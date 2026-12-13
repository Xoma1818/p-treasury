//! Решения по переводам и возвратам должны переживать повторную загрузку.
use budget_core::{
    accounts, bank_analytics, bank_import::late_refunds, bank_inclusion, categories, csv_import,
    import_log, settings, storage::Storage, transactions,
};
use std::{fs, path::Path};

const HEADER: &str =
    "Имя счёта;Дата операции;Сумма операции;Валюта операции;Категория;Описание;Учёт в аналитике\n";

fn load(db: &mut Storage, file: &Path, rows: &str) -> import_log::Saved {
    fs::write(file, format!("{HEADER}{rows}")).unwrap();
    csv_import::import(db.conn_mut(), file, false, None).unwrap()
}

fn ids(db: &Storage) -> Vec<String> {
    let mut ids = transactions::list_all(db.conn(), &Default::default())
        .unwrap()
        .into_iter()
        .map(|t| t.id)
        .collect::<Vec<_>>();
    ids.sort();
    ids
}

fn bank(db: &Storage, transfers: bool) -> (i64, i64) {
    let sums = bank_analytics::sums(db.conn(), &Default::default(), transfers)
        .unwrap()
        .sums;
    (sums.expense, sums.income)
}

fn repeat(db: &mut Storage, file: &Path, rows: &str, expected: &[String]) {
    let changes = db.conn().total_changes();
    assert_eq!(load(db, file, rows).added, 0);
    assert_eq!(db.conn().total_changes(), changes);
    assert_eq!(ids(db), expected);
}

#[test]
fn all_transfer_masks_and_a_personal_exclusion_survive_repeat_and_undo() {
    let mut db = Storage::open_in_memory().unwrap();
    categories::seed_defaults(db.conn()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("выписка.csv");
    let base = "Карта;01.10.2026;-100;RUB;Продукты;Магазин;Да\n";
    load(&mut db, &file, base);
    let original = ids(&db);
    bank_inclusion::set(db.conn_mut(), &original[0], None, Some(false)).unwrap();
    let wide = format!(
        "{base}Карта;02.10.2026;-1;RUB;Переводы;Себе на ИП;Да\n\
         Карта;03.10.2026;-2;RUB;Переводы;Себе в Озон;Да\n\
         Карта;04.10.2026;-4;RUB;Переводы;Другому человеку;Да\n\
         Карта;05.10.2026;8;RUB;Переводы;Себе из другого банка;Да\n\
         Карта;06.10.2026;16;RUB;Переводы;От другого человека;Да\n"
    );
    let batch = load(&mut db, &file, &wide);
    assert_eq!(batch.added, 5);
    let saved = ids(&db);
    let card = accounts::list(db.conn(), false).unwrap()[0].id.clone();
    for mask in 0..32_i64 {
        let value = serde_json::json!({
            "toOwnBank": mask & 1 != 0,
            "toMarketplace": mask & 2 != 0,
            "toPeople": mask & 4 != 0,
            "fromOwnBank": mask & 8 != 0,
            "fromPeople": mask & 16 != 0,
        });
        settings::set(db.conn(), "bank_transfer_settings", &value.to_string()).unwrap();
        repeat(&mut db, &file, &wide, &saved);
        assert_eq!(bank(&db, true), ((mask & 7) * 100, (mask & 24) * 100));
        assert_eq!(bank(&db, false), (0, 0));
        assert_eq!(accounts::balance(db.conn(), &card, None).unwrap(), -8300);
    }
    assert_eq!(import_log::undo(db.conn(), &batch.import_id).unwrap(), 5);
    assert_eq!(ids(&db), original);
    assert_eq!(bank(&db, true), (0, 0));
    assert_eq!(accounts::balance(db.conn(), &card, None).unwrap(), -10_000);
    bank_inclusion::set(db.conn_mut(), &original[0], None, None).unwrap();
    assert_eq!(bank(&db, true), (10_000, 0));
}

#[test]
fn identical_purchases_preserve_selected_refund_after_overlapping_import() {
    let mut db = Storage::open_in_memory().unwrap();
    categories::seed_defaults(db.conn()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("часть.csv");
    let purchase = "Карта;01.10.2026;-100;RUB;Продукты;Магазин;Да\n";
    let credit = "Карта;02.10.2026;30;RUB;Продукты;Магазин;Да\n";
    let both = purchase.repeat(2);
    assert_eq!(load(&mut db, &file, &both).added, 2);
    let purchases = ids(&db);
    assert_eq!(purchases.len(), 2);
    assert_ne!(purchases[0], purchases[1]);
    let batch = load(&mut db, &file, credit);
    assert_eq!(batch.added, 1);
    let questions = late_refunds::choices(db.conn()).unwrap();
    assert_eq!(questions.len(), 1);
    let question = &questions[0];
    assert_eq!(question.purchases.len(), 2);
    let credit_id = &question.credit_id;
    late_refunds::resolve(db.conn_mut(), credit_id, Some(&purchases[1])).unwrap();
    let saved = ids(&db);
    repeat(&mut db, &file, &format!("{both}{credit}"), &saved);
    let refund = transactions::get(db.conn(), credit_id).unwrap();
    assert_eq!(refund.refund_of.as_ref(), Some(&purchases[1]));
    assert_eq!(refund.date, "2026-10-02");
    assert!(late_refunds::choices(db.conn()).unwrap().is_empty());
    assert_eq!(bank(&db, true), (17_000, 0));
    assert_eq!(
        accounts::list(db.conn(), false).unwrap()[0].balance,
        -17_000
    );
    assert_eq!(import_log::undo(db.conn(), &batch.import_id).unwrap(), 1);
    assert_eq!(ids(&db), purchases);
    assert_eq!(bank(&db, false), (20_000, 0));
    assert_eq!(
        accounts::list(db.conn(), false).unwrap()[0].balance,
        -20_000
    );
}
