//! Финансовый аудит. Все примеры используют отдельную SQLite в памяти и вымышленные суммы.
use budget_core::storage::Storage;
use budget_core::{
    accounts, assets, bank_inclusion, budgets, calendar, categories, currencies, events, goals,
    invest, month_review, refunds, reports, settings, tags, transactions, wealth, year,
};

fn purchase(currency: &str, amount: i64) -> (Storage, String, String) {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    categories::seed_defaults(c).unwrap();
    let a = accounts::create(
        c,
        &accounts::AccountInput {
            name: "Карта".into(),
            kind: "debit".into(),
            currency_code: currency.into(),
            opening_balance: 1_000_000,
            opening_date: "2026-01-01".into(),
            credit_limit: None,
            include_in_total: true,
            invest_kind: None,
        },
    )
    .unwrap();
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
#[ignore = "FIN-1. Повторить с --include-ignored до исправления возвратов событий"]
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
    refund(&db, id, 40_000);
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
}

#[test]
#[ignore = "FIN-2. Повторить с --include-ignored до исправления разбивки возвратов"]
fn foreign_refund_is_in_month_review_breakdown() {
    let (db, _, id) = purchase("USD", 1_000);
    let c = db.conn();
    currencies::set_rate(c, "2026-10-01", "USD", "RUB", "90").unwrap();
    refund(&db, id, 400);
    let review = month_review::get(c, "2026-10", "2026-11-02").unwrap();
    assert_eq!(review.expense, 54_000);
    assert_eq!(review.refunds, 36_000);
}

#[test]
#[ignore = "FIN-3. Повторить с --include-ignored до исправления проверки промежуточного резерва"]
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
}

#[test]
#[ignore = "FIN-4. Повторить с --include-ignored до защиты старых сумм от смены валюты"]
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
    // Допустим как запрет изменения, так и сохранение стоимости в основной валюте.
    broker.currency_code = "USD".into();
    let _ = accounts::save_form(c, Some(&b), &broker, None);
    vehicle.currency_code = "USD".into();
    vehicle.date = "2026-10-11".into();
    vehicle.value = 1_000;
    let _ = assets::update(c, &v, &vehicle);
    goal.currency_code = "USD".into();
    goal.target = 10_000;
    let _ = goals::save_with_options(c, Some(&g), &goal, None, None);
    assert_eq!(history_in_rub(c), original);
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
#[ignore = "FIN-5. Повторить с --include-ignored до выравнивания дат годового отчёта"]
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
    settings::set(c, "month_start_day", "25").unwrap();
    transactions::move_to(c, &id, "2026-12-30").unwrap();
    let december = totals("2026-12-31");
    transactions::move_to(c, &id, "2025-12-30").unwrap();
    let previous_year = totals("2026-12-31");
    assert_eq!(
        (future, december, previous_year),
        ((0, 0), (100_000, 100_000), (0, 0))
    );
}

#[test]
#[ignore = "FIN-6. Повторить с --include-ignored до исправления деления на ноль"]
fn cushion_handles_expense_less_than_one_kopeck_per_month() {
    let (db, _, id) = purchase("RUB", 10_000);
    refund(&db, id, 9_999);
    let cushion = wealth::cushion(db.conn(), "2026-12-12").unwrap();
    assert_eq!(cushion.months_counted, 2);
}

#[test]
#[ignore = "FIN-7. Повторить с --include-ignored до исправления смены типа и счёта"]
fn former_transfer_side_does_not_override_an_explicit_purchase_choice() {
    let (mut db, a, id) = purchase("RUB", 100_000);
    let c = db.conn_mut();
    let cat = transactions::get(c, &id).unwrap().category_id;
    let b = accounts::create(
        c,
        &accounts::AccountInput {
            name: "Другая карта".into(),
            kind: "debit".into(),
            currency_code: "RUB".into(),
            opening_balance: 1_000_000,
            opening_date: "2026-01-01".into(),
            credit_limit: None,
            include_in_total: true,
            invest_kind: None,
        },
    )
    .unwrap();
    let mut op = transactions::TxnInput {
        kind: "transfer".into(),
        date: "2026-10-10".into(),
        account_id: a,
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
    transactions::update_with_event(c, &id, &op, &Default::default(), None).unwrap();
    bank_inclusion::set(c, &id, None, Some(true)).unwrap();
    let check = |c: &rusqlite::Connection| {
        let current = transactions::get(c, &id).unwrap();
        let sums = transactions::sum_filter(c, &Default::default()).unwrap();
        (current.inclusion_override, sums.expense)
    };
    assert_eq!(check(c), (Some(true), 100_000));
    op.account_id = b;
    let _ = transactions::update_with_event(c, &id, &op, &Default::default(), None);
    assert_eq!(check(c), (Some(true), 100_000));
}
