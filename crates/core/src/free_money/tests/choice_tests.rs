use super::*;
use crate::{reconciliation, reminders, subscriptions};

const DAY: &str = "2026-11-01";

fn pay(
    c: &Connection,
    account: &str,
    price: i64,
    transfer: Option<TransferTrial>,
    include_series: Vec<String>,
) -> Result<PurchasePreview> {
    preview_card_purchase(
        c,
        DAY,
        Some(price),
        Some("RUB"),
        Some(&PurchaseOptions {
            account_id: Some(account.into()),
            purchase_date: None,
            transfer,
            include_series,
        }),
    )
}

fn gift(c: &Connection, account: &str, date: &str, amount: i64) {
    reminders::create(
        c,
        &reminders::ReminderInput {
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
fn daily_plan_checks_quiet_days_and_restores_actual_spending_only_once() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    let card = acc(c, "Карта", "debit", 100_000);
    let cash = acc(c, "Наличные", "cash", 0);
    let purchase = cleared(c, "expense", DAY, &card, 3_500);
    let spread = cleared(c, "expense", DAY, &card, 2_001);
    transactions::set_spread(c, &spread, Some(3)).unwrap();
    crate::refunds::create(
        c,
        &crate::refunds::RefundInput {
            of: purchase,
            date: DAY.into(),
            amount: 500,
            account_id: None,
            in_purchase_month: true,
            note: None,
        },
    )
    .unwrap();
    transactions::create(
        c,
        &TxnInput {
            kind: "transfer".into(),
            date: DAY.into(),
            account_id: card.clone(),
            amount: 1_000,
            category_id: None,
            to_account_id: Some(cash),
            to_amount: None,
            payee: None,
            note: None,
        },
    )
    .unwrap();
    planned(c, "expense", "2026-11-02", &card, 40_000);
    gift(c, &card, "2026-11-04", 90_000);
    planned(c, "income", "2026-11-05", &card, 200_000);
    let changes = c.total_changes();
    let p = preview_purchase(c, DAY, None, None).unwrap();
    assert_eq!((p.before.liquid, p.before.per_day), (94_999, 36_249));
    assert_eq!(p.today_available, Some(54_999));
    let daily = p.daily_plan.unwrap();
    assert_eq!(daily.free_by_day, [94_999, 54_999, 54_999, 144_999]);
    // До подарка три дня на 60 000, включая уже потраченные 5 001.
    assert_eq!(daily.limiting_date, "2026-11-03");
    assert_eq!(
        (daily.amount, daily.spent, daily.remaining),
        (20_000, 5_001, 14_999)
    );
    assert!(p.daily_impact.is_none());
    assert_eq!(daily.rows.len(), 4);
    assert_eq!(
        daily.rows.iter().filter_map(|row| row.counted).sum::<i64>(),
        daily.spent
    );
    assert!(daily
        .rows
        .iter()
        .any(|r| r.id == spread && r.counted == Some(2_001)));
    assert!(daily
        .rows
        .iter()
        .any(|r| r.refund && r.counted == Some(-500)));
    assert!(daily
        .rows
        .iter()
        .any(|r| r.reason == Some("transfer") && r.counted.is_none()));
    let check = pay(c, &card, 50_000, None, vec![]).unwrap();
    assert_eq!(check.daily_plan, Some(daily));
    assert_eq!(
        check.daily_impact,
        check.choice.unwrap().planned.daily_impact
    );
    let impact = check.daily_impact.unwrap();
    assert_eq!(check.shortfall, 0);
    assert_eq!(
        (impact.remaining_before, impact.remaining_after),
        (14_999, 0)
    );
    assert_eq!((impact.excess_before, impact.excess_after), (0, 35_001));
    assert_eq!(impact.pending_gap, 0);
    assert_eq!(c.total_changes(), changes);
}

#[test]
fn daily_rows_separate_non_forecast_and_excluded_spending_and_use_today_rate() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    let card = acc(c, "Карта", "debit", 100_000);
    let cash = acc(c, "Наличные", "cash", 30_000);
    let euro = accounts::create(c, &accounts::tests::input("Евро", "debit", "EUR", 500)).unwrap();
    currencies::set_rate(c, "2026-10-31", "EUR", "RUB", "99").unwrap();
    currencies::set_rate(c, DAY, "EUR", "RUB", "100").unwrap();
    let converted = cleared(c, "expense", DAY, &euro, 123);
    let hidden = cleared(c, "expense", DAY, &card, 5_000);
    let outside = cleared(c, "expense", DAY, &cash, 600);
    transactions::set_spending_excluded(c, &hidden, true).unwrap();
    forecast::set_excluded_accounts(c, &[cash]).unwrap();
    let changes = c.total_changes();
    let daily = preview_purchase(c, DAY, None, None)
        .unwrap()
        .daily_plan
        .unwrap();
    assert_eq!(daily.spent, 12_300);
    assert_eq!(daily.rows.len(), 3);
    assert!(daily
        .rows
        .iter()
        .any(|r| r.id == converted && r.amount == 123 && r.counted == Some(12_300)));
    assert!(daily
        .rows
        .iter()
        .any(|r| r.id == hidden && r.reason == Some("excluded") && r.counted.is_none()));
    assert!(daily
        .rows
        .iter()
        .any(|r| r.id == outside && r.reason == Some("account") && r.counted.is_none()));
    assert_eq!(c.total_changes(), changes);
}

#[test]
fn purchase_without_a_card_only_affects_todays_spending_if_made_today() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    let cash = acc(c, "Наличные", "cash", 90_000);
    planned(c, "income", "2026-11-04", &cash, 250_000);
    let changes = c.total_changes();
    let now = preview_purchase(c, DAY, Some(30_000), Some("RUB")).unwrap();
    let now = now.daily_impact.unwrap();
    assert_eq!((now.remaining_before, now.remaining_after), (30_000, 0));
    assert_eq!(now.excess_after, 0);
    let later = preview_card_purchase(
        c,
        DAY,
        Some(30_000),
        Some("RUB"),
        Some(&PurchaseOptions {
            account_id: None,
            purchase_date: Some("2026-11-03".into()),
            transfer: None,
            include_series: vec![],
        }),
    )
    .unwrap();
    assert_eq!(later.after_free, 60_000);
    let later = later.choice.unwrap().planned.daily_impact.unwrap();
    assert_eq!(
        (later.remaining_before, later.remaining_after),
        (30_000, 30_000)
    );
    assert_eq!(later.excess_after, 0);
    assert_eq!(c.total_changes(), changes);
}

#[test]
fn daily_rows_distinguish_an_excluded_refund_from_an_excluded_purchase() {
    let mut db = Storage::open_in_memory().unwrap();
    let c = db.conn_mut();
    crate::categories::seed_defaults(c).unwrap();
    let card = acc(c, "Карта", "debit", 100_000);
    let purchase = cleared(c, "expense", DAY, &card, 5_000);
    let refund = crate::refunds::create(
        c,
        &crate::refunds::RefundInput {
            of: purchase.clone(),
            date: DAY.into(),
            amount: 900,
            account_id: None,
            in_purchase_month: false,
            note: None,
        },
    )
    .unwrap();
    let details = |conn: &Connection| {
        let changes = conn.total_changes();
        let preview = preview_purchase(conn, DAY, None, None).unwrap();
        assert_eq!(conn.total_changes(), changes);
        assert_eq!(preview.before.liquid, 95_900);
        let daily = preview.daily_plan.unwrap();
        let reason = daily
            .rows
            .iter()
            .find(|row| row.id == refund)
            .unwrap()
            .reason;
        (daily.spent, reason)
    };
    assert_eq!(details(c), (4_100, None));
    crate::bank_inclusion::set(c, &refund, Some(&card), Some(false)).unwrap();
    assert_eq!(details(c), (5_000, Some("excluded")));
    crate::bank_inclusion::set(c, &refund, Some(&card), None).unwrap();
    crate::bank_inclusion::set(c, &purchase, Some(&card), Some(false)).unwrap();
    assert_eq!(details(c), (0, Some("purchase")));
    crate::bank_inclusion::set(c, &purchase, Some(&card), None).unwrap();
    assert_eq!(details(c), (4_100, None));
}

#[test]
fn today_available_reserves_payments_even_if_income_is_due_today() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    let card = acc(c, "Карта", "debit", 5_000);
    gift(c, &card, DAY, 10_000);
    planned(c, "expense", DAY, &card, 4_000);
    planned(c, "income", "2026-11-02", &card, 200_000);
    let p = preview_purchase(c, DAY, None, None).unwrap();
    assert_eq!((p.before.per_day, p.today_available), (11_000, Some(1_000)));
    let daily = p.daily_plan.unwrap();
    assert_eq!(daily.free_by_day, [11_000]);
    assert_eq!(daily.before_inflows, 1_000);
    assert_eq!((daily.amount, daily.remaining), (1_000, 1_000));
    let impact = pay(c, &card, 1_200, None, vec![])
        .unwrap()
        .daily_impact
        .unwrap();
    assert_eq!((impact.pending_gap, impact.excess_after), (200, 200));
    cleared(c, "expense", DAY, &card, 1_001);
    let p = preview_purchase(c, DAY, None, None).unwrap();
    let daily = p.daily_plan.unwrap();
    assert_eq!((daily.before_inflows, p.today_available), (-1, Some(0)));
    assert_eq!(
        (daily.amount, daily.spent, daily.remaining),
        (1_000, 1_001, 0)
    );
}

#[test]
fn pending_income_today_cannot_fund_spending_before_a_payment() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    let a = acc(c, "А", "debit", 1_000);
    let b = acc(c, "Б", "debit", 100_000);
    gift(c, &a, DAY, 2_000);
    planned(c, "expense", DAY, &a, 800);
    planned(c, "income", "2026-11-02", &a, 200_000);
    let changes = c.total_changes();
    let check = |price, transfer| pay(c, &a, price, transfer, vec![]).unwrap();
    let preview = check(400, None);
    assert_eq!(preview.today_available, Some(100_200));
    assert_eq!(preview.daily_impact.unwrap().pending_gap, 0);
    let scenario = preview.choice.unwrap().planned;
    let after = card(&scenario, &a);
    assert!(after.first_gap.is_none());
    assert_eq!(
        (after.minimum, after.closing, after.pending_gap),
        (600, 1_800, 200)
    );
    assert_eq!(scenario.earliest_date, None);
    assert_eq!(scenario.sources, std::slice::from_ref(&b));
    assert_eq!(after.transfer_needed, 200);
    assert_eq!(scenario.alternatives, std::slice::from_ref(&b));
    let exact = check(200, None).choice.unwrap().planned;
    assert_eq!(card(&exact, &a).pending_gap, 0);
    assert_eq!(exact.earliest_date.as_deref(), Some(DAY));
    let moved = check(400, Some(trial(&b, &a, 200))).choice.unwrap().planned;
    assert_eq!(card(&moved, &a).pending_gap, 0);
    assert_eq!(moved.earliest_date.as_deref(), Some(DAY));
    let short = check(400, Some(trial(&b, &a, 199))).choice.unwrap().planned;
    assert_eq!(card(&short, &a).pending_gap, 1);
    assert_eq!(short.earliest_date, None);
    assert_eq!(c.total_changes(), changes);

    // У отправителя до зачисления остаётся 1,99 ₽. Наличие третьего
    // счёта исключает нехватку в общей сумме, но не на самом отправителе.
    acc(c, "Наличные", "cash", 100_000);
    planned(c, "expense", DAY, &b, 99_801);
    gift(c, &b, DAY, 1_000);
    let changes = c.total_changes();
    let original = check(400, None).choice.unwrap().planned;
    assert!(!original.sources.contains(&b));
    assert!(!original.alternatives.contains(&b));
    let moved = check(400, Some(trial(&b, &a, 200))).choice.unwrap().planned;
    assert_eq!(moved.after.pending_gap, 0);
    assert_eq!(card(&moved, &a).pending_gap, 0);
    assert_eq!(card(&moved, &b).pending_gap, 1);
    assert_eq!(moved.earliest_date, None);
    assert_eq!(c.total_changes(), changes);
}

#[test]
fn future_purchase_can_wait_for_todays_receipts_and_other_cards_keep_their_currency() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    let a = acc(c, "Карта", "debit", 1_000);
    gift(c, &a, DAY, 2_000);
    planned(c, "expense", DAY, &a, 800);
    planned(c, "income", "2026-11-03", &a, 200_000);
    let check = || {
        preview_card_purchase(
            c,
            DAY,
            Some(400),
            Some("RUB"),
            Some(&PurchaseOptions {
                account_id: Some(a.clone()),
                purchase_date: Some("2026-11-02".into()),
                ..Default::default()
            }),
        )
        .unwrap()
        .choice
        .unwrap()
        .planned
    };
    let later = check();
    assert_eq!(later.earliest_date.as_deref(), Some("2026-11-02"));
    assert_eq!(card(&later, &a).pending_gap, 0);
    let euro = accounts::create(c, &accounts::tests::input("Евро", "debit", "EUR", 100)).unwrap();
    currencies::set_rate(c, DAY, "EUR", "RUB", "100").unwrap();
    acc(c, "Запас", "cash", 100_000);
    planned(c, "expense", DAY, &euro, 120);
    // Сумма напоминания в базовой валюте. По курсу 100 ₽ за евро это 50 евроцентов.
    gift(c, &euro, DAY, 5_000);
    let changes = c.total_changes();
    let risk = check();
    assert_eq!(risk.after.pending_gap, 0);
    assert_eq!(card(&risk, &euro).pending_gap, 20);
    assert!(card(&risk, &euro).first_gap.is_none());
    assert_eq!(risk.earliest_date, None);
    assert_eq!(c.total_changes(), changes);
}

#[test]
fn first_day_agrees_with_trying_each_date_even_for_payments_due_today() {
    let dates = [DAY, "2026-11-02", "2026-11-03"];
    let changes = [-100, 0, 100];
    for now in changes {
        for tomorrow in changes {
            for last in changes {
                let mut schedule = by_account::Schedule::default();
                for (day, amount) in dates.into_iter().zip([now, tomorrow, last]) {
                    if amount != 0 {
                        schedule.add(day, "Платёж", amount).unwrap();
                    }
                }
                for (i, end) in ["2026-11-02", "2026-11-03", "2026-11-04"]
                    .iter()
                    .enumerate()
                {
                    if (i < 1 && tomorrow != 0) || (i < 2 && last != 0) {
                        continue;
                    }
                    for price in [1, 100, 101, 200] {
                        let expected = dates[..=i].iter().copied().find(|day| {
                            schedule
                                .with_purchase(DAY, 120, 20, day, price)
                                .unwrap()
                                .first_gap
                                .is_none()
                        });
                        let first = schedule.earliest(DAY, end, 120, 20, price).unwrap();
                        assert_eq!(
                            first.as_deref(),
                            expected,
                            "{now} {tomorrow} {last} {price}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn inactive_account_after_salary_does_not_hide_the_spending_limit() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    let a = acc(c, "Карта", "debit", 100_000);
    planned(c, "income", "2026-11-03", &a, 500_000);
    let later = acc(c, "Позже", "debit", 0);
    c.execute(
        "UPDATE accounts SET opening_date='2026-12-01' WHERE id=?1",
        [&later],
    )
    .unwrap();
    let check = pay(c, &a, 80_000, None, vec![]).unwrap();
    assert_eq!(check.today_available, Some(100_000));
    assert_eq!(
        check.choice.unwrap().planned.earliest_date.as_deref(),
        Some(DAY)
    );
    c.execute(
        "UPDATE accounts SET currency_code='USD' WHERE id=?1",
        [&later],
    )
    .unwrap();
    let foreign = pay(c, &a, 80_000, None, vec![]).unwrap();
    assert!(foreign.before.missing_rates.is_empty());
    assert_eq!(foreign.today_available, Some(100_000));
    assert_eq!(
        foreign.choice.unwrap().planned.earliest_date.as_deref(),
        Some(DAY)
    );
    c.execute(
        "UPDATE accounts SET currency_code='RUB' WHERE id=?1",
        [&later],
    )
    .unwrap();
    planned(c, "expense", "2026-11-02", &later, 40_000);
    let risk = pay(c, &a, 80_000, None, vec![]).unwrap();
    assert_eq!(risk.today_available, None);
    assert!(risk.choice.unwrap().planned.date_incomplete);
}

#[test]
fn today_limit_and_first_affordable_day_use_the_same_plan_and_exclude_salary() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    let a = acc(c, "Карта", "debit", 100_000);
    planned(c, "expense", "2026-11-02", &a, 90_000);
    gift(c, &a, "2026-11-03", 200_000);
    planned(c, "income", "2026-11-04", &a, 500_000);
    let changes = c.total_changes();
    let home = preview_purchase(c, DAY, None, None).unwrap();
    assert_eq!(home.before.free, 210_000);
    assert_eq!(home.before.per_day, 70_000);
    assert_eq!(home.today_available, Some(10_000));
    let check = |date: &str, price| {
        preview_card_purchase(
            c,
            DAY,
            Some(price),
            Some("RUB"),
            Some(&PurchaseOptions {
                account_id: Some(a.clone()),
                purchase_date: Some(date.into()),
                ..Default::default()
            }),
        )
    };
    let now = pay(c, &a, 70_000, None, vec![]).unwrap();
    assert_eq!(now, check(DAY, 70_000).unwrap());
    assert_eq!(now.shortfall, 60_000);
    let choice = now.choice.unwrap();
    assert_eq!(choice.purchase_date, DAY);
    assert_eq!(choice.planned.earliest_date.as_deref(), Some("2026-11-03"));
    let later = check("2026-11-03", 70_000).unwrap();
    assert_eq!(later.before, home.before);
    assert_eq!(later.today_available, home.today_available);
    assert_eq!((later.after_free, later.shortfall), (140_000, 0));
    let later = later.choice.unwrap();
    assert_eq!(later.purchase_date, "2026-11-03");
    assert_eq!(later.planned.after.free_minimum, 10_000);
    assert_eq!(card(&later.planned, &a).free_minimum, 10_000);
    assert_eq!(later.planned.earliest_date, choice.planned.earliest_date);
    let over = check("2026-11-03", 210_001).unwrap();
    assert_eq!(over.shortfall, 1);
    let scenario = over.choice.unwrap().planned;
    assert_eq!(scenario.earliest_date, None);
    assert!(!scenario.date_incomplete);
    for day in ["2026-10-31", "2026-11-04", "2026-11-05", "", "2026-11-0x"] {
        assert!(check(day, 1).is_err());
    }
    assert_eq!(c.total_changes(), changes);
}

#[test]
fn pay_later_compares_cards_on_the_chosen_date_but_moves_money_today() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::settings::set(c, "month_start_day", "4").unwrap();
    let a = acc(c, "Карта А", "debit", 1_000);
    let b = acc(c, "Карта Б", "debit", 2_000);
    gift(c, &b, "2026-11-02", 8_000);
    gift(c, &a, "2026-11-03", 9_000);
    let changes = c.total_changes();
    let check = |date: &str, transfer| {
        preview_card_purchase(
            c,
            DAY,
            Some(10_000),
            Some("RUB"),
            Some(&PurchaseOptions {
                account_id: Some(a.clone()),
                purchase_date: Some(date.into()),
                transfer,
                ..Default::default()
            }),
        )
    };
    assert!(check("2026-11-04", None).is_err());
    let tomorrow = check("2026-11-02", None).unwrap();
    assert_eq!(tomorrow.before.until, "2026-11-04");
    assert_eq!(tomorrow.shortfall, 0);
    let plan = tomorrow.choice.unwrap().planned;
    assert_eq!(plan.earliest_date.as_deref(), Some("2026-11-03"));
    assert_eq!(card(&plan, &a).needed, 9_000);
    assert_eq!(plan.alternatives, std::slice::from_ref(&b));
    assert!(plan.sources.is_empty());
    let moved = check("2026-11-02", Some(trial(&b, &a, 9_000))).unwrap();
    let moved = moved.choice.unwrap().planned;
    assert_eq!(card(&moved, &a).needed, 0);
    assert_eq!(card(&moved, &b).needed, 7_000);
    assert_eq!(moved.earliest_date, None);
    let last = check("2026-11-03", None).unwrap().choice.unwrap().planned;
    assert_eq!(card(&last, &a).free_minimum, 0);
    assert_eq!(last.earliest_date, plan.earliest_date);
    assert_eq!(c.total_changes(), changes);
}

fn card<'a>(scenario: &'a choice::Scenario, id: &str) -> &'a by_account::Projection {
    &scenario
        .accounts
        .iter()
        .find(|line| line.id == id)
        .unwrap()
        .after
}

#[test]
fn choice_keeps_total_and_checks_source_and_target_down_to_one_kopeck() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    let a = acc(c, "Карта А", "debit", 200_000);
    let b = acc(c, "Карта Б", "debit", 800_000);
    planned(c, "expense", "2026-11-02", &a, 180_000);
    planned(c, "income", "2026-11-05", &a, 1_000_000);
    let changes = c.total_changes();
    let check = |from: &str, transfer| {
        pay(c, from, 70_000, transfer, vec![])
            .unwrap()
            .choice
            .unwrap()
            .planned
    };
    let pa = check(&a, None);
    let pb = check(&b, None);
    let moved = check(&a, Some(trial(&b, &a, 50_000)));
    assert_eq!(pa.earliest_date, None);
    assert_eq!(pb.earliest_date.as_deref(), Some(DAY));
    assert_eq!(moved.earliest_date.as_deref(), Some(DAY));
    assert_eq!(pa.before.free_minimum, 820_000);
    assert_eq!(pa.after, pb.after);
    assert_eq!(pa.after, moved.after);
    assert!(pa.daily_impact.is_some());
    assert_eq!(pa.daily_impact, pb.daily_impact);
    assert_eq!(pa.daily_impact, moved.daily_impact);
    assert_eq!(
        (pa.after.free_closing, pa.after.free_minimum),
        (750_000, 750_000)
    );
    assert_eq!(pa.after.free_minimum_date, "2026-11-02");
    assert_eq!(pa.alternatives, std::slice::from_ref(&b));
    assert_eq!(pa.sources, std::slice::from_ref(&b));
    assert_eq!(
        (card(&pa, &a).minimum, card(&pa, &b).minimum),
        (-50_000, 800_000)
    );
    assert_eq!(card(&pa, &a).first_gap.as_ref().unwrap().date, "2026-11-02");
    assert_eq!(
        (card(&pb, &a).minimum, card(&pb, &b).minimum),
        (20_000, 730_000)
    );
    assert_eq!(
        (card(&moved, &a).minimum, card(&moved, &b).minimum),
        (0, 750_000)
    );
    assert!(card(&moved, &a).first_gap.is_none());
    assert_eq!(card(&check(&a, Some(trial(&b, &a, 49_999))), &a).needed, 1);
    assert_eq!(c.total_changes(), changes);

    // Ни одна карта не покрывает цену целиком. Ровно 500 ₽ можно перевести.
    planned(c, "expense", "2026-11-03", &b, 750_000);
    let exact = check(&a, None);
    assert!(exact.alternatives.is_empty());
    assert_eq!(exact.sources, std::slice::from_ref(&b));
    let shifted = check(&a, Some(trial(&b, &a, 50_001)));
    assert_eq!(card(&shifted, &b).needed, 1);
    planned(c, "expense", "2026-11-04", &b, 1);
    assert!(check(&a, None).sources.is_empty());
}

#[test]
fn early_gap_precedes_minimum_and_is_not_removed_by_later_topup() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    let a = acc(c, "Карта А", "debit", 100_000);
    let b = acc(c, "Карта Б", "debit", 0);
    planned(c, "expense", "2026-11-02", &a, 10_001);
    planned(c, "expense", "2026-11-03", &b, 15_000);
    reminders::create(
        c,
        &reminders::ReminderInput {
            title: "Подарок".into(),
            start_at: "2026-11-04T09:00".into(),
            repeat: "once".into(),
            txn_type: Some("income".into()),
            amount: Some(50_000),
            account_id: Some(b.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    let p = pay(c, &a, 90_000, None, vec![]).unwrap();
    let s = p.choice.unwrap().planned;
    assert_eq!(p.after_free, 34_999);
    assert_eq!(s.earliest_date, None);
    let gap = s.after.first_gap.as_ref().unwrap();
    assert_eq!((gap.date.as_str(), gap.gap), ("2026-11-02", 1));
    assert_eq!(s.after.free_minimum_date, "2026-11-03");
    assert_eq!(s.after.free_minimum, -15_001);
    assert_eq!(card(&s, &a).needed, 1);
    assert_eq!(card(&s, &b).first_gap.as_ref().unwrap().date, "2026-11-03");
    assert!(s.alternatives.is_empty() && s.sources.is_empty());
}

#[test]
fn reserve_starting_tomorrow_counts_even_when_released_before_payday() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    let a = acc(c, "Карта", "debit", 100_000);
    planned(c, "income", "2026-11-05", &a, 300_000);
    let goal = goals::create(
        c,
        &GoalInput {
            name: "Резерв".into(),
            target: 100_000,
            currency_code: "RUB".into(),
            account_id: Some(a.clone()),
            deadline: None,
            reserve: true,
        },
    )
    .unwrap();
    goals::deposit(c, &goal, "2026-11-02", 80_000).unwrap();
    goals::deposit(c, &goal, "2026-11-03", -80_000).unwrap();
    let p = pay(c, &a, 90_000, None, vec![]).unwrap();
    assert_eq!((p.after_free, p.shortfall), (10_000, 70_000));
    let daily = p.daily_plan.unwrap();
    assert_eq!(daily.free_by_day, [100_000, 20_000, 100_000, 100_000]);
    assert_eq!(daily.amount, 10_000);
    assert_eq!(p.today_available, Some(20_000));
    let s = p.choice.unwrap().planned;
    assert_eq!(s.earliest_date.as_deref(), Some("2026-11-03"));
    assert_eq!(card(&s, &a).minimum, 10_000);
    assert_eq!(card(&s, &a).free_minimum, -70_000);
    assert_eq!(card(&s, &a).free_minimum_date, "2026-11-02");
    assert_eq!(card(&s, &a).first_gap, s.after.first_gap);
}

#[test]
fn unknowns_prevent_suggestions_and_rejected_options_leave_every_balance_intact() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    let a = acc(c, "Карта", "debit", 100_000);
    let b = acc(c, "Запас", "debit", 300_000);
    let cash = acc(c, "Кошелёк", "cash", 100_000);
    let foreign =
        accounts::create(c, &accounts::tests::input("Евро", "debit", "EUR", 500)).unwrap();
    let missing = pay(c, &a, 150_000, None, vec![]).unwrap();
    assert_eq!(missing.before.missing_rates, ["EUR"]);
    assert_eq!(missing.today_available, None);
    assert!(missing.daily_plan.is_none());
    assert!(missing.daily_impact.is_none());
    assert!(missing
        .choice
        .as_ref()
        .unwrap()
        .planned
        .daily_impact
        .is_none());
    assert!(missing.choice.as_ref().unwrap().planned.date_incomplete);
    assert!(missing.choice.unwrap().planned.sources.is_empty());
    currencies::set_rate(c, DAY, "EUR", "RUB", "100").unwrap();
    reminders::create(
        c,
        &reminders::ReminderInput {
            title: "Без привязки".into(),
            start_at: "2026-11-02T09:00".into(),
            repeat: "once".into(),
            amount: Some(1_000),
            ..Default::default()
        },
    )
    .unwrap();
    let preview = pay(c, &a, 150_000, None, vec![]).unwrap();
    assert_eq!(preview.after_free, 399_000);
    assert_eq!(preview.account_forecast.unassigned.len(), 1);
    assert_eq!(preview.today_available, None);
    let s = preview.choice.unwrap().planned;
    assert!(s.date_incomplete && s.earliest_date.is_none());
    assert!(s.sources.is_empty() && s.alternatives.is_empty());
    let snapshot = || account_forecast(c, DAY, None).unwrap();
    let before = snapshot();
    let changes = c.total_changes();
    for id in [cash.as_str(), foreign.as_str(), "missing"] {
        assert!(pay(c, id, 100, None, vec![]).is_err());
    }
    for t in [
        trial(&a, &b, 1),
        trial(&a, &a, 1),
        trial(&b, &a, 0),
        trial(&foreign, &a, 1),
        trial(&b, &a, 1 << 53),
    ] {
        assert!(pay(c, &a, 100, Some(t), vec![]).is_err());
    }
    assert_eq!(snapshot(), before);
    assert_eq!(c.total_changes(), changes);
    forecast::set_excluded_accounts(c, std::slice::from_ref(&b)).unwrap();
    let changes = c.total_changes();
    assert!(pay(c, &b, 100, None, vec![]).is_err());
    assert_eq!(c.total_changes(), changes);
    forecast::set_excluded_accounts(c, &[]).unwrap();
    assert_eq!(snapshot(), before);
}

#[test]
fn possible_charge_requires_consent_and_cannot_repeat_an_exact_or_stale_match() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    let b = acc(c, "Карта Б", "debit", 920_000);
    for date in ["2026-08-03", "2026-09-03", "2026-10-03"] {
        cleared(c, "expense", date, &b, 40_000);
    }
    let check = |ids| pay(c, &b, 780_000, None, ids);
    let changes = c.total_changes();
    let preview = check(vec![]).unwrap();
    assert_eq!(preview.after_free, 20_000);
    let base = preview.choice.unwrap();
    assert_eq!(base.possible.len(), 1);
    assert!(base.with_series.is_none());
    let bill = &base.possible[0];
    assert!(bill.repeat_source.is_some());
    assert_eq!(bill.date, "2026-11-03");
    let id = bill.id.clone();
    let chosen = check(vec![id.clone()]).unwrap().choice.unwrap();
    let extra = chosen.with_series.unwrap();
    assert_eq!(chosen.planned.earliest_date.as_deref(), Some(DAY));
    assert_eq!(extra.earliest_date, None);
    assert_eq!(card(&chosen.planned, &b).minimum, 20_000);
    assert_eq!(card(&extra, &b).minimum, -20_000);
    assert_eq!(extra.after.free_closing, -20_000);
    let regular = chosen.planned.daily_impact.unwrap();
    let adjusted = extra.daily_impact.unwrap();
    assert!(adjusted.excess_after > regular.excess_after);
    assert!(adjusted.remaining_before < regular.remaining_before);
    let future = preview_card_purchase(
        c,
        DAY,
        Some(780_000),
        Some("RUB"),
        Some(&PurchaseOptions {
            account_id: Some(b.clone()),
            purchase_date: Some("2026-11-04".into()),
            transfer: None,
            include_series: vec![id.clone()],
        }),
    )
    .unwrap()
    .choice
    .unwrap();
    assert_eq!(future.planned.earliest_date.as_deref(), Some(DAY));
    let on_date = future.with_series.unwrap();
    assert_eq!(on_date.earliest_date, None);
    assert_eq!(on_date.after.first_gap.as_ref().unwrap().date, "2026-11-04");
    assert_eq!(on_date.after.first_gap, card(&on_date, &b).first_gap);
    assert!(check(vec![id.clone(), id.clone()]).is_err());
    assert_eq!(c.total_changes(), changes);
    for state in ["paused", "cancelled"] {
        subscriptions::set_state(c, "аренда", "RUB", state, DAY).unwrap();
        assert!(check(vec![]).unwrap().choice.unwrap().possible.is_empty());
        assert!(check(vec![id.clone()]).is_err());
    }
    subscriptions::set_state(c, "аренда", "RUB", "active", DAY).unwrap();
    planned(c, "expense", "2026-11-04", &b, 40_000);
    let changes = c.total_changes();
    let near = check(vec![]).unwrap().choice.unwrap();
    assert_eq!(near.planned.after.free_closing, -20_000);
    let candidate = &near.possible[0];
    assert_eq!(candidate.similar.as_ref().unwrap().date, "2026-11-04");
    assert!(candidate.repeat_source.is_none());
    assert!(check(vec![id.clone()]).is_err());
    let separate = check(vec![candidate.id.clone()]).unwrap().choice.unwrap();
    assert_eq!(separate.with_series.unwrap().after.free_closing, -60_000);
    assert_eq!(c.total_changes(), changes);
    c.execute(
        "UPDATE transactions SET date = '2026-11-03' WHERE status = 'planned'",
        [],
    )
    .unwrap();
    let changes = c.total_changes();
    let plan = check(vec![]).unwrap().choice.unwrap();
    assert_eq!(plan.planned.after.free_closing, -20_000);
    assert!(plan.possible[0].scheduled);
    assert!(check(vec![plan.possible[0].id.clone()]).is_err());
    assert_eq!(c.total_changes(), changes);
    assert_eq!(check(vec![]).unwrap().choice.unwrap(), plan);
}

#[test]
fn reimport_of_a_paid_subscription_does_not_subtract_it_again() {
    let mut db = Storage::open_in_memory().unwrap();
    crate::categories::seed_defaults(db.conn()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("series.csv");
    let mut data = "Имя счёта;Дата операции;Сумма в валюте счёта;Валюта счёта;Категория;Описание;Статус;Учёт в аналитике;Округление;Сумма операции с округлением\n".to_string();
    for month in ["08", "09", "10", "11"] {
        data.push_str(&format!(
            "Карта;01.{month}.2026 10:00:00;-400;RUB;Кафе;Кофейня;Ок;Да;;\n"
        ));
    }
    std::fs::write(&file, data).unwrap();
    let import =
        |db: &mut Storage| crate::csv_import::import(db.conn_mut(), &file, false, None).unwrap();
    import(&mut db);
    let id: String = db
        .conn()
        .query_row(
            "SELECT id FROM accounts WHERE name = 'Карта'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let preview = |db: &Storage| pay(db.conn(), &id, 1, None, vec![]).unwrap();
    let initial = preview(&db);
    assert_eq!(initial.before.liquid, -160_000);
    assert_eq!(initial.after_free, -160_001);
    assert!(initial.choice.as_ref().unwrap().possible.is_empty());
    assert_eq!(
        subscriptions::list(db.conn(), DAY).unwrap().items[0].next_date,
        "2026-12-01"
    );
    import(&mut db);
    assert_eq!(preview(&db), initial);
    let paid: String = db
        .conn()
        .query_row("SELECT id FROM transactions WHERE date = ?1", [DAY], |r| {
            r.get(0)
        })
        .unwrap();
    transactions::set_spending_excluded(db.conn(), &paid, true).unwrap();
    assert_eq!(
        subscriptions::list(db.conn(), DAY).unwrap().items[0].next_date,
        DAY
    );
    let excluded = preview(&db);
    let candidate = &excluded.choice.as_ref().unwrap().possible[0];
    assert_eq!(candidate.paid_on.as_deref(), Some(DAY));
    assert_eq!(candidate.paid_account.as_deref(), Some("Карта"));
    assert_eq!(excluded.before.liquid, -160_000);
    assert_eq!(excluded.after_free, -160_001);
    let changes = db.conn().total_changes();
    assert!(pay(db.conn(), &id, 1, None, vec![candidate.id.clone()]).is_err());
    assert_eq!(db.conn().total_changes(), changes);
    import(&mut db);
    assert_eq!(preview(&db), excluded);
}

#[test]
fn confirmed_charge_on_another_card_cannot_be_subtracted_twice_for_any_period() {
    for (period, dates) in [
        (
            "week",
            vec!["2026-10-04", "2026-10-11", "2026-10-18", "2026-10-25"],
        ),
        ("month", vec!["2026-08-01", "2026-09-01", "2026-10-01"]),
        ("quarter", vec!["2026-02-01", "2026-05-01", "2026-08-02"]),
        ("year", vec!["2024-11-01", "2025-11-01"]),
    ] {
        let mut db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let a = acc(c, "Карта А", "debit", 500_000);
        let b = acc(c, "Карта Б", "debit", 200_000);
        c.execute("UPDATE accounts SET opening_date = '2024-01-01'", [])
            .unwrap();
        for date in dates {
            cleared(c, "expense", date, &a, 40_000);
        }
        let before = pay(c, &a, 1, None, vec![]).unwrap();
        let old = &before.choice.as_ref().unwrap().possible[0];
        assert_eq!((old.period.as_str(), old.date.as_str()), (period, DAY));
        let paid = cleared(c, "expense", DAY, &b, 40_000);
        crate::bank_inclusion::set(db.conn_mut(), &paid, Some(&b), Some(false)).unwrap();
        let c = db.conn();
        let changes = c.total_changes();
        let preview = pay(c, &a, 1, None, vec![]).unwrap();
        let current = &preview.choice.as_ref().unwrap().possible[0];
        assert_eq!(current.paid_on.as_deref(), Some(DAY));
        assert_eq!(current.paid_account.as_deref(), Some("Карта Б"));
        assert_eq!(preview.after_free, before.after_free - 40_000);
        for id in [&old.id, &current.id] {
            assert!(pay(c, &a, 1, None, vec![id.clone()]).is_err());
        }
        assert_eq!(c.total_changes(), changes);
        assert_eq!(pay(c, &a, 1, None, vec![]).unwrap(), preview);
    }
}

#[test]
fn earlier_or_changed_charge_prompts_for_a_separate_payment_and_invalidates_old_choice() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    let a = acc(c, "Карта А", "debit", 500_000);
    let b = acc(c, "Карта Б", "debit", 200_000);
    for date in ["2026-08-01", "2026-09-01", "2026-10-01"] {
        cleared(c, "expense", date, &a, 40_000);
    }
    let old = pay(c, &a, 1, None, vec![])
        .unwrap()
        .choice
        .unwrap()
        .possible[0]
        .id
        .clone();
    let expense = cleared(c, "expense", "2026-10-30", &b, 40_000);
    transactions::set_spending_excluded(c, &expense, true).unwrap();
    for (date, amount) in [("2026-10-30", 40_000), (DAY, 40_001)] {
        c.execute(
            "UPDATE transactions SET date = ?1, amount = ?2 WHERE id = ?3",
            rusqlite::params![date, amount, expense],
        )
        .unwrap();
        let preview = pay(c, &a, 1, None, vec![]).unwrap();
        let candidate = &preview.choice.as_ref().unwrap().possible[0];
        let similar = candidate.similar.as_ref().unwrap();
        assert_eq!((similar.date.as_str(), similar.amount), (date, amount));
        assert_eq!(similar.account_name.as_deref(), Some("Карта Б"));
        assert!(candidate.paid_on.is_none() && candidate.repeat_source.is_none());
        assert_eq!(preview.after_free, 579_999 - amount);
        let changes = c.total_changes();
        assert!(pay(c, &a, 1, None, vec![old.clone()]).is_err());
        let extra = pay(c, &a, 1, None, vec![candidate.id.clone()]).unwrap();
        assert_eq!(
            extra
                .choice
                .unwrap()
                .with_series
                .unwrap()
                .after
                .free_closing,
            539_999 - amount
        );
        assert_eq!(c.total_changes(), changes);
    }
}

#[test]
fn history_distinguishes_reconciliation_from_last_posting_on_either_leg() {
    let mut db = Storage::open_in_memory().unwrap();
    let a = acc(db.conn(), "Карта", "debit", 100_000);
    let b = acc(db.conn(), "Счёт", "debit", 0);
    let date = "2026-10-28";
    let quote = reconciliation::preview(db.conn_mut(), &b, date).unwrap();
    reconciliation::complete(db.conn_mut(), &b, date, 0, &quote.revision).unwrap();
    let c = db.conn();
    crate::categories::seed_defaults(c).unwrap();
    transactions::create(
        c,
        &TxnInput {
            kind: "transfer".into(),
            date: "2026-10-30".into(),
            account_id: a.clone(),
            to_account_id: Some(b.clone()),
            amount: 20_000,
            to_amount: None,
            category_id: None,
            note: None,
            payee: None,
        },
    )
    .unwrap();
    planned(c, "expense", DAY, &b, 500);
    cleared(c, "expense", "2026-11-03", &b, 500);
    let plan = account_forecast(c, DAY, None).unwrap();
    assert_eq!(line(&plan, &b).reconciled_on.as_deref(), Some(date));
    assert!(!line(&plan, &b).reconciliation_stale);
    for id in [&a, &b] {
        assert_eq!(line(&plan, id).last_entry_on.as_deref(), Some("2026-10-30"));
    }
    cleared(c, "expense", "2026-10-27", &b, 100);
    let after = pay(c, &b, 24_000, None, vec![]).unwrap();
    assert!(line(&after.account_forecast, &b).reconciliation_stale);
    assert_eq!(after.today_available, None);
    assert!(after.choice.as_ref().unwrap().planned.date_incomplete);
    assert!(after.choice.unwrap().planned.sources.is_empty());
}
