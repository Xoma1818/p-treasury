//! Независимая учебная выписка. Ни один номер карты не задаёт счёт.
use budget_core::{
    accounts, bank_analytics, categories, csv_import, storage::Storage, transactions,
};
use rusqlite::Connection;

const HEADER: &str = "Имя счёта;Номер карты;Дата операции;Сумма в валюте счёта;Валюта счёта;Статус;Категория по-умолчанию;Ваша категория;Описание;Учёт в аналитике\n";
const ROWS: &str = "Учебная карта;*1111;01.02.2026;-10,50;RUB;Ок;Переводы;Кафе;Учебный обед;Да
Учебная карта;*2222;01.02.2026;500;RUB;Ок;Пополнения;;Учебный доход;Да
Учебная карта;*1111;02.02.2026;-150;RUB;Ок;Переводы;;Между своими счетами;Да
Учебный резерв;*1111;02.02.2026;150;RUB;Ок;Переводы;;Между своими счетами;Нет
Учебная валюта;;02.02.2026;20;USD;Ок;Доход;;Учебное пополнение;Нет
Учебная карта;*1111;03.02.2026;-2,50;RUB;Отказ;Покупки;;Учебная покупка;Да
";

fn count(c: &Connection, table: &str) -> i64 {
    c.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

#[test]
fn discovers_three_accounts_and_reimports_confirmed_legs_without_moving_money() {
    let mut db = Storage::open_in_memory().unwrap();
    categories::seed_defaults(db.conn()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("accounts.csv");
    std::fs::write(&file, format!("{HEADER}{ROWS}")).unwrap();
    let p = csv_import::preview(db.conn(), &file, None).unwrap();
    assert_eq!(
        (
            p.rows.len(),
            p.analytics_rows,
            p.errors,
            p.planned_accounts.len()
        ),
        (5, 5, 0, 3)
    );
    assert!(!p.needs_fallback_account && !p.needs_transfer_choice);
    assert_eq!(count(db.conn(), "accounts"), 0);
    assert_eq!(p.rows[0].account_id, p.rows[1].account_id);
    assert_ne!(p.rows[0].account_id, p.rows[3].account_id);
    let card = p.rows[0].account_id.clone().unwrap();
    let reserve = p.rows[3].account_id.clone().unwrap();
    let foreign = p.rows[4].account_id.clone().unwrap();
    let save = csv_import::import_with_review(
        db.conn_mut(),
        &file,
        false,
        None,
        None,
        p.bank_plan_digest.as_deref(),
    )
    .unwrap();
    assert_eq!((save.added, save.analytics_rows), (4, 5));
    let balances = |c: &Connection| {
        [&card, &reserve, &foreign].map(|id| accounts::balance(c, id, None).unwrap())
    };
    assert_eq!(balances(db.conn()), [33950, 15000, 2000]);
    let filter = transactions::Filter {
        account_id: Some(card.clone()),
        ..Default::default()
    };
    let sums = |c: &Connection, transfers| {
        let bank = bank_analytics::sums(c, &filter, transfers).unwrap();
        (
            bank.sums.income,
            bank.sums.expense,
            bank.source_rows,
            bank.counted_rows,
        )
    };
    assert_eq!(sums(db.conn(), true), (50000, 16050, 3, 3));
    assert_eq!(sums(db.conn(), false), (50000, 1050, 3, 2));
    // Ни банк, ни номер карты не должны породить четвёртый счёт после переименования.
    db.conn()
        .execute(
            "UPDATE accounts SET name='Основная учебная' WHERE id=?1",
            [&card],
        )
        .unwrap();
    let p = csv_import::preview(db.conn(), &file, None).unwrap();
    assert!(p.planned_accounts.is_empty());
    assert_eq!((p.valid, p.duplicates, p.analytics_rows), (0, 5, 0));
    assert_eq!(p.rows[0].account_id.as_deref(), Some(card.as_str()));
    let save = csv_import::import(db.conn_mut(), &file, false, None).unwrap();
    assert_eq!(
        (
            save.added,
            save.analytics_rows,
            count(db.conn(), "bank_leg_versions")
        ),
        (0, 0, 5)
    );
    assert_eq!(count(db.conn(), "import_batches"), 1);
    std::fs::write(
        &file,
        format!(
            "{}{}",
            HEADER,
            ROWS.replace("Учебный обед;Да", "Учебный обед;Нет")
        ),
    )
    .unwrap();
    let updated = csv_import::import(db.conn_mut(), &file, false, None).unwrap();
    assert_eq!(
        (updated.added, sums(db.conn(), false)),
        (0, (50000, 0, 3, 1))
    );
    assert_eq!(balances(db.conn()), [33950, 15000, 2000]);
    budget_core::import_log::undo(db.conn(), &updated.import_id).unwrap();
    assert_eq!(sums(db.conn(), false), (50000, 1050, 3, 2));
}

#[test]
fn rollback_does_not_leave_discovered_accounts_and_skipped_invalid_accounts() {
    let mut db = Storage::open_in_memory().unwrap();
    categories::seed_defaults(db.conn()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("accounts.csv");
    std::fs::write(
        &file,
        format!(
            "{HEADER}{ROWS}Ошибочный счёт;;02.02.2026;не сумма;RUB;Ок;Доход;;Учебная строка;Да\n"
        ),
    )
    .unwrap();
    let p = csv_import::preview(db.conn(), &file, None).unwrap();
    assert_eq!((p.errors, p.planned_accounts.len()), (1, 3));
    assert!(csv_import::import(db.conn_mut(), &file, false, None).is_err());
    db.conn().execute_batch("CREATE TRIGGER interrupt_save BEFORE INSERT ON bank_leg_versions BEGIN SELECT RAISE(ABORT, 'interrupt'); END;").unwrap();
    assert!(csv_import::import(db.conn_mut(), &file, true, None).is_err());
    for table in ["accounts", "transactions", "import_batches", "bank_legs"] {
        assert_eq!(count(db.conn(), table), 0, "{table}");
    }
    db.conn()
        .execute_batch("DROP TRIGGER interrupt_save")
        .unwrap();
    csv_import::import(db.conn_mut(), &file, true, None).unwrap();
    assert_eq!(count(db.conn(), "accounts"), 3);
}

#[test]
fn old_fallback_and_deleted_rows_take_precedence_over_an_empty_namesake() {
    for was_deleted in [false, true] {
        let mut db = Storage::open_in_memory().unwrap();
        categories::seed_defaults(db.conn()).unwrap();
        let new_account = |name: &str| {
            accounts::create(
                db.conn(),
                &accounts::AccountInput {
                    name: name.into(),
                    kind: "debit".into(),
                    currency_code: "RUB".into(),
                    opening_balance: 0,
                    opening_date: "2026-01-01".into(),
                    credit_limit: None,
                    include_in_total: true,
                    invest_kind: None,
                },
            )
            .unwrap()
        };
        let previous = new_account("Моя первая карта");
        let namesake = new_account("Учебная карта");
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("accounts.csv");
        let row = ";*1111;01.02.2026;500;RUB;Ок;Пополнения;;Учебный доход;";
        std::fs::write(&file, format!("{HEADER}{row}\n")).unwrap();
        csv_import::import(db.conn_mut(), &file, false, Some(&previous)).unwrap();
        // У 0.47 банковских флагов ещё не было.
        db.conn()
            .execute("DELETE FROM bank_leg_versions", [])
            .unwrap();
        if was_deleted {
            let id: String = db
                .conn()
                .query_row("SELECT id FROM transactions", [], |r| r.get(0))
                .unwrap();
            transactions::delete(db.conn(), &id).unwrap();
        }
        std::fs::write(&file, format!("{HEADER}Учебная карта{row}Да\n")).unwrap();
        for choice in [None, Some(namesake.as_str())] {
            let p = csv_import::preview(db.conn(), &file, choice).unwrap();
            assert!(p.needs_fallback_account && p.planned_accounts.is_empty());
            assert_eq!((p.errors, p.valid), (1, 0));
            assert!(p.rows[0]
                .error
                .as_deref()
                .unwrap()
                .contains("Моя первая карта"));
            assert!(csv_import::import(db.conn_mut(), &file, false, choice).is_err());
        }
        let p = csv_import::preview(db.conn(), &file, Some(&previous)).unwrap();
        assert_eq!((p.errors, p.duplicates), (0, 1));
        let saved = csv_import::import(db.conn_mut(), &file, false, Some(&previous)).unwrap();
        assert_eq!(
            (saved.added, saved.analytics_rows),
            (0, usize::from(!was_deleted))
        );
        assert_eq!(accounts::balance(db.conn(), &namesake, None).unwrap(), 0);
        assert_eq!(
            accounts::balance(db.conn(), &previous, None).unwrap(),
            if was_deleted { 0 } else { 50000 }
        );
    }
}

#[test]
fn partial_day_reordered_rows_and_other_accounts_keep_their_own_marks() {
    let mut db = Storage::open_in_memory().unwrap();
    categories::seed_defaults(db.conn()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("accounts.csv");
    let row = |name: &str, clock: &str, mark: &str| {
        format!("{name};*1111;01.02.2026 {clock};-100;RUB;Ок;Кафе;;Учебное кафе;{mark}\n")
    };
    let morning = row("Карта А", "09:00:00", "Нет");
    let evening = row("Карта А", "18:00:00", "Да");
    let write =
        |rows: &[&str]| std::fs::write(&file, format!("{HEADER}{}", rows.concat())).unwrap();
    write(&[&morning, &evening]);
    csv_import::import(db.conn_mut(), &file, false, None).unwrap();
    for rows in [
        vec![evening.as_str()],
        vec![evening.as_str(), morning.as_str()],
    ] {
        write(&rows);
        let p = csv_import::preview(db.conn(), &file, None).unwrap();
        assert_eq!((p.duplicates, p.analytics_rows), (rows.len(), 0));
    }
    write(&[&row("Карта А", "19:00:00", "Да")]);
    assert_eq!(
        csv_import::import(db.conn_mut(), &file, false, None)
            .unwrap()
            .added,
        1
    );
    // Другое имя счёта достовернее прежней карты, суммы, времени и получателя.
    write(&[&row("Карта Б", "18:00:00", "Да")]);
    let p = csv_import::preview(db.conn(), &file, None).unwrap();
    assert_eq!((p.planned_accounts.len(), p.valid, p.errors), (1, 1, 0));
    assert_eq!(
        csv_import::import(db.conn_mut(), &file, false, None)
            .unwrap()
            .added,
        1
    );
    assert_eq!(
        (
            count(db.conn(), "accounts"),
            count(db.conn(), "transactions")
        ),
        (2, 4)
    );
    let sums = bank_analytics::sums(db.conn(), &transactions::Filter::default(), false).unwrap();
    assert_eq!((sums.counted_rows, sums.sums.expense), (3, 30000));
    // Две полностью одинаковые строки не схлопываются по времени.
    let same = row("Карта Б", "20:00:00", "Да");
    write(&[&same, &same]);
    assert_eq!(
        csv_import::import(db.conn_mut(), &file, false, None)
            .unwrap()
            .added,
        2
    );
    write(&[&same, &same, &same]);
    let p = csv_import::preview(db.conn(), &file, None).unwrap();
    assert_eq!((p.valid, p.duplicates, p.analytics_rows), (1, 2, 1));
}

#[test]
fn partial_pair_from_two_transfers_stays_on_original_records() {
    let mut db = Storage::open_in_memory().unwrap();
    categories::seed_defaults(db.conn()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("transfers.csv");
    let row = |name: &str, clock: &str, sum: &str| {
        format!("{name};;01.02.2026 {clock};{sum};RUB;Ок;Переводы;;Между своими счетами;Да\n")
    };
    let a1 = row("Карта А", "09:00:00", "-100");
    let b1 = row("Карта Б", "09:00:04", "100");
    let a2 = row("Карта А", "18:00:00", "-100");
    let b2 = row("Карта Б", "18:00:01", "100");
    let write =
        |rows: &[&str]| std::fs::write(&file, format!("{HEADER}{}", rows.concat())).unwrap();
    write(&[&a1, &b1, &a2, &b2]);
    let first = csv_import::import(db.conn_mut(), &file, false, None).unwrap();
    assert_eq!((first.added, first.analytics_rows), (2, 4));
    for rows in [vec![&a1, &b2, &a2, &b1], vec![&a1, &b2]] {
        write(&rows.into_iter().map(String::as_str).collect::<Vec<_>>());
        let p = csv_import::preview(db.conn(), &file, None).unwrap();
        assert_eq!(
            (p.valid, p.analytics_rows, p.errors, p.needs_transfer_choice),
            (0, 0, 0, false)
        );
        assert_eq!(
            csv_import::import(db.conn_mut(), &file, false, None)
                .unwrap()
                .added,
            0
        );
    }
    assert_eq!(count(db.conn(), "transactions"), 2);
}
