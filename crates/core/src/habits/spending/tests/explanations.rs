use super::*;
use crate::reminders::{self, ReminderInput};

#[test]
fn sharp_price_rise_keeps_its_history_and_matches_the_new_price_only_in_habits() {
    let (db, card) = setup();
    let c = db.conn();
    let mut ids = Vec::new();
    for month in 8..=11 {
        let price = if month == 11 { 19_500 } else { 10_000 };
        ids.push(record(
            c,
            &card,
            &format!("2026-{month:02}-08"),
            "Подписки",
            price,
            "Музыка",
        ));
    }
    let today = "2026-11-21";
    assert!(subscriptions::list(c, today).unwrap().items.is_empty());
    reminders::create(
        c,
        &ReminderInput {
            start_at: "2026-12-08T10:00".into(),
            title: "Музыка".into(),
            amount: Some(19_500),
            account_id: Some(card),
            txn_type: Some("expense".into()),
            repeat: "once".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let writes = c.total_changes();
    let r = report(c, "month", "2026-11-01", "2026-11-30", today, 1, None).unwrap();
    assert_eq!(r.price_rises.len(), 1);
    assert_eq!(r.subscriptions.len(), 1);
    assert_eq!(r.subscriptions[0].payment_ids, ids);
    assert_eq!(r.subscriptions[0].amount, 19_500);
    assert_eq!(r.calendar.len(), 1);
    assert_eq!(r.calendar[0].status, RepeatStatus::Scheduled);
    assert!(r.calendar[0].repeat_source.is_none());
    assert_eq!(c.total_changes(), writes);
}

#[test]
fn disabled_and_finished_schedules_retain_link_without_covering_the_next_charge() {
    for disabled in [true, false] {
        let (mut db, card) = setup();
        let c = db.conn_mut();
        for day in ["2026-08-08", "2026-09-08"] {
            record(c, &card, day, "Подписки", 10_000, "Музыка");
        }
        let source = record(c, &card, "2026-10-08", "Подписки", 10_000, "Музыка");
        let input = ReminderInput {
            start_at: if disabled {
                "2026-11-08T10:00"
            } else {
                "2026-10-09T10:00"
            }
            .into(),
            title: "Музыка".into(),
            amount: Some(10_000),
            account_id: Some(card),
            category_id: Some(category(c, "Подписки")),
            txn_type: Some("expense".into()),
            repeat: "monthly".into(),
            count: (!disabled).then_some(1),
            ..Default::default()
        };
        let id = reminders::create_repeat_plan(
            c,
            &source,
            &input,
            time::parse_date("2026-10-08").unwrap(),
        )
        .unwrap();
        if disabled {
            reminders::set_active(c, &id, false).unwrap();
        }
        let writes = c.total_changes();
        let r = report(
            c,
            "month",
            "2026-11-01",
            "2026-11-30",
            "2026-11-01",
            1,
            None,
        )
        .unwrap();
        assert_eq!(r.calendar.len(), 1);
        let row = &r.calendar[0];
        assert_eq!(row.payment_id, source);
        assert_eq!(row.date, "2026-11-08");
        assert_eq!(row.status, RepeatStatus::Missing);
        assert!(row.repeat_source.is_none());
        let link = row.plan.as_ref().unwrap();
        assert_eq!(link.id, id);
        assert_eq!(link.active, !disabled);
        assert!(link.next_at.is_none());
        assert_eq!(c.total_changes(), writes);
    }
}

#[test]
fn change_preserves_kopecks_and_drills_into_exact_ledger_rows() {
    let (db, card) = setup();
    let c = db.conn();
    record(c, &card, "2026-10-15", "Магазины", 101, "Осень");
    record(c, &card, "2026-10-20", "Рынки", 100, "Осень");
    let first = record(c, &card, "2026-11-02", "Магазины", 89, "Магазин");
    let second = record(c, &card, "2026-11-03", "Рынки", 90, "Рынок");
    let third = record(c, &card, "2026-11-04", "Рынки", 90, "Рынок");
    let refund = refunds::create(
        c,
        &RefundInput {
            of: first.clone(),
            date: "2026-12-01".into(),
            amount: 31,
            account_id: None,
            in_purchase_month: true,
            note: None,
        },
    )
    .unwrap();
    let skip = record(c, &card, "2026-11-04", "Рынки", 777, "Исключено");
    transactions::set_spending_excluded(c, &skip, true).unwrap();
    let own = record(c, &card, "2026-11-04", "Рынки", 999, "На свой счёт");
    transactions::set_unpaired_own_transfer(c, &own, true).unwrap();
    record(c, &card, "2026-10-02", "Такси", 200, "Поездка");
    record(c, &card, "2026-11-02", "Такси", 100, "Поездка");
    let writes = c.total_changes();
    let report = november(c);
    assert_eq!(report.change, Some(-63));
    let food = &report.categories[0];
    assert_eq!(food.diff, 37);
    assert_eq!(food.saving, None);
    assert_eq!(
        food.effects,
        [
            ChangeEffect {
                kind: EffectKind::Frequency,
                amount: 101
            },
            ChangeEffect {
                kind: EffectKind::Average,
                amount: -33
            },
            ChangeEffect {
                kind: EffectKind::Refunds,
                amount: -31
            },
        ]
    );
    let mut filter = transactions::Filter {
        date_from: Some(report.from.clone()),
        date_to: Some(report.to.clone()),
        types: vec!["expense".into()],
        counted: true,
        ..Default::default()
    };
    assert_eq!(transactions::sum_filter(c, &filter).unwrap().expense, 338);
    filter.category_id = Some(food.category_id.clone());
    let rows = transactions::list_all(c, &filter).unwrap();
    let ids: BTreeSet<_> = rows.into_iter().map(|t| t.id).collect();
    assert_eq!(ids, BTreeSet::from([first, second, third, refund]));
    assert_eq!(
        transactions::sum_filter(c, &filter).unwrap().expense,
        food.current.total
    );
    filter.date_from = Some(report.prev_from.clone());
    filter.date_to = Some(report.prev_to.clone());
    assert_eq!(
        transactions::sum_filter(c, &filter).unwrap().expense,
        food.previous.total
    );
    assert_eq!(c.total_changes(), writes);
}

#[test]
fn missing_windows_and_import_bounds_are_not_savings() {
    let (db, card) = setup();
    let c = db.conn();
    let prev = record(c, &card, "2026-10-04", "Такси", 10_000, "Поездка");
    assert_eq!(november(c).change, None);
    let current = record(c, &card, "2026-11-03", "Магазины", 9_000, "Еда");
    c.execute(
        "INSERT INTO import_batches(id,created_at,origin,file_name,bank)
        VALUES ('short','2026-11-03','manual','example','Банк')",
        [],
    )
    .unwrap();
    c.execute(
        "UPDATE transactions SET import_id='short' WHERE id IN (?1,?2)",
        [&prev, &current],
    )
    .unwrap();
    record(
        c,
        &card,
        "2026-10-01",
        "Заработная плата",
        100_000,
        "Ручной ввод",
    );
    record(
        c,
        &card,
        "2026-11-30",
        "Заработная плата",
        100_000,
        "Ручной ввод",
    );
    let result = november(c);
    assert_eq!(result.statement_gaps, 1);
    assert_eq!(result.change, Some(-1_000));
    assert_eq!(
        result.categories[0].effects,
        [ChangeEffect {
            kind: EffectKind::Purchases,
            amount: 9_000
        }]
    );
    c.execute("UPDATE transactions SET import_id='short'", [])
        .unwrap();
    assert_eq!(november(c).statement_gaps, 0);
}

#[test]
fn weekly_summary_and_report_use_the_same_two_windows() {
    let (db, card) = setup();
    let c = db.conn();
    let usd = accounts::create(c, &input("Карта USD", "debit", "USD", 0)).unwrap();
    for day in [
        "2026-11-01",
        "2026-11-02",
        "2026-11-08",
        "2026-11-09",
        "2026-11-15",
    ] {
        record(c, &card, day, "Обеды", 12_345, "Кафе");
    }
    let args = ("2026-11-08", "2026-11-14", "2026-11-15");
    for foreign in [false, true] {
        if foreign {
            record(c, &usd, "2026-11-10", "Обеды", 450, "Кафе");
        }
        let week = weekly_categories(c, args.0, args.1, args.2).unwrap();
        let full = report(c, "custom", args.0, args.1, args.2, 1, None).unwrap();
        assert_eq!(week.base_currency, full.base_currency);
        assert_eq!(week.prev_from, full.prev_from);
        assert_eq!(week.has_history, full.has_history);
        assert_eq!(week.missing_rates, full.missing_rates);
        assert_eq!(
            serde_json::json!(week.categories),
            serde_json::json!(full.categories)
        );
    }
}

#[test]
fn current_series_detects_paid_scheduled_and_similar_without_counting_twice() {
    let (db, card) = setup();
    let c = db.conn();
    for (payee, amount, day) in [
        ("Свободно", 1_000, 8),
        ("В календаре", 2_000, 8),
        ("Похоже", 3_000, 8),
        ("Позже", 4_000, 8),
        ("Списано", 5_000, 1),
        ("Скрыто", 6_000, 8),
    ] {
        for month in 8..=10 {
            record(
                c,
                &card,
                &format!("2026-{month:02}-{day:02}"),
                "Подписки",
                amount,
                payee,
            );
        }
    }
    subscriptions::set_series_hidden(c, "скрыто", "RUB", true).unwrap();
    for (name, amount, day) in [
        ("В календаре", 2_000, "2026-11-08"),
        ("Похоже", 3_000, "2026-11-09"),
        ("Позже", 4_000, "2026-12-08"),
    ] {
        reminders::create(
            c,
            &ReminderInput {
                start_at: format!("{day}T10:00"),
                title: name.into(),
                amount: Some(amount),
                account_id: Some(card.clone()),
                txn_type: Some("expense".into()),
                repeat: "once".into(),
                ..Default::default()
            },
        )
        .unwrap();
    }
    let actual = record(c, &card, "2026-11-01", "Подписки", 5_000, "Списано");
    transactions::set_spending_excluded(c, &actual, true).unwrap();
    let writes = c.total_changes();
    let r = report(
        c,
        "month",
        "2026-11-01",
        "2026-11-30",
        "2026-11-01",
        1,
        None,
    )
    .unwrap();
    assert!(r.categories.iter().all(|c| c.current.total == 0));
    assert!(r.change.is_none());
    assert_eq!(r.calendar.len(), 5);
    assert_eq!(r.subscriptions.len(), 5);
    for sub in &r.subscriptions {
        let row = r
            .calendar
            .iter()
            .find(|r| Some(&r.payment_id) == sub.payment_ids.last())
            .unwrap();
        assert_eq!(
            row.status,
            match sub.payee.as_str() {
                "В календаре" => RepeatStatus::Scheduled,
                "Похоже" => RepeatStatus::Similar,
                "Списано" => RepeatStatus::Paid,
                "Свободно" | "Позже" => RepeatStatus::Missing,
                _ => panic!("скрытая серия"),
            }
        );
        assert_eq!(row.repeat_source.is_some(), sub.payee == "Свободно");
        if sub.payee == "Похоже" {
            assert_eq!(row.date, "2026-11-09");
        }
        let filter = transactions::Filter {
            payment_ids: Some(sub.payment_ids.clone()),
            ..Default::default()
        };
        let visible = transactions::list_all(c, &filter).unwrap();
        assert_eq!(visible.len(), 3);
        assert!(visible.iter().all(|t| sub.payment_ids.contains(&t.id)));
    }
    let prior = report(
        c,
        "month",
        "2026-10-01",
        "2026-10-31",
        "2026-11-01",
        1,
        None,
    )
    .unwrap();
    assert!(prior.calendar.is_empty());
    assert_eq!(c.total_changes(), writes);
}
