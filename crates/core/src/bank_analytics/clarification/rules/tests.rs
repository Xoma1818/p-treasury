use super::*;
use crate::bank_analytics::clarification::{apply, list};
use crate::storage::Storage;
use crate::{accounts, bank_analytics, categories, csv_import, settings, transactions, undo};
use std::collections::BTreeMap;
use std::path::Path;

const HEADER: &str =
    "Имя счёта;Дата операции;Сумма операции;Валюта операции;Категория;Описание;Учёт в аналитике\n";
const CARD: &str = "Пополнение через карту *1234";

fn statement(path: &Path, body: &str) {
    std::fs::write(path, format!("{HEADER}{body}")).unwrap();
}

fn fixture(path: &Path, payee: &str) -> Storage {
    let mut db = Storage::open_in_memory().unwrap();
    categories::seed_defaults(db.conn()).unwrap();
    statement(
        path,
        &format!(
            "Карта;01.10.2026;100;RUB;Переводы;{payee};Да\n\
         Карта;02.10.2026;200;RUB;Переводы;{payee};Да\n\
         Карта;03.10.2026;300;RUB;Переводы;{payee};Да\n"
        ),
    );
    assert_eq!(
        csv_import::import(db.conn_mut(), path, false, None)
            .unwrap()
            .added,
        3
    );
    db
}

fn amounts(db: &Storage) -> (i64, i64) {
    let c = db.conn();
    (
        accounts::list(c, false).unwrap()[0].balance,
        transactions::sum_filter(c, &Default::default())
            .unwrap()
            .income,
    )
}

fn choice(row: &Candidate, selection: &[Candidate]) -> ChoiceInput {
    ChoiceInput {
        id: row.id.clone(),
        revision: row.revision.clone(),
        own: true,
        remember: true,
        selection: selection
            .iter()
            .map(|s| Selection {
                id: s.id.clone(),
                revision: s.revision.clone(),
            })
            .collect(),
    }
}

fn rows(db: &mut Storage) -> Vec<Candidate> {
    list(db.conn_mut(), Scope::default()).unwrap()
}

#[test]
fn selected_history_and_rule_are_one_undoable_action() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("card.csv");
    let mut db = fixture(&file, CARD);
    let first = &rows(&mut db)[0];
    let others = similar(db.conn_mut(), &first.id, &first.revision).unwrap();
    assert_eq!(
        others.iter().map(|s| s.amount).collect::<Vec<_>>(),
        [20_000, 10_000]
    );
    assert!(!first.ask_only && first.can_remember);
    assert_eq!(amounts(&db), (60_000, 60_000));
    let mut journal = undo::Journal::default();
    journal
        .record(db.conn_mut(), "Запомнить перевод", |conn| {
            save_choice(conn, choice(first, &others[..1]))
        })
        .unwrap();
    assert_eq!(amounts(&db), (60_000, 10_000));
    assert_eq!(rows(&mut db)[2].decision, None);
    assert_eq!(list_rules(db.conn()).unwrap().len(), 1);
    assert!(save_choice(db.conn_mut(), choice(first, &others[..1])).is_err());
    assert_eq!(amounts(&db), (60_000, 10_000));
    journal.undo(db.conn()).unwrap();
    assert_eq!(amounts(&db), (60_000, 60_000));
    assert!(list_rules(db.conn()).unwrap().is_empty());
    assert!(rows(&mut db).iter().all(|row| row.decision.is_none()));
    journal.redo(db.conn()).unwrap();
    assert_eq!(amounts(&db), (60_000, 10_000));
    assert_eq!(list_rules(db.conn()).unwrap().len(), 1);
}

#[test]
fn stale_duplicate_or_failed_rule_write_rolls_back_every_answer() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = fixture(&dir.path().join("card.csv"), CARD);
    let original = rows(&mut db);
    let request = || choice(&original[0], &original[1..]);
    let unchanged = |db: &mut Storage| {
        assert_eq!(amounts(db), (60_000, 60_000));
        assert!(list_rules(db.conn()).unwrap().is_empty());
        assert!(rows(db)
            .iter()
            .zip(&original)
            .all(|(a, b)| a.revision == b.revision));
    };
    let mut stale = request();
    stale.selection[1].revision = "old".into();
    assert!(save_choice(db.conn_mut(), stale).is_err());
    unchanged(&mut db);
    let mut duplicate = request();
    duplicate.selection[1].id.clone_from(&original[1].id);
    assert!(save_choice(db.conn_mut(), duplicate).is_err());
    unchanged(&mut db);
    db.conn()
        .execute_batch(
            "CREATE TEMP TRIGGER reject_rule BEFORE INSERT ON transfer_rules
         BEGIN SELECT RAISE(ABORT, 'учебный отказ записи'); END;",
        )
        .unwrap();
    assert!(save_choice(db.conn_mut(), request()).is_err());
    unchanged(&mut db);
}

#[test]
fn generic_signature_is_a_hint_and_never_preanswers() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sbp.csv");
    let mut db = fixture(&file, "Пополнение через банк");
    let first = &rows(&mut db)[0];
    assert!(first.ask_only);
    save_choice(db.conn_mut(), choice(first, &[])).unwrap();
    statement(
        &file,
        "Карта;04.10.2026;400;RUB;Переводы;Пополнение через банк;Да\n",
    );
    let preview = csv_import::preview(db.conn(), &file, None).unwrap();
    assert_eq!(preview.rows[0].owner_source, Some(OwnerSource::Ask));
    assert!(!preview.rows[0].unpaired_own_transfer);
    csv_import::import(db.conn_mut(), &file, false, None).unwrap();
    let next = &rows(&mut db)[0];
    assert_eq!(next.decision, None);
    assert!(next
        .rule
        .as_ref()
        .is_some_and(|rule| rule.own && rule.ask_only));
    assert_eq!(amounts(&db), (100_000, 70_000));
    apply(db.conn_mut(), &next.id, &next.revision, Some(false)).unwrap();
    assert!(list_rules(db.conn()).unwrap()[0].own);
    assert_eq!(rows(&mut db)[0].decision_source, Some("manual"));
    assert_eq!(amounts(&db), (100_000, 70_000));
}

#[test]
fn exact_rule_only_applies_to_new_rows_and_manual_answer_survives_reimport() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("card.csv");
    let mut db = fixture(&file, CARD);
    settings::set(db.conn(),"bank_transfer_settings",r#"{"toOwnBank":true,"toMarketplace":true,"toPeople":true,"fromOwnBank":false,"fromPeople":true}"#).unwrap();
    let bank = |db: &Storage| {
        bank_analytics::sums(db.conn(), &Default::default(), true)
            .unwrap()
            .sums
            .income
    };
    let first = &rows(&mut db)[0];
    save_choice(db.conn_mut(), choice(first, &[])).unwrap();
    statement(
        &file,
        &format!(
            "Карта;01.10.2026;100;RUB;Переводы;{CARD};Да\n\
         Карта;04.10.2026;400;RUB;Переводы;{CARD};Да\n\
         Карта;05.10.2026;500;RUB;Переводы;Пополнение через карту *1235;Да\n\
         Карта;06.10.2026;600;RUB;Пополнения;{CARD};Да\n"
        ),
    );
    let preview = csv_import::preview(db.conn(), &file, None).unwrap();
    assert_eq!(preview.duplicates, 1);
    assert_eq!(
        preview
            .rows
            .iter()
            .map(|r| r.owner_source)
            .collect::<Vec<_>>(),
        [None, Some(OwnerSource::Rule), None, None]
    );
    let batch = csv_import::import(db.conn_mut(), &file, false, None).unwrap();
    assert_eq!(batch.added, 3);
    assert_eq!(amounts(&db), (210_000, 140_000));
    assert_eq!(bank(&db), 140_000);
    let after = rows(&mut db);
    let automatic = after.iter().find(|row| row.amount == 40_000).unwrap();
    assert_eq!(automatic.decision_source, Some("rule"));
    assert_eq!(automatic.decision, Some(true));
    assert_eq!(after.iter().filter(|row| row.decision.is_none()).count(), 4);
    transactions::set_unpaired_own_transfer(db.conn(), &automatic.id, false).unwrap();
    let changes = db.conn().total_changes();
    assert_eq!(
        csv_import::import(db.conn_mut(), &file, false, None)
            .unwrap()
            .added,
        0
    );
    assert_eq!(changes, db.conn().total_changes());
    assert_eq!(amounts(&db), (210_000, 180_000));
    assert_eq!(bank(&db), 180_000);
    let after = rows(&mut db);
    let manual = after.iter().find(|row| row.id == automatic.id).unwrap();
    assert_eq!(manual.decision_source, Some("manual"));
    assert_eq!(manual.decision, Some(false));
    assert_eq!(import_log::undo(db.conn(), &batch.import_id).unwrap(), 3);
    assert_eq!(amounts(&db), (60_000, 30_000));
    assert_eq!(list_rules(db.conn()).unwrap().len(), 1);
}

#[test]
fn rule_revision_guards_preview_and_an_explicit_line_override_wins() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("card.csv");
    let mut db = fixture(&file, CARD);
    let first = &rows(&mut db)[0];
    save_choice(db.conn_mut(), choice(first, &[])).unwrap();
    statement(
        &file,
        &format!("Карта;04.10.2026;400;RUB;Переводы;{CARD};Да\n"),
    );
    let stale = csv_import::preview(db.conn(), &file, None).unwrap();
    let old = &list_rules(db.conn()).unwrap()[0];
    change_rule(db.conn_mut(), &old.id, &old.revision, Some(false)).unwrap();
    assert!(change_rule(db.conn_mut(), &old.id, &old.revision, None).is_err());
    assert!(csv_import::import_with_review(
        db.conn_mut(),
        &file,
        false,
        None,
        None,
        stale.bank_plan_digest.as_deref()
    )
    .is_err());
    assert_eq!(amounts(&db), (60_000, 30_000));
    let overrides = [(2, csv_import::UNPAIRED_OWN.to_string())].into();
    let preview =
        csv_import::preview_with_transfers(db.conn(), &file, None, None, &overrides).unwrap();
    assert_eq!(preview.rows[0].owner_source, Some(OwnerSource::Manual));
    csv_import::import_reviewed(
        db.conn_mut(),
        &file,
        false,
        None,
        None,
        csv_import::BankReview {
            expected_plan: preview.bank_plan_digest.as_deref(),
            restore_archived_accounts: false,
            decisions: &BTreeMap::new(),
            overrides: &overrides,
        },
    )
    .unwrap();
    let edited = &list_rules(db.conn()).unwrap()[0];
    assert!(!edited.own);
    assert_eq!(rows(&mut db)[0].decision_source, Some("manual"));
    assert_eq!(amounts(&db), (100_000, 30_000));
    change_rule(db.conn_mut(), &edited.id, &edited.revision, None).unwrap();
    assert!(list_rules(db.conn()).unwrap().is_empty());
    assert_eq!(amounts(&db), (100_000, 30_000));
    assert_eq!(rows(&mut db)[0].decision, Some(true));
    statement(
        &file,
        &format!("Карта;05.10.2026;500;RUB;Переводы;{CARD};Да\n"),
    );
    csv_import::import(db.conn_mut(), &file, false, None).unwrap();
    assert_eq!(rows(&mut db)[0].decision, None);
    assert_eq!(amounts(&db), (150_000, 80_000));
}
