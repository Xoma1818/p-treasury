//! Два бюджета одной схемы с совпадающими ID. Проверяем миграцию и замену базы.
use budget_core::habits::goal;
use budget_core::storage::{backup_to, OpenOptions, Storage, MIGRATIONS};
use budget_core::{accounts, backups};

const DAY: &str = "2026-12-12";

fn check_budget(db: &Storage) {
    let c = db.conn();
    assert_eq!(accounts::balance(c, "card", None).unwrap(), 6_954_000);
    assert_eq!(accounts::balance(c, "cash", None).unwrap(), 300_000);
    let ledger: (i64, i64) = c
        .query_row("SELECT count(*),sum(amount) FROM transactions", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!(ledger, (3, 1_046_000));
    let rule: (String, i64) = c
        .query_row(
            "SELECT payee,own FROM transfer_rules WHERE id='rule'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(rule, ("Получатель".into(), 0));
    let errors: i64 = c
        .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(errors, 0);
}

#[test]
fn migration_and_restore_isolate_goal_even_with_the_same_category_id() {
    let root = tempfile::tempdir().unwrap();
    let opts = OpenOptions {
        backup_dir: root.path().join("copies"),
        keep_backups: 10,
    };
    let a = root.path().join("A.db");
    let b = root.path().join("B.db");
    let archived = root.path().join("before.db");
    {
        let db = Storage::open_with(&a, &opts, &MIGRATIONS[..43]).unwrap();
        let c = db.conn();
        c.execute_batch(
            "INSERT INTO accounts(id,name,type,currency_code,opening_balance,opening_date,sort_order,created_at,updated_at)
             VALUES ('card','Карта','debit','RUB',8000000,'2026-01-01',0,datetime('now'),datetime('now')),
                    ('cash','Наличные','cash','RUB',300000,'2026-01-01',1,datetime('now'),datetime('now'));
             INSERT INTO categories(id,name,kind,created_at,updated_at)
             VALUES ('food','Кафе','expense',datetime('now'),datetime('now'));
             INSERT INTO transfer_rules(id, revision, account_id, currency_code, income, category, payee, own)
             VALUES ('rule','revision','card','RUB',0,'Переводы','Получатель',0);"
        ).unwrap();
        for (id, value) in [("a", 234_000), ("b", 623_000), ("c", 189_000)] {
            c.execute("INSERT INTO transactions(id,type,date,account_id,amount,category_id,created_at,updated_at)
                       VALUES (?1,'expense','2026-12-11','card',?2,'food',datetime('now'),datetime('now'))", (id, value)).unwrap();
        }
        check_budget(&db);
        backup_to(c, &archived).unwrap();
    }

    let mut first = Storage::open(&a, &opts).unwrap();
    let pre = first.pre_migration_backup().unwrap().to_owned();
    assert_eq!(backups::verify(&pre).unwrap().schema_version, 43);
    assert!(first.schema_version().unwrap() >= 44);
    check_budget(&first);
    goal::start(first.conn_mut(), "food", DAY, 2, DAY).unwrap();
    drop(first);

    let mut second = Storage::open(&b, &opts).unwrap();
    second.restore_from(&archived, &opts).unwrap();
    check_budget(&second);
    assert!(goal::view(second.conn(), None, DAY).unwrap().is_none());
    goal::start(second.conn_mut(), "food", DAY, 1, DAY).unwrap();
    let invalid = root.path().join("invalid.db");
    std::fs::write(&invalid, b"broken").unwrap();
    assert!(second.restore_from(&invalid, &opts).is_err());
    check_budget(&second);
    let saved = |db: &Storage| {
        goal::view(db.conn(), None, DAY)
            .unwrap()
            .unwrap()
            .target
            .unwrap()
    };
    assert_eq!(saved(&second), 1);
    let safety = second.restore_from(&pre, &opts).unwrap();
    check_budget(&second);
    assert!(goal::view(second.conn(), None, DAY).unwrap().is_none());
    assert_eq!(saved(&Storage::rehearse_restore(&safety).unwrap()), 1);
    let original = Storage::open(&a, &opts).unwrap();
    check_budget(&original);
    assert_eq!(saved(&original), 2);
    assert_eq!(backups::verify(&archived).unwrap().schema_version, 43);
}
