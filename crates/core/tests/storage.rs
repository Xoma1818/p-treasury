use budget_core::storage::{self, Migration, OpenOptions, Storage, LATEST_VERSION, MIGRATIONS};
use budget_core::{ids, time, Error};
use rusqlite::params;

fn opts(dir: &std::path::Path) -> OpenOptions {
    OpenOptions {
        backup_dir: dir.join("backups"),
        keep_backups: 3,
    }
}

fn backups(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    match std::fs::read_dir(dir.join("backups")) {
        Ok(rd) => rd.map(|e| e.unwrap().path()).collect(),
        Err(_) => vec![],
    }
}

#[test]
fn fresh_database_gets_latest_schema_without_backup() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data/budget.db");
    let db = Storage::open(&path, &opts(dir.path())).unwrap();
    assert_eq!(db.schema_version().unwrap(), LATEST_VERSION);
    assert!(db.pre_migration_backup().is_none());
    assert!(backups(dir.path()).is_empty());

    let fk: i64 = db
        .conn()
        .pragma_query_value(None, "foreign_keys", |r| r.get(0))
        .unwrap();
    assert_eq!(fk, 1);
    let mode: String = db
        .conn()
        .pragma_query_value(None, "journal_mode", |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    let rub: String = db
        .conn()
        .query_row(
            "SELECT symbol FROM currencies WHERE code = 'RUB'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(rub, "₽");
}

#[test]
fn reopening_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("budget.db");
    drop(Storage::open(&path, &opts(dir.path())).unwrap());
    let db = Storage::open(&path, &opts(dir.path())).unwrap();
    assert_eq!(db.schema_version().unwrap(), LATEST_VERSION);
    assert!(db.pre_migration_backup().is_none());
}

#[test]
fn habit_goal_upgrade_preserves_043_data_and_can_restore_old_copy() {
    use budget_core::{accounts, habits::goal, settings};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("budget.db");
    let options = opts(dir.path());
    let (card, old_settings) = {
        let old = Storage::open_with(&path, &options, &MIGRATIONS[..43]).unwrap();
        let card = insert_account(&old);
        old.conn()
            .execute_batch(
                "INSERT INTO categories(id,name,kind,created_at,updated_at)
             VALUES ('snacks','Перекусы','expense','','')",
            )
            .unwrap();
        old.conn().execute(
            "INSERT INTO transactions(id,type,date,account_id,amount,category_id,created_at,updated_at)
             VALUES ('snack','expense','2026-10-20',?1,4567,'snacks','','')",
            [&card],
        ).unwrap();
        old.conn().execute(
            "INSERT INTO transfer_rules(id, revision, account_id, currency_code, income, category, payee, own)
             VALUES ('rule','r',?1,'RUB',1,'Переводы','Моя карта',1)",
            [&card],
        ).unwrap();
        (card, settings::all(old.conn()).unwrap())
    };
    let today = "2026-11-01";
    let verify = |storage: &Storage| {
        let c = storage.conn();
        assert_eq!(accounts::balance(c, &card, None).unwrap(), 1_230_000);
        let mut current = settings::all(c).unwrap();
        assert_eq!(current.remove("salary_categories").as_deref(), Some("[]"));
        assert_eq!(current, old_settings);
        assert_eq!(
            c.query_row("SELECT own FROM transfer_rules WHERE id='rule'", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap(),
            1
        );
    };
    let mut db = Storage::open(&path, &options).unwrap();
    let backup = db.pre_migration_backup().unwrap().to_path_buf();
    verify(&db);
    assert!(goal::view(db.conn(), None, today).unwrap().is_none());
    goal::start(db.conn_mut(), "snacks", today, 0, today).unwrap();
    drop(db);
    let mut db = Storage::open(&path, &options).unwrap();
    verify(&db);
    let goal = goal::view(db.conn(), None, today).unwrap().unwrap();
    assert_eq!((goal.target, goal.previous.count), (Some(0), 1));
    db.restore_from(&backup, &options).unwrap();
    verify(&db);
    assert!(goal::view(db.conn(), None, today).unwrap().is_none());
}

#[test]
fn transfer_rules_upgrade_keeps_existing_answers_manual() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("budget.db");
    let options = opts(dir.path());
    let account = {
        let old = Storage::open_with(&path, &options, &MIGRATIONS[..42]).unwrap();
        let account = insert_account(&old);
        old.conn()
            .execute_batch(
                "INSERT INTO categories(id,name,kind,created_at,updated_at)
             VALUES ('gift','Подарок','expense','','')",
            )
            .unwrap();
        for (id, own) in [("one", true), ("two", false)] {
            old.conn().execute(
                "INSERT INTO transactions(id,type,date,account_id,amount,category_id,unpaired_own_transfer,created_at,updated_at)
                 VALUES (?1,'expense','2026-10-20',?2,375,'gift',?3,'','')",
                params![id, account, own],
            ).unwrap();
            old.conn()
                .execute(
                    "INSERT INTO transfer_decisions(transaction_id,account_id) VALUES (?1,?2)",
                    params![id, account],
                )
                .unwrap();
        }
        account
    };
    let mut db = Storage::open(&path, &options).unwrap();
    let backup = db.pre_migration_backup().unwrap().to_path_buf();
    let verify = |storage: &Storage| {
        let c = storage.conn();
        assert_eq!(
            budget_core::accounts::balance(c, &account, None).unwrap(),
            1_233_817
        );
        let answers: (i64, i64, i64) = c
            .query_row(
                "SELECT count(*),sum(by_rule),sum(unpaired_own_transfer)
             FROM transfer_decisions d JOIN transactions t ON t.id=d.transaction_id",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(answers, (2, 0, 1));
        assert!(budget_core::bank_analytics::clarification::list_rules(c)
            .unwrap()
            .is_empty());
    };
    verify(&db);
    db.restore_from(&backup, &options).unwrap();
    verify(&db);
}

#[test]
fn series_upgrade_preserves_legacy_preferences_and_restores_old_backup() {
    use budget_core::settings;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("budget.db");
    let options = opts(dir.path());
    let hidden = r#"["кино"]"#;
    let notified = r#"{"кино":"2026-11-05"}"#;
    let account = {
        let old = Storage::open_with(&path, &options, &MIGRATIONS[..28]).unwrap();
        settings::set(old.conn(), "subscriptions_hidden", hidden).unwrap();
        settings::set(old.conn(), "subs_notified", notified).unwrap();
        insert_account(&old)
    };
    let mut db = Storage::open(&path, &options).unwrap();
    let backup = db.pre_migration_backup().unwrap().to_path_buf();
    let verify = |db: &Storage| {
        let prefs = settings::all(db.conn()).unwrap();
        assert_eq!(prefs["subscriptions_hidden"], hidden);
        assert_eq!(prefs["subs_notified"], notified);
        assert_eq!(prefs["subs_notified_by_currency"], "{}");
        let count: i64 = db
            .conn()
            .query_row("SELECT count(*) FROM subscription_visibility", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(count, 0);
        let balance: i64 = db
            .conn()
            .query_row(
                "SELECT opening_balance FROM accounts WHERE id = ?1",
                [&account],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(balance, 1_234_567);
    };
    verify(&db);
    budget_core::subscriptions::set_series_hidden(db.conn(), "кино", "JPY", false).unwrap();
    db.restore_from(&backup, &options).unwrap();
    verify(&db);
}

#[test]
fn upgrading_from_048_keeps_existing_transfers_and_personal_choices() {
    use budget_core::{accounts, transactions};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("budget.db");
    let options = opts(dir.path());
    let (from, to, balance) = {
        let old = Storage::open_with(&path, &options, &MIGRATIONS[..37]).unwrap();
        let from = insert_account(&old);
        let now = time::now_utc();
        old.conn().execute(
            "INSERT INTO accounts (id,name,type,currency_code,opening_balance,opening_date,created_at,updated_at)
             VALUES ('reserve','Учебный резерв','debit','RUB',0,'2026-01-01',?1,?1)", [&now],
        ).unwrap();
        let to = "reserve".to_string();
        old.conn()
            .execute_batch(
                "INSERT INTO categories(id,name,kind,created_at,updated_at)
                                   VALUES ('gift','Подарок','expense','','')",
            )
            .unwrap();
        old.conn().execute("INSERT INTO transactions(id,type,date,account_id,amount,to_account_id,to_amount,created_at,updated_at)
             VALUES ('own','transfer','2026-10-20',?1,375,?2,375,'','')", params![from,to]).unwrap();
        old.conn().execute("INSERT INTO transactions(id,type,date,account_id,amount,category_id,created_at,updated_at)
             VALUES ('person','expense','2026-10-20',?1,375,'gift','','')", [&from]).unwrap();
        old.conn()
            .execute(
                "INSERT INTO operation_inclusion VALUES ('person',?1,0)",
                [&from],
            )
            .unwrap();
        let balance = accounts::balance(old.conn(), &from, None).unwrap();
        (from, to, balance)
    };
    let current = Storage::open(&path, &options).unwrap();
    assert!(current.pre_migration_backup().is_some());
    let c = current.conn();
    let matched = transactions::list(c, &Default::default()).unwrap();
    assert_eq!(matched.total, 2);
    assert!(matched.items.iter().all(|row| !row.unpaired_own_transfer));
    let own = transactions::get(c, "own").unwrap();
    assert_eq!(
        (own.kind.as_str(), own.to_account_id),
        ("transfer", Some(to.clone()))
    );
    assert_eq!(
        transactions::get(c, "person").unwrap().inclusion_override,
        Some(false)
    );
    assert_eq!(accounts::balance(c, &from, None).unwrap(), balance);
    assert_eq!(accounts::balance(c, &to, None).unwrap(), 375);
}

#[test]
fn repeat_upgrade_recognizes_paid_series_from_schema_29_and_its_backup() {
    use budget_core::reminders;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("budget.db");
    let options = opts(dir.path());
    {
        let old = Storage::open_with(&path, &options, &MIGRATIONS[..29]).unwrap();
        let account = insert_account(&old);
        let c = old.conn();
        c.execute_batch(
            "INSERT INTO categories (id,name,kind,created_at,updated_at)
                         VALUES ('rent','Аренда','expense','','')",
        )
        .unwrap();
        c.execute(
            "INSERT INTO transactions (id,type,date,account_id,amount,category_id,created_at,updated_at)
             VALUES ('paid','expense','2026-10-01',?1,98765,'rent','','')", [&account]
        ).unwrap();
        c.execute(
            "INSERT INTO reminders (id,title,start_at,repeat,amount,txn_type,account_id,category_id,created_at,updated_at)
             VALUES ('existing','Аренда','2026-10-01T09:00','monthly',98765,'expense',?1,'rent','','')", [&account]
        ).unwrap();
        c.execute_batch(
            "INSERT INTO reminder_occurrences
             (id,source,reminder_id,scheduled_at,status,transaction_id,linked_actual_amount,linked_actual_date)
             VALUES ('oct','reminder','existing','2026-10-01T09:00','done','paid',98765,'2026-10-01')"
        ).unwrap();
    }
    let mut db = Storage::open(&path, &options).unwrap();
    let backup = db.pre_migration_backup().unwrap().to_path_buf();
    let now = reminders::parse_dt("2026-10-02T12:00").unwrap();
    let verify = |db: &Storage| {
        let r = reminders::get_repeat_plan(db.conn(), "paid", now)
            .unwrap()
            .unwrap();
        assert_eq!((r.id.as_str(), r.amount), ("existing", Some(98_765)));
        assert_eq!(
            db.conn()
                .query_row("SELECT count(*) FROM reminder_plan_sources", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
    };
    verify(&db);
    db.restore_from(&backup, &options).unwrap();
    verify(&db);
}

#[test]
fn newer_schema_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("budget.db");
    {
        let db = Storage::open(&path, &opts(dir.path())).unwrap();
        db.conn()
            .pragma_update(None, "user_version", LATEST_VERSION + 5)
            .unwrap();
    }
    match Storage::open(&path, &opts(dir.path())) {
        Err(Error::SchemaTooNew { found, supported }) => {
            assert_eq!(found, LATEST_VERSION + 5);
            assert_eq!(supported, LATEST_VERSION);
        }
        other => panic!("ожидалась ошибка SchemaTooNew, получено {:?}", other.err()),
    }
}

const ADD_COLUMN: Migration = Migration {
    version: 2,
    name: "test_add_column",
    sql: "ALTER TABLE accounts ADD COLUMN test_flag INTEGER NOT NULL DEFAULT 0;",
};

const BROKEN: Migration = Migration {
    version: 2,
    name: "test_broken",
    sql: "CREATE TABLE half_done (x INTEGER); THIS IS NOT SQL;",
};

fn insert_account(db: &Storage) -> String {
    let id = ids::new_id();
    let now = time::now_utc();
    db.conn()
        .execute(
            "INSERT INTO accounts (id, name, type, currency_code, opening_balance, opening_date, created_at, updated_at)
             VALUES (?1, 'Карта', 'debit', 'RUB', 1234567, '2026-10-01', ?2, ?2)",
            params![id, now],
        )
        .unwrap();
    id
}

#[test]
fn spending_rules_upgrade_schema_32_and_survive_reopen_and_restore() {
    use budget_core::{accounts, categories, transactions};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("учебный-бюджет.db");
    let options = opts(dir.path());
    let card = {
        let old = Storage::open_with(&path, &options, &MIGRATIONS[..32]).unwrap();
        let card = insert_account(&old);
        old.conn().execute(
            "INSERT INTO categories(id,name,kind,created_at,updated_at) VALUES ('lunch','Обеды','expense','2026-10-01','2026-10-01')",
            [],
        ).unwrap();
        old.conn().execute(
            "INSERT INTO transactions(id,type,date,account_id,category_id,amount,created_at,updated_at)
             VALUES ('buy','expense','2026-10-02',?1,'lunch',12345,'2026-10-02','2026-10-02')",
            [&card],
        ).unwrap();
        card
    };
    let verify = |db: &Storage, expected| {
        let c = db.conn();
        assert_eq!(
            transactions::get(c, "buy")
                .unwrap()
                .spending_excluded_effective,
            expected
        );
        assert_eq!(
            categories::list(c, false).unwrap()[0].spending_excluded,
            expected
        );
        assert_eq!(
            transactions::sum_filter(c, &Default::default())
                .unwrap()
                .expense,
            if expected { 0 } else { 12_345 }
        );
        assert_eq!(accounts::balance(c, &card, None).unwrap(), 1_222_222);
    };
    let original = {
        let db = Storage::open(&path, &options).unwrap();
        verify(&db, false);
        categories::set_spending_excluded(db.conn(), "lunch", true).unwrap();
        db.pre_migration_backup().unwrap().to_path_buf()
    };
    let mut reopened = Storage::open(&path, &options).unwrap();
    verify(&reopened, true);
    reopened.restore_from(&original, &options).unwrap();
    verify(&reopened, false);
}

#[test]
fn home_transfer_view_upgrades_from_33_and_persists_per_budget() {
    use budget_core::{accounts, settings};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("home-view.db");
    let options = opts(dir.path());
    let (card, previous_settings, balance) = {
        let old = Storage::open_with(&path, &options, &MIGRATIONS[..33]).unwrap();
        let c = old.conn();
        let card = insert_account(&old);
        let balance = accounts::balance(c, &card, None).unwrap();
        settings::set(c, "home_period", "week").unwrap();
        (card, settings::all(c).unwrap(), balance)
    };
    {
        let db = Storage::open(&path, &options).unwrap();
        let c = db.conn();
        let mut upgraded = settings::all(c).unwrap();
        assert_eq!(
            upgraded.remove("home_show_transfer_turnover").as_deref(),
            Some("0")
        );
        assert_eq!(
            upgraded.remove("home_without_transfers").as_deref(),
            Some("0")
        );
        for key in ["home_bank_mode", "home_bank_without_transfers"] {
            assert_eq!(upgraded.remove(key).as_deref(), Some("0"));
        }
        let key = "bank_transfer_settings";
        let mut transfers: serde_json::Value =
            serde_json::from_str(&upgraded.remove(key).unwrap()).unwrap();
        let groups = transfers.as_object().unwrap();
        assert_eq!(groups.len(), 5);
        assert!(groups.values().all(|v| v == true));
        transfers["toPeople"] = false.into();
        settings::set(c, key, &transfers.to_string()).unwrap();
        assert_eq!(upgraded.remove("salary_categories").as_deref(), Some("[]"));
        assert_eq!(upgraded, previous_settings);
        assert_eq!(accounts::balance(c, &card, None).unwrap(), balance);
        settings::set(c, "home_without_transfers", "1").unwrap();
        settings::set(c, "home_show_transfer_turnover", "1").unwrap();
        assert!(settings::set(c, "home_show_transfer_turnover", "2").is_err());
        assert!(settings::set(c, "home_without_transfers", "2").is_err());
    }
    let reopened = Storage::open(&path, &options).unwrap();
    assert_eq!(
        settings::all(reopened.conn()).unwrap()["home_show_transfer_turnover"],
        "1"
    );
    assert_eq!(
        settings::all(reopened.conn()).unwrap()["home_without_transfers"],
        "1"
    );
    let other = Storage::open_in_memory().unwrap();
    let people = |db: &Storage| {
        let json = &settings::all(db.conn()).unwrap()["bank_transfer_settings"];
        serde_json::from_str::<serde_json::Value>(json).unwrap()["toPeople"]
            .as_bool()
            .unwrap()
    };
    assert!(!people(&reopened));
    assert!(people(&other));
    assert_eq!(
        settings::all(other.conn()).unwrap()["home_without_transfers"],
        "0"
    );
}

#[test]
fn operation_inclusion_upgrade_preserves_original_flags_and_choice_on_reopen() {
    use budget_core::{accounts, bank_analytics, bank_inclusion, transactions};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("аналитика.db");
    let options = opts(dir.path());
    let account = {
        let db = Storage::open_with(&path, &options, &MIGRATIONS[..36]).unwrap();
        let id = insert_account(&db);
        db.conn().execute_batch(
            "INSERT INTO categories(id,name,kind,created_at,updated_at) VALUES ('food','Обед','expense','2026-10-01','2026-10-01');
             INSERT INTO import_batches(id,created_at,origin,file_name) VALUES ('batch','2026-10-01','manual','пример.csv')"
        ).unwrap();
        db.conn().execute(
            "INSERT INTO transactions(id,type,date,account_id,category_id,amount,spending_excluded,created_at,updated_at)
             VALUES ('buy','expense','2026-10-01',?1,'food',12345,1,'2026-10-01','2026-10-01')", [&id]
        ).unwrap();
        db.conn().execute("INSERT INTO bank_leg_versions(transaction_id,account_id,import_id,bank_date,signed_amount,category,in_analytics)
            VALUES ('buy', ?1, 'batch','2026-10-01',-12345,'Еда',1)",[&id]).unwrap();
        id
    };
    let filter = transactions::Filter::default();
    {
        let mut db = Storage::open(&path, &options).unwrap();
        assert!(db.pre_migration_backup().is_some());
        assert_eq!(
            bank_analytics::sums(db.conn(), &filter, true)
                .unwrap()
                .sums
                .expense,
            12345
        );
        assert_eq!(
            transactions::sum_filter(db.conn(), &filter)
                .unwrap()
                .expense,
            0
        );
        bank_inclusion::set(db.conn_mut(), "buy", None, Some(false)).unwrap();
    }
    let mut db = Storage::open(&path, &options).unwrap();
    assert_eq!(
        bank_analytics::sums(db.conn(), &filter, true)
            .unwrap()
            .sums
            .expense,
        0
    );
    assert_eq!(
        transactions::get(db.conn(), "buy")
            .unwrap()
            .inclusion_override,
        Some(false)
    );
    bank_inclusion::set(db.conn_mut(), "buy", None, None).unwrap();
    assert_eq!(
        bank_analytics::sums(db.conn(), &filter, true)
            .unwrap()
            .sums
            .expense,
        12345
    );
    assert_eq!(
        transactions::sum_filter(db.conn(), &filter)
            .unwrap()
            .expense,
        0
    );
    assert_eq!(
        accounts::balance(db.conn(), &account, None).unwrap(),
        1_222_222
    );
}

#[test]
fn upgrading_047_keeps_old_statement_rows_visible_without_inventing_bank_flags() {
    use budget_core::{accounts, bank_analytics, transactions};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("учебная-выписка.db");
    let options = opts(dir.path());
    let account = {
        let old = Storage::open_with(&path, &options, &MIGRATIONS[..35]).unwrap();
        let id = insert_account(&old);
        old.conn().execute_batch(
            "INSERT INTO categories(id,name,kind,created_at,updated_at) VALUES ('buy','Обед','expense','2026-10-01','2026-10-01');
             INSERT INTO import_batches(id,created_at,origin,file_name) VALUES ('old','2026-10-01','manual','пример.csv')"
        ).unwrap();
        old.conn().execute(
            "INSERT INTO transactions(id,type,date,account_id,category_id,amount,import_id,created_at,updated_at)
             VALUES ('txn','expense','2026-10-01',?1,'buy',12345,'old','2026-10-01','2026-10-01')",
            [&id],
        ).unwrap();
        id
    };
    let mut db = Storage::open(&path, &options).unwrap();
    let backup = db.pre_migration_backup().unwrap().to_owned();
    db.restore_from(&backup, &options).unwrap();
    let f = transactions::Filter {
        bank_mode: true,
        ..Default::default()
    };
    let bank = bank_analytics::sums(db.conn(), &f, false).unwrap();
    assert_eq!(
        (bank.sums.count, bank.source_rows, bank.sums.expense),
        (1, 0, 0)
    );
    assert_eq!(transactions::list(db.conn(), &f).unwrap().total, 1);
    assert_eq!(
        accounts::balance(db.conn(), &account, None).unwrap(),
        1_222_222
    );
}

#[test]
fn upgrade_makes_backup_and_keeps_data() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("budget.db");
    let account_id = {
        let db = Storage::open_with(&path, &opts(dir.path()), &MIGRATIONS[..1]).unwrap();
        insert_account(&db)
    };

    let upgraded = [MIGRATIONS[0], ADD_COLUMN];
    let db = Storage::open_with(&path, &opts(dir.path()), &upgraded).unwrap();
    assert_eq!(db.schema_version().unwrap(), 2);

    let (balance, flag): (i64, i64) = db
        .conn()
        .query_row(
            "SELECT opening_balance, test_flag FROM accounts WHERE id = ?1",
            [&account_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((balance, flag), (1_234_567, 0));

    let backup = db
        .pre_migration_backup()
        .expect("должна быть копия перед миграцией")
        .to_path_buf();
    assert!(backup
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("before-update-v1-"));
    let copy = rusqlite::Connection::open(&backup).unwrap();
    assert_eq!(storage::schema_version(&copy).unwrap(), 1);
    let n: i64 = copy
        .query_row("SELECT count(*) FROM accounts", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 1);
}

#[test]
fn failed_migration_rolls_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("budget.db");
    {
        let db = Storage::open_with(&path, &opts(dir.path()), &MIGRATIONS[..1]).unwrap();
        insert_account(&db);
    }

    let broken = [MIGRATIONS[0], BROKEN];
    match Storage::open_with(&path, &opts(dir.path()), &broken) {
        Err(Error::Migration {
            version, backup, ..
        }) => {
            assert_eq!(version, 2);
            assert!(backup.expect("копия должна быть указана").exists());
        }
        other => panic!("ожидалась ошибка миграции, получено {:?}", other.err()),
    }

    let db = Storage::open_with(&path, &opts(dir.path()), &MIGRATIONS[..1]).unwrap();
    assert_eq!(db.schema_version().unwrap(), 1);
    let half: i64 = db
        .conn()
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name = 'half_done'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(half, 0, "частично применённая миграция должна откатиться");
    let n: i64 = db
        .conn()
        .query_row("SELECT count(*) FROM accounts", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 1);
}

#[test]
fn prune_keeps_newest_backups() {
    let dir = tempfile::tempdir().unwrap();
    let b = dir.path().join("backups");
    std::fs::create_dir_all(&b).unwrap();
    for stamp in [
        "20260101-000000",
        "20260201-000000",
        "20260301-000000",
        "20260401-000000",
    ] {
        std::fs::write(b.join(format!("before-update-v1-{stamp}.db")), b"x").unwrap();
    }
    std::fs::write(b.join("other.db"), b"x").unwrap();
    storage::prune_backups(&b, "before-update", 2).unwrap();
    let mut left: Vec<_> = backups(dir.path())
        .into_iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    left.sort();
    assert_eq!(
        left,
        [
            "before-update-v1-20260301-000000.db",
            "before-update-v1-20260401-000000.db",
            "other.db"
        ]
    );
}

#[test]
fn schema_rules_hold() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    let acc = insert_account(&db);
    let now = time::now_utc();

    // Расход без категории запрещён.
    let err = c.execute(
        "INSERT INTO transactions (id, type, date, account_id, amount, created_at, updated_at)
         VALUES (?1, 'expense', '2026-10-20', ?2, 100, ?3, ?3)",
        params![ids::new_id(), acc, now],
    );
    assert!(err.is_err());

    // Перевод на тот же счёт запрещён.
    let err = c.execute(
        "INSERT INTO transactions (id, type, date, account_id, amount, to_account_id, to_amount, created_at, updated_at)
         VALUES (?1, 'transfer', '2026-10-20', ?2, 100, ?2, 100, ?3, ?3)",
        params![ids::new_id(), acc, now],
    );
    assert!(err.is_err());

    // Корректировка может быть отрицательной.
    c.execute(
        "INSERT INTO transactions (id, type, date, account_id, amount, created_at, updated_at)
         VALUES (?1, 'adjustment', '2026-10-20', ?2, -35000, ?3, ?3)",
        params![ids::new_id(), acc, now],
    )
    .unwrap();

    // Внешний ключ на несуществующий счёт запрещён.
    let err = c.execute(
        "INSERT INTO transactions (id, type, date, account_id, amount, created_at, updated_at)
         VALUES (?1, 'adjustment', '2026-10-20', 'missing', 5, ?2, ?2)",
        params![ids::new_id(), now],
    );
    assert!(err.is_err());
}

#[test]
fn notes_full_text_search_in_russian() {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    let now = time::now_utc();
    let id = ids::new_id();
    c.execute(
        "INSERT INTO notes (id, body, date, created_at, updated_at) VALUES (?1, ?2, '2026-10-20', ?3, ?3)",
        params![id, "Холодильник: гарантия до 10.2028, чек в ящике", now],
    )
    .unwrap();
    let find = |q: &str| -> i64 {
        c.query_row(
            "SELECT count(*) FROM notes_fts WHERE notes_fts MATCH ?1",
            [q],
            |r| r.get(0),
        )
        .unwrap()
    };
    assert_eq!(find("гарантия"), 1);
    assert_eq!(find("ГАРАНТИЯ"), 1);
    assert_eq!(find("холод*"), 1);

    c.execute(
        "UPDATE notes SET body = 'Телефон банка 900' WHERE id = ?1",
        [&id],
    )
    .unwrap();
    assert_eq!(find("гарантия"), 0);
    assert_eq!(find("банка"), 1);

    c.execute("DELETE FROM notes WHERE id = ?1", [&id]).unwrap();
    assert_eq!(find("банка"), 0);
}

/// Настоящее обновление 1 → 2 (этап 6): данные на месте, копия сделана,
/// новые настройки появились; копия из версии 1 восстанавливается в версии 2.
#[test]
fn real_upgrade_from_first_version_and_old_backup_restores() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("budget.db");
    let account_id = {
        let db = Storage::open_with(&path, &opts(dir.path()), &MIGRATIONS[..1]).unwrap();
        insert_account(&db)
    };
    let old_copy = dir.path().join("old-copy.db");
    std::fs::copy(&path, &old_copy).unwrap();

    let mut db = Storage::open(&path, &opts(dir.path())).unwrap();
    assert_eq!(db.schema_version().unwrap(), storage::LATEST_VERSION);
    assert!(db.pre_migration_backup().is_some());
    let settings = budget_core::settings::all(db.conn()).unwrap();
    assert_eq!(settings["update_check"], "1");
    assert_eq!(settings["last_backup_at"], "");
    let n: i64 = db
        .conn()
        .query_row(
            "SELECT count(*) FROM accounts WHERE id = ?1",
            [&account_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 1);

    db.conn().execute("DELETE FROM accounts", []).unwrap();
    db.restore_from(&old_copy, &opts(dir.path())).unwrap();
    assert_eq!(db.schema_version().unwrap(), storage::LATEST_VERSION);
    let n: i64 = db
        .conn()
        .query_row("SELECT count(*) FROM accounts", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 1);
    assert_eq!(
        budget_core::settings::get(db.conn(), "update_check")
            .unwrap()
            .as_deref(),
        Some("1")
    );
}

/// Таблицы открытой схемы и их колонки (в порядке схемы), кроме служебных.
fn schema_tables(c: &rusqlite::Connection) -> Vec<(String, Vec<String>)> {
    let names: Vec<String> = c
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table'
             AND name NOT LIKE 'sqlite_%' AND name NOT LIKE 'notes_fts%' ORDER BY name",
        )
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    names
        .into_iter()
        .map(|t| {
            let cols: Vec<String> = c
                .prepare(&format!("PRAGMA table_info({t})"))
                .unwrap()
                .query_map([], |r| r.get(1))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
            (t, cols)
        })
        .collect()
}

/// Все строки таблицы по заданным колонкам, отсортированные, текстом.
fn dump(c: &rusqlite::Connection, table: &str, cols: &[String]) -> Vec<String> {
    let list = cols.join(", ");
    let mut rows: Vec<String> = c
        .prepare(&format!("SELECT {list} FROM {table}"))
        .unwrap()
        .query_map([], |r| {
            let mut s = String::new();
            for i in 0..cols.len() {
                let v: rusqlite::types::Value = r.get(i)?;
                s.push_str(&format!("{v:?}|"));
            }
            Ok(s)
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    rows.sort();
    rows
}

/// Сеем пример актуальным приложением, затем переносим только реальные
/// таблицы, поля и ключи настроек нужной старой версии.
fn seed_legacy_demo(db: &Storage, dir: &std::path::Path, today: &str) {
    let src = dir.join("demo-source.db");
    {
        let mut source = Storage::open(&src, &opts(dir)).unwrap();
        budget_core::demo::seed(source.conn_mut(), today).unwrap();
    }
    let c = db.conn();
    let tables = schema_tables(c);
    c.execute("ATTACH DATABASE ?1 AS src", [src.to_str().unwrap()])
        .unwrap();
    c.execute_batch("PRAGMA foreign_keys = OFF; BEGIN;")
        .unwrap();
    for (table, columns) in tables {
        if table == "settings" {
            c.execute(
                "UPDATE main.settings SET value = src.settings.value FROM src.settings
                 WHERE main.settings.key = src.settings.key",
                [],
            )
            .unwrap();
            continue;
        }
        let list = columns.join(", ");
        c.execute(&format!("DELETE FROM main.{table}"), []).unwrap();
        c.execute(
            &format!("INSERT INTO main.{table} ({list}) SELECT {list} FROM src.{table}"),
            [],
        )
        .unwrap();
    }
    c.execute_batch("COMMIT; PRAGMA foreign_keys = ON; DETACH DATABASE src;")
        .unwrap();
    let fk: i64 = c
        .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(fk, 0, "старая учебная база согласована");
}

/// База 0.15.2 (миграции 0001–0008) с данными примера обновляется до 0010
/// (через займы 0009)
/// без потерь: все прежние строки и колонки на месте, копия сделана,
/// новые расчёты работают на старых данных.
#[test]
fn upgrade_from_0_15_2_with_demo_data_keeps_everything() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("budget.db");
    let tables = {
        let db = Storage::open_with(&path, &opts(dir.path()), &MIGRATIONS[..8]).unwrap();
        assert_eq!(db.schema_version().unwrap(), 8);
        seed_legacy_demo(&db, dir.path(), "2026-10-20");
        schema_tables(db.conn())
    };
    let before: Vec<Vec<String>> = {
        let c = rusqlite::Connection::open(&path).unwrap();
        tables.iter().map(|(t, cols)| dump(&c, t, cols)).collect()
    };
    let txns = before[tables
        .iter()
        .position(|(t, _)| t == "transactions")
        .unwrap()]
    .len();
    assert!(txns > 50, "в примере много операций: {txns}");

    let db = Storage::open(&path, &opts(dir.path())).unwrap();
    assert_eq!(db.schema_version().unwrap(), LATEST_VERSION);
    assert!(
        db.pre_migration_backup().is_some(),
        "копия перед обновлением"
    );
    let c = db.conn();
    for ((t, cols), old) in tables.iter().zip(&before) {
        if t == "settings" {
            continue;
        }
        assert_eq!(&dump(c, t, cols), old, "таблица {t} не изменилась");
    }
    let settings = budget_core::settings::all(c).unwrap();
    assert_eq!(settings["budget_alerts"], "1");
    let old_settings = &before[tables.iter().position(|(t, _)| t == "settings").unwrap()];
    for row in old_settings {
        assert!(
            dump(c, "settings", &["key".into(), "value".into()]).contains(row),
            "настройка {row}"
        );
    }
    // Новые колонки пусты, представление совпадает с операциями.
    let (split, spread): (i64, i64) = c
        .query_row(
            "SELECT count(split_id), count(spread_months) FROM transactions",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((split, spread), (0, 0));
    let view: i64 = c
        .query_row("SELECT count(*) FROM txn_by_month", [], |r| r.get(0))
        .unwrap();
    assert_eq!(view as usize, txns);
    // Расчёты 0.16 работают на старых данных.
    budget_core::budgets::get(c, "2026-10", "2026-10-20").unwrap();
    budget_core::usual::compare(c, "2026-10", "2026-10-20").unwrap();
    budget_core::checks::list(c, "2026-10-20").unwrap();
    let h = budget_core::net_worth::history(c, "2026-10-20", Some(12)).unwrap();
    assert_eq!(h.points.len(), 12);
}

/// Настоящая схема 0.16 (0001–0009), а не новая база с подменённым user_version:
/// заём по дням и платёж с заметками переживают обновление и восстановление.
#[test]
fn upgrade_from_0_16_keeps_daily_loan_payments_notes_and_restores_old_backup() {
    use budget_core::accounts::{self, AccountInput};
    use budget_core::debts::{self, DebtInput, PaymentInput};
    use budget_core::notes::{self, NoteInput};

    const AS_OF: &str = "2026-10-20";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("budget.db");
    let options = opts(dir.path());
    let (card, debt, tables, before, balance, detail, interest) = {
        let mut db = Storage::open_with(&path, &options, &MIGRATIONS[..9]).unwrap();
        assert_eq!(db.schema_version().unwrap(), 9);
        let has_monthly_view: i64 = db
            .conn()
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE name = 'txn_by_month'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(has_monthly_view, 0);
        budget_core::categories::seed_defaults(db.conn()).unwrap();
        let card = accounts::create(
            db.conn(),
            &AccountInput {
                name: "Карта из 0.16".into(),
                kind: "debit".into(),
                currency_code: "RUB".into(),
                opening_balance: 1_000_000,
                opening_date: "2026-08-01".into(),
                credit_limit: None,
                include_in_total: true,
                invest_kind: None,
            },
        )
        .unwrap();
        let debt = debts::create(
            db.conn_mut(),
            &DebtInput {
                direction: "borrowed".into(),
                counterparty: "Банк 0.16".into(),
                note: Some("Исходные условия займа".into()),
                currency_code: "RUB".into(),
                principal: 30_000_000,
                issue_date: "2026-08-15".into(),
                rate_bp: 1_200,
                repayment_type: "annuity".into(),
                term_months: Some(24),
                first_payment_date: Some("2026-09-15".into()),
                maturity_date: None,
                account_id: Some(card.clone()),
                interest_method: Some("daily".into()),
                rate_period: None,
                pay_every: None,
                rate_changes: vec![],
                planned_early: vec![],
            },
        )
        .unwrap();
        let first = debts::get(db.conn(), &debt, AS_OF)
            .unwrap()
            .schedule
            .into_iter()
            .next()
            .unwrap();
        assert!(first.interest_part > 0);
        let payment = debts::pay(
            db.conn_mut(),
            &debt,
            &PaymentInput {
                date: first.due_date,
                account_id: card.clone(),
                principal: first.principal_part,
                interest: first.interest_part,
                schedule_id: Some(first.id),
                recalc_mode: None,
            },
        )
        .unwrap();
        let (principal_txn, interest_txn): (String, String) = db
            .conn()
            .query_row(
                "SELECT principal_transaction_id, interest_transaction_id
                 FROM debt_payments WHERE id = ?1",
                [&payment],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        for (body, transaction_id, debt_id) in [
            ("Подтверждение возврата долга", Some(principal_txn), None),
            ("Квитанция процентов", Some(interest_txn), None),
            ("Документы по займу", None, Some(debt.clone())),
        ] {
            notes::create(
                db.conn(),
                &NoteInput {
                    body: body.into(),
                    transaction_id,
                    debt_id,
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let c = db.conn();
        let tables = schema_tables(c);
        let before: Vec<Vec<String>> = tables.iter().map(|(t, cols)| dump(c, t, cols)).collect();
        let balance = accounts::balance(c, &card, None).unwrap();
        let detail = serde_json::to_value(debts::get(c, &debt, AS_OF).unwrap()).unwrap();
        assert_eq!(detail["card"]["interestMethod"], "daily");
        (
            card,
            debt,
            tables,
            before,
            balance,
            detail,
            first.interest_part,
        )
    };

    let mut db = Storage::open(&path, &options).unwrap();
    assert_eq!(db.schema_version().unwrap(), LATEST_VERSION);
    let old_backup = db
        .pre_migration_backup()
        .expect("перед переходом со схемы 9 нужна копия")
        .to_path_buf();
    {
        let copy = rusqlite::Connection::open_with_flags(
            &old_backup,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        assert_eq!(storage::schema_version(&copy).unwrap(), 9);
        for ((table, cols), old) in tables.iter().zip(&before) {
            assert_eq!(&dump(&copy, table, cols), old, "копия: {table}");
        }
    }

    let assert_migrated_data = |c: &rusqlite::Connection| {
        for ((table, cols), old) in tables.iter().zip(&before) {
            let current = dump(c, table, cols);
            if table == "settings" {
                for row in old {
                    assert!(current.contains(row), "прежняя настройка {row}");
                }
            } else {
                assert_eq!(&current, old, "данные 0.16: {table}");
            }
        }
        assert_eq!(accounts::balance(c, &card, None).unwrap(), balance);
        assert_eq!(
            serde_json::to_value(debts::get(c, &debt, AS_OF).unwrap()).unwrap(),
            detail,
            "условия, график и платёж по займу не пересчитаны миграцией"
        );
        let violations: i64 = c
            .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(violations, 0);
        let extras: i64 = c
            .query_row(
                "SELECT count(*) FROM transactions
                 WHERE split_id IS NOT NULL OR spread_months IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(extras, 0, "старые платежи не стали чеками или рассрочками");
        let (actual, monthly): (i64, i64) = c
            .query_row(
                "SELECT (SELECT count(*) FROM transactions),
                        (SELECT count(*) FROM txn_by_month)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(monthly, actual);
        let summary = budget_core::reports::period_summary(c, "2026-08-01", "2026-09-30").unwrap();
        assert_eq!(summary.income, 0, "выдача займа осталась переводом");
        assert_eq!(summary.expense, interest, "основной долг не стал расходом");
    };
    assert_migrated_data(db.conn());

    // Вносим второй платёж уже в 0.17, чтобы восстановление действительно
    // заменяло изменённые финансовые данные, а не повторно открывало их.
    let next = debts::get(db.conn(), &debt, AS_OF)
        .unwrap()
        .schedule
        .into_iter()
        .find(|row| row.status == "pending")
        .unwrap();
    let later_payment = debts::pay(
        db.conn_mut(),
        &debt,
        &PaymentInput {
            date: next.due_date,
            account_id: card.clone(),
            principal: next.principal_part,
            interest: next.interest_part,
            schedule_id: Some(next.id),
            recalc_mode: None,
        },
    )
    .unwrap();
    assert_ne!(accounts::balance(db.conn(), &card, None).unwrap(), balance);
    let safety = db.restore_from(&old_backup, &options).unwrap();
    assert_eq!(db.schema_version().unwrap(), LATEST_VERSION);
    assert_migrated_data(db.conn());

    // Страховка сохраняет состояние 0.17 до восстановления: второй платёж
    // есть там, но отсутствует в восстановленной и обновлённой базе 0.16.
    let safety =
        rusqlite::Connection::open_with_flags(safety, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    assert_eq!(storage::schema_version(&safety).unwrap(), LATEST_VERSION);
    let payments_in_safety: i64 = safety
        .query_row(
            "SELECT count(*) FROM debt_payments WHERE id = ?1",
            [&later_payment],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(payments_in_safety, 1);
    let restored_payment: i64 = db
        .conn()
        .query_row(
            "SELECT count(*) FROM debt_payments WHERE id = ?1",
            [&later_payment],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(restored_payment, 0);
}

/// Настоящая схема 0.17 (0001–0010) с данными примера обновляется до 0.18
/// (0011_forecast): прежние таблицы не меняются, сценариев нет, прогноз и
/// поток денег считаются на старых данных.
#[test]
fn upgrade_from_0_17_keeps_data_and_forecast_works() {
    const AS_OF: &str = "2026-10-20";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("budget.db");
    let options = opts(dir.path());
    let (tables, before) = {
        let db = Storage::open_with(&path, &options, &MIGRATIONS[..10]).unwrap();
        assert_eq!(db.schema_version().unwrap(), 10);
        seed_legacy_demo(&db, dir.path(), AS_OF);
        let c = db.conn();
        let tables = schema_tables(c);
        assert!(!tables.iter().any(|(t, _)| t.starts_with("forecast_")));
        let before: Vec<Vec<String>> = tables.iter().map(|(t, cols)| dump(c, t, cols)).collect();
        (tables, before)
    };
    let db = Storage::open(&path, &options).unwrap();
    assert_eq!(db.schema_version().unwrap(), LATEST_VERSION);
    assert!(
        db.pre_migration_backup().is_some(),
        "копия перед обновлением"
    );
    let c = db.conn();
    for ((t, cols), old) in tables.iter().zip(&before) {
        let now = dump(c, t, cols);
        if t == "settings" {
            // Новые версии добавляют свои настройки; прежние не меняются.
            assert!(
                old.iter().all(|r| now.contains(r)),
                "настройки не изменились"
            );
            continue;
        }
        assert_eq!(&now, old, "таблица {t} не изменилась");
    }
    assert!(budget_core::forecast::list(c).unwrap().is_empty());
    let f = budget_core::forecast::forecast(c, AS_OF, None).unwrap();
    assert_eq!(f.months.len(), budget_core::forecast::HORIZON);
    assert!(f.history_months > 0, "в примере есть прошлые месяцы");
    budget_core::forecast::flow(c, "month", "2026-09").unwrap();
    budget_core::forecast::flow(c, "year", "2026-10").unwrap();
}

/// Каждый файл `NNNN_имя.sql` зарегистрирован ровно под своим номером и
/// именем, номера идут подряд без повторов: параллельные ветки не могут
/// незаметно занять один номер (0.21 — 0013, 0.22 — 0014).
#[test]
fn migration_files_match_their_numbers() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.ends_with(".sql"))
        .collect();
    files.sort();
    assert_eq!(files.len(), MIGRATIONS.len(), "файлы: {files:?}");
    for (i, (file, m)) in files.iter().zip(MIGRATIONS).enumerate() {
        assert_eq!(m.version, i as i64 + 1);
        assert_eq!(file, &format!("{:04}_{}.sql", m.version, m.name));
        let sql = std::fs::read_to_string(dir.join(file)).unwrap();
        assert_eq!(sql, m.sql, "{file} зарегистрирован не под своим номером");
    }
    let at = |v: i64| MIGRATIONS.iter().find(|m| m.version == v).unwrap().name;
    assert_eq!(at(13), "clear_and_safe");
    assert_eq!(at(14), "import_matching");
    assert_eq!(at(15), "reminders_ahead");
    assert_eq!(at(16), "free_and_reserves");
    assert_eq!(at(19), "ui_modules_and_prefs");
    assert_eq!(at(20), "fine_settings");
    assert_eq!(at(21), "txn_history");
    assert_eq!(at(22), "account_groups_look");
    assert_eq!(at(23), "budget_kinds_groups");
    assert_eq!(at(24), "import_deleted");
    assert_eq!(at(25), "budget_start_provenance");
    assert_eq!(at(26), "account_reconciliations");
    assert_eq!(at(27), "reminder_actual_links");
    assert_eq!(at(28), "goal_funding");
    assert_eq!(at(29), "subscription_series");
    assert_eq!(at(30), "reminder_plan_sources");
    assert_eq!(at(31), "import_refund_counts");
    assert_eq!(at(32), "invest_plan_currency");
    assert_eq!(at(33), "spending_exclusions");
    assert_eq!(at(34), "home_without_transfers");
    assert_eq!(at(35), "home_transfer_turnover");
    assert_eq!(at(36), "bank_analytics");
    assert_eq!(at(37), "operation_inclusion");
    assert_eq!(at(38), "unpaired_own_transfer");
    assert_eq!(at(39), "tbank_roundings");
    assert_eq!(at(40), "bank_transfer_settings");
    assert_eq!(at(41), "statement_repairs");
    assert_eq!(at(42), "statement_review");
    assert_eq!(at(43), "transfer_rules");
    assert_eq!(at(44), "habit_goal");
    assert_eq!(at(45), "money_review");
    assert_eq!(at(46), "salary_categories");
    assert_eq!(at(47), "free_view");
    assert_eq!(at(48), "report_ranges");
    assert_eq!(LATEST_VERSION, 48);
}
