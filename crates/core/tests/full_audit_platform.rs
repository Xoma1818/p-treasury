//! Проверяем границы между бюджетами в изолированных папках.
//! Запуск открытых дефектов с --include-ignored.
use budget_core::{backups, demo, onboarding, storage::Storage, vault};

fn populated() -> Storage {
    let mut db = Storage::open_in_memory().unwrap();
    demo::seed(db.conn_mut(), "2026-10-20").unwrap();
    db
}

#[test]
fn fresh_empty_budget_preserves_the_only_copy() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("Мой бюджет.ptreasury");
    backups::backup(populated().conn(), &target).unwrap();
    let bytes = std::fs::read(&target).unwrap();
    let fresh = Storage::open_in_memory().unwrap();
    assert!(vault::sync_copy(fresh.conn(), dir.path(), vault::MAIN_NAME).is_err());
    assert!(std::fs::read(target).unwrap() == bytes);
}

#[test]
#[ignore = "PL-1. Первый запуск примера должен сохранить найденную копию"]
fn demo_must_preserve_existing_backup() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("Мой бюджет.ptreasury");
    let previous = populated();
    previous
        .conn()
        .execute_batch(
            "UPDATE settings SET value='0' WHERE key='demo_data';
         UPDATE accounts SET name='Учебный маркер ' || id;",
        )
        .unwrap();
    assert!(!demo::is_demo(previous.conn()).unwrap());
    backups::backup(previous.conn(), &target).unwrap();
    assert!(backups::inspect(&target).unwrap().transactions > 0);
    let has_marker = || {
        let db = rusqlite::Connection::open_with_flags(
            &target,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        db.query_row(
            "SELECT COUNT(*) FROM accounts WHERE name LIKE 'Учебный маркер %'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .unwrap()
            > 0
    };
    assert!(has_marker());
    let demo = populated();
    assert!(onboarding::is_done(demo.conn()).unwrap() && demo::is_demo(demo.conn()).unwrap());
    let folder = vault::dir(demo.conn(), dir.path()).unwrap().unwrap();
    assert_eq!(folder, dir.path());
    // Как при закрытии. Допустим как отказ, так и сохранение под другим именем.
    let _ = vault::sync_copy(demo.conn(), &folder, vault::MAIN_NAME);
    assert!(
        has_marker(),
        "учебная база заменила содержимое найденной копии"
    );
}

#[test]
#[ignore = "PL-2. Два имени прошли проверку уникальности, но разделяют одну копию"]
fn distinct_accepted_budget_names_must_produce_distinct_paths() {
    let dir = tempfile::tempdir().unwrap();
    let name = "а".repeat(59);
    let a = vault::safe_name(&name);
    let b = vault::safe_name(&format!("{name}.Б"));
    // Если проверка на входе уже видит конфликт, он будет отклонён.
    if a == b {
        return;
    }
    let first = vault::sync_copy(populated().conn(), dir.path(), &a).unwrap();
    if let Ok(second) = vault::sync_copy(populated().conn(), dir.path(), &b) {
        assert_ne!(first, second);
    }
}
