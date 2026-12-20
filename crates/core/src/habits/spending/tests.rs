use super::*;
use crate::accounts::{self, tests::input};
use crate::receipts::{self, PartInput, ReceiptInput};
use crate::refunds::{self, RefundInput};
use crate::storage::Storage;
use crate::transactions::{self, TxnInput};
use crate::{categories, debts, settings};

mod explanations;
mod progress;

fn setup() -> (Storage, String) {
    let db = Storage::open_in_memory().unwrap();
    categories::seed_defaults(db.conn()).unwrap();
    let card = accounts::create(db.conn(), &input("Карта", "debit", "RUB", 0)).unwrap();
    (db, card)
}

fn category(c: &Connection, name: &str) -> String {
    c.query_row("SELECT id FROM categories WHERE name = ?1", [name], |r| {
        r.get(0)
    })
    .unwrap()
}

fn record(c: &Connection, card: &str, date: &str, cat: &str, amount: i64, payee: &str) -> String {
    let id = category(c, cat);
    transactions::create(
        c,
        &TxnInput {
            kind: categories::kind_of(c, &id).unwrap(),
            date: date.into(),
            account_id: card.into(),
            amount,
            category_id: Some(id),
            to_account_id: None,
            to_amount: None,
            payee: Some(payee.into()),
            note: None,
        },
    )
    .unwrap()
}

fn november(c: &Connection) -> HabitsReport {
    report(
        c,
        "month",
        "2026-11-01",
        "2026-11-30",
        "2026-12-01",
        2,
        None,
    )
    .unwrap()
}

#[test]
fn goal_uses_two_full_windows_and_explains_the_average_check() {
    let (mut db, card) = setup();
    let c = db.conn();
    let id = category(c, "Общепит");
    for day in [4, 5, 6, 8, 11, 12, 21, 31] {
        record(
            c,
            &card,
            &format!("2026-10-{day:02}"),
            "Обеды",
            30_000,
            "Кафе",
        );
    }
    let start = "2026-11-01";
    let prev = goal::view(c, Some(&id), start).unwrap().unwrap();
    assert_eq!(
        (prev.prev_from.as_str(), prev.prev_to.as_str()),
        ("2026-10-04", "2026-10-31")
    );
    assert_eq!((prev.state, prev.previous.count), ("preview", 8));
    assert!(goal::view(c, None, start).unwrap().is_none());
    for target in [-1, 8, 9] {
        assert!(goal::start(db.conn_mut(), &id, start, target, start).is_err());
    }
    assert!(goal::start(db.conn_mut(), &id, start, 6, "2026-11-02").is_err());
    goal::start(db.conn_mut(), &id, start, 6, start).unwrap();
    assert!(goal::start(db.conn_mut(), &id, start, 3, start).is_err());
    let c = db.conn();
    for day in [1, 3, 5, 14, 21, 28, 29] {
        record(
            c,
            &card,
            &format!("2026-11-{day:02}"),
            "Обеды",
            35_000,
            "Кафе",
        );
    }
    let active = goal::view(c, None, "2026-11-28").unwrap().unwrap();
    assert_eq!(
        (active.days, active.state, active.met),
        (28, "active", None)
    );
    let changes = c.total_changes();
    let g = goal::view(c, None, "2026-11-29").unwrap().unwrap();
    assert_eq!(
        (g.state, g.current.count, g.met),
        ("finished", 6, Some(true))
    );
    assert_eq!(
        (g.previous.purchases, g.current.purchases),
        (240_000, 210_000)
    );
    assert_eq!(
        (g.previous.average, g.current.average),
        (Some(30_000), Some(35_000))
    );
    assert_eq!(
        (g.expected, g.expected_saving),
        (Some(180_000), Some(60_000))
    );
    assert_eq!(g.average_effect, Some(30_000));
    assert_eq!(g.expense_change, Some(-30_000));
    assert_eq!(c.total_changes(), changes);
    assert_eq!(accounts::balance(c, &card, None).unwrap(), -485_000);
}

#[test]
fn goal_does_not_claim_success_on_an_empty_or_partial_statement() {
    let (mut db, card) = setup();
    let c = db.conn();
    let id = category(c, "Общепит");
    let start = "2026-11-01";
    let now = "2026-11-29";
    record(c, &card, "2026-10-04", "Обеды", 9_000, "Кафе");
    record(c, &card, "2026-10-31", "Обеды", 8_000, "Кафе");
    goal::start(db.conn_mut(), &id, start, 0, start).unwrap();
    let c = db.conn();
    let other = accounts::create(c, &input("Карта 2", "debit", "RUB", 0)).unwrap();
    record(c, &other, "2026-11-28", "Магазины", 8_000, "Кафе");
    record(c, &card, "2026-11-30", "Магазины", 8_000, "Кафе");
    let incomplete = goal::view(c, None, now).unwrap().unwrap();
    assert_eq!(incomplete.current.count, 0);
    assert_eq!(incomplete.coverage[0].last.as_deref(), Some("2026-10-31"));
    assert_eq!(incomplete.met, None);
    assert_eq!(incomplete.expense_change, None);
    record(c, &card, "2026-11-28", "Магазины", 8_000, "Магазин");
    assert_eq!(goal::view(c, None, now).unwrap().unwrap().met, Some(true));
    let usd = accounts::create(c, &input("USD", "debit", "USD", 0)).unwrap();
    record(c, &usd, "2026-11-27", "Магазины", 200, "Магазин");
    assert_eq!(goal::view(c, None, now).unwrap().unwrap().met, Some(true));
    record(c, &usd, "2026-11-27", "Обеды", 200, "Кафе");
    let no_rate = goal::view(c, None, now).unwrap().unwrap();
    assert_eq!(no_rate.missing_rates, ["USD"]);
    assert_eq!(no_rate.met, None);
    assert_eq!(no_rate.expected_saving, None);
}

#[test]
fn goal_keeps_statement_coverage_separate_from_manual_activity() {
    for linked in [false, true] {
        let (mut db, card) = setup();
        let c = db.conn();
        let id = category(c, "Общепит");
        c.execute(
            "INSERT INTO import_batches(id,created_at,origin,file_name,bank)
             VALUES ('source','2026-11-01','manual','sample',?1)",
            [linked.then_some("Сбер")],
        )
        .unwrap();
        let mark = |c: &Connection, txn: &str, date: &str| {
            if linked {
                c.execute(
                    "INSERT INTO import_links(transaction_id,account_id,import_id,kind,bank_date,bank_amount,auto)
                     SELECT id,account_id,'source',type,?2,amount,1 FROM transactions WHERE id=?1",
                    [txn, date],
                )
            } else {
                c.execute("UPDATE transactions SET import_id='source' WHERE id=?1", [txn])
            }
            .unwrap();
        };
        for day in ["2026-10-04", "2026-10-31"] {
            let txn = record(c, &card, day, "Обеды", 9_000, "Кафе");
            mark(c, &txn, day);
        }
        goal::start(db.conn_mut(), &id, "2026-11-01", 0, "2026-11-01").unwrap();
        let c = db.conn();
        let last = record(
            c,
            &card,
            "2026-11-28",
            "Заработная плата",
            20_000,
            "Выплата",
        );
        let outcome = || goal::view(c, None, "2026-11-29").unwrap().unwrap();
        let pending = outcome();
        assert!(pending.coverage[0].bank && pending.coverage[0].previous_covered);
        assert_eq!(pending.coverage[0].last.as_deref(), Some("2026-10-31"));
        assert_eq!(pending.met, None);
        if linked {
            mark(c, &last, "2026-11-27");
            assert_eq!(outcome().coverage[0].last.as_deref(), Some("2026-11-27"));
            assert_eq!(outcome().met, None);
            let other = record(c, &card, "2026-11-28", "Магазины", 1_000, "Магазин");
            mark(c, &other, "2026-11-28");
        } else {
            mark(c, &last, "2026-11-28");
        }
        assert_eq!(outcome().met, Some(true));
    }
}

#[test]
fn goal_counts_a_split_once_and_keeps_refunds_separate() {
    let (mut db, card) = setup();
    let c = db.conn();
    let id = category(c, "Питание");
    record(c, &card, "2026-10-04", "Магазины", 100_000, "Магазин");
    record(c, &card, "2026-10-31", "Рынки", 80_000, "Магазин");
    let start = "2026-11-01";
    goal::start(db.conn_mut(), &id, start, 1, start).unwrap();
    let c = db.conn();
    receipts::create_in(
        c,
        &ReceiptInput {
            date: "2026-11-02".into(),
            account_id: card.clone(),
            payee: Some("Магазин".into()),
            note: None,
            total: 40_000,
            parts: ["Магазины", "Рынки"]
                .map(|cat| PartInput {
                    category_id: category(c, cat),
                    amount: 20_000,
                    note: None,
                })
                .to_vec(),
            event_id: None,
            tags: vec![],
        },
    )
    .unwrap();
    let ignored = record(c, &card, "2026-11-03", "Магазины", 999, "Исключено");
    transactions::set_spending_excluded(c, &ignored, true).unwrap();
    let spread = record(c, &card, "2026-11-10", "Магазины", 30_000, "Запас");
    transactions::set_spread(c, &spread, Some(3)).unwrap();
    let purchase = record(c, &card, "2026-11-25", "Магазины", 5_000, "Магазин");
    refunds::create(
        c,
        &RefundInput {
            of: purchase,
            date: "2026-11-28".into(),
            amount: 2_500,
            account_id: None,
            in_purchase_month: true,
            note: None,
        },
    )
    .unwrap();
    let outcome = goal::view(c, None, "2026-11-29").unwrap().unwrap();
    assert_eq!(outcome.met, Some(false));
    let s = outcome.current;
    assert_eq!((s.count, s.purchases, s.average), (3, 75_000, Some(25_000)));
    assert_eq!(
        (s.refunds, s.allocation_adjustment, s.total),
        (2_500, -20_000, 52_500)
    );
}

#[test]
fn stop_cancel_and_undo_goal_do_not_change_payments() {
    let (mut db, card) = setup();
    let c = db.conn();
    let category = category(c, "Общепит");
    record(c, &card, "2026-10-31", "Обеды", 8_000, "Кафе");
    let day = "2026-11-01";
    let mut journal = crate::undo::Journal::default();
    journal
        .record(db.conn_mut(), "Цель", |c| {
            goal::start(c, &category, day, 0, day)
        })
        .unwrap();
    let active = goal::view(db.conn(), None, day).unwrap().unwrap();
    let id = active.id.unwrap();
    assert!(goal::finish(db.conn_mut(), "устарело", true, day).is_err());
    journal
        .record(db.conn_mut(), "Завершить", |c| {
            goal::finish(c, &id, false, "2026-11-07")
        })
        .unwrap();
    let c = db.conn();
    let stopped = goal::view(c, None, "2026-12-01").unwrap().unwrap();
    assert_eq!(
        (stopped.state, stopped.days, stopped.met),
        ("stopped", 7, None)
    );
    journal.undo(c).unwrap();
    assert_eq!(goal::view(c, None, day).unwrap().unwrap().state, "active");
    journal.undo(c).unwrap();
    assert!(goal::view(c, None, day).unwrap().is_none());
    journal.redo(c).unwrap();
    journal
        .record(db.conn_mut(), "Убрать", |c| {
            goal::finish(c, &id, true, day)
        })
        .unwrap();
    let c = db.conn();
    assert!(goal::view(c, None, day).unwrap().is_none());
    journal.undo(c).unwrap();
    assert_eq!(goal::view(c, None, day).unwrap().unwrap().id, Some(id));
    categories::set_archived(c, &category, true).unwrap();
    assert!(!goal::view(c, None, day).unwrap().unwrap().available);
    assert_eq!(accounts::balance(c, &card, None).unwrap(), -8_000);
}

#[test]
fn growth_threshold_is_applied_before_rounding_the_two_averages() {
    let (db, card) = setup();
    let c = db.conn();
    for (name, old, new) in [
        ("Ниже порога", vec![199, 199, 200], [209, 209]),
        ("Выше порога", vec![100, 101], [106, 106]),
    ] {
        for value in old {
            record(c, &card, "2026-10-10", "Обеды", value, name);
        }
        for value in new {
            record(c, &card, "2026-11-10", "Обеды", value, name);
        }
    }
    let result = november(c);
    assert_eq!(result.merchants.len(), 1);
    assert_eq!(result.merchants[0].payee, "Выше порога");
}

#[test]
fn cafe_frequency_and_monthly_scenario_do_not_change_the_journal() {
    let (db, card) = setup();
    let c = db.conn();
    for (month, visits) in [(10, 8), (11, 12)] {
        for day in 1..=visits {
            record(
                c,
                &card,
                &format!("2026-{month}-{day:02}"),
                "Обеды",
                60_000,
                "Кафе",
            );
        }
    }
    let changes = c.total_changes();
    let r = november(c);
    let row = &r.categories[0];
    assert_eq!(row.name, "Общепит");
    assert_eq!((row.previous.count, row.current.count), (8, 12));
    assert_eq!(
        (row.previous.average, row.current.average),
        (Some(60_000), Some(60_000))
    );
    assert_eq!(row.diff, 240_000);
    assert_eq!(
        (row.frequency_effect, row.check_effect),
        (Some(240_000), Some(0))
    );
    assert_eq!(
        (row.saving, row.annual_saving),
        (Some(120_000), Some(1_440_000))
    );
    assert_eq!(november(c).categories[0].diff, row.diff);
    assert!(report(
        c,
        "custom",
        "2026-11-03",
        "2026-11-01",
        "2026-11-30",
        2,
        None
    )
    .is_err());
    assert!(report(
        c,
        "custom",
        "2026-11-01",
        "2026-11-03",
        "2026-11-30",
        0,
        None
    )
    .is_err());
    assert!(report(
        c,
        "custom",
        "2026-11-01",
        "2026-11-03",
        "2026-11-30",
        2,
        Some(0)
    )
    .is_err());
    assert_eq!(c.total_changes(), changes);
    assert_eq!(accounts::get(c, &card).unwrap().balance, -1_200_000);
}

#[test]
fn salary_dates_follow_the_home_rule_and_survive_failed_and_successful_merges() {
    let (mut db, card) = setup();
    let c = db.conn();
    let old = category(c, "Прочие доходы");
    let new = category(c, "Дополнительный доход");
    let salary = record(c, &card, "2026-11-02", "Прочие доходы", 60_000, "Оклад");
    record(c, &card, "2026-11-03", "Магазины", 1_001, "Чай");
    record(
        c,
        &card,
        "2026-11-09",
        "Полученные подарки",
        9_000_000,
        "Друг",
    );
    record(c, &card, "2026-11-12", "Кешбэк и бонусы", 50_000, "Аванс");
    record(c, &card, "2026-11-14", "Магазины", 2_002, "Кофе");
    record(c, &card, "2026-11-18", "Прочие доходы", 40_000, "Оклад");
    let check = |c: &Connection, dates: &[&str], spent: i64, until: &str| {
        let changes = c.total_changes();
        let payday = november(c).payday.unwrap();
        assert_eq!(payday.dates, dates);
        assert_eq!(
            (payday.purchases.count, payday.purchases.amount),
            (1, spent)
        );
        let p = crate::free_money::preview_purchase(c, "2026-11-05", None, None).unwrap();
        assert_eq!(p.before.until, until);
        assert_eq!(c.total_changes(), changes);
    };
    let stale = serde_json::to_string(&["missing".to_string(), category(c, "Питание")]).unwrap();
    settings::set(c, "salary_categories", &stale).unwrap();
    check(c, &["2026-11-12"], 2_002, "2026-11-12");

    let selected = serde_json::to_string(&[&old]).unwrap();
    settings::set(c, "salary_categories", &selected).unwrap();
    let dates = ["2026-11-02", "2026-11-18"];
    categories::set_archived(c, &old, true).unwrap();
    check(c, &dates, 1_001, "2026-11-18");
    categories::set_archived(c, &old, false).unwrap();
    // Отказ после смены категории и записи настройки должен откатить обе правки.
    c.execute_batch(
        "CREATE TEMP TRIGGER deny_delete BEFORE DELETE ON categories
         BEGIN SELECT RAISE(ABORT, 'stop'); END;",
    )
    .unwrap();
    assert!(categories::merge(db.conn_mut(), &old, &new).is_err());
    let c = db.conn();
    assert_eq!(
        settings::get(c, "salary_categories").unwrap(),
        Some(selected)
    );
    assert_eq!(
        transactions::get(c, &salary).unwrap().category_id,
        Some(old.clone())
    );
    check(c, &dates, 1_001, "2026-11-18");
    c.execute_batch("DROP TRIGGER deny_delete").unwrap();

    categories::merge(db.conn_mut(), &old, &new).unwrap();
    let c = db.conn();
    let selected = serde_json::to_string(&[&new]).unwrap();
    assert_eq!(
        settings::get(c, "salary_categories").unwrap(),
        Some(selected)
    );
    assert_eq!(
        transactions::get(c, &salary).unwrap().category_id,
        Some(new)
    );
    check(c, &dates, 1_001, "2026-11-18");
    crate::forecast::set_excluded_accounts(c, &[card]).unwrap();
    assert!(november(c).payday.is_none());
}

#[test]
fn salary_windows_and_receipts_are_counted_once_even_in_adjacent_subcategories() {
    let (db, card) = setup();
    let c = db.conn();
    for d in ["2026-10-31", "2026-11-02"] {
        record(c, &card, d, "Заработная плата", 500_000, "Работа");
    }
    receipts::create_in(
        c,
        &ReceiptInput {
            date: "2026-11-02".into(),
            account_id: card.clone(),
            payee: Some("Магазин".into()),
            note: None,
            total: 40_000,
            parts: ["Магазины", "Рынки"]
                .map(|cat| PartInput {
                    category_id: category(c, cat),
                    amount: 20_000,
                    note: None,
                })
                .to_vec(),
            event_id: None,
            tags: vec![],
        },
    )
    .unwrap();
    record(c, &card, "2026-11-04", "Магазины", 50_000, "Магазин");
    record(c, &card, "2026-11-05", "Магазины", 50_001, "Магазин");
    let hidden = record(c, &card, "2026-11-03", "Магазины", 100, "Исключено");
    transactions::set_spending_excluded(c, &hidden, true).unwrap();
    let own = record(c, &card, "2026-11-03", "Магазины", 200, "Свой перевод");
    transactions::set_unpaired_own_transfer(c, &own, true).unwrap();
    let r = november(c);
    assert!(!r.has_history);
    assert_eq!(
        (r.small.count, r.small.amount, r.small.days),
        (2, 90_000, 2)
    );
    assert_eq!(r.small.payment_ids.len(), 3);
    let p = r.payday.unwrap();
    assert_eq!(p.dates, ["2026-10-31", "2026-11-02"]);
    assert_eq!((p.purchases.amount, p.purchases.count), (90_000, 2));
    let row = &r.categories[0];
    assert_eq!((row.current.total, row.current.count), (140_001, 3));
    assert_eq!(row.current.average, Some(46_667));
    assert_eq!(row.saving, Some(93_334));
    let short = report(
        c,
        "custom",
        "2026-11-01",
        "2026-11-05",
        "2026-11-30",
        2,
        Some(30_000),
    )
    .unwrap();
    assert_eq!(
        short.small.count, 0,
        "две части по 200 ₽ не являются мелкими чеками"
    );
    assert_eq!(short.categories[0].annual_saving, None);
}

#[test]
fn full_receipt_once_parts_refund_and_debt_interest_follow_reports() {
    let (mut db, card) = setup();
    let debt = debts::create(
        db.conn_mut(),
        &debts::DebtInput {
            direction: "borrowed".into(),
            counterparty: "Банк".into(),
            note: None,
            currency_code: "RUB".into(),
            principal: 1_000_000,
            issue_date: "2026-11-01".into(),
            rate_bp: 1200,
            repayment_type: "annuity".into(),
            term_months: Some(12),
            first_payment_date: None,
            maturity_date: None,
            account_id: Some(card.clone()),
            interest_method: None,
            rate_period: None,
            pay_every: None,
            rate_changes: vec![],
            planned_early: vec![],
        },
    )
    .unwrap();
    debts::pay(
        db.conn_mut(),
        &debt,
        &debts::PaymentInput {
            date: "2026-11-10".into(),
            account_id: card.clone(),
            principal: 100_000,
            interest: 2_500,
            schedule_id: None,
            recalc_mode: None,
        },
    )
    .unwrap();
    let c = db.conn();
    let id = record(c, &card, "2026-10-09", "Магазины", 10_001, "Запас");
    transactions::set_spread(c, &id, Some(3)).unwrap();
    let purchase = record(c, &card, "2026-11-07", "Магазины", 12_345, "Покупка");
    refunds::create(
        c,
        &RefundInput {
            of: purchase,
            date: "2026-12-07".into(),
            amount: 2_345,
            account_id: None,
            in_purchase_month: true,
            note: None,
        },
    )
    .unwrap();
    let r = november(c);
    let food = r.categories.iter().find(|r| r.name == "Питание").unwrap();
    assert_eq!(
        (food.previous.total, food.previous.purchases),
        (3_335, 10_001)
    );
    assert_eq!((food.current.count, food.current.purchases), (1, 12_345));
    assert_eq!((food.current.total, food.current.refunds), (13_333, 2_345));
    assert!(food.effects.contains(&ChangeEffect {
        kind: EffectKind::Refunds,
        amount: -2_345
    }));
    assert!(food.effects.contains(&ChangeEffect {
        kind: EffectKind::Allocation,
        amount: 9_999
    }));
    assert_eq!(
        food.effects.iter().map(|e| e.amount).sum::<i64>(),
        food.diff
    );
    let rows = transactions::Filter {
        category_id: Some(food.category_id.clone()),
        date_from: Some(r.from.clone()),
        date_to: Some(r.to.clone()),
        types: vec!["expense".into()],
        counted: true,
        ..Default::default()
    };
    let journal = transactions::sum_filter(c, &rows).unwrap();
    assert_eq!((journal.count, journal.expense), (3, food.current.total));
    let visible = transactions::list_all(c, &rows).unwrap();
    assert!(visible.iter().any(|t| t.id == id));
    assert!(visible.iter().any(|t| t.refund && t.date == "2026-12-07"));
    assert_eq!(
        food.diff,
        food.frequency_effect.unwrap() + food.check_effect.unwrap() + food.other_effect
    );
    let interest = r
        .categories
        .iter()
        .find(|r| r.current.interest > 0)
        .unwrap();
    assert_eq!((interest.current.total, interest.current.count), (2_500, 0));
    assert_eq!(
        interest.effects,
        [ChangeEffect {
            kind: EffectKind::Interest,
            amount: 2_500
        }]
    );
    assert_eq!(r.small.amount, 12_345);
    assert!(r.payday.is_none());
    let expected = reports::period_summary(c, &r.from, &r.to).unwrap().expense;
    assert_eq!(expected, 15_833);
    assert_eq!(
        r.categories
            .iter()
            .map(|cat| cat.current.total)
            .sum::<i64>(),
        expected
    );
}

#[test]
fn unfinished_budget_month_and_custom_ranges_use_elapsed_days() {
    let (db, card) = setup();
    let c = db.conn();
    settings::set(c, "month_start_day", "25").unwrap();
    for day in [
        "2026-09-25",
        "2026-10-02",
        "2026-10-03",
        "2026-10-25",
        "2026-11-03",
    ] {
        record(c, &card, day, "Такси", 9_000, "Такси");
    }
    let r = report(
        c,
        "month",
        "2026-10-25",
        "2026-11-24",
        "2026-11-02",
        1,
        None,
    )
    .unwrap();
    assert_eq!(
        (r.prev_from.as_str(), r.prev_to.as_str()),
        ("2026-09-25", "2026-10-03")
    );
    assert_eq!(
        (r.to.as_str(), r.categories[0].diff),
        ("2026-11-02", -18_000)
    );
    let r = report(
        c,
        "custom",
        "2026-10-25",
        "2026-11-24",
        "2026-11-02",
        1,
        None,
    )
    .unwrap();
    assert_eq!(
        (r.prev_from.as_str(), r.prev_to.as_str()),
        ("2026-10-16", "2026-10-24")
    );
}

#[test]
fn same_payee_different_currencies_rates_and_missing_rates() {
    let (db, card) = setup();
    let c = db.conn();
    let usd = accounts::create(c, &input("Доллары", "debit", "USD", 0)).unwrap();
    for date in ["2026-10-01", "2026-10-02", "2026-11-01", "2026-11-02"] {
        record(c, &usd, date, "Обеды", 1_000, "Кафе");
        let rub = if date < "2026-11-01" { 60_000 } else { 70_000 };
        record(c, &card, date, "Обеды", rub, "кафе");
    }
    let incomplete = november(c);
    assert_eq!(incomplete.missing_rates, ["USD"]);
    assert_eq!(incomplete.categories[0].saving, None);
    assert_eq!(incomplete.change, None);
    assert!(incomplete.categories[0].effects.is_empty());
    currencies::set_rate(c, "2026-10-01", "USD", "RUB", "90").unwrap();
    currencies::set_rate(c, "2026-11-01", "USD", "RUB", "100").unwrap();
    let r = november(c);
    assert_eq!(r.categories[0].previous.total, 300_000);
    assert_eq!(r.categories[0].current.total, 340_000);
    assert_eq!(r.change, Some(40_000));
    assert_eq!(r.merchants.len(), 1);
    assert_eq!(r.merchants[0].currency_code, "RUB");
    assert_eq!(
        (r.merchants[0].previous, r.merchants[0].current),
        (60_000, 70_000)
    );
}

#[test]
fn recognized_payment_rise_is_not_shown_twice_or_when_hidden() {
    let (db, card) = setup();
    let c = db.conn();
    for month in 8..=11 {
        let date = format!("2026-{month:02}-08");
        let price = if month == 11 { 11_000 } else { 10_000 };
        record(c, &card, &date, "Подписки", price, "Музыка");
        record(c, &card, &date, "Подписки", 20_000, "Кино");
    }
    let r = november(c);
    assert_eq!(r.price_rises.len(), 1);
    assert_eq!(r.subscriptions.len(), 2);
    let music = r
        .subscriptions
        .iter()
        .find(|s| s.payee == "Музыка")
        .unwrap();
    assert_eq!(music.payment_ids.len(), 4);
    assert_eq!(
        music.payment_ids.last(),
        Some(&r.price_rises[0].transaction_id)
    );
    assert_eq!(music.amount, 11_000);
    let current = report(
        c,
        "month",
        "2026-11-01",
        "2026-11-30",
        "2026-11-20",
        2,
        None,
    )
    .unwrap();
    assert_eq!(current.calendar.len(), 2);
    assert!(current
        .calendar
        .iter()
        .all(|item| item.status == RepeatStatus::Missing
            && item.date == "2026-12-08"
            && item.repeat_source.is_some()));
    assert!(current
        .calendar
        .iter()
        .any(|item| item.payment_id == r.price_rises[0].transaction_id));
    assert!(current.merchants.is_empty());
    subscriptions::set_series_hidden(c, "музыка", "RUB", true).unwrap();
    subscriptions::set_series_hidden(c, "кино", "RUB", true).unwrap();
    let hidden = november(c);
    assert!(hidden.price_rises.is_empty() && hidden.subscriptions.is_empty());
}
