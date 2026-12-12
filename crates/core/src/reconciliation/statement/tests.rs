use super::*;
use crate::accounts::tests::input;
use crate::reconciliation::list;
use crate::storage::Storage;
use crate::transactions::TxnInput;
use crate::undo::Journal;
use crate::{categories, csv_import, invest, transactions};
use std::path::Path;

const HEADER: &str = "Имя счёта;Дата операции;Сумма операции;Валюта операции;Категория;Описание;Округление;Сумма операции с округлением;Учёт в аналитике\n";

fn fixture(c: &mut Connection, file: &Path) -> StatementInput {
    categories::seed_defaults(c).unwrap();
    std::fs::write(
        file,
        format!(
            "{HEADER}\
        Карта;04.03.2024;13,44;RUB;Супермаркеты;Магазин;;;Да\n\
        Карта;03.03.2024;-153,03;RUB;Супермаркеты;Магазин;4,97;-158;Да\n\
        Вклад;02.03.2024;135;RUB;Переводы;Себе из другого банка;;;Нет\n"
        ),
    )
    .unwrap();
    let saved = csv_import::import(c, file, false, None).unwrap();
    assert_eq!((saved.added, saved.statement_accounts.len()), (4, 2));
    assert_eq!(accounts::list(c, false).unwrap().len(), 3); // ещё брокер — только назначение
    let mut rows = Vec::new();
    for (name, day, value) in [
        ("Карта", "2024-03-04", 908),
        ("Вклад", "2024-03-02", 13_500),
    ] {
        let info = saved
            .statement_accounts
            .iter()
            .find(|s| accounts::get(c, &s.account_id).unwrap().name == name)
            .unwrap();
        assert_eq!(info.date, day);
        rows.push(item(&info.account_id, day, Some(value)));
    }
    StatementInput {
        import_id: Some(saved.import_id),
        rows,
    }
}

fn item(id: &str, date: &str, actual_balance: Option<i64>) -> StatementItem {
    StatementItem {
        account_id: id.into(),
        date: date.into(),
        actual_balance,
        revision: None,
        full_history: false,
        action: None,
    }
}

fn approve(c: &mut Connection, planned: &mut StatementInput) -> Vec<StatementRow> {
    let rows = statement_preview(c, planned.clone()).unwrap();
    for (item, row) in planned.rows.iter_mut().zip(&rows) {
        item.revision = Some(row.revision.clone());
        if row.actual_balance.is_some() {
            item.action = Some(if row.suggested_opening.is_some() {
                item.full_history = true;
                StatementAction::SetOpening
            } else {
                StatementAction::Confirm
            });
        }
    }
    rows
}

#[test]
fn import_scope_and_opening_are_separate_undoable_steps() {
    let mut db = Storage::open_in_memory().unwrap();
    let c = db.conn_mut();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("выписка.csv");
    let mut plan = fixture(c, &file);
    let card = plan.rows[0].account_id.clone();
    let rows = approve(c, &mut plan);
    let a = &rows[0];
    assert_eq!(
        (a.debited, a.refunds, a.transfers_out, a.roundings),
        (15_303, 1_344, 497, 497)
    );
    assert_eq!((a.balance, a.suggested_opening), (-14_456, Some(15_364)));
    assert_eq!(
        (rows[1].credited, rows[1].transfers_in, rows[1].difference),
        (0, 13_500, Some(0))
    );
    assert_eq!(accounts::get(c, &card).unwrap().opening_balance, 0);
    let mut journal = Journal::default();
    journal
        .record(c, "Сверка", |c| complete_statement(c, plan.clone()))
        .unwrap();
    assert_eq!(accounts::balance(c, &card, None).unwrap(), 908);
    assert_eq!(list(c).unwrap().len(), 2);
    assert!(complete_statement(c, plan.clone()).is_err());
    assert_eq!(journal.undo(c).unwrap().as_deref(), Some("Сверка"));
    assert_eq!(accounts::balance(c, &card, None).unwrap(), -14_456);
    assert!(list(c).unwrap().is_empty());
    journal.redo(c).unwrap();
    assert_eq!(accounts::balance(c, &card, None).unwrap(), 908);
    let before = c.total_changes();
    let repeat = csv_import::import(c, &file, false, None).unwrap();
    assert!(repeat.import_id.is_empty());
    assert_eq!((repeat.added, repeat.statement_accounts.len()), (0, 2));
    assert_eq!(c.total_changes(), before);
    let mut confirm = plan.clone();
    confirm.import_id = None;
    approve(c, &mut confirm);
    complete_statement(c, confirm.clone()).unwrap();
    complete_statement(c, confirm).unwrap();
    assert_eq!(c.total_changes(), before);
    import_log::undo(c, plan.import_id.as_deref().unwrap()).unwrap();
    assert_eq!(accounts::balance(c, &card, None).unwrap(), 15_364);
    assert!(list(c).unwrap().iter().all(|r| r.stale));
    assert!(statement_preview(c, plan.clone()).is_err());
    assert!(complete_statement(c, plan).is_err());
}

#[test]
fn rejected_or_stale_batch_preserves_every_account_and_existing_operations() {
    let mut db = Storage::open_in_memory().unwrap();
    let c = db.conn_mut();
    let dir = tempfile::tempdir().unwrap();
    let mut plan = fixture(c, &dir.path().join("выписка.csv"));
    approve(c, &mut plan);
    let card = &plan.rows[0].account_id;
    let second = &plan.rows[1].account_id;
    let unchanged = |c: &mut Connection| {
        assert_eq!(accounts::get(c, card).unwrap().opening_balance, 0);
        assert_eq!(accounts::balance(c, card, None).unwrap(), -14_456);
        assert_eq!(accounts::balance(c, second, None).unwrap(), 13_500);
        assert!(list(c).unwrap().is_empty());
    };
    for i in 0..6 {
        let mut bad = plan.clone();
        match i {
            0 => bad.rows[0].full_history = false,
            1 => bad.rows[0].actual_balance = Some(0),
            2 => bad.rows[0].action = Some(StatementAction::Confirm),
            3 => bad.rows[1].revision = None,
            4 => bad.rows.push(plan.rows[1].clone()),
            _ => bad.import_id = None,
        }
        assert!(complete_statement(c, bad).is_err());
        unchanged(c);
    }
    c.execute_batch(
        "CREATE TRIGGER deny_second BEFORE INSERT ON account_reconciliations
         WHEN EXISTS (SELECT 1 FROM account_reconciliations)
         BEGIN SELECT RAISE(ABORT, 'second checkpoint'); END;",
    )
    .unwrap();
    assert!(complete_statement(c, plan.clone())
        .unwrap_err()
        .to_string()
        .contains("second checkpoint"));
    unchanged(c);
    c.execute_batch("DROP TRIGGER deny_second").unwrap();
    // У второго счёта та же сумма, но изменился состав проводок.
    accounts::record_adjustment(c, second, "2024-03-02", 1, None).unwrap();
    accounts::record_adjustment(c, second, "2024-03-02", -1, None).unwrap();
    assert!(complete_statement(c, plan.clone()).is_err());
    unchanged(c);
    accounts::record_adjustment(c, card, "2024-03-03", 1, None).unwrap();
    let updated = statement_preview(c, plan).unwrap();
    assert_eq!(updated[0].suggested_opening, None);
    assert_eq!((updated[0].balance, updated[0].adjustments), (-14_455, 1));
}

#[test]
fn native_currency_and_valuation_are_distinct_and_blank_is_not_zero() {
    let mut db = Storage::open_in_memory().unwrap();
    let c = db.conn_mut();
    let mut credit = input("Кредитная", "credit", "RUB", 9_000);
    credit.credit_limit = Some(100_000);
    let rub = accounts::create(c, &credit).unwrap();
    let usd = accounts::create(c, &input("Портфель", "investment", "USD", 0)).unwrap();
    let day = "2024-04-04";
    transactions::create(
        c,
        &TxnInput {
            kind: "transfer".into(),
            date: day.into(),
            account_id: rub.clone(),
            amount: 9_000,
            to_account_id: Some(usd.clone()),
            to_amount: Some(100),
            category_id: None,
            payee: None,
            note: None,
        },
    )
    .unwrap();
    invest::set_value(c, &usd, day, 3_000).unwrap();
    accounts::record_adjustment(c, &usd, "2024-04-05", -25, None).unwrap();
    let mut plan = StatementInput {
        import_id: None,
        rows: vec![item(&rub, day, Some(0)), item(&usd, day, None)],
    };
    let rows = approve(c, &mut plan);
    assert_eq!(
        (rows[0].transfers_out, rows[0].balance, rows[0].difference),
        (9_000, 0, Some(0))
    );
    assert_eq!(
        (rows[1].transfers_in, rows[1].balance, rows[1].after_date),
        (100, 100, 1)
    );
    assert_eq!(rows[1].difference, None);
    complete_statement(c, plan.clone()).unwrap();
    let checkpoints = list(c).unwrap();
    assert_eq!(checkpoints.len(), 1);
    assert_eq!(checkpoints[0].account_id, rub);
    plan.rows.remove(0);
    assert!(complete_statement(c, plan.clone()).is_err());
    plan.rows[0].actual_balance = Some(9_007_199_254_740_992);
    assert!(statement_preview(c, plan).is_err());
    assert_eq!(accounts::balance(c, &usd, None).unwrap(), 75);
    assert_eq!(invest::value_on(c, &usd, day).unwrap().0, 3_000);
}

#[test]
fn only_a_zero_without_rounding_or_rounded_debit_is_safe_to_omit() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("выписка.csv");
    for (amount, rounding, total, safe) in [
        ("0,00", "0", "0,00", true),
        ("-0", "", "", true),
        ("0", "2", "-2", false),
        ("0", "0", "-2", false),
        ("0", "?", "", false),
        ("ошибка", "0", "0", false),
    ] {
        let mut db = Storage::open_in_memory().unwrap();
        let c = db.conn_mut();
        categories::seed_defaults(c).unwrap();
        std::fs::write(
            &file,
            format!(
                "{HEADER}\
            Карта;04.03.2024;{amount};RUB;Прочее;Проверка;{rounding};{total};Нет\n\
            Карта;03.03.2024;-50;RUB;Супермаркеты;Магазин;;;Да\n"
            ),
        )
        .unwrap();
        let preview = csv_import::preview(c, &file, None).unwrap();
        assert_eq!((preview.valid, preview.errors), (1, 1));
        let saved = csv_import::import(c, &file, true, None).unwrap();
        let id = &saved.statement_accounts[0].account_id;
        let plan = StatementInput {
            import_id: Some(saved.import_id),
            rows: vec![item(id, "2024-03-04", Some(0))],
        };
        let row = statement_preview(c, plan).unwrap().remove(0);
        assert_eq!(row.balance, -5_000);
        assert_eq!(
            row.suggested_opening,
            safe.then_some(5_000),
            "{amount}/{rounding}/{total}"
        );
    }
}

#[test]
fn upgraded_accounts_never_infer_creation_from_a_new_import() {
    use crate::storage::{OpenOptions, MIGRATIONS};
    let dir = tempfile::tempdir().unwrap();
    let opts = OpenOptions {
        backup_dir: dir.path().join("backups"),
        keep_backups: 1,
    };
    let path = dir.path().join("old.db");
    let card = {
        let old = Storage::open_with(&path, &opts, &MIGRATIONS[..41]).unwrap();
        categories::seed_defaults(old.conn()).unwrap();
        accounts::create(old.conn(), &input("Карта", "debit", "RUB", 0)).unwrap()
    };
    let mut db = Storage::open(&path, &opts).unwrap();
    let c = db.conn_mut();
    let file = dir.path().join("первая.csv");
    std::fs::write(
        &file,
        format!("{HEADER}Карта;03.03.2024;-50;RUB;Супермаркеты;Магазин;;;Да\n"),
    )
    .unwrap();
    let saved = csv_import::import(c, &file, false, None).unwrap();
    assert_eq!(saved.statement_accounts[0].account_id, card);
    let mut plan = StatementInput {
        import_id: Some(saved.import_id),
        rows: vec![item(&card, "2024-03-04", Some(0))],
    };
    let preview = approve(c, &mut plan);
    assert_eq!(preview[0].suggested_opening, None);
    plan.rows[0].action = Some(StatementAction::SetOpening);
    plan.rows[0].full_history = true;
    assert!(complete_statement(c, plan).is_err());
    assert_eq!(accounts::get(c, &card).unwrap().opening_balance, 0);
    assert_eq!(accounts::balance(c, &card, None).unwrap(), -5_000);
    assert!(list(c).unwrap().is_empty());
}
