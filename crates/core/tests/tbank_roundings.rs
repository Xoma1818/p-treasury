use budget_core::{
    accounts, auto_import, bank_analytics, categories, csv_import, import_log, storage::Storage,
    transactions,
};
use rusqlite::Connection;
use std::{collections::BTreeMap, fs};

const HEADER: &str = "Имя счёта;Дата операции;Сумма в валюте счёта;Валюта счёта;Категория;Описание;Статус;Учёт в аналитике";
const PURCHASE: &str = "Карта;04.10.2026 10:00:00;-73,60;RUB;Кафе;Кофейня;Ок;Да";
const COLUMNS: &str = ";Округление;Сумма операции с округлением";
const ROUNDING: &str = ";26,40;-100,00";

fn database() -> Storage {
    let db = Storage::open_in_memory().unwrap();
    categories::seed_defaults(db.conn()).unwrap();
    db
}

fn scalar(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn make_broker(conn: &Connection, name: &str) -> String {
    accounts::create(
        conn,
        &accounts::AccountInput {
            name: name.into(),
            kind: "investment".into(),
            currency_code: "RUB".into(),
            opening_balance: 0,
            opening_date: "2026-01-01".into(),
            credit_limit: None,
            include_in_total: true,
            invest_kind: Some("broker".into()),
        },
    )
    .unwrap()
}

fn verify_money(conn: &Connection, transfer_total: i64, expense_total: i64) {
    let account = |kind: &str| -> String {
        conn.query_row("SELECT id FROM accounts WHERE type=?1", [kind], |r| {
            r.get(0)
        })
        .unwrap()
    };
    assert_eq!(
        accounts::balance(conn, &account("debit"), None).unwrap(),
        -expense_total - transfer_total
    );
    assert_eq!(
        accounts::balance(conn, &account("investment"), None).unwrap(),
        transfer_total
    );
    assert_eq!(
        scalar(
            conn,
            "SELECT sum(amount) FROM counted_transactions WHERE type='expense'"
        ),
        expense_total
    );
    assert_eq!(
        scalar(
            conn,
            "SELECT -sum(signed_amount) FROM bank_legs WHERE in_analytics"
        ),
        expense_total
    );
    for include_transfers in [false, true] {
        let bank = bank_analytics::sums(conn, &transactions::Filter::default(), include_transfers)
            .unwrap();
        assert_eq!((bank.sums.income, bank.sums.expense), (0, expense_total));
    }
}

#[test]
fn backfill_repeat_undo_and_equal_purchases_preserve_price_and_multiplicity() {
    let mut db = database();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sample.csv");
    fs::write(&file, format!("{HEADER}\n{PURCHASE}\n{PURCHASE}\n")).unwrap();
    assert_eq!(
        csv_import::import(db.conn_mut(), &file, false, None)
            .unwrap()
            .added,
        2
    );
    fs::write(
        &file,
        format!("{HEADER}{COLUMNS}\n{PURCHASE}{ROUNDING}\n{PURCHASE}{ROUNDING}\n"),
    )
    .unwrap();
    let preview = csv_import::preview(db.conn(), &file, None).unwrap();
    assert_eq!(
        (preview.valid, preview.roundings, preview.duplicates),
        (0, 2, 2)
    );
    let first = csv_import::import(db.conn_mut(), &file, false, None).unwrap();
    assert_eq!(first.added, 2);
    verify_money(db.conn(), 5280, 14720);
    assert_eq!(
        csv_import::import(db.conn_mut(), &file, false, None)
            .unwrap()
            .added,
        0
    );
    assert_eq!(import_log::undo(db.conn(), &first.import_id).unwrap(), 2);
    assert_eq!(scalar(db.conn(), "SELECT count(*) FROM tbank_roundings"), 0);
    let explicit =
        "Карта;04.10.2026 13:00:05;-26,40;RUB;Переводы;Пополнение инвесткопилки;Ок;Нет;0;-26,40";
    let again = csv_import::import(db.conn_mut(), &file, false, None).unwrap();
    assert_eq!(again.added, 2);
    let later = dir.path().join("overlap.csv");
    fs::write(
        &later,
        format!("{HEADER}{COLUMNS}\n{explicit}\n{PURCHASE}{ROUNDING}\n{PURCHASE}{ROUNDING}\n"),
    )
    .unwrap();
    assert_eq!(
        csv_import::import(db.conn_mut(), &later, false, None)
            .unwrap()
            .added,
        1
    );
    verify_money(db.conn(), 7920, 14720);
    let id: String = db
        .conn()
        .query_row("SELECT transfer_id FROM tbank_roundings LIMIT 1", [], |r| {
            r.get(0)
        })
        .unwrap();
    transactions::delete(db.conn(), &id).unwrap();
    assert_eq!(
        csv_import::import(db.conn_mut(), &later, false, None)
            .unwrap()
            .added,
        0
    );
    verify_money(db.conn(), 5280, 14720);
}

#[test]
fn ambiguous_brokers_require_a_choice_and_invalid_rounding_is_atomic() {
    let mut db = database();
    let first = make_broker(db.conn(), "Первый портфель");
    let second = make_broker(db.conn(), "Второй портфель");
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("one.csv");
    fs::write(&f, format!("{HEADER}{COLUMNS}\n{PURCHASE}{ROUNDING}\n")).unwrap();
    let p = csv_import::preview(db.conn(), &f, None).unwrap();
    assert_eq!((p.errors, p.roundings), (1, 0));
    assert_eq!(p.rows[0].rounding_currency.as_deref(), Some("RUB"));
    let choices = BTreeMap::from([(2, second.clone())]);
    let p = csv_import::preview_with_transfers(db.conn(), &f, None, None, &choices).unwrap();
    assert_eq!((p.errors, p.roundings, p.valid), (0, 1, 1));
    let new = csv_import::import_reviewed(
        db.conn_mut(),
        &f,
        false,
        None,
        None,
        csv_import::BankReview {
            restore_archived_accounts: false,
            expected_plan: p.bank_plan_digest.as_deref(),
            decisions: &Default::default(),
            overrides: &choices,
        },
    )
    .unwrap();
    assert_eq!(new.added, 2);
    assert_eq!(accounts::balance(db.conn(), &second, None).unwrap(), 2640);
    assert_eq!(accounts::balance(db.conn(), &first, None).unwrap(), 0);
    fs::write(
        &f,
        format!("{HEADER}{COLUMNS}\n{PURCHASE}{ROUNDING}\n{PURCHASE};40;-123\n"),
    )
    .unwrap();
    let p = csv_import::preview(db.conn(), &f, None).unwrap();
    assert_eq!(p.errors, 1);
    assert!(csv_import::import(db.conn_mut(), &f, false, None).is_err());
    assert_eq!(scalar(db.conn(), "SELECT count(*) FROM transactions"), 2);
}

#[test]
fn folder_revisits_pre_upgrade_file_only_once_and_skips_declined_rows() {
    let mut db = database();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("bank.csv");
    let refused = PURCHASE.replace(";Ок;", ";Отказ;");
    fs::write(
        &file,
        format!("{HEADER}{COLUMNS}\n{PURCHASE}{ROUNDING}\n{refused}{ROUNDING}\n"),
    )
    .unwrap();
    let first = auto_import::scan(db.conn_mut(), dir.path()).unwrap();
    assert_eq!(first.added, 2);
    let first_id: String = db
        .conn()
        .query_row("SELECT import_id FROM tbank_roundings", [], |r| r.get(0))
        .unwrap();
    assert_eq!(import_log::undo(db.conn(), &first_id).unwrap(), 2);
    let legacy = dir.path().join("legacy.csv");
    fs::write(&legacy, format!("{HEADER}\n{PURCHASE}\n")).unwrap();
    csv_import::import(db.conn_mut(), &legacy, false, None).unwrap();
    fs::remove_file(legacy).unwrap();
    db.conn()
        .execute("UPDATE import_files SET rounding_checked=0", [])
        .unwrap();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let _exclusive = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&file)
            .unwrap();
        let locked = auto_import::scan(db.conn_mut(), dir.path()).unwrap();
        assert_eq!(locked.files.len(), 1);
        assert!(locked.files[0].error.as_ref().unwrap().contains("Повторим"));
        assert_eq!(
            scalar(db.conn(), "SELECT rounding_checked FROM import_files"),
            0
        );
        assert_eq!(scalar(db.conn(), "SELECT count(*) FROM transactions"), 1);
    }
    assert_eq!(
        auto_import::scan(db.conn_mut(), dir.path()).unwrap().added,
        1
    );
    assert!(auto_import::scan(db.conn_mut(), dir.path())
        .unwrap()
        .files
        .is_empty());
    verify_money(db.conn(), 2640, 7360);
}

#[test]
fn folder_retries_ambiguous_broker_without_repeating_notifications() {
    let mut db = database();
    let first = make_broker(db.conn(), "Первый портфель");
    let second = make_broker(db.conn(), "Второй портфель");
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("bank.csv");
    fs::write(&file, format!("{HEADER}{COLUMNS}\n{PURCHASE}{ROUNDING}\n")).unwrap();
    let waiting = auto_import::scan(db.conn_mut(), dir.path()).unwrap();
    assert_eq!(waiting.added, 0);
    assert!(waiting.files[0]
        .error
        .as_ref()
        .unwrap()
        .contains("брокерский счёт"));
    assert!(auto_import::scan(db.conn_mut(), dir.path())
        .unwrap()
        .files
        .is_empty());
    accounts::set_archived(db.conn(), &first, true).unwrap();
    let saved = auto_import::scan(db.conn_mut(), dir.path()).unwrap();
    assert_eq!(saved.added, 2);
    assert!(saved.files[0].error.is_none());
    assert!(auto_import::scan(db.conn_mut(), dir.path())
        .unwrap()
        .files
        .is_empty());
    assert_eq!(scalar(db.conn(), "SELECT count(*) FROM transactions"), 2);
    assert_eq!(accounts::balance(db.conn(), &second, None).unwrap(), 2640);
}

#[test]
fn failed_rounding_write_rolls_back_purchase_accounts_and_batch() {
    let mut db = database();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("one.csv");
    fs::write(&file, format!("{HEADER}{COLUMNS}\n{PURCHASE}{ROUNDING}\n")).unwrap();
    db.conn()
        .execute_batch(
            "CREATE TEMP TRIGGER fail_rounding BEFORE INSERT ON tbank_roundings
         BEGIN SELECT RAISE(ABORT,'test failure'); END;",
        )
        .unwrap();
    assert!(csv_import::import(db.conn_mut(), &file, false, None).is_err());
    for table in [
        "transactions",
        "accounts",
        "import_batches",
        "tbank_roundings",
    ] {
        assert_eq!(
            scalar(db.conn(), &format!("SELECT count(*) FROM {table}")),
            0
        );
    }
    db.conn()
        .execute_batch("DROP TRIGGER fail_rounding")
        .unwrap();
    let saved = csv_import::import(db.conn_mut(), &file, false, None).unwrap();
    assert_eq!(saved.added, 2);
    verify_money(db.conn(), 2640, 7360);
}
