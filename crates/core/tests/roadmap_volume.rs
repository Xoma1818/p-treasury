//! Локальный прогон на двух временных базах с разными объёмами журнала.
//! cargo test --release -p budget-core --test roadmap_volume -- --ignored --nocapture

use std::time::Instant;

use budget_core::accounts::{self, AccountInput};
use budget_core::storage::{OpenOptions, Storage};
use budget_core::transactions::{self, Filter, Sums};
use budget_core::{bank_analytics, categories, free_money, habits, time, Connection};
use chrono::Duration;
use rusqlite::params;

const TODAY: &str = "2026-11-20";
const DAYS: i64 = 1_000;
const OPENING: i64 = 1_000_000;
const PRICE: i64 = 250_000;

fn date(day: i64) -> String {
    (time::parse_date(TODAY).unwrap() - Duration::days(DAYS - 1 - day)).to_string()
}

fn timed<T>(rows: i64, label: &str, run: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = run();
    let elapsed = start.elapsed().as_secs_f64() * 1_000.0;
    println!("{rows:>6} операций | {label:<40} {elapsed:>9.2} мс");
    result
}

fn account(c: &Connection, name: &str, opening: i64) -> String {
    accounts::create(
        c,
        &AccountInput {
            name: name.into(),
            kind: "debit".into(),
            currency_code: "RUB".into(),
            opening_balance: opening,
            opening_date: date(0),
            credit_limit: None,
            include_in_total: true,
            invest_kind: None,
        },
    )
    .unwrap()
}

fn category(c: &Connection, name: &str) -> String {
    c.query_row("SELECT id FROM categories WHERE name = ?1", [name], |r| {
        r.get(0)
    })
    .unwrap()
}

/// Каждый десяток строк содержит доход 1 000 или 1 100 ₽ через день,
/// восемь покупок по 100 ₽ и перевод 200 ₽ между двумя своими картами.
/// В выписке обе стороны перевода и отметка «Нет» у восьмой покупки.
fn fill(db: &mut Storage, rows: i64) {
    let c = db.conn();
    categories::seed_defaults(c).unwrap();
    let card = account(c, "Учебная карта", OPENING);
    let other = account(c, "Вторая карта", 0);
    let food = category(c, "Обеды");
    let income = category(c, "Прочие доходы");
    let tx = db.conn_mut().transaction().unwrap();
    tx.execute(
        "INSERT INTO import_batches (id, created_at, origin, file_name)
         VALUES ('synthetic', '2026-11-20', 'manual', 'учебная.csv')",
        [],
    )
    .unwrap();
    {
        let mut insert = tx
            .prepare(
                "INSERT INTO transactions
                 (id, type, date, account_id, amount, category_id, to_account_id, to_amount,
                  payee, created_at, updated_at, import_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?3, ?3, 'synthetic')",
            )
            .unwrap();
        let per_day = rows / DAYS;
        for day in 0..DAYS {
            let date = date(day);
            for n in 0..per_day {
                let id = day * per_day + n;
                let (kind, amount, cat, dest, payee) = match n % 10 {
                    0 => (
                        "income",
                        100_000 + day % 2 * 10_000,
                        Some(&income),
                        None,
                        "Доход",
                    ),
                    9 => ("transfer", 20_000, None, Some(&other), "Мои карты"),
                    _ => ("expense", 10_000, Some(&food), None, "Кафе"),
                };
                insert
                    .execute(params![
                        id.to_string(),
                        kind,
                        date,
                        card,
                        amount,
                        cat,
                        dest,
                        dest.map(|_| amount),
                        payee,
                    ])
                    .unwrap();
            }
        }
    }
    tx.execute_batch(
        "INSERT INTO bank_leg_versions
            (transaction_id, account_id, import_id, bank_date, signed_amount, category, in_analytics)
         SELECT id, account_id, import_id, date,
                CASE WHEN type = 'income' THEN amount ELSE -amount END,
                CASE type WHEN 'transfer' THEN 'Переводы' WHEN 'income' THEN 'Доход' ELSE 'Кафе' END,
                CAST(id AS INTEGER) % 10 <> 8
           FROM transactions
         UNION ALL
         SELECT id, to_account_id, import_id, date, to_amount, 'Переводы', 1
           FROM transactions WHERE type = 'transfer';",
    )
    .unwrap();
    tx.commit().unwrap();
}

fn assert_journal(sums: &Sums, rows: i64, expense_per_ten: i64) {
    let groups = rows / 10;
    assert_eq!(sums.count, rows);
    assert_eq!(sums.base_currency, "RUB");
    assert!(sums.missing_rates.is_empty());
    assert_eq!(sums.income, groups * 105_000);
    assert_eq!(sums.expense, groups * expense_per_ten);
    assert_eq!(sums.total, groups * (105_000 - expense_per_ten));
    let days = sums.daily.as_ref().expect("ожидались итоги по датам");
    assert_eq!(days.len() as i64, DAYS);
    for day in 0..DAYS {
        let key = date(day);
        let daily = &days[&key];
        let expected = (groups / DAYS) * (100_000 + day % 2 * 10_000 - expense_per_ten);
        assert_eq!(daily.total, expected, "{key}");
        assert!(!daily.missing_rate);
    }
    assert_eq!(days.values().map(|d| d.total).sum::<i64>(), sums.total);
    println!(
        "Доходы {}, расходы {}, сальдо {} коп., дней {}",
        sums.income,
        sums.expense,
        sums.total,
        days.len()
    );
}

#[test]
#[ignore = "локальные замеры на 50 000 и 100 000 операций"]
fn roadmap_reports_on_large_journals() {
    for rows in [50_000_i64, 100_000] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("roadmap.db");
        let opts = OpenOptions {
            backup_dir: dir.path().join("backups"),
            keep_backups: 1,
        };
        timed(rows, "Подготовка учебной базы", || {
            let mut db = Storage::open(&path, &opts).unwrap();
            fill(&mut db, rows);
        });
        let db = Storage::open(&path, &opts).unwrap();
        let c = db.conn();
        let changes = c.total_changes();
        let from = date(DAYS / 2);
        let report = timed(rows, "report_habits", || {
            habits::report(c, "custom", &from, TODAY, TODAY, 2, Some(10_000)).unwrap()
        });
        let purchases = rows / 10 * 8 / 2;
        assert_eq!(report.prev_from, date(0));
        assert_eq!(report.prev_to, date(DAYS / 2 - 1));
        assert!(report.has_history && report.missing_rates.is_empty());
        assert_eq!(report.categories.len(), 1);
        let food = &report.categories[0];
        assert_eq!(food.diff, 0);
        for part in [&food.previous, &food.current] {
            assert_eq!(part.count, purchases);
            assert_eq!(part.average, Some(10_000));
            assert_eq!(part.total, purchases * 10_000);
        }
        assert_eq!(food.saving, Some(20_000));
        assert_eq!(food.annual_saving, None);
        assert_eq!(report.small.count, purchases);
        assert_eq!(report.small.days as i64, DAYS / 2);
        assert_eq!(report.small.amount, purchases * 10_000);
        println!(
            "Чеков в каждом периоде {purchases}, по {} коп.",
            food.current.total
        );
        drop(report);

        let preview = timed(rows, "preview_purchase", || {
            free_money::preview_purchase(c, TODAY, Some(PRICE), Some("RUB")).unwrap()
        });
        let free = OPENING + rows / 10 * 25_000;
        assert_eq!(preview.before.liquid, free);
        assert_eq!(preview.before.free, free);
        assert_eq!(preview.before.until, "2026-12-01");
        assert_eq!(preview.before.days, 11);
        assert_eq!(preview.after_free, free - PRICE);
        assert_eq!(preview.after_per_day, (free - PRICE) / 11);
        assert_eq!(preview.shortfall, 0);
        println!(
            "Свободно {} коп., после покупки {} коп.",
            preview.before.free, preview.after_free
        );

        // Лимит страницы не должен ограничивать итоги по дням.
        let filter = Filter {
            limit: Some(100),
            ..Default::default()
        };
        let ordinary = timed(rows, "transactions::journal_sums daily", || {
            transactions::journal_sums(c, &filter, false, true).unwrap()
        });
        assert_journal(&ordinary, rows, 80_000);
        let bank = timed(rows, "bank_analytics::journal_sums daily", || {
            bank_analytics::journal_sums(c, &filter, false, true).unwrap()
        });
        assert_eq!(bank.source_rows as i64, rows / 10 * 11);
        assert_eq!(bank.counted_rows as i64, rows / 10 * 8);
        assert_eq!(bank.manual_rows, 0);
        assert_journal(&bank.sums, rows, 70_000);
        assert_eq!(
            c.total_changes(),
            changes,
            "отчёты и примерка только читают данные"
        );
    }
}
