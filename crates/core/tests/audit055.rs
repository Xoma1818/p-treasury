//! Приёмка 0.55.0. Только учебные данные. Для открытых дефектов ниже
//! зафиксировано ожидаемое поведение, запускать отдельно с --ignored.

use budget_core::balance_change::{explain_view, View};
use budget_core::storage::{backup_to, OpenOptions, Storage, MIGRATIONS};
use budget_core::{
    accounts, backups, bank_inclusion, categories, csv_import, free_money, goals, habits::goal,
    refunds, transactions, undo,
};

fn card(db: &Storage, name: &str, opening: i64) -> String {
    accounts::create(
        db.conn(),
        &accounts::AccountInput {
            name: name.into(),
            kind: "debit".into(),
            currency_code: "RUB".into(),
            opening_balance: opening,
            opening_date: "2026-01-01".into(),
            credit_limit: None,
            include_in_total: true,
            invest_kind: None,
        },
    )
    .unwrap()
}

#[test]
fn bank_toggle_and_reimport_leave_cash_and_payment_ids_intact() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/testing/fixtures/kazna-055-bank.csv");
    let mut db = Storage::open_in_memory().unwrap();
    categories::seed_defaults(db.conn()).unwrap();
    let load = |db: &mut Storage| {
        csv_import::import(db.conn_mut(), &path, false, None)
            .unwrap()
            .added
    };
    assert_eq!(load(&mut db), 6);
    let inspect = |db: &Storage, mode| {
        let r = explain_view(db.conn(), "2026-11-01", "2026-11-30", None, Some(mode)).unwrap();
        let bank = r.comparison.unwrap();
        assert_eq!(bank.net + bank.to_report, r.net);
        assert_eq!(r.change, 32_470);
        (bank.income, bank.expense)
    };
    let payments = |db: &Storage| {
        transactions::list(db.conn(), &Default::default())
            .unwrap()
            .items
            .into_iter()
            .map(|t| (t.id, t.amount))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let original = payments(&db);
    let cafe = original.iter().find(|(_, v)| **v == 9000).unwrap().0;
    assert_eq!(inspect(&db, View::Bank), (62_000, 20_530));
    assert_eq!(inspect(&db, View::BankWithoutTransfers), (62_000, 15_530));
    bank_inclusion::set(db.conn_mut(), cafe, None, Some(true)).unwrap();
    let changes = db.conn().total_changes();
    assert_eq!(load(&mut db), 0);
    assert_eq!(db.conn().total_changes(), changes);
    assert_eq!(payments(&db), original);
    assert_eq!(inspect(&db, View::Bank), (62_000, 29_530));
    bank_inclusion::set(db.conn_mut(), cafe, None, None).unwrap();
    assert_eq!(inspect(&db, View::Bank), (62_000, 20_530));
}

#[test]
#[ignore = "Р01: свежая копия может быть удалена при ротации"]
fn migrating_a_budget_keeps_its_new_backup_among_older_schema_numbers() {
    let dir = tempfile::tempdir().unwrap();
    let options = OpenOptions {
        backup_dir: dir.path().join("system"),
        keep_backups: 10,
    };
    let old = dir.path().join("old.db");
    let legacy = Storage::open_with(&old, &options, &MIGRATIONS[..9]).unwrap();
    for day in 1..=10 {
        let name = format!("before-update-v9-202501{day:02}-120000.db");
        backup_to(legacy.conn(), &options.backup_dir.join(name)).unwrap();
    }
    let path = dir.path().join("budget.db");
    let db = Storage::open_with(&path, &options, &MIGRATIONS[..43]).unwrap();
    let key = card(&db, "Моя карта", 10_000);
    drop(db);
    let upgraded = Storage::open(&path, &options).unwrap();
    assert_eq!(upgraded.schema_version().unwrap(), 44);
    assert_eq!(
        accounts::balance(upgraded.conn(), &key, None).unwrap(),
        10_000
    );
    let saved = upgraded.pre_migration_backup().unwrap();
    assert!(saved.is_file(), "Путь к копии схемы 43 уже не существует");
    assert_eq!(backups::verify(saved).unwrap().schema_version, 43);
}

#[test]
#[ignore = "Р01: целостность SQLite не подтверждает полноту схемы"]
fn verify_rejects_an_incomplete_schema_before_replacing_the_budget() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("broken.db");
    let src = Storage::open_in_memory().unwrap();
    src.conn().execute("DROP TABLE habit_goal", []).unwrap();
    backup_to(src.conn(), &path).unwrap();
    backups::check_integrity(&path).unwrap();
    let opts = OpenOptions {
        backup_dir: dir.path().join("backups"),
        keep_backups: 10,
    };
    let mut dst = Storage::open(&dir.path().join("main.db"), &opts).unwrap();
    let key = card(&dst, "Карта", 100_000);
    let verified = backups::verify(&path).is_ok();
    let restored = dst.restore_from(&path, &opts);
    let readable = goal::view(dst.conn(), None, "2026-11-01").is_ok();
    if let Ok(safety) = &restored {
        assert_eq!(backups::verify(safety).unwrap().accounts, 1);
    }
    assert_eq!((verified, restored.is_ok(), readable), (false, false, true));
    assert_eq!(accounts::balance(dst.conn(), &key, None).unwrap(), 100_000);
}

#[test]
#[ignore = "Р02: суммы оборота сравнения выходят за пределы точного JS Number"]
fn comparison_checks_both_turnover_totals_even_if_net_is_zero() {
    let db = Storage::open_in_memory().unwrap();
    let a = card(&db, "А", 0);
    let b = card(&db, "Б", 0);
    let half = 1_i64 << 52;
    for (from, to, amount) in [(&a, &b, half), (&b, &a, half + 1)] {
        transactions::create(
            db.conn(),
            &transactions::TxnInput {
                kind: "transfer".into(),
                date: "2026-11-01".into(),
                account_id: from.clone(),
                to_account_id: Some(to.clone()),
                amount,
                to_amount: None,
                category_id: None,
                payee: None,
                note: None,
            },
        )
        .unwrap();
    }
    let result = explain_view(
        db.conn(),
        "2026-11-01",
        "2026-11-01",
        None,
        Some(View::Turnover),
    );
    if let Ok(r) = result {
        let comparison = r.comparison.unwrap();
        assert_eq!(comparison.net, 0);
        assert!(
            comparison.income < (1 << 53),
            "Доходы {}",
            comparison.income
        );
        assert!(
            comparison.expense < (1 << 53),
            "Траты {}",
            comparison.expense
        );
    }
}

#[test]
#[ignore = "Р04: будущая отметка в резерве не попадает в прогноз"]
fn future_reserve_limits_a_purchase_and_a_trial_transfer() {
    let db = Storage::open_in_memory().unwrap();
    let a = card(&db, "Карта А", 100_000);
    let b = card(&db, "Карта Б", 0);
    let c = db.conn();
    let goal_id = goals::create(
        c,
        &goals::GoalInput {
            name: "Резерв".into(),
            target: 80_000,
            currency_code: "RUB".into(),
            account_id: Some(a.clone()),
            deadline: None,
            reserve: true,
        },
    )
    .unwrap();
    goals::deposit(c, &goal_id, "2026-11-02", 80_000).unwrap();
    let changes = c.total_changes();
    let purchase =
        free_money::preview_purchase(c, "2026-11-01", Some(90_000), Some("RUB")).unwrap();
    let trial = free_money::TransferTrial {
        from_account_id: a,
        to_account_id: b,
        currency_code: "RUB".into(),
        amount: 90_000,
    };
    let plan = free_money::account_forecast(c, "2026-11-01", Some(&trial)).unwrap();
    let tomorrow = free_money::account_forecast(c, "2026-11-02", None).unwrap();
    assert_eq!(c.total_changes(), changes);
    assert_eq!(tomorrow.free, 20_000);
    let source = plan.trial.unwrap().from;
    assert_eq!(source.closing, 10_000);
    assert_eq!((purchase.shortfall, source.needed), (70_000, 70_000));
    assert_eq!(purchase.shortfall_date.as_deref(), Some("2026-11-02"));
}

#[test]
#[ignore = "Р03: при переносе перевода отметка списания дублируется на зачисление"]
fn editing_both_accounts_does_not_duplicate_a_one_sided_exclusion() {
    let mut db = Storage::open_in_memory().unwrap();
    let a = card(&db, "А", 100_000);
    let b = card(&db, "Б", 100_000);
    let c = card(&db, "В", 0);
    let transfer = |from: &str, to: &str| transactions::TxnInput {
        kind: "transfer".into(),
        date: "2026-11-01".into(),
        account_id: from.into(),
        to_account_id: Some(to.into()),
        amount: 10_000,
        to_amount: None,
        category_id: None,
        payee: None,
        note: None,
    };
    let id = transactions::create(db.conn(), &transfer(&a, &b)).unwrap();
    bank_inclusion::set(db.conn_mut(), &id, Some(&a), Some(false)).unwrap();
    let totals = |db: &Storage| {
        let r =
            transactions::sum_filter_with_transfers(db.conn(), &Default::default(), true).unwrap();
        (r.income, r.expense)
    };
    assert_eq!(totals(&db), (10_000, 0));
    let mut journal = undo::Journal::default();
    journal
        .record(
            db.conn_mut(),
            "Изменение операции",
            |conn| {
                transactions::update_with_event(
                    conn,
                    &id,
                    &transfer(&b, &c),
                    &Default::default(),
                    None,
                )
            },
        )
        .unwrap();
    assert_eq!(accounts::balance(db.conn(), &b, None).unwrap(), 90_000);
    assert_eq!(accounts::balance(db.conn(), &c, None).unwrap(), 10_000);
    let after = totals(&db);
    journal.undo(db.conn()).unwrap();
    assert_eq!(totals(&db), (10_000, 0));
    assert_eq!(after, (10_000, 0));
}

#[test]
#[ignore = "Р01: копии двух бюджетов одной схемы могут получить одно имя"]
fn two_migrations_in_one_second_must_keep_both_original_budgets() {
    let dir = tempfile::tempdir().unwrap();
    let opts = OpenOptions {
        backup_dir: dir.path().join("system"),
        keep_backups: 10,
    };
    let paths = ["A.db", "B.db"].map(|p| dir.path().join(p));
    for (path, name) in paths.iter().zip(["Первая", "Вторая"]) {
        let old = Storage::open_with(path, &opts, &MIGRATIONS[..43]).unwrap();
        card(&old, name, 10_000);
    }
    // Убираем неопределённость теста, если подготовка пришлась на границу секунды.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(
        1010 - u64::from(now.subsec_millis()),
    ));
    let stamp = budget_core::time::file_stamp();
    let backups = paths.map(|p| {
        let upgraded = Storage::open(&p, &opts).unwrap();
        upgraded.pre_migration_backup().unwrap().to_owned()
    });
    assert_eq!(
        stamp,
        budget_core::time::file_stamp(),
        "Тест не уложился в одну секунду, повторите воспроизведение"
    );
    for (path, name) in backups.iter().zip(["Первая", "Вторая"]) {
        let db = Storage::rehearse_restore(path).unwrap();
        let actual: String = db
            .conn()
            .query_row("SELECT name FROM accounts", [], |row| row.get(0))
            .unwrap();
        assert_eq!(
            actual,
            name,
            "Подмена копии при общем имени: {}",
            backups[0] == backups[1]
        );
    }
}

#[test]
fn restored_goal_recounts_a_late_refund_and_a_category_correction() {
    let dir = tempfile::tempdir().unwrap();
    let opts = OpenOptions {
        backup_dir: dir.path().join("copies"),
        keep_backups: 10,
    };
    let path = dir.path().join("budget-a.db");
    let mut db = Storage::open(&path, &opts).unwrap();
    categories::seed_defaults(db.conn()).unwrap();
    let a = card(&db, "Карта", 100_000);
    let category = |name| {
        db.conn()
            .query_row(
                "SELECT id FROM categories WHERE name=?1 AND kind='expense'",
                [name],
                |r| r.get::<_, String>(0),
            )
            .unwrap()
    };
    let food = category("Общепит");
    let other = category("Питание");
    let txn = |date: &str, id: &str| transactions::TxnInput {
        kind: "expense".into(),
        date: date.into(),
        account_id: a.clone(),
        amount: 10_000,
        category_id: Some(id.into()),
        to_account_id: None,
        to_amount: None,
        payee: Some("Кафе".into()),
        note: None,
    };
    for day in ["2026-10-04", "2026-10-31"] {
        transactions::create(db.conn(), &txn(day, &food)).unwrap();
    }
    goal::start(db.conn_mut(), &food, "2026-11-01", 1, "2026-11-01").unwrap();
    let order = transactions::create(db.conn(), &txn("2026-11-01", &food)).unwrap();
    let second = transactions::create(db.conn(), &txn("2026-11-28", &food)).unwrap();
    let preview = |db: &Storage, day| goal::view(db.conn(), None, day).unwrap().unwrap();
    assert_eq!(preview(&db, "2026-11-28").met, None);
    let copy = dir.path().join("a.db");
    backup_to(db.conn(), &copy).unwrap();
    drop(db);
    let reopened = Storage::open(&path, &opts).unwrap();
    assert_eq!(preview(&reopened, "2026-11-29").met, Some(false));
    let mut restored = Storage::open(&dir.path().join("budget-b.db"), &opts).unwrap();
    categories::seed_defaults(restored.conn()).unwrap();
    assert!(goal::view(restored.conn(), None, "2026-11-29")
        .unwrap()
        .is_none());
    restored.restore_from(&copy, &opts).unwrap();
    let conn = restored.conn();
    transactions::update(conn, &second, &txn("2026-11-28", &other)).unwrap();
    refunds::create(
        conn,
        &refunds::RefundInput {
            of: order,
            date: "2026-12-01".into(),
            amount: 2_500,
            in_purchase_month: true,
            account_id: None,
            note: None,
        },
    )
    .unwrap();
    let result = preview(&restored, "2026-12-01");
    assert_eq!(result.met, Some(true));
    assert_eq!((result.current.count, result.current.total), (1, 7500));
    assert_eq!(result.expense_change, Some(-12_500));
    assert_eq!(
        accounts::balance(conn, &a, Some("2026-11-28")).unwrap(),
        60_000
    );
    assert_eq!(
        accounts::balance(conn, &a, Some("2026-12-01")).unwrap(),
        62_500
    );
    assert_eq!(preview(&reopened, "2026-12-01").met, Some(false));
}
