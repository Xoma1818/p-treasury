//! Локальные замеры ядра на временных базах. Для независимых пиков памяти
//! запускать каждый объём отдельным процессом, заменяя 100k на 500k.
//! cargo test --locked --release -p budget-core --test roadmap_volume -- audit_volume_100k --exact --ignored --nocapture

use std::fmt::Write;
use std::path::Path;
use std::time::Instant;

use budget_core::accounts::{self, AccountInput};
use budget_core::csv_import::{self, impact::Simulation, BankReview};
use budget_core::storage::{OpenOptions, Storage};
use budget_core::transactions::{self, Filter, Sums};
use budget_core::{
    bank_analytics, categories, free_money, guidance, habits, reports, time, Connection, Error,
};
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
fn fill(db: &mut Storage, rows: i64) -> (String, String) {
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
    (card, other)
}

fn assert_journal(sums: &Sums, rows: i64, expense_per_ten: i64, extra_per_day: i64) {
    let groups = rows / 10;
    // В дополнительном CSV по одному расходу в день за весь период.
    let extra_rows = if extra_per_day > 0 { DAYS } else { 0 };
    assert_eq!(sums.count, rows + extra_rows);
    assert_eq!(sums.base_currency, "RUB");
    assert!(sums.missing_rates.is_empty());
    assert_eq!(sums.income, groups * 105_000);
    assert_eq!(
        sums.expense,
        groups * expense_per_ten + DAYS * extra_per_day
    );
    assert_eq!(sums.total, sums.income - sums.expense);
    let days = sums.daily.as_ref().expect("ожидались итоги по датам");
    assert_eq!(days.len() as i64, DAYS);
    for day in 0..DAYS {
        let key = date(day);
        let daily = &days[&key];
        let expected = (groups / DAYS) * (100_000 + day % 2 * 10_000 - expense_per_ten);
        assert_eq!(daily.total, expected - extra_per_day, "{key}");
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
        assert_journal(&ordinary, rows, 80_000, 0);
        let bank = timed(rows, "bank_analytics::journal_sums daily", || {
            bank_analytics::journal_sums(c, &filter, false, true).unwrap()
        });
        assert_eq!(bank.source_rows as i64, rows / 10 * 11);
        assert_eq!(bank.counted_rows as i64, rows / 10 * 8);
        assert_eq!(bank.manual_rows, 0);
        assert_journal(&bank.sums, rows, 70_000, 0);
        assert_eq!(
            c.total_changes(),
            changes,
            "отчёты и примерка только читают данные"
        );
    }
}

// Снимок после шага вне таймера. Пик относится ко всему процессу теста,
// включая подготовку данных. WebView и графическая оболочка здесь не запущены.
#[cfg(windows)]
fn memory(label: &str) {
    use std::os::windows::process::CommandExt;
    use std::process::{self, Command};

    let output = Command::new("powershell.exe")
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(format!(
            "$p = Get-Process -Id {} -ErrorAction Stop; \
             $p.WorkingSet64; $p.PeakWorkingSet64; $p.PrivateMemorySize64",
            process::id()
        ))
        .output();
    if let Ok(result) = output {
        let values: Vec<_> = String::from_utf8_lossy(&result.stdout)
            .split_whitespace()
            .filter_map(|s| s.parse::<u64>().ok())
            .collect();
        if let [current, peak, private] = values.as_slice() {
            println!("{label} | WorkingSet {current}, PeakWorkingSet {peak}, PrivateMemory {private} байт");
            return;
        }
    }
    println!("{label} | данные памяти процесса недоступны");
}

#[cfg(not(windows))]
fn memory(_label: &str) {}

const CSV_EXPENSE: i64 = 1_234;

fn check_state(c: &Connection, rows: i64, cards: &(String, String), extra: i64, label: &str) {
    let (sums, card, other) = timed(rows, label, || {
        (
            transactions::journal_sums(c, &Filter::default(), false, true).unwrap(),
            accounts::balance(c, &cards.0, None).unwrap(),
            accounts::balance(c, &cards.1, None).unwrap(),
        )
    });
    assert_journal(&sums, rows, 80_000, extra);
    assert_eq!(card, OPENING + rows / 10 * 5_000 - DAYS * extra);
    assert_eq!(other, rows / 10 * 20_000);
    assert_eq!(card + other, OPENING + sums.total);
    println!("Записей {}, остатки {card} и {other} коп.", sums.count);
}

fn check_impact(db: &Storage, rows: i64, csv: &Path, card: &str) {
    let bytes: i64 = db
        .conn()
        .query_row(
            "SELECT page_count * page_size FROM pragma_page_count, pragma_page_size",
            [],
            |r| r.get(0),
        )
        .unwrap();
    println!("Размер SQLite перед загрузкой {bytes} байт");
    let simulation = timed(
        rows,
        "Снимок для расчёта импорта",
        || Simulation::capture(db),
    );
    if bytes > 256 * 1024 * 1024 {
        assert!(matches!(simulation, Err(Error::Validation(ref message))
            if message.contains("Бюджет слишком большой")));
        println!("Расчёт импорта недоступен при размере базы более 256 МиБ");
        return;
    }
    let simulation = simulation.unwrap();
    let totals = timed(rows, "Расчёт импорта на копии", || {
        simulation
            .estimate(
                csv,
                None,
                None,
                None,
                BankReview {
                    restore_archived_accounts: false,
                    expected_plan: None,
                    decisions: &Default::default(),
                    overrides: &Default::default(),
                },
                None,
            )
            .unwrap()
            .totals
    });
    assert!(totals.missing_rates.is_empty());
    assert_eq!((totals.income, totals.expense), (0, DAYS * CSV_EXPENSE));
    assert_eq!(totals.accounts.len(), 1);
    assert_eq!(totals.accounts[0].id, card);
    assert_eq!(totals.accounts[0].delta, -DAYS * CSV_EXPENSE);
}

fn audit_volume(rows: i64) {
    println!(
        "budget-core {} | {} {} | PID {} | {rows} исходных операций",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::process::id()
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("audit.db");
    let opts = OpenOptions {
        backup_dir: dir.path().join("backups"),
        keep_backups: 1,
    };
    let cards = timed(rows, "Подготовка учебной базы", || {
        let mut db = Storage::open(&path, &opts).unwrap();
        fill(&mut db, rows)
    });
    let mut db = timed(
        rows,
        "Открытие заполненной базы",
        || Storage::open(&path, &opts).unwrap(),
    );
    memory("После открытия");
    let c = db.conn();
    let changes = c.total_changes();
    let filter = Filter {
        limit: Some(100),
        ..Default::default()
    };
    let first = timed(rows, "Журнал, первые 100 строк", || {
        transactions::list(c, &filter).unwrap()
    });
    assert_eq!((first.total, first.items.len()), (rows, 100));
    assert!(first.items.iter().all(|t| t.date == TODAY));
    let search = timed(
        rows,
        "Поиск «КАФЕ» за всё время",
        || {
            transactions::list(
                c,
                &Filter {
                    search: Some("КАФЕ".into()),
                    ..filter
                },
            )
            .unwrap()
        },
    );
    assert_eq!((search.total, search.items.len()), (rows / 10 * 8, 100));
    assert!(search
        .items
        .iter()
        .all(|t| t.payee.as_deref() == Some("Кафе") && t.amount == 10_000));
    memory("После поиска");
    let period = timed(rows, "Отчёт за 1 000 дней", || {
        reports::period_summary(c, &date(0), TODAY).unwrap()
    });
    assert_eq!(period.income, rows / 10 * 105_000);
    assert_eq!(period.expense, rows / 10 * 80_000);
    assert!(period.missing_rates.is_empty());
    check_state(c, rows, &cards, 0, "Дневные итоги и остатки до импорта");

    let daily_expense = rows / DAYS / 10 * 80_000;
    let outlook = timed(
        rows,
        "Прогноз по покупкам за 28 дней",
        || guidance::outlook(c, TODAY).unwrap(),
    );
    assert_eq!(outlook.pace.unwrap().average, daily_expense);
    let digest = timed(
        rows,
        "Недельный обзор с дублями",
        || guidance::digest(c, TODAY).unwrap(),
    );
    assert_eq!(digest.week.expense, daily_expense * 7);
    assert_eq!(digest.week.prev_expense, daily_expense * 7);
    assert!(digest.truncated);
    assert_eq!(digest.unusual.len(), 40);
    for alert in &digest.unusual {
        assert_eq!(alert.check.date, digest.week.to);
        assert_eq!(alert.payment_ids.len(), 2);
        assert!(alert.payment_ids.contains(&alert.check.transaction_id));
        assert!(alert
            .payment_ids
            .contains(alert.check.second_id.as_ref().unwrap()));
    }
    memory("После недельного обзора");

    let csv = dir.path().join("учебный импорт.csv");
    let mut data = String::from("Дата;Тип;Счёт;Сумма;Категория;Получатель\n");
    for day in 0..DAYS {
        writeln!(
            data,
            "{};Расход;Учебная карта;12,34;Обеды;Столовая",
            date(day)
        )
        .unwrap();
    }
    std::fs::write(&csv, &data).unwrap();
    let preview = timed(
        rows,
        "Предпросмотр CSV, 1 000 строк",
        || csv_import::preview(c, &csv, None).unwrap(),
    );
    assert_eq!(
        (preview.valid, preview.errors, preview.duplicates),
        (DAYS as usize, 0, 0)
    );
    check_impact(&db, rows, &csv, &cards.0);
    memory("После расчёта импорта");
    assert_eq!(c.total_changes(), changes, "чтение изменило учебную базу");

    let bad = dir.path().join("ошибка в конце.csv");
    writeln!(data, "{TODAY};Расход;Учебная карта;0;Обеды;Столовая").unwrap();
    std::fs::write(&bad, data).unwrap();
    let error = timed(
        rows,
        "Отказ при нулевой сумме в конце CSV",
        || csv_import::import(db.conn_mut(), &bad, false, None).unwrap_err(),
    );
    assert!(
        matches!(error, Error::Validation(ref message) if message.contains("строк с ошибками: 1"))
    );
    assert_eq!(db.conn().total_changes(), changes, "отказ изменил базу");
    let saved = timed(rows, "Запись CSV, 1 000 строк", || {
        csv_import::import(db.conn_mut(), &csv, false, None).unwrap()
    });
    assert_eq!(saved.added, DAYS as usize);
    check_state(
        db.conn(),
        rows,
        &cards,
        CSV_EXPENSE,
        "Итоги и остатки после импорта",
    );

    let repeat = timed(rows, "Предпросмотр повтора", || {
        csv_import::preview(db.conn(), &csv, None).unwrap()
    });
    assert_eq!(
        (repeat.valid, repeat.errors, repeat.duplicates),
        (0, 0, DAYS as usize)
    );
    let saved = timed(rows, "Повторная загрузка CSV", || {
        csv_import::import(db.conn_mut(), &csv, false, None).unwrap()
    });
    assert_eq!(saved.added, 0);
    check_state(
        db.conn(),
        rows,
        &cards,
        CSV_EXPENSE,
        "Итоги и остатки после повтора",
    );
    memory("После повтора");
    drop(db);
    let reopened = timed(rows, "Повторное открытие базы", || {
        Storage::open(&path, &opts).unwrap()
    });
    check_state(
        reopened.conn(),
        rows,
        &cards,
        CSV_EXPENSE,
        "Итоги и остатки после открытия",
    );
    memory("После повторного открытия");
}

#[test]
#[ignore = "локальный аудит на 100 000 операций"]
fn audit_volume_100k() {
    audit_volume(100_000);
}

#[test]
#[ignore = "локальный аудит на 500 000 операций"]
fn audit_volume_500k() {
    audit_volume(500_000);
}

#[test]
#[ignore = "локальная приёмка 0.64.0 на миллионе операций"]
fn audit_volume_1m() {
    audit_volume(1_000_000);
}
