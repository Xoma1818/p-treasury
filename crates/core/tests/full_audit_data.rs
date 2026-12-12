//! Проверка путей восстановления и повторного чтения на независимых учебных данных.
use budget_core::{
    accounts, auto_import, bank_inclusion, categories, csv_import,
    storage::{OpenOptions, Storage, MIGRATIONS},
    transactions, vault,
};
use std::{fs, path::Path};

fn options(root: &Path) -> OpenOptions {
    OpenOptions {
        backup_dir: root.join("copies"),
        keep_backups: 10,
    }
}

fn card(db: &Storage, name: &str, amount: i64) -> String {
    accounts::create(
        db.conn(),
        &accounts::AccountInput {
            name: name.into(),
            kind: "debit".into(),
            currency_code: "RUB".into(),
            opening_balance: amount,
            opening_date: "2026-01-01".into(),
            credit_limit: None,
            include_in_total: true,
            invest_kind: None,
        },
    )
    .unwrap()
}

#[test]
fn excel_books_from_each_vault_schema_keep_the_opening_balance() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = options(dir.path());
    let path = dir.path().join("all.xlsx");
    // В схеме 8 впервые появилось зеркало «Все данные».
    let mut old =
        Storage::open_with(&dir.path().join("source.db"), &cfg, &MIGRATIONS[..8]).unwrap();
    old.conn().execute_batch(
        "INSERT INTO accounts(id,name,type,currency_code,opening_balance,opening_date,created_at,updated_at)
         VALUES ('card','Карта','debit','RUB',12500,'2026-01-01','start','start')",
    ).unwrap();
    let mut dst = Storage::open_in_memory().unwrap();
    for version in 8..=MIGRATIONS.len() {
        budget_core::storage::migrate(old.conn_mut(), &MIGRATIONS[..version]).unwrap();
        vault::write_all_data(old.conn(), &path).unwrap();
        vault::restore_excel(&mut dst, &path, &cfg)
            .unwrap_or_else(|error| panic!("схема {version}: {error}"));
        assert_eq!(
            dst.schema_version().unwrap(),
            budget_core::storage::LATEST_VERSION
        );
        assert_eq!(accounts::balance(dst.conn(), "card", None).unwrap(), 12500);
    }
}

#[test]
fn same_old_budget_migrates_consistently_from_xlsx_and_sqlite() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = options(dir.path());
    let old = dir.path().join("old.db");
    let book = dir.path().join("old.xlsx");
    let src = Storage::open_with(&old, &cfg, &MIGRATIONS[..40]).unwrap();
    categories::seed_defaults(src.conn()).unwrap();
    let id = card(&src, "Карта", 0);
    let refunds = card(&src, "Возвраты", 0);
    src.conn().execute_batch(
        "INSERT INTO import_batches(id,created_at,origin,file_name,bank)
          VALUES ('test','2026-12-01','manual','example.csv','Т-Банк');
         INSERT INTO transactions(id,type,account_id,amount,date,payee,category_id,created_at,updated_at,import_id)
          VALUES('in','income',(SELECT id FROM accounts WHERE name='Карта'),7500,'2026-12-01',
            'Себе из другого банка',(SELECT id FROM categories WHERE kind='income' LIMIT 1),'start','start','test');
         INSERT INTO import_keys(transaction_id,account_id,kind,bank_date,bank_amount,bank_payee)
          SELECT id,account_id,type,date,amount,payee FROM transactions WHERE id='in';
         INSERT INTO bank_leg_versions(transaction_id,account_id,import_id,bank_date,signed_amount,category,in_analytics)
          SELECT id,account_id,'test',date,amount,'Переводы',1 FROM transactions WHERE id='in';
         INSERT INTO import_batches(id,created_at,origin,file_name,bank)
          VALUES ('later','2026-12-02','manual','prior.csv','Т-Банк');
         INSERT INTO transactions(id,type,account_id,amount,date,payee,category_id,created_at,updated_at,import_id)
          VALUES ('credit','income',(SELECT id FROM accounts WHERE name='Возвраты'),1500,'2026-12-01',
            'Кофейня',(SELECT id FROM categories WHERE kind='income' LIMIT 1),'start','start','test'),
          ('purchase','expense',(SELECT id FROM accounts WHERE name='Возвраты'),9000,'2026-11-29',
            'Кофейня',(SELECT id FROM categories WHERE kind='expense' LIMIT 1),'start','start','later');
         INSERT INTO import_keys(transaction_id,account_id,kind,bank_date,bank_amount,bank_payee)
          SELECT id,account_id,type,date,amount,payee FROM transactions WHERE id IN ('credit','purchase');
         INSERT INTO bank_leg_versions(transaction_id,account_id,import_id,bank_date,signed_amount,category,in_analytics)
          SELECT id,account_id,import_id,date,CASE type WHEN 'expense' THEN -amount ELSE amount END,'Кафе',1
          FROM transactions WHERE id IN ('credit','purchase');"
    ).unwrap();
    vault::write_all_data(src.conn(), &book).unwrap();
    assert_eq!(vault::inspect_excel(&book).unwrap().schema_version, 40);
    drop(src);
    let from_sql = Storage::rehearse_restore(&old).unwrap();
    let mut from_xlsx = Storage::open(&dir.path().join("new.db"), &cfg).unwrap();
    vault::restore_excel(&mut from_xlsx, &book, &cfg).unwrap();
    let values = |db: &Storage| {
        (
            accounts::balance(db.conn(), &id, None).unwrap(),
            accounts::balance(db.conn(), &refunds, None).unwrap(),
            transactions::sum_filter(db.conn(), &Default::default())
                .unwrap()
                .income,
            expense(db),
            db.conn()
                .query_row(
                    "SELECT refund_of FROM transactions WHERE id='credit'",
                    [],
                    |r| r.get::<_, String>(0),
                )
                .unwrap(),
        )
    };
    assert_eq!(values(&from_sql), (7500, -7500, 0, 7500, "purchase".into()));
    assert_eq!(values(&from_xlsx), values(&from_sql));
}

#[test]
fn restore_rejects_an_incomplete_current_workbook_before_replacing_data() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = options(dir.path());
    let mut db = Storage::open(&dir.path().join("working.db"), &cfg).unwrap();
    let id = card(&db, "Моя карта", 12500);
    let path = dir.path().join("incomplete.xlsx");
    let mut wb = rust_xlsxwriter::Workbook::new();
    wb.add_worksheet()
        .set_name("О файле")
        .unwrap()
        .write_string(0, 0, "Версия данных")
        .unwrap()
        .write_string(0, 1, db.schema_version().unwrap().to_string())
        .unwrap();
    wb.add_worksheet()
        .set_name("transactions")
        .unwrap()
        .write_string(0, 0, "id")
        .unwrap();
    wb.save(&path).unwrap();
    assert!(vault::inspect_excel(&path).is_err());
    let restore = vault::restore_excel(&mut db, &path, &cfg);
    let found: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM accounts WHERE id=?1", [&id], |r| {
            r.get(0)
        })
        .unwrap();
    let saved = restore.as_ref().is_ok_and(|p| p.is_file());
    assert_eq!((restore.is_err(), found, saved), (true, 1, false));
    assert_eq!(accounts::balance(db.conn(), &id, None).unwrap(), 12500);
    assert!(!cfg.backup_dir.exists());
}

const HEADER:&str="Имя счёта;Дата операции;Сумма в валюте счёта;Валюта счёта;Категория;Описание;Статус;Учёт в аналитике";
const BASE: &str = "Карта;03.11.2026 10:30:00;-42,50;RUB;Кафе;Кофейня;Ок;Да";

#[test]
fn legacy_folder_marker_does_not_replay_an_undone_import_on_upgrade() {
    use budget_core::import_log;
    let dir = tempfile::tempdir().unwrap();
    let cfg = options(dir.path());
    let path = dir.path().join("budget.db");
    let file = dir.path().join("statement.csv");
    let write = |row: &str| {
        fs::write(&file, format!("{HEADER}\n{row}\n")).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1700000000))
            .unwrap();
    };
    write(BASE);
    let mut db = Storage::open(&path, &cfg).unwrap();
    categories::seed_defaults(db.conn()).unwrap();
    let account = card(&db, "Карта", 12500);
    assert_eq!(
        auto_import::scan(db.conn_mut(), dir.path()).unwrap().added,
        1
    );
    assert_eq!(expense(&db), 4250);
    let id = import_log::history(db.conn(), 1).unwrap()[0].id.clone();
    assert_eq!(import_log::undo(db.conn(), &id).unwrap(), 1);
    let before = import_log::history(db.conn(), 10).unwrap();
    assert!(before[0].undone_at.is_some());
    assert_eq!(expense(&db), 0);
    // В 0.55.0 отметка оставалась после отмены. Формат ключа — секунды.
    db.conn()
        .execute("UPDATE import_files SET modified='1700000000'", [])
        .unwrap();
    drop(db);
    let mut db = Storage::open(&path, &cfg).unwrap();
    db.conn()
        .execute_batch(
            "CREATE TEMP TRIGGER reject_update BEFORE UPDATE ON import_files
        BEGIN SELECT RAISE(ABORT,'test'); END;",
        )
        .unwrap();
    assert!(auto_import::scan(db.conn_mut(), dir.path()).is_err());
    assert_eq!(import_log::history(db.conn(), 10).unwrap(), before);
    assert_eq!(expense(&db), 0);
    assert_eq!(
        db.conn()
            .query_row("SELECT modified FROM import_files", [], |r| r
                .get::<_, String>(0))
            .unwrap(),
        "1700000000"
    );
    db.conn()
        .execute_batch("DROP TRIGGER reject_update")
        .unwrap();
    for pass in 0..2 {
        let scan = auto_import::scan(db.conn_mut(), dir.path()).unwrap();
        assert_eq!((scan.added, expense(&db)), (0, 0));
        if pass == 0 {
            assert_eq!(scan.files.len(), 1);
            assert!(scan.files[0]
                .error
                .as_deref()
                .unwrap()
                .contains("Проверьте файл вручную"));
        } else {
            assert!(scan.files.is_empty());
        }
        assert_eq!(accounts::balance(db.conn(), &account, None).unwrap(), 12500);
        assert_eq!(import_log::history(db.conn(), 10).unwrap(), before);
    }
    let marker: (i64, bool, i64) = db
        .conn()
        .query_row(
            "SELECT count(*), modified LIKE 'sha256:%', added FROM import_files",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(marker, (1, true, 1));
    write(&BASE.replace("03.11.", "04.11."));
    assert_eq!(
        auto_import::scan(db.conn_mut(), dir.path()).unwrap().added,
        1
    );
    assert_eq!(expense(&db), 4250);
    assert_eq!(accounts::balance(db.conn(), &account, None).unwrap(), 8250);
}

#[test]
fn legacy_folder_marker_warns_once_only_if_preview_is_not_an_exact_repeat() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("statement.csv");
    let mut db = Storage::open_in_memory().unwrap();
    categories::seed_defaults(db.conn()).unwrap();
    let account = card(&db, "Карта", 12500);
    let write = |row: &str| {
        fs::write(&file, format!("{HEADER}\n{row}\n")).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1700000000))
            .unwrap();
    };
    write(BASE);
    assert_eq!(
        auto_import::scan(db.conn_mut(), dir.path()).unwrap().added,
        1
    );
    let history = budget_core::import_log::history(db.conn(), 10).unwrap();
    for (row, warn) in [
        (BASE.to_owned(), false),
        (BASE.replace("03.11.", "04.11."), true),
    ] {
        db.conn()
            .execute("UPDATE import_files SET modified='1700000000'", [])
            .unwrap();
        write(&row);
        let scan = auto_import::scan(db.conn_mut(), dir.path()).unwrap();
        assert_eq!(scan.added, 0);
        assert_eq!(scan.files.len(), usize::from(warn));
        if warn {
            assert!(scan.files[0]
                .error
                .as_deref()
                .unwrap()
                .contains("Проверьте файл вручную"));
            let manual = csv_import::preview(db.conn(), &file, None).unwrap();
            assert_eq!((manual.valid, manual.duplicates), (1, 0));
        }
        assert!(auto_import::scan(db.conn_mut(), dir.path())
            .unwrap()
            .files
            .is_empty());
        assert_eq!(
            budget_core::import_log::history(db.conn(), 10).unwrap(),
            history
        );
        assert_eq!(accounts::balance(db.conn(), &account, None).unwrap(), 8250);
    }
}

#[test]
fn legacy_folder_marker_requires_same_path_size_and_second() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("statement.csv");
    fs::write(&file, format!("{HEADER}\n{BASE}\n")).unwrap();
    let meta = fs::metadata(&file).unwrap();
    let seconds = meta
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let mut db = Storage::open_in_memory().unwrap();
    categories::seed_defaults(db.conn()).unwrap();
    db.conn()
        .execute(
            "INSERT INTO import_files(path,size,modified,imported_at,rounding_checked) VALUES
         (?1 || '.other',?2,?3,'start',1), (?1,?2+1,?3,'start',1), (?1,?2,?3-1,'start',1)",
            rusqlite::params![file.to_string_lossy(), meta.len() as i64, seconds as i64],
        )
        .unwrap();
    assert_eq!(
        auto_import::scan(db.conn_mut(), dir.path()).unwrap().added,
        1
    );
    assert_eq!(expense(&db), 4250);
    assert_eq!(
        db.conn()
            .query_row(
                "SELECT count(*) FROM import_files WHERE modified NOT LIKE 'sha256:%'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        3
    );
}

#[test]
fn rescan_reads_a_changed_file_with_the_same_length_and_mtime() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("statement.csv");
    let mut db = Storage::open_in_memory().unwrap();
    categories::seed_defaults(db.conn()).unwrap();
    let write = |row: &str| {
        fs::write(&file, format!("{HEADER}\n{row}\n")).unwrap();
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1700000000);
        fs::OpenOptions::new()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(t)
            .unwrap();
    };
    write(BASE);
    assert_eq!(
        auto_import::scan(db.conn_mut(), dir.path()).unwrap().added,
        1
    );
    write(&BASE.replace("03.11.", "04.11."));
    let manual = csv_import::preview(db.conn(), &file, None).unwrap();
    assert_eq!((manual.valid, manual.duplicates), (1, 0));
    assert_eq!(
        auto_import::scan(db.conn_mut(), dir.path()).unwrap().added,
        1
    );
    assert_eq!(expense(&db), 8_500);
    fs::OpenOptions::new()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1700000100))
        .unwrap();
    assert!(auto_import::scan(db.conn_mut(), dir.path())
        .unwrap()
        .files
        .is_empty());
}

#[test]
fn rejected_file_marker_rolls_back_categories_accounts_and_operations() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("statement.csv");
    let mut db = Storage::open_in_memory().unwrap();
    categories::seed_defaults(db.conn()).unwrap();
    card(&db, "Моя карта", 12500);
    let counts = |db: &Storage| {
        [
            "categories",
            "accounts",
            "transactions",
            "import_batches",
            "import_files",
        ]
        .map(|table| {
            db.conn()
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| {
                    r.get::<_, i64>(0)
                })
                .unwrap()
        })
    };
    let before = counts(&db);
    db.conn()
        .execute_batch(
            "CREATE TRIGGER reject_marker BEFORE INSERT ON import_files
        BEGIN SELECT RAISE(ABORT,'test'); END;",
        )
        .unwrap();
    for data in [
        format!("{HEADER}\n{BASE}\n"),
        "Дата;Тип;Счёт;Сумма;Категория;Получатель\n03.11.2026;Расход;Моя карта;42,50;Новая категория;Магазин\n".into(),
    ] {
        fs::write(&file, data).unwrap();
        assert!(auto_import::scan(db.conn_mut(), dir.path()).is_err());
        assert_eq!(counts(&db),before);
        assert_eq!(expense(&db),0);
    }
    db.conn()
        .execute_batch("DROP TRIGGER reject_marker")
        .unwrap();
    assert_eq!(
        auto_import::scan(db.conn_mut(), dir.path()).unwrap().added,
        1
    );
    assert_eq!(expense(&db), 4250);
}

fn import_card(file: &Path, row: &str) -> Storage {
    let mut db = Storage::open_in_memory().unwrap();
    categories::seed_defaults(db.conn()).unwrap();
    fs::write(file, format!("{HEADER}\n{row}\n")).unwrap();
    let saved = csv_import::import(db.conn_mut(), file, false, None).unwrap();
    assert_eq!(saved.added, 1);
    db
}

fn exclude_card_purchase(db: &mut Storage) {
    let id: String = db
        .conn()
        .query_row("SELECT id FROM transactions", [], |r| r.get(0))
        .unwrap();
    bank_inclusion::set(db.conn_mut(), &id, None, Some(false)).unwrap();
}

fn expense(db: &Storage) -> i64 {
    transactions::sum_filter(db.conn(), &Default::default())
        .unwrap()
        .expense
}

#[test]
fn reviewed_sqlite_and_excel_are_bound_to_the_file_contents() {
    use budget_core::{backups, storage};
    for extension in ["ptreasury", "xlsx"] {
        let dir = tempfile::tempdir().unwrap();
        let cfg = options(dir.path());
        let path = dir.path().join(format!("budget.{extension}"));
        let csv = dir.path().join("bank.csv");
        let mut dst = import_card(&csv, &BASE.replace("-42,50", "-81,00"));
        let write = |row: &str| {
            let source = import_card(&csv, row);
            if extension == "xlsx" {
                vault::write_all_data(source.conn(), &path).unwrap();
            } else {
                storage::backup_to(source.conn(), &path).unwrap();
            }
        };
        write(BASE);
        let preview = vault::review_file(&path).unwrap();
        assert_eq!(
            preview.file_digest,
            vault::review_file(&path).unwrap().file_digest
        );
        let mut wire = serde_json::to_value(&preview).unwrap();
        assert_eq!(wire["fileDigest"], preview.file_digest);
        let reviewed: backups::Reviewed<vault::Found> =
            serde_json::from_value(wire.clone()).unwrap();
        wire.as_object_mut().unwrap().remove("fileDigest");
        assert!(serde_json::from_value::<backups::Reviewed<vault::Found>>(wire).is_err());
        if extension == "ptreasury" {
            assert_eq!(
                backups::review(&path).unwrap().file_digest,
                preview.file_digest
            );
        }

        write(&BASE.replace("-42,50", "-51,00"));
        let current = vault::review_file(&path).unwrap();
        assert_eq!(current.info.accounts, preview.info.accounts);
        assert_eq!(current.info.transactions, preview.info.transactions);
        assert_eq!(current.info.last_date, preview.info.last_date);
        assert_ne!(current.file_digest, preview.file_digest);
        let error = vault::restore_reviewed(&mut dst, &reviewed, &cfg).unwrap_err();
        assert!(error.to_string().contains("изменился после просмотра"));
        if extension == "ptreasury" {
            assert!(
                backups::restore_reviewed(&mut dst, &path, &preview.file_digest, &cfg).is_err()
            );
        }
        assert_eq!(expense(&dst), 8100);
        assert!(!cfg.backup_dir.exists());
        let safety = vault::restore_reviewed(&mut dst, &current, &cfg).unwrap();
        assert_eq!(expense(&dst), 5100);
        assert_eq!(expense(&Storage::rehearse_restore(&safety).unwrap()), 8100);
    }
}

#[test]
fn reviewed_backup_includes_committed_changes_in_wal() {
    use budget_core::backups;
    let dir = tempfile::tempdir().unwrap();
    let cfg = options(dir.path());
    let path = dir.path().join("working.db");
    let source = Storage::open(&path, &cfg).unwrap();
    let id = card(&source, "Карта", 12500);
    source
        .conn()
        .execute_batch("PRAGMA wal_autocheckpoint=0; PRAGMA wal_checkpoint(TRUNCATE)")
        .unwrap();
    let disk = fs::read(&path).unwrap();
    let old = backups::review(&path).unwrap();
    source
        .conn()
        .execute("UPDATE accounts SET opening_balance=8250", [])
        .unwrap();
    assert_eq!(fs::read(&path).unwrap(), disk);
    let mut dst = Storage::open_in_memory().unwrap();
    let live = card(&dst, "Рабочий", 17500);
    assert!(backups::restore_reviewed(&mut dst, &path, &old.file_digest, &cfg).is_err());
    assert_eq!(accounts::balance(dst.conn(), &live, None).unwrap(), 17500);
    assert!(!cfg.backup_dir.exists());
    let fresh = backups::review(&path).unwrap();
    assert_ne!(fresh.file_digest, old.file_digest);
    assert_eq!(
        backups::review(&path).unwrap().file_digest,
        fresh.file_digest
    );
    backups::restore_reviewed(&mut dst, &path, &fresh.file_digest, &cfg).unwrap();
    assert_eq!(accounts::balance(dst.conn(), &id, None).unwrap(), 8250);
}

#[test]
fn current_excel_roundtrip_keeps_manual_exclusion_and_second_review() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("bank.csv");
    let book = dir.path().join("book.xlsx");
    let mut src = import_card(&file, BASE);
    exclude_card_purchase(&mut src);
    vault::write_all_data(src.conn(), &book).unwrap();
    let mut dst = Storage::open_in_memory().unwrap();
    vault::restore_excel(&mut dst, &book, &options(dir.path())).unwrap();
    assert_eq!(expense(&dst), 0);
    assert_eq!(
        csv_import::preview(dst.conn(), &file, None)
            .unwrap()
            .duplicates,
        1
    );
    let row = BASE.replace("10:30:00", "10:30:01");
    fs::write(&file, format!("{HEADER}\n{row}\n")).unwrap();
    let review = csv_import::preview(dst.conn(), &file, None).unwrap();
    assert_eq!(review.doubtful, 1);
    assert!(review.rows[0].time_conflict.is_some());
    assert!(csv_import::import(dst.conn_mut(), &file, false, None).is_err());
    assert_eq!(expense(&dst), 0);
}

#[test]
fn missing_inclusion_sheet_must_not_silently_change_totals() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("bank.csv");
    let book = dir.path().join("missing_sheet.xlsx");
    let mut src = import_card(&file, BASE);
    exclude_card_purchase(&mut src);
    assert_eq!(expense(&src), 0);
    // Воспроизводим удаление единственного листа в выходном файле,
    // сохраняя исходные заголовки всех остальных листов экспортёром Kazna.
    src.conn()
        .execute_batch("DROP TABLE operation_inclusion")
        .unwrap();
    vault::write_all_data(src.conn(), &book).unwrap();
    let mut dst = import_card(&file, &BASE.replace("-42,50", "-81,00"));
    let cfg = options(dir.path());
    assert!(vault::inspect_excel(&book)
        .unwrap_err()
        .to_string()
        .contains("operation_inclusion"));
    assert!(vault::restore_excel(&mut dst, &book, &cfg)
        .unwrap_err()
        .to_string()
        .contains("operation_inclusion"));
    assert_eq!(expense(&dst), 8100);
    assert!(!cfg.backup_dir.exists());
}

#[test]
fn excel_requires_reference_rows_before_preview_or_restore() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = options(dir.path());
    let file = dir.path().join("bank.csv");
    let book = dir.path().join("missing_rows.xlsx");
    let src = import_card(&file, BASE);
    src.conn()
        .execute("UPDATE transactions SET spread_months=3", [])
        .unwrap();
    let mut dst = import_card(&file, &BASE.replace("-42,50", "-81,00"));
    let parts = |db: &Storage| {
        db.conn()
            .prepare("SELECT amount FROM txn_by_month ORDER BY part")
            .unwrap()
            .query_map([], |r| r.get::<_, i64>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    };
    assert_eq!(parts(&src), [1418, 1416, 1416]);
    for (damage, key) in [
        ("DELETE FROM spread_steps", "spread_steps"),
        ("UPDATE spread_steps SET k=24 WHERE k=0", "spread_steps"),
        (
            "DELETE FROM settings WHERE key='onboarding_done'",
            "onboarding_done",
        ),
        (
            "DELETE FROM settings WHERE key='month_start_day'",
            "month_start_day",
        ),
        (
            "UPDATE currencies SET minor_units=0 WHERE code='RUB'",
            "RUB",
        ),
    ] {
        src.conn().execute_batch("SAVEPOINT damage").unwrap();
        src.conn().execute(damage, []).unwrap();
        vault::write_all_data(src.conn(), &book).unwrap();
        src.conn()
            .execute_batch("ROLLBACK TO damage; RELEASE damage")
            .unwrap();
        assert!(vault::inspect_excel(&book)
            .unwrap_err()
            .to_string()
            .contains(key));
        assert!(vault::restore_excel(&mut dst, &book, &cfg)
            .unwrap_err()
            .to_string()
            .contains(key));
        assert_eq!(expense(&dst), 8100);
        assert_eq!(parts(&dst), [8100]);
        assert!(!cfg.backup_dir.exists());
    }
    // У старой копии могли отсутствовать настройки папки этого компьютера.
    for key in budget_core::storage::LOCAL_SETTINGS {
        src.conn()
            .execute("DELETE FROM settings WHERE key=?1", [key])
            .unwrap();
    }
    budget_core::settings::set(dst.conn(), "vault_dir", "local").unwrap();
    vault::write_all_data(src.conn(), &book).unwrap();
    vault::inspect_excel(&book).unwrap();
    vault::restore_excel(&mut dst, &book, &cfg).unwrap();
    assert_eq!(expense(&dst), 4250);
    assert_eq!(parts(&dst), [1418, 1416, 1416]);
    assert_eq!(
        budget_core::settings::get(dst.conn(), "vault_dir")
            .unwrap()
            .as_deref(),
        Some("local")
    );
    budget_core::settings::set(dst.conn(), "onboarding_done", "1").unwrap();
}

#[test]
fn malformed_excel_integers_leave_the_budget_and_reports_readable() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = options(dir.path());
    let file = dir.path().join("bank.csv");
    let book = dir.path().join("bad_number.xlsx");
    let src = import_card(&file, BASE);
    let mut dst = import_card(&file, &BASE.replace("-42,50", "-81,00"));
    for (table, column, value) in [
        ("transactions", "amount", "'42,50'"),
        ("transactions", "amount", "42.5"),
        ("transactions", "amount", "''"),
        ("transactions", "amount", "9223372036854775808"),
        ("accounts", "opening_balance", "-1e20"),
        ("accounts", "credit_limit", "'ошибка'"),
    ] {
        src.conn().execute_batch("SAVEPOINT damage").unwrap();
        src.conn()
            .execute(&format!("UPDATE {table} SET {column}={value}"), [])
            .unwrap();
        vault::write_all_data(src.conn(), &book).unwrap();
        src.conn()
            .execute_batch("ROLLBACK TO damage; RELEASE damage")
            .unwrap();
        let error = vault::inspect_excel(&book).unwrap_err().to_string();
        assert!(
            error.contains(table) && error.contains(column) && error.contains("строка 2"),
            "{error}"
        );
        assert_eq!(
            vault::restore_excel(&mut dst, &book, &cfg)
                .unwrap_err()
                .to_string(),
            error
        );
        assert!(vault::import_all_data(dst.conn_mut(), &book).is_err());
        let report =
            budget_core::reports::period_summary(dst.conn(), "2026-11-01", "2026-11-30").unwrap();
        assert_eq!((expense(&dst), report.expense), (8100, 8100));
        assert!(!cfg.backup_dir.exists());
    }
}

#[test]
fn excel_rejects_missing_transaction_key_but_keeps_legacy_file_markers() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = options(dir.path());
    let book = dir.path().join("missing_id.xlsx");
    let src = Storage::open_in_memory().unwrap();
    categories::seed_defaults(src.conn()).unwrap();
    card(&src, "Карта", 0);
    src.conn().execute_batch(
        "INSERT INTO transactions(id,type,account_id,amount,date,category_id,created_at,updated_at)
         VALUES(NULL,'expense',(SELECT id FROM accounts),4250,'2026-11-03',
         (SELECT id FROM categories WHERE kind='expense' LIMIT 1),'start','start');
         INSERT INTO import_files(path,size,modified,imported_at) VALUES('legacy.csv',42,'','start');",
    ).unwrap();
    vault::write_all_data(src.conn(), &book).unwrap();
    let mut dst = import_card(
        &dir.path().join("bank.csv"),
        &BASE.replace("-42,50", "-81,00"),
    );
    let error = vault::inspect_excel(&book).unwrap_err().to_string();
    assert!(
        error.contains("transactions") && error.contains("«id»"),
        "{error}"
    );
    assert_eq!(
        vault::restore_excel(&mut dst, &book, &cfg)
            .unwrap_err()
            .to_string(),
        error
    );
    assert_eq!(
        transactions::list(dst.conn(), &Default::default())
            .unwrap()
            .items
            .len(),
        1
    );
    assert_eq!(expense(&dst), 8100);
    assert!(!cfg.backup_dir.exists());
    src.conn()
        .execute("UPDATE transactions SET id='purchase'", [])
        .unwrap();
    vault::write_all_data(src.conn(), &book).unwrap();
    vault::restore_excel(&mut dst, &book, &cfg).unwrap();
    assert_eq!(
        transactions::list(dst.conn(), &Default::default())
            .unwrap()
            .items[0]
            .id,
        "purchase"
    );
    assert_eq!(expense(&dst), 4250);
    let modified: String = dst
        .conn()
        .query_row("SELECT modified FROM import_files", [], |r| r.get(0))
        .unwrap();
    assert_eq!(modified, "");
}

#[test]
fn excel_keeps_exact_integer_limits_and_nullable_cells() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = options(dir.path());
    let book = dir.path().join("exact_numbers.xlsx");
    let src = Storage::open_in_memory().unwrap();
    let mut dst = Storage::open_in_memory().unwrap();
    for (name, value) in [
        ("Плюс", i64::MAX),
        ("Минус", i64::MIN),
        ("Большое", 9_007_199_254_740_993_i64),
    ] {
        let id = card(&src, name, 0);
        src.conn()
            .execute(
                "UPDATE accounts SET opening_balance=?1 WHERE id=?2",
                rusqlite::params![value, id],
            )
            .unwrap();
        vault::write_all_data(src.conn(), &book).unwrap();
        vault::inspect_excel(&book).unwrap();
        vault::restore_excel(&mut dst, &book, &cfg).unwrap();
        let actual: (i64, Option<i64>) = dst
            .conn()
            .query_row(
                "SELECT opening_balance,credit_limit FROM accounts WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(actual, (value, None));
    }
}

#[test]
fn malformed_excel_header_blocks_preview_and_direct_restore() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = options(dir.path());
    let file = dir.path().join("bank.csv");
    let book = dir.path().join("wrong_header.xlsx");
    let src = import_card(&file, BASE);
    src.conn()
        .execute_batch("ALTER TABLE habit_goal RENAME COLUMN target TO other")
        .unwrap();
    vault::write_all_data(src.conn(), &book).unwrap();
    let mut dst = import_card(&file, &BASE.replace("-42,50", "-81,00"));
    assert!(vault::inspect_excel(&book)
        .unwrap_err()
        .to_string()
        .contains("target"));
    assert!(vault::restore_excel(&mut dst, &book, &cfg)
        .unwrap_err()
        .to_string()
        .contains("target"));
    assert!(vault::import_all_data(dst.conn_mut(), &book).is_err());
    assert_eq!(expense(&dst), 8100);
    assert!(!cfg.backup_dir.exists());
}

#[test]
fn one_second_at_midnight_is_not_an_automatic_new_charge() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("bank.csv");
    let mut db = import_card(&file, &BASE.replace("10:30:00", "23:59:59"));
    let row = BASE.replace("03.11.2026 10:30:00", "04.11.2026 00:00:00");
    fs::write(&file, format!("{HEADER}\n{row}\n")).unwrap();
    let p = csv_import::preview(db.conn(), &file, None).unwrap();
    let blocked = csv_import::import(db.conn_mut(), &file, false, None).is_err();
    assert_eq!(
        (
            p.doubtful,
            p.rows[0].time_conflict.is_some(),
            blocked,
            expense(&db)
        ),
        (1, true, true, 4250)
    );
}

#[test]
fn year_boundary_is_reviewed_both_ways_after_exact_matches() {
    use csv_import::BankImportDecision::{Add, Skip};
    let before = BASE.replace("03.11.2026 10:30:00", "31.12.2026 23:59:59");
    let after = BASE.replace("03.11.2026 10:30:00", "01.01.2027 00:00:00");
    for (old, new) in [(&before, &after), (&after, &before)] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("bank.csv");
        let mut db = import_card(&file, old);
        for (one, two) in [(old, new), (new, old)] {
            fs::write(&file, format!("{HEADER}\n{one}\n{two}\n")).unwrap();
            let p = csv_import::preview(db.conn(), &file, None).unwrap();
            assert_eq!((p.valid, p.duplicates, p.doubtful), (1, 1, 0));
        }
        fs::write(&file, format!("{HEADER}\n{new}\n")).unwrap();
        let scan = auto_import::scan(db.conn_mut(), dir.path()).unwrap();
        assert_eq!((scan.added, expense(&db)), (0, 4250));
        assert!(scan.files[0].error.as_ref().unwrap().contains("совпадения"));
        for (decision, expected, total) in [(Skip, 0, 4250), (Add, 1, 8500)] {
            let p = csv_import::preview(db.conn(), &file, None).unwrap();
            assert_eq!((p.doubtful, p.duplicates), (1, 0));
            let saved = csv_import::import_with_decisions(
                db.conn_mut(),
                &file,
                false,
                None,
                None,
                p.bank_plan_digest.as_deref(),
                &[(p.rows[0].line, decision)].into(),
            )
            .unwrap();
            assert_eq!((saved.added, expense(&db)), (expected, total));
        }
        fs::write(&file, format!("{HEADER}\n{new}\n{old}\n")).unwrap();
        let p = csv_import::preview(db.conn(), &file, None).unwrap();
        assert_eq!((p.duplicates, p.doubtful), (2, 0));
        assert_eq!(
            csv_import::import(db.conn_mut(), &file, false, None)
                .unwrap()
                .added,
            0
        );
        assert_eq!(expense(&db), 8500);
    }
}

#[test]
fn pdf_minus_sign_must_not_panic_in_preview() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("card.pdf");
    let mut pdf = lopdf::Document::load_mem(include_bytes!("../testdata/sber-card.pdf")).unwrap();
    // В учебном PDF знак перед второй суммой при извлечении текста станет U+2212.
    let mut changed = false;
    for obj in pdf.objects.values_mut() {
        let Ok(stream) = obj.as_stream_mut() else {
            continue;
        };
        let Ok(bytes) = stream.decompressed_content() else {
            continue;
        };
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        if text.contains("<2B> <002B>") {
            stream.set_plain_content(text.replace("<2B> <002B>", "<2B> <2212>").into_bytes());
            changed = true;
        }
    }
    assert!(changed);
    pdf.save(&file).unwrap();
    let db = Storage::open_in_memory().unwrap();
    categories::seed_defaults(db.conn()).unwrap();
    let id = card(&db, "Карта", 0);
    let p = csv_import::preview(db.conn(), &file, Some(&id)).unwrap();
    assert_eq!(p.valid, 5);
    assert_eq!(
        (p.rows[1].kind.as_str(), p.rows[1].amount.as_str()),
        ("Расход", "50 000,00")
    );
}

#[test]
fn restore_does_not_accept_an_outdated_view_with_the_same_columns() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("bank.csv");
    let copy = dir.path().join("stale_view.db");
    let mut src = import_card(&file, BASE);
    exclude_card_purchase(&mut src);
    assert_eq!(expense(&src), 0);
    src.conn()
        .execute_batch(
            "DROP VIEW analytics_excluded_transactions;
         CREATE VIEW analytics_excluded_transactions AS
            SELECT id FROM spending_excluded_transactions;",
        )
        .unwrap();
    budget_core::storage::backup_to(src.conn(), &copy).unwrap();
    let verified = budget_core::backups::verify(&copy).is_ok();
    let mut dst = import_card(&file, &BASE.replace("-42,50", "-81,00"));
    let cfg = options(dir.path());
    let accepted = dst.restore_from(&copy, &cfg).is_ok();
    assert_eq!((verified, accepted, expense(&dst)), (false, false, 8100));
    assert!(!cfg.backup_dir.exists());
}
