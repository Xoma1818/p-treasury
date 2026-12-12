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

fn with_rule(file: &Path) -> Storage {
    let mut db = fixture(file, CARD);
    let first = &rows(&mut db)[0];
    save_choice(db.conn_mut(), choice(first, &[])).unwrap();
    statement(
        file,
        &format!("Карта;04.10.2026;400;RUB;Переводы;{CARD};Да\n"),
    );
    db
}

fn manual_credit(db: &mut Storage, payee: &str, own: bool) -> String {
    let first_id = rows(db)[0].id.clone();
    let first = transactions::get(db.conn(), &first_id).unwrap();
    let id = transactions::create(
        db.conn(),
        &transactions::TxnInput {
            kind: "income".into(),
            date: "2026-10-04".into(),
            account_id: first.account_id,
            amount: 40_000,
            category_id: first.category_id,
            to_account_id: None,
            to_amount: None,
            payee: Some(payee.into()),
            note: None,
        },
    )
    .unwrap();
    if own {
        transactions::set_unpaired_own_transfer(db.conn(), &id, true).unwrap();
    }
    id
}

fn reviewed(
    db: &mut Storage,
    file: &Path,
    preview: &csv_import::Preview,
    overrides: &csv_import::TransferOverrides,
    link: Option<&str>,
) -> crate::Result<import_log::Saved> {
    let decisions = link
        .map(|id| {
            (
                2,
                csv_import::BankImportDecision::Link {
                    transaction_id: id.to_owned(),
                },
            )
        })
        .into_iter()
        .collect();
    csv_import::import_reviewed(
        db.conn_mut(),
        file,
        false,
        None,
        None,
        csv_import::BankReview {
            expected_plan: preview.bank_plan_digest.as_deref(),
            restore_archived_accounts: false,
            decisions: &decisions,
            overrides,
        },
    )
}

#[test]
fn owner_conflict_includes_manual_own_and_never_automatically_links_or_adds() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("card.csv");
    let mut db = with_rule(&file);
    settings::set(db.conn(),"bank_transfer_settings",r#"{"toOwnBank":true,"toMarketplace":true,"toPeople":true,"fromOwnBank":false,"fromPeople":true}"#).unwrap();
    let id = manual_credit(&mut db, CARD, true);
    let preview = csv_import::preview(db.conn(), &file, None).unwrap();
    assert_eq!((preview.linked, preview.doubtful), (0, 1));
    assert_eq!(preview.rows[0].owner_source, Some(OwnerSource::Ask));
    assert_eq!(preview.matches[&2][0].id, id);
    assert!(preview.matches[&2][0].unpaired_own_transfer);
    let before = import_log::history(db.conn(), 10).unwrap();
    assert!(reviewed(&mut db, &file, &preview, &BTreeMap::new(), None).is_err());
    assert_eq!(before, import_log::history(db.conn(), 10).unwrap());
    assert_eq!(amounts(&db), (100_000, 30_000));
    let batch = reviewed(&mut db, &file, &preview, &BTreeMap::new(), Some(&id)).unwrap();
    assert_eq!((batch.added, batch.linked), (0, 1));
    assert!(
        transactions::get(db.conn(), &id)
            .unwrap()
            .unpaired_own_transfer
    );
    assert_eq!(amounts(&db), (100_000, 30_000));
    let linked = &rows(&mut db)[0];
    assert_eq!(linked.id, id);
    assert_eq!(
        (linked.decision, linked.decision_source),
        (Some(true), Some("manual"))
    );
    assert_eq!(
        bank_analytics::sums(db.conn(), &Default::default(), true)
            .unwrap()
            .sums
            .income,
        30_000
    );
    assert_eq!(import_log::undo(db.conn(), &batch.import_id).unwrap(), 0);
    assert!(
        transactions::get(db.conn(), &id)
            .unwrap()
            .unpaired_own_transfer
    );
    assert_eq!(amounts(&db), (100_000, 30_000));
    assert!(!db
        .conn()
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM transfer_decisions WHERE transaction_id=?1)",
            [&id],
            |r| r.get::<_, bool>(0)
        )
        .unwrap());
}

#[test]
fn undo_legacy_own_link_keeps_a_subsequent_manual_income() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("card.csv");
    let mut db = with_rule(&file);
    let id = manual_credit(&mut db, "Ручной платёж", true);
    let overrides = [(2, csv_import::UNPAIRED_OWN.to_string())].into();
    let preview =
        csv_import::preview_with_transfers(db.conn(), &file, None, None, &overrides).unwrap();
    let batch = reviewed(&mut db, &file, &preview, &overrides, Some(&id)).unwrap();
    // В схеме 42 привязка снимала состояние только для отметки «Свой».
    // В снимке ещё не было нового ответа и источника решения.
    let c = db.conn();
    assert_eq!(
        c.execute(
            "UPDATE import_converts SET attached_json=json_remove(attached_json,'$.linkedOwner','$.ownerSource')
             WHERE transaction_id=?1 AND import_id=?2",
            rusqlite::params![id, batch.import_id],
        ).unwrap(), 1
    );
    transactions::set_unpaired_own_transfer(c, &id, false).unwrap();
    assert_eq!(import_log::undo(c, &batch.import_id).unwrap(), 0);
    assert!(!transactions::get(c, &id).unwrap().unpaired_own_transfer);
    assert_eq!(amounts(&db), (100_000, 70_000));
}

#[test]
fn undo_owner_link_keeps_later_amount_note_and_tag() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("card.csv");
    for own in [false, true] {
        let mut db = with_rule(&file);
        let id = manual_credit(&mut db, "Ручной платёж", false);
        let owner = if own { csv_import::UNPAIRED_OWN } else { "" };
        let overrides = [(2, owner.to_string())].into();
        let preview =
            csv_import::preview_with_transfers(db.conn(), &file, None, None, &overrides).unwrap();
        let linked = reviewed(&mut db, &file, &preview, &overrides, Some(&id)).unwrap();
        assert_eq!((linked.added, linked.linked), (0, 1));
        let old = transactions::get(db.conn(), &id).unwrap();
        assert_eq!(old.unpaired_own_transfer, own);
        transactions::update(
            db.conn(),
            &id,
            &transactions::TxnInput {
                kind: old.kind,
                account_id: old.account_id,
                category_id: old.category_id,
                date: old.date,
                amount: 45_000,
                payee: old.payee,
                note: Some("Уточнено после загрузки".into()),
                to_account_id: None,
                to_amount: None,
            },
        )
        .unwrap();
        crate::tags::set_for(db.conn(), &id, &["проверено".into()]).unwrap();
        assert_eq!(amounts(&db), (105_000, if own { 30_000 } else { 75_000 }));
        assert_eq!(import_log::undo(db.conn(), &linked.import_id).unwrap(), 0);
        let current = transactions::get(db.conn(), &id).unwrap();
        assert_eq!(current.amount, 45_000);
        assert_eq!(current.note.as_deref(), Some("Уточнено после загрузки"));
        assert_eq!(current.payee.as_deref(), Some("Ручной платёж"));
        assert_eq!(
            crate::tags::names_of(db.conn(), &id).unwrap(),
            ["проверено"]
        );
        assert!(!current.unpaired_own_transfer);
        assert_eq!(amounts(&db), (105_000, 75_000));
        let links: i64 = db
            .conn()
            .query_row(
                "SELECT (SELECT count(*) FROM transfer_decisions WHERE transaction_id=?1)
                    +(SELECT count(*) FROM import_links WHERE transaction_id=?1)
                    +(SELECT count(*) FROM import_converts WHERE transaction_id=?1)",
                [&id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(links, 0);
    }
}

#[test]
fn receipt_and_refunded_purchase_require_review_but_cannot_be_linked_as_own() {
    use crate::{receipts, refunds};
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("debit.csv");
    let mut db = with_rule(&file);
    let account = rows(&mut db)[0].account_id.clone();
    let category: String = db
        .conn()
        .query_row(
            "SELECT id FROM categories WHERE kind='expense' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    receipts::create(
        db.conn_mut(),
        &receipts::ReceiptInput {
            date: "2026-10-04".into(),
            account_id: account.clone(),
            payee: Some("Чек".into()),
            note: None,
            total: 40_000,
            parts: [15_000, 25_000]
                .into_iter()
                .map(|amount| receipts::PartInput {
                    amount,
                    category_id: category.clone(),
                    note: None,
                })
                .collect(),
            tags: vec![],
            event_id: None,
        },
    )
    .unwrap();
    let purchase = transactions::create(
        db.conn(),
        &transactions::TxnInput {
            kind: "expense".into(),
            date: "2026-10-04".into(),
            account_id: account.clone(),
            amount: 40_000,
            category_id: Some(category),
            payee: Some("Покупка".into()),
            note: None,
            to_account_id: None,
            to_amount: None,
        },
    )
    .unwrap();
    refunds::create(
        db.conn(),
        &refunds::RefundInput {
            of: purchase.clone(),
            date: "2026-10-05".into(),
            amount: 10_000,
            account_id: None,
            in_purchase_month: true,
            note: None,
        },
    )
    .unwrap();
    statement(
        &file,
        "Карта;04.10.2026;-400;RUB;Переводы;Перевод на карту *1234;Да\n",
    );
    let overrides = [(2, csv_import::UNPAIRED_OWN.to_string())].into();
    let preview =
        csv_import::preview_with_transfers(db.conn(), &file, None, None, &overrides).unwrap();
    assert_eq!((preview.linked, preview.doubtful), (0, 1));
    let matches = &preview.matches[&2];
    assert_eq!(matches.len(), 2);
    assert!(matches.iter().any(|side| side.parts == 2));
    assert!(matches.iter().any(|side| side.id == purchase));
    assert!(matches
        .iter()
        .all(|side| side.link_blocked_reason.is_some()));
    let before = import_log::history(db.conn(), 10).unwrap();
    for link in [
        None,
        Some("unknown"),
        Some(matches[0].id.as_str()),
        Some(matches[1].id.as_str()),
    ] {
        assert!(reviewed(&mut db, &file, &preview, &overrides, link).is_err());
        assert_eq!(before, import_log::history(db.conn(), 10).unwrap());
        assert_eq!(
            accounts::balance(db.conn(), &account, None).unwrap(),
            -10_000
        );
        assert_eq!(
            refunds::info(db.conn(), &purchase, None).unwrap().refunded,
            10_000
        );
        let sums = transactions::sum_filter(db.conn(), &Default::default()).unwrap();
        assert_eq!((sums.income, sums.expense), (30_000, 70_000));
    }
}

#[test]
fn manual_link_records_the_answer_and_undo_restores_the_original_absence() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("card.csv");
    let mut db = with_rule(&file);
    let id = manual_credit(&mut db, "Ручной платёж", false);
    settings::set(db.conn(),"bank_transfer_settings",r#"{"toOwnBank":true,"toMarketplace":true,"toPeople":true,"fromOwnBank":false,"fromPeople":true}"#).unwrap();
    assert_eq!(amounts(&db), (100_000, 70_000));
    let ordinary = csv_import::preview(db.conn(), &file, None).unwrap();
    assert_eq!((ordinary.linked, ordinary.doubtful), (0, 1));
    let overrides = [(2, csv_import::UNPAIRED_OWN.to_string())].into();
    let preview =
        csv_import::preview_with_transfers(db.conn(), &file, None, None, &overrides).unwrap();
    let batch = reviewed(&mut db, &file, &preview, &overrides, Some(&id)).unwrap();
    assert_eq!((batch.added, batch.linked), (0, 1));
    let linked = &rows(&mut db)[0];
    assert_eq!(linked.id, id);
    assert_eq!(linked.decision, Some(true));
    assert_eq!(linked.decision_source, Some("manual"));
    assert_eq!(amounts(&db), (100_000, 30_000));
    assert_eq!(
        bank_analytics::sums(db.conn(), &Default::default(), true)
            .unwrap()
            .sums
            .income,
        30_000
    );
    import_log::undo(db.conn(), &batch.import_id).unwrap();
    assert_eq!(amounts(&db), (100_000, 70_000));
    let marked = |db: &Storage| {
        db.conn()
            .query_row(
                "SELECT count(*) FROM transfer_decisions WHERE transaction_id=?1",
                [&id],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
    };
    assert_eq!(marked(&db), 0);
    db.conn()
        .execute(
            "INSERT INTO transfer_decisions(transaction_id,account_id)
        SELECT id,account_id FROM transactions WHERE id=?1",
            [&id],
        )
        .unwrap();
    let preview =
        csv_import::preview_with_transfers(db.conn(), &file, None, None, &overrides).unwrap();
    assert!(reviewed(&mut db, &file, &preview, &overrides, Some(&id)).is_err());
    assert_eq!(marked(&db), 1);
    assert_eq!(amounts(&db), (100_000, 70_000));
}

#[test]
fn undo_conversion_restores_automatic_owner_and_bank_settings() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("card.csv");
    let mut db = with_rule(&file);
    csv_import::import(db.conn_mut(), &file, false, None).unwrap();
    let original = &rows(&mut db)[0];
    assert_eq!(original.decision_source, Some("rule"));
    let other = accounts::create(
        db.conn(),
        &accounts::tests::input("Резерв", "debit", "RUB", 0),
    )
    .unwrap();
    let overrides = [(2, other.clone())].into();
    let preview =
        csv_import::preview_with_transfers(db.conn(), &file, None, None, &overrides).unwrap();
    assert_eq!(preview.to_transfers, 1);
    let conversion = reviewed(&mut db, &file, &preview, &overrides, None).unwrap();
    assert_eq!(accounts::balance(db.conn(), &other, None).unwrap(), -40_000);
    assert!(rows(&mut db).iter().all(|row| row.id != original.id));
    import_log::undo(db.conn(), &conversion.import_id).unwrap();
    assert_eq!(accounts::balance(db.conn(), &other, None).unwrap(), 0);
    assert_eq!(
        accounts::balance(db.conn(), &original.account_id, None).unwrap(),
        100_000
    );
    let restored = &rows(&mut db)[0];
    assert_eq!(restored.id, original.id);
    assert_eq!(restored.decision, Some(true));
    assert_eq!(restored.decision_source, Some("rule"));
    assert_eq!(
        transactions::sum_filter(db.conn(), &Default::default())
            .unwrap()
            .income,
        30_000
    );
}

#[test]
fn undo_merge_restores_original_payee_and_owner_source() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("card.csv");
    let mut db = with_rule(&file);
    csv_import::import(db.conn_mut(), &file, false, None).unwrap();
    let original = &rows(&mut db)[0];
    db.conn()
        .execute(
            "UPDATE transactions SET payee='Название в журнале' WHERE id=?1",
            [&original.id],
        )
        .unwrap();
    statement(
        &file,
        "Резерв;04.10.2026;-400;RUB;Переводы;Перевод на карту *1234;Да\n",
    );
    let other = csv_import::import(db.conn_mut(), &file, false, None).unwrap();
    let suggestion = &import_log::suggestions(db.conn()).unwrap()[0];
    assert_eq!(suggestion.old.id, original.id);
    import_log::accept(db.conn(), &suggestion.id).unwrap();
    assert!(rows(&mut db).iter().all(|row| row.id != original.id));
    import_log::undo(db.conn(), &other.import_id).unwrap();
    let restored = &rows(&mut db)[0];
    assert_eq!(restored.id, original.id);
    assert_eq!(restored.payee, CARD);
    assert_eq!(restored.decision, Some(true));
    assert_eq!(restored.decision_source, Some("rule"));
    assert!(restored.can_remember);
    assert_eq!(
        accounts::balance(db.conn(), &original.account_id, None).unwrap(),
        100_000
    );
}

#[test]
fn only_unambiguous_counterparty_details_match_the_direction() {
    for (payee, income) in [
        ("Перевод с карты *1234", true),
        ("Перевод на карту *1234", false),
        ("Перевод по СБП от +7 (000) 000-00-00", true),
        ("Перевод по СБП на номер +7 (000) 000-00-00", false),
    ] {
        assert!(!ask_only(payee, "Переводы", income));
        assert!(ask_only(payee, "Переводы", !income));
    }
    for payee in [
        "Перевод по СБП карта *1234",
        "Перевод с карты *9999 на карту *1234",
        "Перевод по номеру телефона +7 (000) 000-00-00",
    ] {
        assert!(ask_only(payee, "Переводы", true));
        assert!(ask_only(payee, "Переводы", false));
    }
}

#[test]
fn own_card_and_unrelated_category_save_only_hints() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("ask.csv");
    for (category, payee, sign) in [
        ("Переводы", "Перевод с карты *1234", "-"),
        ("Переводы", "Перевод на карту *1234", ""),
        ("Прочее", CARD, ""),
    ] {
        let mut db = Storage::open_in_memory().unwrap();
        categories::seed_defaults(db.conn()).unwrap();
        let import = |db: &mut Storage, day, amount| {
            statement(
                &file,
                &format!("Карта;0{day}.10.2026;{sign}{amount};RUB;{category};{payee};Да\n"),
            );
            csv_import::import(db.conn_mut(), &file, false, None).unwrap();
        };
        import(&mut db, 1, 100);
        let item = &rows(&mut db)[0];
        assert!(item.ask_only);
        save_choice(db.conn_mut(), choice(item, &[])).unwrap();
        assert!(list_rules(db.conn()).unwrap()[0].ask_only);
        import(&mut db, 2, 400);
        let next = &rows(&mut db)[0];
        assert!(next
            .rule
            .as_ref()
            .is_some_and(|rule| rule.ask_only && rule.own));
        assert_eq!(next.decision, None);
        let sums = transactions::sum_filter(db.conn(), &Default::default()).unwrap();
        assert_eq!(
            (sums.income, sums.expense),
            if sign.is_empty() {
                (40_000, 0)
            } else {
                (0, 40_000)
            }
        );
    }
}

#[test]
fn undo_conversion_restores_both_sources_after_absorbing_another_import() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("card.csv");
    let mut db = with_rule(&file);
    csv_import::import(db.conn_mut(), &file, false, None).unwrap();
    let credit = &rows(&mut db)[0];
    statement(
        &file,
        "Резерв;04.10.2026;-400;RUB;Переводы;Перевод на карту *1234;Да\n",
    );
    csv_import::import(db.conn_mut(), &file, false, None).unwrap();
    let debit = rows(&mut db)
        .into_iter()
        .find(|row| row.amount < 0)
        .unwrap();
    apply(db.conn_mut(), &debit.id, &debit.revision, Some(false)).unwrap();
    db.conn().execute(
        "INSERT INTO import_batches(id,created_at,origin,file_name) VALUES('combine','','manual','pair.csv')",
        [],
    ).unwrap();
    import_log::convert_to_transfer(
        db.conn(),
        "combine",
        &debit.id,
        transactions::TxnInput {
            kind: "transfer".into(),
            date: debit.date.clone(),
            account_id: debit.account_id.clone(),
            amount: 40_000,
            category_id: None,
            to_account_id: Some(credit.account_id.clone()),
            to_amount: Some(40_000),
            payee: None,
            note: None,
        },
        Some(&credit.id),
    )
    .unwrap();
    assert!(rows(&mut db)
        .iter()
        .all(|row| row.id != debit.id && row.id != credit.id));
    import_log::undo(db.conn(), "combine").unwrap();
    let restored = rows(&mut db);
    let incoming = restored.iter().find(|row| row.id == credit.id).unwrap();
    let outgoing = restored.iter().find(|row| row.id == debit.id).unwrap();
    assert_eq!(
        (incoming.decision, incoming.decision_source),
        (Some(true), Some("rule"))
    );
    assert_eq!(
        (outgoing.decision, outgoing.decision_source),
        (Some(false), Some("manual"))
    );
    let sums = transactions::sum_filter(db.conn(), &Default::default()).unwrap();
    assert_eq!((sums.income, sums.expense), (30_000, 40_000));
    assert_eq!(
        accounts::balance(db.conn(), &credit.account_id, None).unwrap(),
        100_000
    );
    assert_eq!(
        accounts::balance(db.conn(), &debit.account_id, None).unwrap(),
        -40_000
    );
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
