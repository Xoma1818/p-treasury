//! cargo test -p budget-core --test money_volume -- --ignored --nocapture

use std::time::Instant;

use budget_core::accounts::{self, AccountInput};
use budget_core::balance_change::{explain, explain_view, View};
use budget_core::free_money::{account_forecast, TransferTrial};
use budget_core::habits::goal;
use budget_core::storage::Storage;
use budget_core::{categories, currencies, time, Connection};
use chrono::Duration;
use rusqlite::params;

fn timed<T>(label: &str, run: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = run();
    println!("{label} {:.1} ms", start.elapsed().as_secs_f64() * 1_000.0);
    result
}

fn card(c: &Connection, name: &str, initial: i64) -> String {
    accounts::create(
        c,
        &AccountInput {
            name: name.into(),
            kind: "debit".into(),
            currency_code: "USD".into(),
            opening_balance: initial,
            opening_date: "2025-12-31".into(),
            credit_limit: None,
            include_in_total: true,
            invest_kind: None,
        },
    )
    .unwrap()
}

// 100 дней по 500 покупок на доллар. Курс чередуется, каждая пятая покупка
// исключена только в аналитике банка. Все 50 000 покупок списаны с карты.
fn seed(db: &mut Storage) -> (String, String, String) {
    let tx = db.conn_mut().transaction().unwrap();
    categories::seed_defaults(&tx).unwrap();
    let a = card(&tx, "Карта", 6_000_000);
    let b = card(&tx, "Запас", 0);
    let cat: String = tx
        .query_row(
            "SELECT id FROM categories WHERE name='Общепит'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    currencies::set_rate(&tx, "2025-12-31", "USD", "RUB", "90").unwrap();
    tx.execute(
        "INSERT INTO import_batches(id, created_at, origin, file_name)
         VALUES ('test', '2026-04-10', 'manual', 'учебная.csv')",
        [],
    )
    .unwrap();
    let first = time::parse_date("2026-01-01").unwrap();
    for day in 0..100 {
        let date = (first + Duration::days(day)).to_string();
        let rate = if day % 2 == 0 { "90" } else { "100" };
        currencies::set_rate(&tx, &date, "USD", "RUB", rate).unwrap();
        tx.execute(
            "WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<500)
             INSERT INTO transactions(id,type,date,account_id,amount,category_id,created_at,updated_at,import_id)
             SELECT ?1+i,'expense',?2,?3,100,?4,?2,?2,'test' FROM seq",
            params![day * 500, date, a, cat],
        )
        .unwrap();
    }
    tx.execute(
        "INSERT INTO bank_leg_versions
            (transaction_id,account_id,import_id,bank_date,signed_amount,category,in_analytics)
         SELECT id,account_id,import_id,date,-amount,'Кафе',CAST(id AS INTEGER)%5<>0
         FROM transactions",
        [],
    )
    .unwrap();
    tx.commit().unwrap();
    (a, b, cat)
}

fn snapshot(c: &Connection, a: &str, b: &str) -> (i64, i64, i64) {
    (
        c.query_row("SELECT count(*) FROM transactions", [], |r| r.get(0))
            .unwrap(),
        accounts::balance(c, a, None).unwrap(),
        accounts::balance(c, b, None).unwrap(),
    )
}

#[test]
#[ignore = "локальная проверка на 50 000 валютных покупок"]
fn large_foreign_currency_journal() {
    let mut db = Storage::open_in_memory().unwrap();
    let (a, b, cat) = timed("seed", || seed(&mut db));
    let before = snapshot(db.conn(), &a, &b);
    assert_eq!(before, (50_000, 1_000_000, 0));
    let start = "2026-03-14";
    timed("goal/start", || {
        goal::start(db.conn_mut(), &cat, start, 13_999, start).unwrap()
    });
    let c = db.conn();
    let changes = c.total_changes();
    let from = "2026-01-01";
    let to = "2026-04-10";
    let r = timed("explain", || explain(c, from, to, None).unwrap());
    assert!(r.missing_rates.is_empty());
    assert_eq!((r.opening, r.closing), (540_000_000, 100_000_000));
    assert_eq!((r.net, r.change), (-475_000_000, -440_000_000));
    assert_eq!(r.expense_ids.len(), 50_000);
    assert_eq!(r.groups.len(), 1);
    assert_eq!((r.groups[0].key, r.groups[0].amount), ("fx", 35_000_000));
    let bank = timed("explain_view/bank", || {
        explain_view(c, from, to, None, Some(View::Bank)).unwrap()
    });
    assert_eq!((bank.net, bank.change), (r.net, r.change));
    let other = bank.comparison.unwrap();
    assert!(other.missing_rates.is_empty());
    assert_eq!((other.expense, other.to_report), (380_000_000, -95_000_000));
    assert_eq!(other.reasons.len(), 1);
    assert_eq!(other.reasons[0].payment_ids.len(), 10_000);

    let input = TransferTrial {
        from_account_id: a.clone(),
        to_account_id: b.clone(),
        currency_code: "USD".into(),
        amount: 100_000,
    };
    let p = timed("account_forecast/trial", || {
        account_forecast(c, to, Some(&input)).unwrap()
    });
    assert_eq!(p.accounts.len(), 2);
    assert!(p.missing_rates.is_empty());
    let trial = p.trial.unwrap();
    assert_eq!((trial.from.closing, trial.to.closing), (900_000, 100_000));

    let result = timed("goal/view", || {
        goal::view(c, None, "2026-04-11").unwrap().unwrap()
    });
    assert_eq!((result.days, result.met), (28, Some(false)));
    assert_eq!(result.expected_saving, Some(9_500));
    assert_eq!(result.expense_change, Some(0));
    for part in [result.previous, result.current] {
        assert_eq!((part.count, part.total), (14_000, 133_000_000));
        assert_eq!(part.average, Some(9_500));
    }
    assert_eq!(before, snapshot(c, &a, &b));
    assert_eq!(c.total_changes(), changes);
}
