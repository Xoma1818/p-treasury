use super::*;
use crate::{
    accounts::tests::input, categories, debts, refunds, reports, storage::Storage, transactions,
};

fn budget() -> Storage {
    let db = Storage::open_in_memory().unwrap();
    categories::seed_defaults(db.conn()).unwrap();
    db
}

fn account(conn: &Connection, name: &str, kind: &str, initial: i64) -> String {
    accounts::create(conn, &input(name, kind, "RUB", initial)).unwrap()
}

fn movement(
    conn: &Connection,
    id: &str,
    date: &str,
    amount: i64,
    destination: Option<(&str, i64)>,
) -> String {
    let kind = if destination.is_some() {
        "transfer"
    } else if amount < 0 {
        "expense"
    } else {
        "income"
    };
    let category_id = destination.is_none().then(|| {
        conn.query_row(
            "SELECT id FROM categories WHERE kind=?1 LIMIT 1",
            [kind],
            |r| r.get(0),
        )
        .unwrap()
    });
    transactions::create(
        conn,
        &transactions::TxnInput {
            kind: kind.into(),
            account_id: id.into(),
            date: date.into(),
            amount: amount.abs(),
            to_account_id: destination.map(|(to, _)| to.into()),
            to_amount: destination.map(|(_, money)| money),
            category_id,
            payee: None,
            note: None,
        },
    )
    .unwrap()
}

fn group<'a>(r: &'a Explanation, key: &str) -> &'a Group {
    r.groups
        .iter()
        .find(|g| g.key == key)
        .unwrap_or_else(|| panic!("нет группы {key}"))
}

fn november(c: &Connection, ids: Option<&[String]>) -> Explanation {
    explain(c, "2026-11-01", "2026-11-30", ids).unwrap()
}

fn batch(c: &Connection) {
    c.execute(
        "INSERT INTO import_batches(id,created_at,origin,file_name) VALUES ('batch','','manual','пример.csv')",
        [],
    )
    .unwrap();
}

#[test]
fn turnover_accepts_the_last_exact_kopeck_and_rejects_the_next() {
    let db = budget();
    let c = db.conn();
    let a = account(c, "Карта", "debit", 0);
    let b = account(c, "Другая", "debit", 0);
    let compare = || explain_view(c, "2026-11-01", "2026-11-01", None, Some(View::Turnover));
    let half = 1_i64 << 52;
    movement(c, &a, "2026-11-01", half, Some((&b, half)));
    movement(c, &b, "2026-11-01", half - 1, Some((&a, half - 1)));
    let totals = compare().unwrap().comparison.unwrap();
    let max = (1_i64 << 53) - 1;
    assert_eq!((totals.income, totals.expense, totals.net), (max, max, 0));
    movement(c, &b, "2026-11-01", 1, Some((&a, 1)));
    assert!(
        matches!(compare(), Err(crate::Error::Validation(message)) if message.contains("точной сверки"))
    );
    assert_eq!(november(c, None).change, 0);
}

#[test]
fn broker_selection_changes_cash_but_not_earnings_or_settings() {
    let db = budget();
    let c = db.conn();
    let card = account(c, "Карта", "debit", 1_000_000);
    let broker = account(c, "Брокер", "investment", 0);
    let income = movement(c, &card, "2026-11-01", 10_000_000, None);
    let expense = movement(c, &card, "2026-11-02", -7_000_000, None);
    let transfer = movement(
        c,
        &card,
        "2026-11-30",
        2_000_000,
        Some((&broker, 2_000_000)),
    );
    let before = c.total_changes();
    let a = november(c, None);
    assert_eq!(
        (a.opening, a.net, a.change, a.closing),
        (1_000_000, 3_000_000, 1_000_000, 2_000_000)
    );
    assert_eq!(a.income_ids, [income]);
    assert_eq!(a.expense_ids, [expense]);
    assert_eq!(group(&a, "investment").amount, -2_000_000);
    let b = november(c, Some(&[broker, card.clone(), card.clone()]));
    assert_eq!(b.accounts.len(), 2);
    assert!(b.accounts[1].investment);
    assert_eq!(b.accounts[0].account_id, card);
    assert_eq!(
        (b.net, b.change, b.closing),
        (3_000_000, 3_000_000, 4_000_000)
    );
    let g = group(&b, "investment");
    assert_eq!(g.amount, 0);
    assert_eq!(g.payment_ids, [transfer]);
    assert_eq!(
        (g.parts[0].amount, g.parts[1].amount),
        (-2_000_000, 2_000_000)
    );
    assert_eq!(november(c, None).accounts.len(), 1);
    assert_eq!(before, c.total_changes());
}

#[test]
fn counting_dates_and_partial_allocations_reconcile_in_both_months() {
    let db = budget();
    let c = db.conn();
    let card = account(c, "Карта", "debit", 0);
    let spread = movement(c, &card, "2026-10-31", -10_001, None);
    transactions::set_spread(c, &spread, Some(3)).unwrap();
    let order = movement(c, &card, "2026-10-30", -5_000, None);
    let refund = refunds::create(
        c,
        &refunds::RefundInput {
            of: order,
            date: "2026-11-02".into(),
            amount: 1_500,
            account_id: None,
            in_purchase_month: true,
            note: None,
        },
    )
    .unwrap();
    let october = explain(c, "2026-10-01", "2026-10-31", None).unwrap();
    assert_eq!((october.expense, october.change), (6_835, -15_001));
    assert_eq!(group(&october, "spread").amount, -6_666);
    assert_eq!(group(&october, "refund").amount, -1_500);
    assert!(october.expense_ids.contains(&refund));

    let nov = november(c, None);
    assert_eq!((nov.expense, nov.change), (3_333, 1_500));
    assert_eq!(group(&nov, "refund").payment_ids, [refund]);
    assert_eq!(group(&nov, "spread").amount, 3_333);
    assert_eq!(nov.expense_ids, [spread]);
    let whole = explain(c, "2026-10-01", "2026-12-31", None).unwrap();
    assert_eq!(whole.expense_ids.len(), 3);
    assert_eq!(whole.expense, 13_501);
    assert!(whole.groups.is_empty());
    assert_eq!(
        reports::period_summary(c, &whole.from, &whole.to)
            .unwrap()
            .expense,
        whole.expense
    );
}

#[test]
fn opening_adjustments_excluded_and_one_sided_do_not_disappear() {
    let db = budget();
    let c = db.conn();
    let mut def = input("Позже", "debit", "RUB", 3_000);
    def.opening_date = "2026-11-15".into();
    let id = accounts::create(c, &def).unwrap();
    let excluded = movement(c, &id, "2026-11-01", -400, None);
    transactions::set_spending_excluded(c, &excluded, true).unwrap();
    let own = movement(c, &id, "2026-11-05", 200, None);
    transactions::set_unpaired_own_transfer(c, &own, true).unwrap();
    accounts::record_adjustment(c, &id, "2026-11-10", -19, None).unwrap();
    let plan = movement(c, &id, "2026-11-11", 400, None);
    c.execute(
        "UPDATE transactions SET status='planned' WHERE id=?1",
        [plan],
    )
    .unwrap();
    let r = november(c, None);
    assert_eq!((r.opening, r.net, r.closing), (0, 0, 2_781));
    assert_eq!(group(&r, "opening").amount, 3_000);
    assert_eq!(group(&r, "adjustment").amount, -19);
    assert_eq!(group(&r, "excluded").payment_ids, [excluded]);
    assert_eq!(group(&r, "own").payment_ids, [own]);
    assert_eq!(
        explain(c, "", "2026-11-14", None).unwrap().from,
        "2026-11-01"
    );
}

#[test]
fn roundings_and_bank_settlement_dates_are_not_extra_spending() {
    let db = budget();
    let c = db.conn();
    let card = account(c, "Карта", "debit", 10_000);
    let savings = account(c, "Сбережения", "savings", 0);
    let broker = account(c, "Инвесткопилка", "investment", 0);
    let purchase = movement(c, &card, "2026-10-01", -991, None);
    let rounding = movement(c, &card, "2026-10-01", 9, Some((&broker, 9)));
    let transfer = movement(c, &card, "2026-10-31", 1_000, Some((&savings, 1_000)));
    batch(c);
    c.execute(
        "INSERT INTO tbank_roundings(source_key,purchase_id,transfer_id,amount,import_id)
         VALUES('key',?1,?2,9,'batch')",
        params![purchase, rounding],
    )
    .unwrap();
    c.execute(
        "INSERT INTO bank_leg_versions(transaction_id,account_id,import_id,bank_date,signed_amount,category)
         VALUES(?1,?2,'batch','2026-10-31',-1000,'Переводы'),
               (?1,?3,'batch','2026-11-01',1000,'Переводы')",
        params![transfer, card, savings],
    )
    .unwrap();
    let october = explain(c, "2026-10-01", "2026-10-31", None).unwrap();
    assert_eq!((october.net, october.closing), (-991, 9_000));
    assert_eq!(group(&october, "rounding").amount, -9);
    assert_eq!(
        group(&october, "internal").payment_ids,
        std::slice::from_ref(&transfer)
    );
    assert_eq!(group(&october, "internal").amount, 0);
    assert_eq!(october.bank_date_ids, std::slice::from_ref(&transfer));
    let nov = november(c, Some(&[savings]));
    assert_eq!(nov.bank_date_ids, [transfer]);
    assert_eq!((nov.opening, nov.net, nov.closing), (1_000, 0, 1_000));
    assert!(nov.groups.is_empty());
}

#[test]
fn selected_home_mode_explains_bank_transfer_filter_and_turnover() {
    let db = budget();
    let c = db.conn();
    let card = account(c, "Карта", "debit", 100_000);
    let savings = account(c, "Копилка", "savings", 5_000);
    let person = movement(c, &card, "2026-11-02", -10_000, None);
    let own = movement(c, &card, "2026-11-03", 15_000, Some((&savings, 15_000)));
    let another = movement(c, &savings, "2026-11-03", 3_000, None);
    batch(c);
    c.execute(
        "INSERT INTO bank_leg_versions(transaction_id,account_id,import_id,bank_date,signed_amount,category,in_analytics)
         VALUES(?1,?2,'batch','2026-11-02',-10000,'Переводы',1),
               (?3,?4,'batch','2026-11-03',3000,'Пополнение',1)",
        params![person, card, another, savings],
    ).unwrap();
    let view = |mode| {
        let r = explain_view(
            c,
            "2026-11-01",
            "2026-11-30",
            Some(std::slice::from_ref(&card)),
            Some(mode),
        )
        .unwrap();
        assert_eq!((r.net, r.change, r.closing), (-10_000, -25_000, 75_000));
        let start = r.comparison.unwrap();
        assert_eq!(start.net + start.to_report, r.net);
        start
    };
    let bank = view(View::Bank);
    let filtered = view(View::BankWithoutTransfers);
    assert_eq!(bank.net - filtered.net, -10_000);
    assert_eq!(filtered.net, 0);
    assert!(filtered
        .reasons
        .iter()
        .any(|r| r.payment_ids.contains(&person) && r.amount == -10_000));
    let turnover = view(View::Turnover);
    assert_eq!(turnover.net, -25_000);
    assert_eq!(turnover.reasons[0].payment_ids, [own]);
    let both = explain_view(c, "2026-11-01", "2026-11-30", None, Some(View::Turnover)).unwrap();
    let start = both.comparison.unwrap();
    assert_eq!(
        (start.income, start.expense, start.to_report),
        (18_000, 25_000, 0)
    );
}

#[test]
fn full_currency_revaluation_and_missing_rates_are_distinct() {
    let db = budget();
    let c = db.conn();
    let usd = accounts::create(c, &input("Валюта", "cash", "USD", 1_000)).unwrap();
    movement(c, &usd, "2026-11-15", -100, None);
    let missing = november(c, None);
    assert_eq!(missing.missing_rates, ["USD"]);
    let a = &missing.accounts[0];
    assert_eq!((a.opening, a.closing, a.net), (1_000, 900, -100));
    assert!(missing.groups.is_empty());
    for (date, rate) in [
        ("2026-10-31", "90"),
        ("2026-11-15", "95"),
        ("2026-11-30", "100"),
    ] {
        currencies::set_rate(c, date, "USD", "RUB", rate).unwrap();
    }
    let complete = november(c, None);
    assert_eq!((complete.opening, complete.closing), (90_000, 90_000));
    assert_eq!(complete.net, -9_500);
    assert_eq!(group(&complete, "fx").amount, 9_500);
    assert!(complete.missing_rates.is_empty());

    let rub = account(c, "Рубли", "debit", 9_200);
    movement(c, &rub, "2026-11-15", 9_200, Some((&usd, 100)));
    let both = november(c, None);
    assert_eq!(group(&both, "internal").amount, 300);
    assert_eq!(both.change, 800);
    assert_eq!(group(&both, "fx").amount, 10_000);
}

#[test]
fn credit_purchase_paid_once_and_principal_separate_from_interest() {
    let mut db = budget();
    let c = db.conn_mut();
    let cash = account(c, "Карта", "debit", 0);
    let mut input = input("Кредитка", "credit", "RUB", 0);
    input.credit_limit = Some(999_999);
    let credit = accounts::create(c, &input).unwrap();
    movement(c, &credit, "2026-11-01", -300, None);
    movement(c, &cash, "2026-11-03", 300, Some((&credit, 300)));
    let loan = debts::create(
        c,
        &debts::DebtInput {
            direction: "borrowed".into(),
            counterparty: "Банк".into(),
            note: None,
            currency_code: "RUB".into(),
            principal: 1_000_000,
            issue_date: "2026-10-15".into(),
            rate_bp: 1200,
            repayment_type: "annuity".into(),
            term_months: Some(12),
            first_payment_date: None,
            maturity_date: None,
            account_id: Some(cash.clone()),
            interest_method: Some("monthly".into()),
            rate_period: None,
            pay_every: None,
            rate_changes: vec![],
            planned_early: vec![],
        },
    )
    .unwrap();
    debts::pay(
        c,
        &loan,
        &debts::PaymentInput {
            date: "2026-11-15".into(),
            account_id: cash.clone(),
            principal: 10_000,
            interest: 1_000,
            schedule_id: None,
            recalc_mode: None,
        },
    )
    .unwrap();
    let liquid = november(c, None);
    assert_eq!(liquid.opening, 1_000_000);
    assert_eq!(liquid.expense, 1_000);
    assert_eq!(group(&liquid, "credit").amount, -300);
    assert_eq!(group(&liquid, "loan").amount, -10_000);
    let all = november(c, Some(&[cash, credit]));
    assert_eq!(all.expense, 1_300);
    assert_eq!(group(&all, "credit").amount, 0);
    assert_eq!((all.change, all.closing), (-11_300, 988_700));
}

#[test]
fn validate_selection_and_dates_before_reporting() {
    let db = budget();
    let c = db.conn();
    let card = account(c, "Карта", "debit", 2_500);
    forecast::set_excluded_accounts(c, std::slice::from_ref(&card)).unwrap();
    assert!(november(c, None).accounts.is_empty());
    assert!(explain(c, "", "", Some(&[])).is_err());
    assert!(explain(c, "", "", Some(&["unknown".into()])).is_err());
    assert!(explain(c, "2026-11-01", "2026-10-01", None).is_err());
    assert!(explain(c, "2026-11-32", "", None).is_err());
    let future = movement(c, &card, "2098-01-01", -12, None);
    let all = explain(c, "", "", Some(&[card])).unwrap();
    assert_eq!(
        (all.from.as_str(), all.to.as_str()),
        ("2026-10-01", "2098-01-01")
    );
    assert_eq!(all.expense_ids, [future]);
    assert_eq!(all.closing, 2_488);
}
