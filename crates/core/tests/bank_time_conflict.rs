//! Уточнение времени Т-Банком не доказывает ни повтор, ни новую покупку.
use budget_core::{
    accounts, auto_import, bank_analytics, bank_inclusion, categories,
    csv_import::{self, BankImportDecision as Decision},
    import_log,
    storage::Storage,
};
use std::{fs, path::Path};

const HEADER: &str = "Имя счёта;Дата операции;Сумма в валюте счёта;Валюта счёта;Категория;Описание;Статус;Учёт в аналитике;Округление;Сумма операции с округлением";
const BASE: &str = "Карта;04.10.2026 10:59:59;-73,60;RUB;Кафе;Кофейня;Ок;Да;;";
const NEXT: &str = "Карта;04.10.2026 11:00:00;-73,60;RUB;Кафе;Кофейня;Ок;Да;;";
const THIRD: &str = "Карта;04.10.2026 11:00:01;-73,60;RUB;Кафе;Кофейня;Ок;Да;;";

fn write(path: &Path, rows: &[&str]) {
    fs::write(path, format!("{HEADER}\n{}\n", rows.join("\n"))).unwrap();
}

fn seed(path: &Path, rows: &[&str]) -> Storage {
    let mut db = Storage::open_in_memory().unwrap();
    categories::seed_defaults(db.conn()).unwrap();
    write(path, rows);
    csv_import::import(db.conn_mut(), path, false, None).unwrap();
    db
}

fn reviewed(db: &mut Storage, file: &Path, choice: Decision) -> import_log::Saved {
    let p = csv_import::preview(db.conn(), file, None).unwrap();
    assert_eq!(p.doubtful, 1);
    assert!(p.rows[0].time_conflict.is_some());
    csv_import::import_with_decisions(
        db.conn_mut(),
        file,
        false,
        None,
        None,
        p.bank_plan_digest.as_deref(),
        &[(p.rows[0].line, choice)].into(),
    )
    .unwrap()
}

#[test]
fn remember_only_for_the_same_bytes_row_and_unchanged_single_purchase() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("повтор.csv");
    let mut db = seed(&file, &[BASE]);
    write(&file, &[NEXT]);
    let conflict = |db: &Storage| {
        csv_import::preview(db.conn(), &file, None)
            .unwrap()
            .rows
            .remove(0)
            .time_conflict
            .unwrap()
    };
    assert!(conflict(&db).can_remember);
    assert!(!conflict(&db).remembered);
    assert_eq!(reviewed(&mut db, &file, Decision::RememberSkip).added, 0);
    assert!(conflict(&db).remembered);
    let unchanged = db.conn().total_changes();
    assert_eq!(
        csv_import::import(db.conn_mut(), &file, false, None)
            .unwrap()
            .added,
        0
    );
    assert_eq!(db.conn().total_changes(), unchanged);
    let mut bytes = std::fs::read(&file).unwrap();
    bytes.push(b'\n');
    std::fs::write(&file, bytes).unwrap();
    assert!(!conflict(&db).remembered);
    write(&file, &[NEXT]);
    db.conn()
        .execute("UPDATE transactions SET note='Правка'", [])
        .unwrap();
    assert!(!conflict(&db).remembered);
    assert!(csv_import::import(db.conn_mut(), &file, false, None).is_err());
    assert_eq!(balance(&db), -7360);
}

#[test]
fn never_remember_ambiguous_time_match() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("две.csv");
    let mut db = seed(&file, &[BASE, THIRD]);
    write(&file, &[NEXT]);
    let p = csv_import::preview(db.conn(), &file, None).unwrap();
    assert!(!p.rows[0].time_conflict.as_ref().unwrap().can_remember);
    assert!(csv_import::import_with_decisions(
        db.conn_mut(),
        &file,
        false,
        None,
        None,
        p.bank_plan_digest.as_deref(),
        &[(p.rows[0].line, Decision::RememberSkip)].into()
    )
    .is_err());
    assert_eq!(balance(&db), -14720);
}

fn balance(db: &Storage) -> i64 {
    let id: String = db
        .conn()
        .query_row("SELECT id FROM accounts WHERE name='Карта'", [], |r| {
            r.get(0)
        })
        .unwrap();
    accounts::balance(db.conn(), &id, None).unwrap()
}

#[test]
fn time_change_requires_review_and_skip_keeps_stamp_decision_and_rounding() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("выписка.csv");
    let mut db = seed(&file, &[&BASE.replace(";;", ";26,40;-100,00")]);
    let old: String = db
        .conn()
        .query_row("SELECT transaction_id FROM bank_legs", [], |r| r.get(0))
        .unwrap();
    bank_inclusion::set(db.conn_mut(), &old, None, Some(false)).unwrap();
    let new = "Карта;05.10.2026 11:00:00;-10;RUB;Кафе;Другое кафе;Ок;Да;;";
    write(&file, &[&NEXT.replace(";;", ";26,40;-100,00"), new]);
    let p = csv_import::preview(db.conn(), &file, None).unwrap();
    assert_eq!((p.doubtful, p.duplicates, p.rows[0].maybe), (1, 0, 1));
    let row = serde_json::to_value(&p.rows[0]).unwrap();
    assert_eq!(row["timeConflict"]["existingStamp"], "2026-10-04T10:59:59");
    assert_eq!(row["timeConflict"]["incomingStamp"], "2026-10-04T11:00:00");
    assert_eq!(row["timeConflict"]["payee"], "Кофейня");
    let unchanged = db.conn().total_changes();
    assert!(csv_import::import(db.conn_mut(), &file, true, None).is_err());
    assert_eq!(db.conn().total_changes(), unchanged);
    let link = Decision::Link {
        transaction_id: old.clone(),
    };
    assert!(csv_import::import_with_decisions(
        db.conn_mut(),
        &file,
        true,
        None,
        None,
        p.bank_plan_digest.as_deref(),
        &[(p.rows[0].line, link)].into()
    )
    .is_err());
    let scan = auto_import::scan(db.conn_mut(), dir.path()).unwrap();
    assert_eq!(scan.added, 0);
    assert!(scan.files[0].error.as_ref().unwrap().contains("совпадения"));
    assert_eq!(balance(&db), -10_000);
    let batch = reviewed(&mut db, &file, Decision::Skip);
    assert_eq!(batch.added, 1);
    assert_eq!(balance(&db), -11_000);
    let state: (String, bool) = db.conn().query_row(
        "SELECT b.source_stamp,i.included FROM bank_legs b JOIN operation_inclusion i USING(transaction_id,account_id) WHERE b.transaction_id=?1",
        [old], |r| Ok((r.get(0)?,r.get(1)?))
    ).unwrap();
    assert_eq!(state, ("2026-10-04T10:59:59".into(), false));
    let changes = db.conn().total_changes();
    assert_eq!(reviewed(&mut db, &file, Decision::Skip).added, 0);
    assert_eq!(db.conn().total_changes(), changes);
    assert_eq!(import_log::undo(db.conn(), &batch.import_id).unwrap(), 1);
    assert_eq!(balance(&db), -10_000);
}

#[test]
fn explicit_new_purchase_can_exist_a_second_apart_and_repeat_exactly() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("выписка.csv");
    let mut db = seed(&file, &[BASE, THIRD]);
    write(&file, &[NEXT]);
    let p = csv_import::preview(db.conn(), &file, None).unwrap();
    assert_eq!(p.rows[0].maybe, 2);
    assert_eq!(
        p.rows[0]
            .time_conflict
            .as_ref()
            .unwrap()
            .existing_stamps
            .len(),
        2
    );
    assert_eq!(reviewed(&mut db, &file, Decision::Add).added, 1);
    assert_eq!(balance(&db), -22_080);
    let bank = bank_analytics::sums(db.conn(), &Default::default(), true).unwrap();
    assert_eq!(bank.sums.expense, 22_080);
    write(&file, &[THIRD, NEXT, BASE]);
    let p = csv_import::preview(db.conn(), &file, None).unwrap();
    assert_eq!((p.duplicates, p.doubtful), (3, 0));
    assert_eq!(
        csv_import::import(db.conn_mut(), &file, false, None)
            .unwrap()
            .added,
        0
    );
}

#[test]
fn exact_time_wins_in_any_order_and_stale_answers_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("выписка.csv");
    let mut db = seed(&file, &[NEXT]);
    write(&file, &[BASE]);
    let old = csv_import::preview(db.conn(), &file, None).unwrap();
    assert_eq!(old.doubtful, 1);
    for rows in [[BASE, NEXT], [NEXT, BASE]] {
        write(&file, &rows);
        let p = csv_import::preview(db.conn(), &file, None).unwrap();
        assert_eq!((p.valid, p.duplicates, p.doubtful), (1, 1, 0));
    }
    assert!(csv_import::import_with_decisions(
        db.conn_mut(),
        &file,
        false,
        None,
        None,
        old.bank_plan_digest.as_deref(),
        &[(old.rows[0].line, Decision::Skip)].into()
    )
    .is_err());
    assert_eq!(balance(&db), -7_360);
    assert_eq!(
        csv_import::import(db.conn_mut(), &file, false, None)
            .unwrap()
            .added,
        1
    );
    assert_eq!(balance(&db), -14_720);
}
