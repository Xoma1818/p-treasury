//! Проверка путей восстановления и повторного чтения на независимых учебных данных.
//! Запуск открытых дефектов отдельно с --include-ignored.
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
#[ignore = "Перенос Excel старой версии должен давать те же итоги, что и SQLite"]
fn same_old_budget_migrates_consistently_from_xlsx_and_sqlite() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = options(dir.path());
    let old = dir.path().join("old.db");
    let book = dir.path().join("old.xlsx");
    let src = Storage::open_with(&old, &cfg, &MIGRATIONS[..40]).unwrap();
    categories::seed_defaults(src.conn()).unwrap();
    let id = card(&src, "Карта", 0);
    src.conn().execute_batch(
        "INSERT INTO import_batches(id,created_at,origin,file_name,bank)
          VALUES ('test','2026-12-01','manual','example.csv','Т-Банк');
         INSERT INTO transactions(id,type,account_id,amount,date,payee,category_id,created_at,updated_at,import_id)
          VALUES('in','income',(SELECT id FROM accounts WHERE name='Карта'),7500,'2026-12-01',
            'Себе из другого банка',(SELECT id FROM categories WHERE kind='income' LIMIT 1),'start','start','test');
         INSERT INTO import_keys(transaction_id,account_id,kind,bank_date,bank_amount,bank_payee)
          SELECT id,account_id,type,date,amount,payee FROM transactions WHERE id='in';
         INSERT INTO bank_leg_versions(transaction_id,account_id,import_id,bank_date,signed_amount,category,in_analytics)
          SELECT id,account_id,'test',date,amount,'Переводы',1 FROM transactions WHERE id='in';"
    ).unwrap();
    vault::write_all_data(src.conn(), &book).unwrap();
    drop(src);
    let from_sql = Storage::rehearse_restore(&old).unwrap();
    let mut from_xlsx = Storage::open(&dir.path().join("new.db"), &cfg).unwrap();
    vault::restore_excel(&mut from_xlsx, &book, &cfg).unwrap();
    let values = |db: &Storage| {
        (
            accounts::balance(db.conn(), &id, None).unwrap(),
            transactions::sum_filter(db.conn(), &Default::default())
                .unwrap()
                .income,
        )
    };
    assert_eq!(values(&from_sql), (7500, 0));
    assert_eq!(values(&from_xlsx), values(&from_sql));
}

#[test]
#[ignore = "До замены рабочей базы требуется проверить состав листов и колонок книги"]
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
    let restore = vault::restore_excel(&mut db, &path, &cfg);
    let found: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM accounts WHERE id=?1", [id], |r| {
            r.get(0)
        })
        .unwrap();
    let saved = restore.as_ref().is_ok_and(|p| p.is_file());
    assert_eq!((restore.is_err(), found, saved), (true, 1, false));
}

const HEADER:&str="Имя счёта;Дата операции;Сумма в валюте счёта;Валюта счёта;Категория;Описание;Статус;Учёт в аналитике";
const BASE: &str = "Карта;03.11.2026 10:30:00;-42,50;RUB;Кафе;Кофейня;Ок;Да";

#[test]
#[ignore = "Автоимпорт не должен считать разные по содержимому файлы одним и тем же"]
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
#[ignore = "Счётчики книги не обнаруживают исчезновение листа с личными правилами"]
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
    let Ok(info) = vault::inspect_excel(&book) else {
        return;
    };
    assert_eq!((info.accounts, info.transactions), (1, 1));
    let mut dst = Storage::open_in_memory().unwrap();
    if vault::restore_excel(&mut dst, &book, &options(dir.path())).is_ok() {
        assert_eq!(expense(&dst), 0);
    }
}

#[test]
#[ignore = "Секунда через границу суток тоже требует решения, если нет номера покупки"]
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
#[ignore = "Математический минус в PDF Сбера должен разбираться так же, как дефис"]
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
}

#[test]
#[ignore = "Структура представления с подменённым расчётом совпадает по именам, но меняет итог"]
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
    let mut dst = Storage::open_in_memory().unwrap();
    let accepted = dst.restore_from(&copy, &options(dir.path())).is_ok();
    assert_eq!((verified, accepted, expense(&dst)), (false, false, 0));
}
