use super::*;
use crate::{
    accounts, bank_analytics, categories, csv_import, reconciliation, storage::Storage, undo,
};
use std::path::Path;

fn statement(path: &Path) -> (Storage, Input) {
    let mut db = Storage::open_in_memory().unwrap();
    let c = db.conn_mut();
    categories::seed_defaults(c).unwrap();
    let account =
        accounts::create(c, &accounts::tests::input("Карта", "debit", "RUB", 200_000)).unwrap();
    std::fs::write(
        path,
        "Имя счёта;Дата операции;Сумма операции;Валюта операции;Категория;Описание;Учёт в аналитике\n\
         Карта;03.10.2026;-500,51;RUB;Продукты;Магазин А;Да\n\
         Карта;04.10.2026;-400,84;RUB;Продукты;Магазин Б;Да\n\
         Карта;05.10.2026;-50,40;RUB;Переводы;Ирина А.;Да\n\
         Карта;03.11.2026;100,21;RUB;Продукты;Магазин А;Нет\n\
         Карта;04.11.2026;40,19;RUB;Продукты;Магазин Б;Нет\n",
    )
    .unwrap();
    assert_eq!(csv_import::import(c, path, false, None).unwrap().added, 5);
    let input = Input {
        from: "2026-10-01".into(),
        to: "2026-10-31".into(),
        accounts: vec![account],
        without_transfers: false,
        currency: "RUB".into(),
        whole: false,
        other: None,
        expense: 81_135,
        income: 0,
    };
    (db, input)
}

fn both(c: &Connection, input: &Input) -> Vec<String> {
    let view = preview(c, input.clone(), vec![]).unwrap();
    assert_eq!(view.refunds.len(), 2);
    view.refunds.into_iter().map(|r| r.id).collect()
}

fn marks(c: &Connection) -> Vec<(String, bool)> {
    c.prepare("SELECT transaction_id,included FROM operation_inclusion ORDER BY transaction_id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[test]
fn both_bank_cards_share_one_snapshot_and_have_independent_precision() {
    let dir = tempfile::tempdir().unwrap();
    let (mut db, mut input) = statement(&dir.path().join("cards.csv"));
    let c = db.conn_mut();
    let ids = both(c, &input);
    let changes = c.total_changes();
    input.other = Some(super::super::CardTotals {
        whole: true,
        expense: 76_000,
        income: 0,
    });
    let q = preview(c, input.clone(), ids.clone()).unwrap();
    assert_eq!((q.result.expense_gap, q.after_gap), (14_040, 0));
    let other = q.other.unwrap();
    assert_eq!((other.expense_gap, other.income_gap), (14_100, 0));
    assert_eq!(q.other_after_gap, Some(0));
    assert!(other.hints.iter().any(|h| h.matches));
    input.other.as_mut().unwrap().expense += 1;
    assert!(preview(c, input.clone(), ids.clone()).is_err());
    input.other.as_mut().unwrap().whole = false;
    let exact = preview(c, input.clone(), ids.clone()).unwrap();
    assert_eq!(exact.other_after_gap, Some(94));
    assert!(confirm(c, input.clone(), ids.clone(), &q.revision, None).is_err());
    input.other.as_mut().unwrap().income = -1;
    assert!(preview(c, input, ids).is_err());
    assert_eq!(changes, c.total_changes());
}

#[test]
fn two_corrections_share_one_undo_and_survive_duplicate_import() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("пример.csv");
    let (mut db, input) = statement(&path);
    let c = db.conn_mut();
    let account = &input.accounts[0];
    let changes = c.total_changes();
    let ids = both(c, &input);
    let q = preview(c, input.clone(), ids.clone()).unwrap();
    assert_eq!(q.with_transfers.expense, 95_175);
    assert_eq!(q.without_transfers.expense, 90_135);
    assert_eq!(q.with_transfers.after_expense, 81_135);
    assert_eq!(q.without_transfers.after_expense, 76_095);
    assert_eq!((q.result.expense_gap, q.after_gap), (14_040, 0));
    assert!(q.refunds.iter().all(|r| r.bank_flag == Some(false)
        && r.reason.contains("Банк исключил")
        && r.ids.len() == 2
        && r.purchase_date.starts_with("2026-10")
        && r.date.starts_with("2026-11")));
    let alternative = Input {
        without_transfers: true,
        whole: true,
        expense: 76_000,
        ..input.clone()
    };
    let other = preview(c, alternative, ids.clone()).unwrap();
    assert_eq!((other.result.expense, other.after_gap), (90_100, 0));
    assert_eq!(c.total_changes(), changes);
    assert!(marks(c).is_empty());
    let mut journal = undo::Journal::default();
    journal
        .record(c, "Возвраты", |c| {
            confirm(c, input.clone(), ids.clone(), &q.revision, None)
        })
        .unwrap();
    let changed = c.total_changes();
    assert!(confirm(c, input.clone(), ids, &q.revision, None).is_err());
    assert_eq!(csv_import::import(c, &path, false, None).unwrap().added, 0);
    assert_eq!(c.total_changes(), changed);
    assert_eq!(marks(c).len(), 2);
    assert_eq!(
        accounts::balance(c, account, Some(&input.to)).unwrap(),
        104_825
    );
    assert_eq!(accounts::balance(c, account, None).unwrap(), 118_865);
    let journal_totals = |from: &str, to: &str| {
        let filter = crate::transactions::Filter {
            date_from: Some(from.into()),
            date_to: Some(to.into()),
            ..Default::default()
        };
        let sums = bank_analytics::sums(c, &filter, true).unwrap().sums;
        (sums.expense, sums.income)
    };
    assert_eq!(journal_totals(&input.from, &input.to), (81_135, 0));
    assert_eq!(journal_totals("2026-11-01", "2026-11-30"), (0, 0));
    assert_eq!(journal.undo(c).unwrap().as_deref(), Some("Возвраты"));
    assert!(marks(c).is_empty());
    assert_eq!(journal_totals(&input.from, &input.to), (95_175, 0));
    journal.redo(c).unwrap();
    assert_eq!(journal_totals(&input.from, &input.to), (81_135, 0));
    assert_eq!(accounts::balance(c, account, None).unwrap(), 118_865);
}

#[test]
fn stale_wrong_scope_and_failed_second_write_preserve_both_initial_decisions() {
    let dir = tempfile::tempdir().unwrap();
    let (mut db, input) = statement(&dir.path().join("пример.csv"));
    let c = db.conn_mut();
    let ids = both(c, &input);
    bank_inclusion::set(c, &ids[0], None, Some(false)).unwrap();
    let original = marks(c);
    let q = preview(c, input.clone(), ids.clone()).unwrap();
    assert!(q.refunds[0].reason.contains("вручную"));
    assert_eq!(q.refunds[0].bank_flag, Some(false));
    for selection in [
        vec![],
        vec![ids[0].clone(), ids[0].clone()],
        vec![ids[0].clone(), q.refunds[0].purchase_id.clone()],
        vec![ids[0].clone()],
    ] {
        assert!(confirm(c, input.clone(), selection, &q.revision, None).is_err());
    }
    let different = Input {
        from: "2026-11-01".into(),
        to: "2026-11-30".into(),
        ..input.clone()
    };
    assert!(confirm(c, different, ids.clone(), &q.revision, None).is_err());
    c.execute(
        "UPDATE transactions SET payee='Правка' WHERE id=?1",
        [&ids[1]],
    )
    .unwrap();
    assert!(confirm(c, input.clone(), ids.clone(), &q.revision, None).is_err());
    assert_eq!(marks(c), original);
    let fresh = preview(c, input.clone(), ids.clone()).unwrap();
    c.execute_batch(
        "CREATE TRIGGER reject_second BEFORE INSERT ON operation_inclusion
         WHEN EXISTS(SELECT 1 FROM operation_inclusion WHERE included=1)
         BEGIN SELECT RAISE(ABORT,'отказ второй записи'); END;",
    )
    .unwrap();
    let error = confirm(c, input.clone(), ids, &fresh.revision, None).unwrap_err();
    assert!(error.to_string().contains("отказ второй записи"));
    assert_eq!(marks(c), original);
    assert_eq!(
        accounts::balance(c, &input.accounts[0], None).unwrap(),
        118_865
    );
    let unchanged = preview(c, input, vec![]).unwrap();
    assert_eq!(unchanged.result.expense, 95_175);
    assert_eq!(unchanged.refunds.len(), 2);
}

#[test]
fn matching_sum_cannot_link_a_credit_or_override_an_excluded_purchase() {
    let dir = tempfile::tempdir().unwrap();
    let (mut db, input) = statement(&dir.path().join("пример.csv"));
    let c = db.conn_mut();
    let ids = both(c, &input);
    // У зачисления прежние реквизиты и та же сумма. Связи с покупкой уже нет.
    c.execute(
        "UPDATE transactions SET refund_of=NULL, count_date=NULL WHERE id=?1",
        [&ids[0]],
    )
    .unwrap();
    let q = preview(c, input.clone(), vec![]).unwrap();
    assert_eq!(q.refunds.len(), 1);
    assert_eq!(q.refunds[0].id, ids[1]);
    assert!(!q.result.hints.iter().any(|h| h.matches));
    assert!(preview(c, input.clone(), ids.clone()).is_err());
    bank_inclusion::set(c, &q.refunds[0].purchase_id, None, Some(false)).unwrap();
    let blocked = preview(c, input.clone(), vec![]).unwrap();
    assert_eq!(
        blocked.refunds[0].blocked,
        Some("Сама покупка исключена вручную.")
    );
    let existing = marks(c);
    assert!(preview(c, input, vec![ids[1].clone()]).is_err());
    assert_eq!(marks(c), existing);
    assert_eq!(existing, vec![(q.refunds[0].purchase_id.clone(), false)]);
}

#[test]
fn reconciled_purchase_requires_consent_before_any_refund_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let (mut db, input) = statement(&dir.path().join("пример.csv"));
    let c = db.conn_mut();
    let account = &input.accounts[0];
    let checked = reconciliation::preview(c, account, &input.to).unwrap();
    reconciliation::complete(c, account, &input.to, 104_825, &checked.revision).unwrap();
    let ids = both(c, &input);
    let q = preview(c, input.clone(), ids.clone()).unwrap();
    let error = confirm(c, input.clone(), ids.clone(), &q.revision, None)
        .unwrap_err()
        .to_string();
    assert!(error.starts_with("KAZNA_RECONCILED|") && error.ends_with("|2|2026-10-31"));
    assert!(marks(c).is_empty());
    assert!(!reconciliation::list(c).unwrap()[0].stale);
    confirm(c, input, ids, &q.revision, error.split('|').nth(1)).unwrap();
    assert_eq!(marks(c).len(), 2);
    assert!(!reconciliation::list(c).unwrap()[0].stale);
}

#[test]
fn split_purchase_uses_its_rate_and_credited_card_keeps_the_actual_date() {
    let mut db = Storage::open_in_memory().unwrap();
    let c = db.conn_mut();
    c.execute_batch(
        "INSERT INTO accounts(id,name,type,currency_code,opening_date,created_at,updated_at)
         VALUES ('a','Списание','debit','USD','2026-01-01','x','x'),
                ('b','Возврат','debit','USD','2026-01-01','x','x');
         INSERT INTO import_batches(id,created_at,origin,file_name) VALUES('i','2026-03-01','manual','example.csv');
         INSERT INTO categories(id,name,kind,created_at,updated_at) VALUES('cat','Еда','expense','x','x');
         INSERT INTO transactions(id,type,date,account_id,amount,refund,refund_of,split_id,import_id,category_id,created_at,updated_at)
         VALUES ('p1','expense','2026-01-15','a',51,0,NULL,'s','i','cat','x','x'),
                ('p2','expense','2026-01-15','a',50,0,NULL,'s','i','cat','x','x'),
                ('r1','income','2026-02-01','b',11,1,'p2',NULL,'i','cat','x','x'),
                ('r2','income','2026-02-02','b',11,1,'p1',NULL,'i','cat','x','x');
         INSERT INTO bank_leg_versions(transaction_id,account_id,import_id,bank_date,signed_amount,category,in_analytics)
         VALUES ('p1','a','i','2026-01-15',-101,'Еда',1),('r1','b','i','2026-02-01',11,'Еда',NULL),
                ('r2','b','i','2026-02-02',11,'Еда',0);",
    )
    .unwrap();
    let input = Input {
        from: "2026-01-01".into(),
        to: "2026-01-31".into(),
        accounts: vec!["a".into()],
        without_transfers: false,
        currency: "RUB".into(),
        whole: false,
        other: None,
        expense: 7_150,
        income: 0,
    };
    let ids = both(c, &input);
    assert!(preview(c, input.clone(), ids.clone()).is_err());
    assert!(marks(c).is_empty());
    currencies::set_rate(c, "2026-01-15", "USD", "RUB", "90.5").unwrap();
    currencies::set_rate(c, "2026-02-01", "USD", "RUB", "100").unwrap();
    let q = preview(c, input.clone(), ids.clone()).unwrap();
    assert_eq!(q.result.unknown, 1);
    assert!(q.refunds[0].reason.contains("нет отметки"));
    assert_eq!(q.refunds[0].ids.len(), 3);
    assert_eq!(q.refunds[0].after, 79);
    // 101 × 90,5 = 9 140,5 → 9 141. 79 × 90,5 = 7 149,5 → 7 150.
    assert_eq!(
        (q.result.expense, q.with_transfers.after_expense),
        (9_141, 7_150)
    );
    confirm(c, input.clone(), ids, &q.revision, None).unwrap();
    let updated = preview(c, input, vec![]).unwrap();
    assert_eq!((updated.result.unknown, updated.result.expense_gap), (0, 0));
    assert_eq!(accounts::balance(c, "a", None).unwrap(), -101);
    assert_eq!(accounts::balance(c, "b", Some("2026-01-31")).unwrap(), 0);
    assert_eq!(accounts::balance(c, "b", None).unwrap(), 22);
}
