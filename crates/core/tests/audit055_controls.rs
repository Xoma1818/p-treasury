//! Контрольные примеры М10. Цены и проценты заданы независимо от расчётов ядра.
use budget_core::storage::Storage;
use budget_core::{accounts, categories, debts, reports, settings, transactions, undo};

fn budget() -> (Storage, String) {
    let db = Storage::open_in_memory().unwrap();
    categories::seed_defaults(db.conn()).unwrap();
    let a = accounts::create(
        db.conn(),
        &accounts::AccountInput {
            name: "Учебная карта".into(),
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
    (db, a)
}

#[test]
fn interest_only_hits_expenses_and_duplicate_scheduled_payment_is_rejected() {
    let (mut db, account) = budget();
    let loan = debts::create(
        db.conn_mut(),
        &debts::DebtInput {
            direction: "borrowed".into(),
            counterparty: "Учебный кредитор".into(),
            note: None,
            currency_code: "RUB".into(),
            principal: 200_000,
            issue_date: "2026-10-15".into(),
            rate_bp: 6000,
            repayment_type: "annuity".into(),
            term_months: Some(1),
            first_payment_date: None,
            maturity_date: None,
            account_id: None,
            interest_method: Some("monthly".into()),
            rate_period: None,
            pay_every: None,
            rate_changes: vec![],
            planned_early: vec![],
        },
    )
    .unwrap();
    let day = "2026-11-15";
    let schedule = debts::get(db.conn(), &loan, day).unwrap().schedule;
    let pay = debts::PaymentInput {
        date: day.into(),
        account_id: account.clone(),
        principal: 200_000,
        interest: 10_000,
        schedule_id: Some(schedule[0].id.clone()),
        recalc_mode: None,
    };
    let snapshot = |db: &Storage| {
        let detail = debts::get(db.conn(), &loan, day).unwrap();
        let totals = reports::period_summary(db.conn(), day, day).unwrap();
        (
            accounts::balance(db.conn(), &account, None).unwrap(),
            detail.card.outstanding,
            totals.income,
            totals.expense,
            detail.payments.len(),
        )
    };
    let original = snapshot(&db);
    assert_eq!(original, (1_000_000, 200_000, 0, 0, 0));
    let mut history = undo::Journal::default();
    history
        .record(db.conn_mut(), "Платёж", |c| {
            debts::pay(c, &loan, &pay)
        })
        .unwrap();
    let paid = snapshot(&db);
    assert_eq!(paid, (790_000, 0, 0, 10_000, 1));
    assert!(debts::pay(db.conn_mut(), &loan, &pay).is_err());
    assert_eq!(snapshot(&db), paid);
    history.undo(db.conn()).unwrap();
    assert_eq!(snapshot(&db), original);
    history.redo(db.conn()).unwrap();
    assert_eq!(snapshot(&db), paid);
}

#[test]
fn three_budget_months_keep_every_kopeck_and_only_one_charge() {
    let (mut db, account) = budget();
    settings::set(db.conn(), "month_start_day", "19").unwrap();
    let cat: String = db
        .conn()
        .query_row(
            "SELECT id FROM categories WHERE name='Питание' AND kind='expense'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let id = transactions::create(
        db.conn(),
        &transactions::TxnInput {
            kind: "expense".into(),
            date: "2026-09-19".into(),
            account_id: account.clone(),
            amount: 100_000,
            category_id: Some(cat),
            payee: None,
            note: None,
            to_account_id: None,
            to_amount: None,
        },
    )
    .unwrap();
    let read = |db: &Storage| {
        let parts = [
            ("2026-09-19", "2026-10-18"),
            ("2026-10-19", "2026-11-18"),
            ("2026-11-19", "2026-12-18"),
        ]
        .map(|(from, to)| {
            assert_eq!(
                accounts::balance(db.conn(), &account, Some(to)).unwrap(),
                900_000
            );
            reports::period_summary(db.conn(), from, to)
                .unwrap()
                .expense
        });
        assert_eq!(parts.iter().sum::<i64>(), 100_000);
        parts
    };
    let mut history = undo::Journal::default();
    history
        .record(db.conn_mut(), "На три месяца", |c| {
            transactions::set_spread(c, &id, Some(3))
        })
        .unwrap();
    let parts = read(&db);
    let mut sorted = parts;
    sorted.sort();
    assert_eq!(sorted, [33_333, 33_333, 33_334]);
    history.undo(db.conn()).unwrap();
    assert_eq!(read(&db), [100_000, 0, 0]);
    history.redo(db.conn()).unwrap();
    assert_eq!(read(&db), parts);
}
