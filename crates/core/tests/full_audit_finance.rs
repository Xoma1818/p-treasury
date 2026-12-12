//! Финансовый аудит. Все примеры используют отдельную SQLite в памяти и вымышленные суммы.
use budget_core::storage::Storage;
use budget_core::{
    accounts, assets, bank_analytics, bank_inclusion, budgets, calendar, categories, csv_import,
    currencies, events, goals, invest, month_review, receipts, refunds, reports, settings, tags,
    transactions, undo, usual, wealth, year,
};

fn card(name: &str, currency: &str) -> accounts::AccountInput {
    accounts::AccountInput {
        name: name.into(),
        kind: "debit".into(),
        currency_code: currency.into(),
        opening_balance: 1_000_000,
        opening_date: "2026-01-01".into(),
        credit_limit: None,
        include_in_total: true,
        invest_kind: None,
    }
}

fn purchase(currency: &str, amount: i64) -> (Storage, String, String) {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    categories::seed_defaults(c).unwrap();
    let a = accounts::create(c, &card("Карта", currency)).unwrap();
    let cat: String = c
        .query_row(
            "SELECT id FROM categories WHERE name='Питание' AND kind='expense'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let id = transactions::create(
        c,
        &transactions::TxnInput {
            kind: "expense".into(),
            date: "2026-10-10".into(),
            account_id: a.clone(),
            amount,
            category_id: Some(cat),
            payee: None,
            note: None,
            to_account_id: None,
            to_amount: None,
        },
    )
    .unwrap();
    (db, a, id)
}

fn refund(db: &Storage, of: String, amount: i64) {
    refunds::create(
        db.conn(),
        &refunds::RefundInput {
            of,
            date: "2026-10-15".into(),
            amount,
            account_id: None,
            in_purchase_month: true,
            note: None,
        },
    )
    .unwrap();
}

#[test]
fn ordinary_refund_leaves_account_and_reports_consistent() {
    let (db, a, id) = purchase("RUB", 100_000);
    refund(&db, id, 40_000);
    let c = db.conn();
    assert_eq!(
        accounts::balance(c, &a, Some("2026-10-14")).unwrap(),
        900_000
    );
    assert_eq!(
        accounts::balance(c, &a, Some("2026-10-15")).unwrap(),
        940_000
    );
    let b = budgets::get(c, "2026-10", "2026-11-02").unwrap();
    assert_eq!((b.actual_expense, b.event_expense), (60_000, 0));
    assert_eq!(
        reports::period_summary(c, "2026-10-01", "2026-10-31")
            .unwrap()
            .expense,
        60_000
    );
    assert_eq!(
        calendar::month(c, "2026-10", "2026-11-02").unwrap().expense,
        60_000
    );
    assert_eq!(
        month_review::get(c, "2026-10", "2026-11-02")
            .unwrap()
            .refunds,
        40_000
    );
}

#[test]
fn refund_of_event_expense_reduces_the_event_only() {
    let (db, a, id) = purchase("RUB", 100_000);
    let c = db.conn();
    let e = events::create(
        c,
        &events::EventInput {
            name: "Учебная поездка".into(),
            start_date: "2026-10-01".into(),
            end_date: "2026-10-31".into(),
            budget: Some(150_000),
            note: None,
        },
    )
    .unwrap();
    events::assign(c, Some(&e), std::slice::from_ref(&id)).unwrap();
    refund(&db, id.clone(), 40_000);
    assert_eq!(accounts::balance(c, &a, None).unwrap(), 940_000);
    assert_eq!(
        reports::period_summary(c, "2026-10-01", "2026-10-31")
            .unwrap()
            .expense,
        60_000
    );
    assert_eq!(
        calendar::month(c, "2026-10", "2026-11-02").unwrap().expense,
        60_000
    );
    let b = budgets::get(c, "2026-10", "2026-11-02").unwrap();
    let ev = events::list(c, "2026-11-02").unwrap();
    assert_eq!(
        (b.actual_expense, b.event_expense, ev[0].spent),
        (0, 60_000, 60_000)
    );
    let f = transactions::Filter {
        event_id: Some(e.clone()),
        ..Default::default()
    };
    let entries = transactions::list(c, &f).unwrap();
    assert_eq!(entries.total, 2);
    assert_eq!(i64::from(ev[0].count), entries.total);
    assert!(entries
        .items
        .iter()
        .all(|t| t.event_id.as_ref() == Some(&e)));
    assert_eq!(transactions::sum_filter(c, &f).unwrap().expense, 60_000);
    let ordinary = transactions::Filter {
        counted: true,
        budget_month: Some("2026-10".into()),
        ..Default::default()
    };
    assert_eq!(transactions::list(c, &ordinary).unwrap().total, 0);
    assert!(usual::compare(c, "2026-10", "2026-11-02")
        .unwrap()
        .items
        .is_empty());
    events::assign(c, None, std::slice::from_ref(&id)).unwrap();
    assert_eq!(transactions::list(c, &f).unwrap().total, 0);
    assert_eq!(
        transactions::sum_filter(c, &ordinary).unwrap().expense,
        60_000
    );
    let b = budgets::get(c, "2026-10", "2026-11-02").unwrap();
    assert_eq!((b.actual_expense, b.event_expense), (60_000, 0));
    events::assign(c, Some(&e), std::slice::from_ref(&id)).unwrap();
    for (excluded, total) in [(true, 0), (false, 60_000)] {
        transactions::set_spending_excluded(c, &id, excluded).unwrap();
        let b = budgets::get(c, "2026-10", "2026-11-02").unwrap();
        assert_eq!((b.actual_expense, b.event_expense), (0, total));
        assert_eq!(events::list(c, "2026-11-02").unwrap()[0].spent, total);
        assert_eq!(accounts::balance(c, &a, None).unwrap(), 940_000);
    }
}

#[test]
fn partial_receipt_refund_tracks_purchase_event_but_keeps_its_own_month() {
    let (mut db, account, purchase) = purchase("RUB", 100_000);
    let c = db.conn_mut();
    let category = transactions::get(c, &purchase)
        .unwrap()
        .category_id
        .unwrap();
    transactions::move_to(c, &purchase, "2026-09-10").unwrap();
    let event = events::create(
        c,
        &events::EventInput {
            name: "Поездка".into(),
            start_date: "2026-10-10".into(),
            end_date: "2026-10-10".into(),
            budget: None,
            note: None,
        },
    )
    .unwrap();
    let split = receipts::create(
        c,
        &receipts::ReceiptInput {
            date: "2026-10-10".into(),
            account_id: account.clone(),
            total: 100_000,
            parts: [70_000, 30_000]
                .map(|amount| receipts::PartInput {
                    category_id: category.clone(),
                    amount,
                    note: None,
                })
                .into(),
            payee: None,
            note: None,
            tags: vec![],
            event_id: Some(event),
        },
    )
    .unwrap();
    let receipt = receipts::get(c, &split).unwrap();
    let part = receipt.parts.iter().find(|p| p.amount == 70_000).unwrap();
    let mut input = refunds::RefundInput {
        of: part.id.clone(),
        date: "2026-11-02".into(),
        amount: 40_000,
        account_id: None,
        in_purchase_month: false,
        note: None,
    };
    let id = refunds::create(c, &input).unwrap();
    let totals = || {
        ["2026-10", "2026-11"].map(|m| {
            let b = budgets::get(c, m, "2026-11-03").unwrap();
            (b.actual_expense, b.event_expense)
        })
    };
    assert_eq!(totals(), [(0, 100_000), (0, -40_000)]);
    input.in_purchase_month = true;
    refunds::update(c, &id, &input).unwrap();
    assert_eq!(totals(), [(0, 60_000), (0, 0)]);
    assert_eq!(events::list(c, "2026-11-03").unwrap()[0].spent, 60_000);
    assert_eq!(
        accounts::balance(c, &account, Some("2026-11-01")).unwrap(),
        800_000
    );
    assert_eq!(
        accounts::balance(c, &account, Some("2026-11-02")).unwrap(),
        840_000
    );
}

#[test]
fn foreign_refund_is_in_month_review_breakdown() {
    let (db, _, id) = purchase("USD", 1_000);
    let c = db.conn();
    refund(&db, id.clone(), 400);
    currencies::set_rate(c, "2026-10-15", "USD", "RUB", "100").unwrap();
    let incomplete = month_review::get(c, "2026-10", "2026-11-02").unwrap();
    assert_eq!((incomplete.expense, incomplete.refunds), (0, 0));
    assert_eq!(incomplete.missing_rates, ["USD"]);
    currencies::set_rate(c, "2026-10-01", "USD", "RUB", "90").unwrap();
    let review = month_review::get(c, "2026-10", "2026-11-02").unwrap();
    assert_eq!(review.expense, 54_000);
    assert_eq!(review.refunds, 36_000);
    refunds::create(
        c,
        &refunds::RefundInput {
            of: id.clone(),
            date: "2026-10-15".into(),
            amount: 100,
            account_id: None,
            in_purchase_month: false,
            note: None,
        },
    )
    .unwrap();
    let rub = accounts::create(c, &card("Рубли", "RUB")).unwrap();
    let other = transactions::create(
        c,
        &transactions::TxnInput {
            kind: "expense".into(),
            date: "2026-10-10".into(),
            amount: 10_000,
            account_id: rub,
            category_id: transactions::get(c, &id).unwrap().category_id,
            to_account_id: None,
            to_amount: None,
            payee: None,
            note: None,
        },
    )
    .unwrap();
    refund(&db, other, 5_000);
    let mixed = month_review::get(c, "2026-10", "2026-11-02").unwrap();
    assert_eq!((mixed.expense, mixed.refunds), (49_000, 51_000));
    assert!(mixed.missing_rates.is_empty());
}

#[test]
fn reserve_cannot_spend_another_goals_intermediate_peak() {
    let (db, a, _) = purchase("RUB", 100_000);
    let c = db.conn();
    let [first, second] = ["А", "Б"].map(|name| {
        goals::create(
            c,
            &goals::GoalInput {
                name: name.into(),
                target: 1_000_000,
                currency_code: "RUB".into(),
                account_id: Some(a.clone()),
                deadline: None,
                reserve: true,
            },
        )
        .unwrap()
    });
    goals::deposit(c, &first, "2026-10-12", 800_000).unwrap();
    goals::deposit(c, &first, "2026-10-13", -800_000).unwrap();
    let attempt = goals::deposit(c, &second, "2026-10-11", 800_000);
    let balance = accounts::balance(c, &a, Some("2026-10-12")).unwrap();
    let saved = goals::list(c, "2026-10-12")
        .unwrap()
        .iter()
        .map(|g| g.saved)
        .sum::<i64>();
    assert_eq!((attempt.is_err(), balance, saved), (true, 900_000, 800_000));
    let changes = c.total_changes();
    assert!(goals::deposit(c, &second, "2026-10-11", 100_001).is_err());
    assert_eq!(c.total_changes(), changes);
    goals::deposit(c, &second, "2026-10-11", 100_000).unwrap();
    assert_eq!(
        goals::list(c, "2026-10-12")
            .unwrap()
            .iter()
            .map(|g| g.saved)
            .sum::<i64>(),
        900_000
    );
}

#[test]
fn moving_even_a_fully_withdrawn_reserve_checks_intermediate_account_movements() {
    let (mut db, a, id) = purchase("RUB", 100_000);
    refund(&db, id, 100_000);
    let c = db.conn_mut();
    let b = accounts::create(c, &card("Копилка", "RUB")).unwrap();
    let mut input = goals::GoalInput {
        name: "Поездка".into(),
        target: 1_000_000,
        currency_code: "RUB".into(),
        account_id: Some(b.clone()),
        deadline: None,
        reserve: true,
    };
    let goal = goals::create(c, &input).unwrap();
    goals::deposit(c, &goal, "2026-10-09", 900_001).unwrap();
    goals::deposit(c, &goal, "2026-10-12", -900_001).unwrap();
    let state = |c: &rusqlite::Connection| {
        let g = &goals::list(c, "2026-10-10").unwrap()[0];
        (g.account_id.clone(), g.saved)
    };
    let mut journal = undo::Journal::default();
    input.account_id = Some(a.clone());
    let save =
        |c: &mut rusqlite::Connection| goals::save_with_options(c, Some(&goal), &input, None, None);
    let err = journal.record(c, "Перенести", save).unwrap_err();
    assert!(err.to_string().contains("2026-10-10"));
    assert_eq!(state(c), (Some(b.clone()), 900_001));
    assert!(journal.state().undo.is_none());
    assert_eq!(
        accounts::balance(c, &a, Some("2026-10-10")).unwrap(),
        900_000
    );
    assert_eq!(
        accounts::balance(c, &a, Some("2026-10-15")).unwrap(),
        1_000_000
    );
    goals::deposit(c, &goal, "2026-10-12", 1).unwrap();
    goals::deposit(c, &goal, "2026-10-09", -1).unwrap();
    journal.record(c, "Перенести", save).unwrap();
    assert_eq!(state(c), (Some(a.clone()), 900_000));
    journal.undo(c).unwrap();
    assert_eq!(state(c), (Some(b), 900_000));
    journal.redo(c).unwrap();
    assert_eq!(state(c), (Some(a), 900_000));
}

#[test]
fn editing_currency_does_not_relabel_saved_values() {
    let mut db = Storage::open_in_memory().unwrap();
    let c = db.conn_mut();
    let day = "2026-10-10";
    currencies::set_rate(c, day, "USD", "RUB", "90").unwrap();
    let mut broker = accounts::AccountInput {
        name: "Портфель".into(),
        kind: "investment".into(),
        currency_code: "RUB".into(),
        opening_balance: 0,
        opening_date: day.into(),
        credit_limit: None,
        include_in_total: true,
        invest_kind: Some("broker".into()),
    };
    let b = accounts::save_form(c, None, &broker, None).unwrap();
    invest::set_value(c, &b, day, 90_000).unwrap();
    let mut vehicle = assets::AssetInput {
        name: "Транспорт".into(),
        kind: "vehicle".into(),
        currency_code: "RUB".into(),
        date: day.into(),
        value: 90_000,
        note: None,
    };
    let v = assets::create(c, &vehicle).unwrap();
    let mut goal = goals::GoalInput {
        name: "Цель".into(),
        target: 900_000,
        currency_code: "RUB".into(),
        account_id: None,
        deadline: None,
        reserve: false,
    };
    let g = goals::save_with_options(c, None, &goal, None, None).unwrap();
    goals::deposit(c, &g, day, 90_000).unwrap();
    let history_in_rub = |c: &rusqlite::Connection| {
        let progress = &goals::list(c, day).unwrap()[0];
        (
            accounts::totals(c, day).unwrap().total,
            assets::total(c, day).unwrap().0,
            currencies::convert(c, progress.saved, &progress.currency_code, "RUB", day)
                .unwrap()
                .unwrap(),
        )
    };
    let original = history_in_rub(c);
    assert_eq!(original, (90_000, 90_000, 90_000));
    let changes = c.total_changes();
    broker.currency_code = "USD".into();
    assert!(accounts::save_form(c, Some(&b), &broker, None).is_err());
    vehicle.currency_code = "USD".into();
    vehicle.date = "2026-10-11".into();
    vehicle.value = 1_000;
    assert!(assets::update(c, &v, &vehicle).is_err());
    goal.currency_code = "USD".into();
    goal.target = 10_000;
    assert!(goals::save_with_options(c, Some(&g), &goal, None, None).is_err());
    assert_eq!(c.total_changes(), changes);
    assert_eq!(history_in_rub(c), original);
    assert_eq!(assets::list(c).unwrap()[0].history.len(), 1);
    assert_eq!(goals::list(c, day).unwrap()[0].target, 900_000);
    // Ошибка второй записи не должна сохранить первую половину изменения.
    c.execute_batch(
        "CREATE TEMP TRIGGER fail_value BEFORE INSERT ON asset_values
        BEGIN SELECT RAISE(FAIL,'отказ записи оценки'); END;",
    )
    .unwrap();
    vehicle.currency_code = "RUB".into();
    vehicle.name = "Другое название".into();
    assert!(assets::update(c, &v, &vehicle).is_err());
    assert!(assets::create(c, &vehicle).is_err());
    let vehicles = assets::list(c).unwrap();
    assert_eq!(vehicles.len(), 1);
    assert_eq!(vehicles[0].name, "Транспорт");
    assert_eq!(vehicles[0].history.len(), 1);
    assert_eq!(history_in_rub(c), original);
}

#[test]
fn deleted_statement_row_keeps_currency_and_does_not_hide_foreign_purchase() {
    let mut db = Storage::open_in_memory().unwrap();
    let c = db.conn_mut();
    categories::seed_defaults(c).unwrap();
    let mut input = card("Карта", "RUB");
    let id = accounts::create(c, &input).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Учебная.csv");
    let statement = |currency: &str| {
        let header = "Имя счёта;Дата операции;Сумма в валюте счёта;Валюта счёта;Статус;Категория по-умолчанию;Описание;Учёт в аналитике";
        let row = format!("Карта;10.10.2026;-42,50;{currency};Ок;Кафе;Учебный обед;Да");
        std::fs::write(&file, format!("{header}\n{row}\n")).unwrap();
    };
    statement("RUB");
    csv_import::import(c, &file, false, None).unwrap();
    let purchase = &transactions::list(c, &Default::default()).unwrap().items[0];
    assert_eq!(purchase.account_id, id);
    assert_eq!(purchase.amount, 4250);
    transactions::delete(c, &purchase.id).unwrap();
    assert_eq!(transactions::list(c, &Default::default()).unwrap().total, 0);
    let changes = c.total_changes();
    input.currency_code = "USD".into();
    let attempt = accounts::save_form(c, Some(&id), &input, None);
    statement("USD");
    let usd = csv_import::preview(c, &file, None).unwrap();
    assert_eq!((usd.valid, usd.duplicates, usd.errors), (1, 0, 0));
    assert!(
        matches!(attempt, Err(budget_core::Error::Validation(message)) if message.contains("удалён"))
    );
    assert_eq!(c.total_changes(), changes);
    let account = accounts::get(c, &id).unwrap();
    assert_eq!(
        (account.currency_code.as_str(), account.balance),
        ("RUB", 1_000_000)
    );
    statement("RUB");
    let rub = csv_import::preview(c, &file, None).unwrap();
    assert_eq!((rub.valid, rub.duplicates, rub.errors), (0, 1, 0));
}

#[test]
fn reserve_and_closed_deposits_keep_their_currency_and_precision() {
    let mut db = Storage::open_in_memory().unwrap();
    let c = db.conn_mut();
    let account = accounts::create(c, &card("Иены", "JPY")).unwrap();
    let mut input = goals::GoalInput {
        name: "Резерв".into(),
        target: 900,
        currency_code: "JPY".into(),
        account_id: Some(account.clone()),
        deadline: None,
        reserve: true,
    };
    let id = goals::create(c, &input).unwrap();
    assert!(accounts::save_form(c, Some(&account), &card("Рубли", "RUB"), None).is_err());
    assert_eq!(accounts::get(c, &account).unwrap().minor_units, 0);
    goals::deposit(c, &id, "2026-10-10", 900).unwrap();
    goals::deposit(c, &id, "2026-10-11", -900).unwrap();
    input.reserve = false;
    input.account_id = None;
    input.currency_code = "RUB".into();
    assert!(goals::save_with_options(c, Some(&id), &input, None, None).is_err());
    let old = &goals::list(c, "2026-10-10").unwrap()[0];
    assert_eq!((old.reserve, old.minor_units, old.saved), (true, 0, 900));
    assert_eq!(goals::list(c, "2026-10-11").unwrap()[0].saved, 0);
    let monthly = goals::FundingInput::Monthly { amount: 300 };
    let empty = goals::save_with_options(c, None, &input, None, Some(&monthly)).unwrap();
    input.currency_code = "JPY".into();
    assert!(goals::update(c, &empty, &input).is_err());
    let revised = goals::FundingInput::Monthly { amount: 7 };
    goals::save_with_options(c, Some(&empty), &input, None, Some(&revised)).unwrap();
    let g = goals::list(c, "2026-10-11")
        .unwrap()
        .into_iter()
        .find(|g| g.id == empty)
        .unwrap();
    assert_eq!((g.minor_units, g.monthly_amount), (0, Some(7)));
}

#[test]
fn spread_tag_and_exclusions_do_not_change_real_balance() {
    let (db, a, id) = purchase("RUB", 10_001);
    let c = db.conn();
    let tag = tags::ensure(c, "Учебный").unwrap();
    tags::set_for(c, &id, &["Учебный".into()]).unwrap();
    transactions::set_spread(c, &id, Some(3)).unwrap();
    for exclude in [false, true, false] {
        transactions::set_spending_excluded(c, &id, exclude).unwrap();
        let expected = if exclude { 0 } else { 10_001 };
        let tagged = tags::report(c, &tag, "2026-10-01", "2026-12-31").unwrap();
        assert_eq!(tagged.expense, expected);
        assert_eq!(
            accounts::balance(c, &a, Some("2026-10-10")).unwrap(),
            989_999
        );
        let mut total = 0;
        for month in ["2026-10", "2026-11", "2026-12"] {
            let b = budgets::get(c, month, "2027-01-02").unwrap();
            let by_tag = tagged
                .by_month
                .iter()
                .find(|r| r.month == month)
                .map_or(0, |r| r.expense);
            assert_eq!(b.actual_expense, by_tag);
            total += b.actual_expense;
        }
        assert_eq!(total, expected);
    }
}

#[test]
fn year_review_months_are_limited_to_the_report_dates() {
    let (db, _, id) = purchase("RUB", 100_000);
    let c = db.conn();
    let totals = |day: &str| {
        let report = year::review(c, 2026, day).unwrap();
        (
            report.expense,
            report.months.iter().map(|m| m.expense).sum::<i64>(),
        )
    };
    let future = totals("2026-10-05");
    let october = year::review(c, 2026, "2026-10-05").unwrap();
    assert_eq!(october.months[9].period.end, "2026-10-05");
    assert_eq!(october.costliest_month, None);
    settings::set(c, "month_start_day", "25").unwrap();
    transactions::move_to(c, &id, "2026-12-30").unwrap();
    let december = totals("2026-12-31");
    let full = year::review(c, 2026, "2026-12-31").unwrap();
    assert_eq!(full.costliest_month.as_deref(), Some("2026-12"));
    assert_eq!(full.months[0].period.start, "2026-01-01");
    assert_eq!(full.months[11].period.end, "2026-12-31");
    transactions::move_to(c, &id, "2025-12-30").unwrap();
    let previous_year = totals("2026-12-31");
    assert_eq!(
        (future, december, previous_year),
        ((0, 0), (100_000, 100_000), (0, 0))
    );
}

#[test]
fn cushion_handles_expense_less_than_one_kopeck_per_month() {
    let (db, _, id) = purchase("RUB", 10_000);
    refund(&db, id, 9_999);
    let cushion = wealth::cushion(db.conn(), "2026-12-12").unwrap();
    assert_eq!(cushion.months_counted, 2);
    assert_eq!(
        (cushion.avg_monthly_expense, cushion.months_tenths),
        (None, None)
    );
    let one = wealth::cushion(db.conn(), "2026-11-12").unwrap();
    assert_eq!(
        (one.avg_monthly_expense, one.months_tenths),
        (Some(1), Some(9_999_990))
    );
}

#[test]
fn former_transfer_side_does_not_override_an_explicit_purchase_choice() {
    let (mut db, a, id) = purchase("RUB", 100_000);
    let c = db.conn_mut();
    let cat = transactions::get(c, &id).unwrap().category_id;
    let b = accounts::create(c, &card("Другая карта", "RUB")).unwrap();
    let mut op = transactions::TxnInput {
        kind: "transfer".into(),
        date: "2026-10-10".into(),
        account_id: a.clone(),
        amount: 100_000,
        category_id: None,
        to_account_id: Some(b.clone()),
        to_amount: None,
        payee: None,
        note: None,
    };
    transactions::update_with_event(c, &id, &op, &Default::default(), None).unwrap();
    bank_inclusion::set(c, &id, None, Some(false)).unwrap();
    op.kind = "expense".into();
    op.to_account_id = None;
    op.category_id = cat;
    c.execute_batch(
        "CREATE TEMP TRIGGER fail_removal BEFORE DELETE ON operation_inclusion
         BEGIN SELECT RAISE(FAIL,'отказ удаления правила'); END;",
    )
    .unwrap();
    assert!(transactions::update(c, &id, &op).is_err());
    let unchanged = transactions::get(c, &id).unwrap();
    assert_eq!(unchanged.kind, "transfer");
    assert_eq!(
        (
            unchanged.inclusion_override,
            unchanged.to_inclusion_override
        ),
        (Some(false), Some(false))
    );
    assert_eq!(accounts::balance(c, &b, None).unwrap(), 1_100_000);
    c.execute_batch("DROP TRIGGER fail_removal").unwrap();
    transactions::update_with_event(c, &id, &op, &Default::default(), None).unwrap();
    bank_inclusion::set(c, &id, None, Some(true)).unwrap();
    let check = |c: &rusqlite::Connection| {
        let current = transactions::get(c, &id).unwrap();
        let sums = transactions::sum_filter(c, &Default::default()).unwrap();
        (current.inclusion_override, sums.expense)
    };
    assert_eq!(check(c), (Some(true), 100_000));
    op.account_id = b;
    transactions::update_with_event(c, &id, &op, &Default::default(), None).unwrap();
    assert_eq!(check(c), (Some(true), 100_000));
    // В старой базе правило уже могло остаться у отсутствующей стороны.
    bank_inclusion::set(c, &id, None, None).unwrap();
    c.execute(
        "INSERT INTO operation_inclusion(transaction_id,account_id,included) VALUES (?1,?2,0)",
        [&id, &a],
    )
    .unwrap();
    op.account_id = a;
    transactions::update(c, &id, &op).unwrap();
    assert_eq!(check(c), (None, 100_000));
}

#[test]
fn legacy_removed_side_cannot_reappear_on_a_simultaneous_type_and_account_edit() {
    let (mut db, a, id) = purchase("RUB", 4_250);
    let c = db.conn_mut();
    let b = accounts::create(c, &card("Другая", "RUB")).unwrap();
    // Состояние после исправления перевода на расход в 0.55.0.
    c.execute(
        "INSERT INTO operation_inclusion(transaction_id,account_id,included)
         VALUES (?1,?2,1), (?1,?3,0)",
        [&id, &a, &b],
    )
    .unwrap();
    let op = transactions::TxnInput {
        kind: "income".into(),
        date: "2026-10-10".into(),
        account_id: b.clone(),
        amount: 4_250,
        category_id: Some(
            c.query_row(
                "SELECT id FROM categories WHERE kind='income' AND name='Заработная плата'",
                [],
                |r| r.get(0),
            )
            .unwrap(),
        ),
        to_account_id: None,
        to_amount: None,
        payee: None,
        note: None,
    };
    let rules = |c: &rusqlite::Connection| {
        c.query_row(
            "SELECT count(*) FROM operation_inclusion WHERE transaction_id=?1",
            [&id],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
    };
    let invalid = transactions::TxnExtra {
        spread_months: Some(2),
        ..Default::default()
    };
    assert!(transactions::update_with_event(c, &id, &op, &invalid, None).is_err());
    assert_eq!(rules(c), 2);
    assert_eq!(accounts::balance(c, &a, None).unwrap(), 995_750);
    assert_eq!(accounts::balance(c, &b, None).unwrap(), 1_000_000);
    transactions::update_with_event(c, &id, &op, &Default::default(), None).unwrap();
    let current = transactions::get(c, &id).unwrap();
    let sums = transactions::sum_filter(c, &Default::default()).unwrap();
    assert_eq!(
        (current.inclusion_override, sums.income, sums.expense),
        (None, 4_250, 0)
    );
    assert_eq!(rules(c), 0);
    assert_eq!(accounts::balance(c, &a, None).unwrap(), 1_000_000);
    assert_eq!(accounts::balance(c, &b, None).unwrap(), 1_004_250);
}

#[test]
fn type_change_preserves_active_and_historical_choices_and_supports_undo() {
    for bank in [false, true] {
        let (mut db, a, id) = purchase("RUB", 100_000);
        let c = db.conn_mut();
        let b = accounts::create(c, &card("Другая", "RUB")).unwrap();
        let category = transactions::get(c, &id).unwrap().category_id;
        let mut op = transactions::TxnInput {
            kind: "transfer".into(),
            account_id: a.clone(),
            to_account_id: Some(b.clone()),
            amount: 100_000,
            date: "2026-10-10".into(),
            to_amount: None,
            category_id: None,
            payee: None,
            note: None,
        };
        transactions::update(c, &id, &op).unwrap();
        if bank {
            c.execute("INSERT INTO import_batches(id,created_at,origin,file_name) VALUES ('one','2026-10-10','manual','учебная.csv')", []).unwrap();
            bank_analytics::save_leg(
                c,
                &id,
                &bank_analytics::BankLeg {
                    account_id: a.clone(),
                    date: op.date.clone(),
                    signed_amount: -100_000,
                    category: "Переводы".into(),
                    in_analytics: Some(true),
                    source_stamp: None,
                },
                "one",
            )
            .unwrap();
        }
        bank_inclusion::set(c, &id, Some(&a), Some(false)).unwrap();
        bank_inclusion::set(c, &id, Some(&b), Some(true)).unwrap();
        op.kind = "expense".into();
        op.account_id = b.clone();
        op.to_account_id = None;
        op.category_id = category;
        let rules = |c: &rusqlite::Connection| {
            c.query_row("SELECT count(*) FROM operation_inclusion", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap()
        };
        let mut journal = undo::Journal::default();
        journal
            .record(c, "Расход", |c| transactions::update(c, &id, &op))
            .unwrap();
        assert_eq!(rules(c), if bank { 2 } else { 1 });
        assert_eq!(
            transactions::get(c, &id).unwrap().inclusion_override,
            Some(true)
        );
        journal.undo(c).unwrap();
        let old = transactions::get(c, &id).unwrap();
        assert_eq!(
            (old.inclusion_override, old.to_inclusion_override),
            (Some(false), Some(true))
        );
        journal.redo(c).unwrap();
        op.account_id = a.clone();
        if bank {
            assert!(transactions::update(c, &id, &op).is_err());
            assert_eq!(transactions::get(c, &id).unwrap().account_id, b);
            assert_eq!(accounts::balance(c, &a, None).unwrap(), 1_000_000);
            assert_eq!(accounts::balance(c, &b, None).unwrap(), 900_000);
            assert_eq!(rules(c), 2);
        }
        bank_inclusion::set(c, &id, None, None).unwrap();
        assert_eq!(rules(c), 0);
        transactions::update(c, &id, &op).unwrap();
        let current = transactions::get(c, &id).unwrap();
        assert_eq!((current.account_id, current.inclusion_override), (a, None));
        assert_eq!(
            transactions::sum_filter(c, &Default::default())
                .unwrap()
                .expense,
            100_000
        );
    }
}
