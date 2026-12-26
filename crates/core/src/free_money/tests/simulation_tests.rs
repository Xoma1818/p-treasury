use super::simulation::{simulate, Charge, Deposit, Mode, Replacement, SimulationInput};
use super::*;
use crate::reminders::{self, ReminderInput};

const TODAY: &str = "2026-11-01";
const SECOND: &str = "2026-11-02";
const THIRD: &str = "2026-11-03";
const PAYDAY: &str = "2026-11-05";

fn input(mode: Mode) -> SimulationInput {
    SimulationInput {
        mode,
        today: TODAY.into(),
        base_currency: "RUB".into(),
        ..Default::default()
    }
}

fn charge(id: &str, date: &str, amount: i64) -> Charge {
    Charge {
        date: date.into(),
        account_id: id.into(),
        amount,
    }
}

fn reserve(c: &Connection, account: &str, date: &str, value: i64) -> String {
    let goal = goals::create(
        c,
        &GoalInput {
            name: "Отпуск".into(),
            target: 200_000,
            currency_code: "RUB".into(),
            account_id: Some(account.into()),
            deadline: None,
            reserve: true,
        },
    )
    .unwrap();
    goals::deposit(c, &goal, date, value).unwrap();
    goal
}

fn income(c: &Connection, account: &str, date: &str, amount: i64) {
    reminders::create(
        c,
        &ReminderInput {
            title: "Подарок".into(),
            start_at: format!("{date}T10:00"),
            repeat: "once".into(),
            amount: Some(amount),
            account_id: Some(account.into()),
            txn_type: Some("income".into()),
            ..Default::default()
        },
    )
    .unwrap();
}

#[test]
fn separate_purchases_fit_but_together_block_rent_even_before_a_later_income() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    let card = acc(c, "Карта", "debit", 100_000);
    planned(c, "expense", SECOND, &card, 50_000);
    income(c, &card, THIRD, 20_000);
    planned(c, "income", PAYDAY, &card, 200_000);
    let writes = c.total_changes();
    let mut request = input(Mode::Basket);
    request.purchases.push(charge(&card, TODAY, 30_000));
    let one = simulate(c, TODAY, &request).unwrap();
    let home = preview_purchase(c, TODAY, None, None).unwrap();
    assert_eq!(one.forecast, home.account_forecast);
    assert_eq!(one.before.days[0].available, home.today_available.unwrap());
    assert_eq!(one.forecast.until, PAYDAY);
    assert_eq!(one.before.days.len(), 4);
    assert!(one.after.first_gap.is_none());
    assert_eq!(one.daily_impact.unwrap().excess_after, 12_500);

    request.purchases.push(charge(&card, SECOND, 30_000));
    let both = simulate(c, TODAY, &request).unwrap();
    assert_eq!(both.purchase_total, 60_000);
    assert_eq!(both.after.days.last().unwrap().free, 10_000);
    let gap = both.after.first_gap.unwrap();
    assert_eq!((gap.date.as_str(), gap.amount), (SECOND, 10_000));
    let affected = &both.after.accounts[0];
    assert_eq!(affected.id, card);
    assert_eq!(affected.first_gap.as_ref().unwrap().amount, 10_000);
    assert_eq!(both.daily_impact.unwrap().excess_after, 12_500);
    request.purchases.remove(0);
    assert!(simulate(c, TODAY, &request)
        .unwrap()
        .after
        .first_gap
        .is_none());
    request.purchases.push(charge(&card, THIRD, 30_000));
    assert!(simulate(c, TODAY, &request)
        .unwrap()
        .after
        .first_gap
        .is_none());
    assert_eq!(c.total_changes(), writes);
}

#[test]
fn basket_price_keeps_other_rows_and_reserve_and_checks_the_last_cent() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    let card = acc(c, "Карта", "debit", 100_001);
    acc(c, "Другой счёт", "debit", 500_000);
    reserve(c, &card, SECOND, 10_000);
    planned(c, "expense", SECOND, &card, 40_000);
    income(c, &card, THIRD, 20_000);
    planned(c, "income", PAYDAY, &card, 100_000);
    let writes = c.total_changes();
    let mut request = input(Mode::Basket);
    request.purchases = vec![charge(&card, TODAY, 30_000), charge(&card, TODAY, 30_000)];
    request.advice_index = Some(1);
    let trial = simulate(c, TODAY, &request).unwrap();
    let advice = trial.advice.unwrap();
    assert_eq!(trial.purchase_total, 60_000);
    let gap = trial
        .after
        .accounts
        .iter()
        .find_map(|a| a.first_gap.as_ref())
        .unwrap();
    assert_eq!(gap.amount, 9_999);
    assert_eq!(advice.max_price, 20_001);
    assert_eq!(advice.limiting_date, SECOND);
    assert_eq!(advice.affordable_date.as_deref(), Some(THIRD));
    request.purchases[1].amount = advice.max_price;
    let fits = simulate(c, TODAY, &request).unwrap();
    assert!(fits.after.accounts.iter().all(|a| a.first_gap.is_none()));
    request.purchases[1].amount += 1;
    let over = simulate(c, TODAY, &request).unwrap();
    assert_eq!(
        over.after
            .accounts
            .iter()
            .find_map(|a| a.first_gap.as_ref())
            .unwrap()
            .amount,
        1
    );
    request.purchases[1] = charge(&card, THIRD, 40_002);
    let late = simulate(c, TODAY, &request).unwrap().advice.unwrap();
    assert_eq!(late.max_price, 40_001);
    assert!(late.affordable_date.is_none());
    request.advice_index = Some(2);
    assert!(simulate(c, TODAY, &request).is_err());
    assert_eq!(c.total_changes(), writes);
}

#[test]
fn basket_does_not_spend_today_pending_money_or_hide_a_gap_on_another_card() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    let card = acc(c, "Карта", "debit", 2_000);
    let other = acc(c, "Другая", "debit", 1_000);
    income(c, &card, TODAY, 40_000);
    planned(c, "income", PAYDAY, &card, 100_000);
    let writes = c.total_changes();
    let mut request = input(Mode::Basket);
    request.purchases = vec![charge(&card, TODAY, 2_001)];
    request.advice_index = Some(0);
    let advice = simulate(c, TODAY, &request).unwrap().advice.unwrap();
    assert_eq!(advice.max_price, 2_000);
    assert_eq!(advice.affordable_date.as_deref(), Some(SECOND));
    request.purchases.push(charge(&other, SECOND, 1_001));
    let advice = simulate(c, TODAY, &request).unwrap().advice.unwrap();
    assert_eq!(advice.gap_account_id.as_deref(), Some(other.as_str()));
    assert_eq!(advice.existing_gap.unwrap().amount, 1);
    assert_eq!(advice.max_price, 0);
    assert!(advice.affordable_date.is_none());
    assert_eq!(c.total_changes(), writes);
}

#[test]
fn delay_splits_payments_and_purchases_at_both_boundaries_but_carries_balances() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    let card = acc(c, "Карта", "debit", 100_000);
    reserve(c, &card, SECOND, 5_000);
    planned(c, "expense", SECOND, &card, 20_000);
    planned(c, "income", THIRD, &card, 80_000);
    planned(c, "expense", THIRD, &card, 70_000);
    let writes = c.total_changes();
    let mut request = input(Mode::Scenario);
    request.purchases = vec![
        charge(&card, TODAY, 10_000),
        charge(&card, THIRD, 2_100),
        charge(&card, "2026-11-04", 1),
        charge(&card, PAYDAY, 100_000),
    ];
    let normal = simulate(c, TODAY, &request).unwrap();
    assert!(normal.delay.is_none());
    request.delay_days = 2;
    let sim = simulate(c, TODAY, &request).unwrap();
    let split = sim.delay.unwrap();
    // 1–2 ноября. Платёж и покупка в день прежней зарплаты входят только
    // в задержку, дефицит 5 ноября — только в полный прогноз.
    assert_eq!(split.main.purchase_total, 10_000);
    assert_eq!(split.main.after.days.len(), 2);
    assert_eq!(split.main.after.days[1].date, SECOND);
    assert_eq!(split.main.before.days[0].available, 75_000);
    assert_eq!(split.main.after.days[0].available, 65_000);
    assert_eq!(split.main.after.accounts[0].closing, 70_000);
    assert_eq!(split.main.after.accounts[0].free, 65_000);
    assert!(split.main.after.first_gap.is_none());
    assert!(split.main.after.accounts[0].first_gap.is_none());
    // 3–4 ноября. Пришли с остатком 65 000 после резерва. Без задержки
    // к концу 3 ноября было бы 75 000 + 80 000 − 70 000.
    assert_eq!(split.extra.purchase_total, 2_101);
    assert_eq!(split.extra.after.days.len(), 2);
    assert_eq!(split.extra.before.days[0].available, 85_000);
    assert!(split.extra.before.first_gap.is_none());
    assert_eq!(split.extra.after.days[0].free, -7_100);
    assert_eq!(split.extra.after.days[1].date, "2026-11-04");
    let gap = split.extra.after.first_gap.unwrap();
    assert_eq!((gap.date.as_str(), gap.amount), (THIRD, 7_100));
    let account = &split.extra.after.accounts[0];
    assert_eq!(account.first_gap.as_ref().unwrap().amount, 7_100);
    assert_eq!((account.closing, account.free), (-2_101, -7_101));
    assert_eq!(sim.purchase_total, 112_101);
    assert_eq!(sim.after.days[4].free, -27_101);
    assert_eq!(sim.after.days[4].free, normal.after.days[4].free);

    // Если до прежней зарплаты ушли в минус, этот минус тоже переносится.
    request.purchases[0].amount = 90_000;
    let negative = simulate(c, TODAY, &request).unwrap().delay.unwrap();
    assert_eq!(negative.main.after.first_gap.unwrap().amount, 15_000);
    let gap = negative.extra.after.first_gap.unwrap();
    assert_eq!((gap.date.as_str(), gap.amount), (THIRD, 87_100));
    assert_eq!(negative.extra.after.accounts[0].free, -87_101);
    assert_eq!(c.total_changes(), writes);
}

#[test]
fn scenario_overrides_one_salary_once_and_includes_purchases_during_the_delay() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    let card = acc(c, "Карта", "debit", 50_000);
    planned(c, "income", SECOND, &card, 80_000);
    planned(c, "income", SECOND, &card, 10_001);
    planned(c, "expense", THIRD, &card, 35_000);
    let writes = c.total_changes();
    let mut request = input(Mode::Scenario);
    let base = simulate(c, TODAY, &request).unwrap();
    let original = base
        .salaries
        .into_iter()
        .find(|p| p.amount == 80_000)
        .unwrap();
    request.salary = Some(Replacement {
        original,
        amount: 72_003,
    });
    request.delay_days = 3;
    request.income_cut_pct = 25;
    request.purchases = vec![charge(&card, TODAY, 10_000), charge(&card, THIRD, 7_000)];
    let trial = simulate(c, TODAY, &request).unwrap();
    assert_eq!(trial.shifted_date.as_deref(), Some(PAYDAY));
    assert_eq!(trial.before.days[1].free, 140_001);
    assert_eq!(trial.after.days[1].free, 40_000);
    let gap = trial.after.first_gap.unwrap();
    assert_eq!((gap.date.as_str(), gap.amount), (THIRD, 2_000));
    assert_eq!(trial.after.days[4].free, 77_504); // −2 000 + 72 003 + 7 501
    request.salary.as_mut().unwrap().amount = 0;
    assert_eq!(
        simulate(c, TODAY, &request).unwrap().after.days[4].free,
        5_501
    );
    request.salary.as_mut().unwrap().original.amount += 1;
    assert!(simulate(c, TODAY, &request).is_err());
    request.salary = None;
    request.advice_index = Some(0);
    assert!(simulate(c, TODAY, &request).is_err());
    assert_eq!(c.total_changes(), writes);
}

#[test]
fn delayed_salary_moves_only_the_pending_part_today_and_preserves_the_next_payday() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    let card = acc(c, "Карта", "debit", 0);
    cleared(c, "income", TODAY, &card, 120_000);
    planned(c, "income", TODAY, &card, 40_000);
    planned(c, "income", PAYDAY, &card, 90_000);
    let writes = c.total_changes();
    let mut request = input(Mode::Scenario);
    request.delay_days = 5;
    let sim = simulate(c, TODAY, &request).unwrap();
    assert_eq!(sim.salary_date.as_deref(), Some(TODAY));
    assert_eq!(sim.shifted_date.as_deref(), Some("2026-11-06"));
    let split = sim.delay.as_ref().unwrap();
    assert!(split.main.after.days.is_empty());
    assert!(split.main.before.accounts.is_empty());
    assert!(split.main.after.first_gap.is_none());
    assert_eq!(split.main.purchase_total, 0);
    assert_eq!(split.extra.after.days.len(), 5);
    assert_eq!(split.extra.after.days[0].date, TODAY);
    assert_eq!(split.extra.after.days[4].free, 210_000);
    assert_eq!(sim.before.days[0].free, 160_000);
    assert_eq!(sim.after.days[0].free, 120_000);
    assert_eq!(sim.after.days[4].free, 210_000);
    assert_eq!(sim.after.days[5].free, 250_000);
    assert_eq!(sim.after.days.last().unwrap().free, 250_000);
    let basket = simulate(c, TODAY, &input(Mode::Basket)).unwrap();
    assert_eq!(basket.forecast.until, PAYDAY);
    assert_eq!(basket.before.days[0].free, 160_000);
    assert_eq!(basket.before.days[0].available, 120_000);
    assert_eq!(c.total_changes(), writes);
}

#[test]
fn transfer_cannot_fund_its_sender_through_a_direct_or_indirect_same_day_credit() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    let a = acc(c, "А", "debit", 0);
    let b = acc(c, "Б", "debit", 0);
    let transfer = |from: &str, to: &str, amount| {
        let id = transactions::create(
            c,
            &TxnInput {
                kind: "transfer".into(),
                date: SECOND.into(),
                account_id: from.into(),
                amount,
                category_id: None,
                to_account_id: Some(to.into()),
                to_amount: Some(amount),
                payee: None,
                note: None,
            },
        )
        .unwrap();
        c.execute(
            "UPDATE transactions SET status = 'planned' WHERE id = ?1",
            [id],
        )
        .unwrap();
    };
    transfer(&a, &b, 150_000);
    let mut request = input(Mode::Basket);
    request.target_account_id = Some(a.clone());
    let writes = c.total_changes();
    let direct = simulate(c, TODAY, &request).unwrap().transfers.unwrap();
    assert!(direct.steps.is_empty());
    assert_eq!((direct.uncovered, direct.target_free), (150_000, -150_000));
    assert_eq!(c.total_changes(), writes);

    // Собственный остаток третьей карты доступен, поступление А → Б → В нет.
    let third = acc(c, "В", "debit", 20_000);
    transfer(&b, &third, 150_000);
    let writes = c.total_changes();
    for mode in [Mode::Basket, Mode::Scenario] {
        request.mode = mode;
        let indirect = simulate(c, TODAY, &request).unwrap().transfers.unwrap();
        assert_eq!(indirect.steps.len(), 1);
        assert_eq!(indirect.steps[0].source_account_id, third);
        assert_eq!(indirect.steps[0].amount, 20_000);
        assert_eq!(indirect.uncovered, 130_000);
    }
    assert_eq!(c.total_changes(), writes);

    // Если дефицит на другой карте, та же цепочка также не может её пополнить.
    let target = acc(c, "Платежи", "debit", 0);
    request.target_account_id = Some(target.clone());
    request.purchases = vec![charge(&target, THIRD, 150_000)];
    let other = simulate(c, TODAY, &request).unwrap().transfers.unwrap();
    assert!(other.blocked_credits);
    assert_eq!(other.uncovered, 130_000);
    assert_eq!(other.steps.len(), 1);
    assert_eq!(other.steps[0].amount, 20_000);
    c.execute(
        "UPDATE accounts SET opening_balance=150000 WHERE id=?1",
        [&a],
    )
    .unwrap();
    let funded = simulate(c, TODAY, &request).unwrap().transfers.unwrap();
    assert!(!funded.blocked_credits);
    assert_eq!(funded.uncovered, 0);

    // Утром А нужен весь остаток, чтобы деньги прошли по кругу А → Б → В → А.
    // Возврат на А в тот же день не позволяет заранее потратить даже копейку.
    transfer(&third, &a, 150_000);
    let mut basket = input(Mode::Basket);
    basket.purchases = vec![charge(&a, TODAY, 1)];
    basket.advice_index = Some(0);
    let result = simulate(c, TODAY, &basket).unwrap();
    let advice = result.advice.unwrap();
    assert_eq!(advice.max_price, 0);
    assert_eq!(advice.limiting_date, SECOND);
    assert_eq!(advice.affordable_date.as_deref(), Some(THIRD));
    assert!(result.transfers.unwrap().blocked_credits);
}

#[test]
fn restricted_balance_never_funds_a_transfer_and_late_money_cannot_cover_an_earlier_gap() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    let card = acc(c, "Карта", "debit", 0);
    let first = acc(c, "Первая", "debit", 100_000);
    let second = acc(c, "Вторая", "debit", 80_000);
    planned(c, "expense", SECOND, &card, 150_000);
    planned(c, "expense", THIRD, &first, 10_000);
    planned(c, "income", PAYDAY, &card, 500_000);
    reserve(c, &second, THIRD, 20_000);
    let mut request = input(Mode::Basket);
    request.target_account_id = Some(card.clone());
    let writes = c.total_changes();
    let result = simulate(c, TODAY, &request).unwrap();
    let plan = result.transfers.unwrap();
    assert_eq!((plan.needed, plan.uncovered), (150_000, 0));
    assert_eq!(plan.steps.len(), 2);
    for step in &plan.steps {
        assert_eq!(step.date, SECOND);
        assert_eq!(step.target_closing, 0);
        if step.source_account_id == first {
            assert_eq!((step.amount, step.source_closing), (90_000, 10_000));
        } else {
            assert_eq!(step.source_account_id, second);
            assert_eq!((step.amount, step.source_closing), (60_000, 20_000));
        }
    }
    assert_eq!(c.total_changes(), writes);

    reserve(c, &first, THIRD, 5_000);
    // Зачисление в день пополнения резерва покрыло бы его вовремя.
    // Здесь проверяем поступление на следующий день после резервирования.
    income(c, &second, "2026-11-04", 100_000);
    let writes = c.total_changes();
    let plan = simulate(c, TODAY, &request).unwrap().transfers.unwrap();
    assert_eq!((plan.uncovered, plan.target_free), (5_000, -5_000));
    assert_eq!(plan.uncovered_date.as_deref(), Some(SECOND));
    assert_eq!(plan.steps.iter().map(|s| s.amount).sum::<i64>(), 145_000);
    assert_eq!(c.total_changes(), writes);
}

#[test]
fn income_only_becomes_available_after_credit_and_a_source_cannot_be_used_twice() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    let card = acc(c, "Карта", "debit", 0);
    let other = acc(c, "Источник", "debit", 1_000);
    income(c, &card, TODAY, 1_500);
    income(c, &other, THIRD, 300);
    let mut request = input(Mode::Basket);
    request.purchases = vec![
        charge(&card, TODAY, 500),
        charge(&card, SECOND, 1_500),
        charge(&card, THIRD, 850),
    ];
    let result = simulate(c, TODAY, &request).unwrap();
    let risk = result
        .after
        .accounts
        .iter()
        .find(|a| a.id == card)
        .unwrap()
        .first_gap
        .as_ref()
        .unwrap();
    assert_eq!(
        (risk.date.as_str(), risk.amount, risk.before_inflows),
        (TODAY, 500, true)
    );
    let plan = result.transfers.unwrap();
    assert_eq!(plan.steps.len(), 2);
    assert_eq!(
        (plan.steps[0].date.as_str(), plan.steps[0].amount),
        (TODAY, 500)
    );
    assert_eq!(
        (plan.steps[1].date.as_str(), plan.steps[1].amount),
        (THIRD, 800)
    );
    assert_eq!((plan.uncovered, plan.target_free), (50, -50));
}

#[test]
fn shifted_payday_with_cut_replacement_and_deposit_leaves_journal_and_schedule_unchanged() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    let card = acc(c, "Карта", "debit", 45_000);
    cleared(c, "income", TODAY, &card, 5_000);
    planned(c, "income", PAYDAY, &card, 100_001);
    planned(c, "income", PAYDAY, &card, 10_000);
    planned(c, "expense", "2026-11-06", &card, 50_000);
    let goal = reserve(c, &card, SECOND, 10_000);
    let writes = c.total_changes();
    let mut request = input(Mode::Scenario);
    let base = simulate(c, TODAY, &request).unwrap();
    assert_eq!(base.before.days[4].free, 150_001);
    assert_eq!(base.before.days[5].free, 100_001);
    request.delay_days = 5;
    request.income_cut_pct = 20;
    request.purchases.push(charge(&card, THIRD, 2_500));
    request.payment = Some(Replacement {
        original: base.payments[0].clone(),
        amount: 55_000,
    });
    request.savings = Some(Deposit {
        change: charge(&card, SECOND, 5_000),
        original: Some(base.deposits[0].clone()),
    });
    let sim = simulate(c, TODAY, &request).unwrap();
    assert_eq!(sim.shifted_date.as_deref(), Some("2026-11-10"));
    assert_eq!(sim.after.days[4].free, 42_500);
    let risk = sim.after.first_gap.unwrap();
    assert_eq!((risk.date.as_str(), risk.amount), ("2026-11-06", 12_500));
    assert_eq!(sim.after.days[8].free, -12_500);
    assert_eq!(sim.after.days[9].free, 75_501);
    assert_eq!(sim.after.accounts[0].closing, 80_501);
    assert_eq!(sim.after.accounts[0].free, 75_501);
    let reset = simulate(c, TODAY, &input(Mode::Scenario)).unwrap();
    assert_eq!(reset.after.days[9].free, 100_001);
    assert_eq!(c.total_changes(), writes);

    goals::deposit(c, &goal, THIRD, -10_000).unwrap();
    reserve(c, &card, TODAY, 5_000);
    let writes = c.total_changes();
    assert!(simulate(c, TODAY, &request).is_err());
    let updated = simulate(c, TODAY, &input(Mode::Scenario)).unwrap();
    assert_eq!(updated.deposits[0].minimum, 10_000);
    request.savings.as_mut().unwrap().original = Some(updated.deposits[0].clone());
    assert!(simulate(c, TODAY, &request).is_err());
    assert_eq!(c.total_changes(), writes);
    assert_eq!(
        simulate(c, TODAY, &input(Mode::Scenario))
            .unwrap()
            .before
            .days[9]
            .free,
        105_001
    );
}

#[test]
fn rejects_stale_card_currency_date_amount_and_payment_without_writing() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    crate::settings::set(c, "month_start_day", "15").unwrap();
    let card = acc(c, "Карта", "debit", 50_000);
    let cash = acc(c, "Наличные", "cash", 100);
    planned(c, "expense", SECOND, &card, 5_000);
    let writes = c.total_changes();
    let mut request = input(Mode::Basket);
    let baseline = simulate(c, TODAY, &request).unwrap();
    assert_eq!(baseline.forecast.until, "2026-11-15");
    for invalid in [
        charge(&card, "2026-11-15", 10),
        charge(&card, "2026-11-1", 10),
        charge(&card, "2026-10-31", 10),
        charge("unknown", TODAY, 10),
        charge(&cash, TODAY, 10),
        charge(&card, TODAY, 0),
        charge(&card, TODAY, -1),
        charge(&card, TODAY, 1_i64 << 53),
    ] {
        request.purchases = vec![invalid];
        assert!(simulate(c, TODAY, &request).is_err());
    }
    request.purchases.clear();
    request.base_currency = "USD".into();
    assert!(simulate(c, TODAY, &request).is_err());
    let mut request = input(Mode::Scenario);
    request.delay_days = 5;
    assert!(simulate(c, TODAY, &request).is_err());
    request.delay_days = 0;
    let mut original = simulate(c, TODAY, &request).unwrap().payments.remove(0);
    original.amount += 1;
    request.payment = Some(Replacement {
        original,
        amount: 9_000,
    });
    assert!(simulate(c, TODAY, &request).is_err());
    assert_eq!(
        simulate(c, TODAY, &input(Mode::Basket)).unwrap().forecast,
        baseline.forecast
    );
    assert_eq!(c.total_changes(), writes);
}

#[test]
fn incomplete_fx_blocks_suggestions_and_foreign_balance_is_not_a_ruble_source() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    let target = acc(c, "Карта", "debit", 0);
    acc(c, "Запас", "debit", 1_000);
    let foreign =
        accounts::create(c, &accounts::tests::input("Доллары", "debit", "USD", 100)).unwrap();
    planned(c, "expense", SECOND, &target, 1_500);
    let mut request = input(Mode::Basket);
    let incomplete = simulate(c, TODAY, &request).unwrap();
    assert_eq!(incomplete.forecast.missing_rates, ["USD"]);
    assert!(incomplete.transfers.is_none());
    request.purchases.push(charge(&target, TODAY, 1));
    request.advice_index = Some(0);
    assert!(simulate(c, TODAY, &request).unwrap().advice.is_none());
    request.purchases.clear();
    request.advice_index = None;
    currencies::set_rate(c, TODAY, "USD", "RUB", "90.4").unwrap();
    currencies::set_rate(c, SECOND, "USD", "RUB", "95").unwrap();
    let writes = c.total_changes();
    let result = simulate(c, TODAY, &request).unwrap();
    assert_eq!(result.before.days[0].free, 10_040);
    let plan = result.transfers.unwrap();
    assert_eq!(plan.uncovered, 500);
    assert_eq!(plan.steps.len(), 1);
    assert_ne!(plan.steps[0].source_account_id, foreign);
    request.purchases.push(charge(&foreign, SECOND, 100));
    assert!(simulate(c, TODAY, &request).is_err());
    assert_eq!(c.total_changes(), writes);
}

#[test]
fn reduction_excludes_purchase_refunds_and_internal_transfers() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    let card = acc(c, "Карта", "debit", 10_000);
    let other = acc(c, "Запас", "debit", 0);
    let purchase = cleared(c, "expense", TODAY, &card, 3_000);
    crate::refunds::create(
        c,
        &crate::refunds::RefundInput {
            of: purchase,
            date: SECOND.into(),
            amount: 2_000,
            account_id: None,
            in_purchase_month: false,
            note: None,
        },
    )
    .unwrap();
    transactions::create(
        c,
        &TxnInput {
            kind: "transfer".into(),
            date: SECOND.into(),
            account_id: card.clone(),
            amount: 1_000,
            category_id: None,
            to_account_id: Some(other.clone()),
            to_amount: None,
            payee: None,
            note: None,
        },
    )
    .unwrap();
    income(c, &card, SECOND, 1_000);
    let writes = c.total_changes();
    let mut request = input(Mode::Scenario);
    request.income_cut_pct = 20;
    let result = simulate(c, TODAY, &request).unwrap();
    assert_eq!(result.before.days[1].free, 10_000);
    assert_eq!(result.after.days[1].free, 9_800);
    let balance = |id: &str| {
        result
            .after
            .accounts
            .iter()
            .find(|a| a.id == id)
            .unwrap()
            .closing
    };
    assert_eq!((balance(&card), balance(&other)), (8_800, 1_000));
    assert_eq!(c.total_changes(), writes);
}
