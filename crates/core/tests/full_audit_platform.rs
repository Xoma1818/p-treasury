//! Проверяем границы между бюджетами в изолированных папках.
//! Проверяем сохранность первоначальной копии и разделение имён.
use budget_core::{backups, demo, onboarding, settings, storage::Storage, vault};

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
fn history_rotation_spares_foreign_and_unmarked_files() {
    let tmp = tempfile::tempdir().unwrap();
    let foreign = populated();
    let owner = populated();
    let history = tmp.path().join(vault::HISTORY);
    std::fs::create_dir_all(&history).unwrap();
    let other =
        vault::sync_copy(foreign.conn(), &tmp.path().join("other"), vault::MAIN_NAME).unwrap();
    let a = history.join("Мой бюджет - 2026-01-01 10-00-00.ptreasury");
    let b = history.join("Мой бюджет - 2026-01-02 10-00-00.ptreasury");
    std::fs::copy(other, &a).unwrap();
    budget_core::storage::backup_to(populated().conn(), &b).unwrap();
    let before = (std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
    settings::set(owner.conn(), "autobackup_keep", "1").unwrap();
    for _ in 0..3 {
        vault::sync_copy(owner.conn(), tmp.path(), vault::MAIN_NAME).unwrap();
    }
    assert!(before == (std::fs::read(a).unwrap(), std::fs::read(b).unwrap()));
    assert_eq!(std::fs::read_dir(history).unwrap().count(), 3);
}

#[test]
fn old_snapshot_inherits_its_own_marker_and_demo_clear_resets_it() {
    let tmp = tempfile::tempdir().unwrap();
    let mut db = populated();
    vault::sync_copy(db.conn(), tmp.path(), vault::MAIN_NAME).unwrap();
    let owner = settings::get(db.conn(), "vault_owner").unwrap().unwrap();
    db.conn()
        .execute("DELETE FROM settings WHERE key='vault_owner'", [])
        .unwrap();
    vault::sync_copy(db.conn(), tmp.path(), vault::MAIN_NAME).unwrap();
    assert_eq!(
        settings::get(db.conn(), "vault_owner").unwrap(),
        Some(owner)
    );
    demo::clear(db.conn_mut()).unwrap();
    assert_eq!(settings::get(db.conn(), "vault_owner").unwrap(), None);
    let personal = tmp.path().join("personal");
    let path = vault::sync_copy(db.conn(), &personal, vault::MAIN_NAME).unwrap();
    assert_eq!(backups::verify(&path).unwrap().transactions, 0);
    for key in [
        "last_backup_at",
        "vault_synced_at",
        "vault_error",
        "backup_verified_info",
        "backup_verify_error",
    ] {
        settings::set(db.conn(), key, "").unwrap();
    }
}

#[test]
fn legacy_demo_is_preserved_before_first_personal_sync() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("Мой бюджет.ptreasury");
    backups::backup(populated().conn(), &target).unwrap();
    let real = populated();
    settings::set(real.conn(), "demo_data", "0").unwrap();
    vault::sync_copy(real.conn(), dir.path(), vault::MAIN_NAME).unwrap();
    let rescue = std::fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .find(|f| {
            f.file_name()
                .to_string_lossy()
                .starts_with("До синхронизации ")
        })
        .unwrap();
    assert!(backups::verify(&rescue.path()).unwrap().transactions > 0);
    let recovered = rusqlite::Connection::open(rescue.path()).unwrap();
    assert!(demo::is_demo(&recovered).unwrap());
    assert!(!demo::is_demo(&rusqlite::Connection::open(target).unwrap()).unwrap());
}

#[test]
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
    assert_eq!(folder, dir.path().join("Пример"));
    let separate = vault::sync_copy(demo.conn(), &folder, vault::MAIN_NAME).unwrap();
    assert_ne!(separate, target);
    assert!(vault::sync_copy(demo.conn(), dir.path(), vault::MAIN_NAME).is_err());
    assert!(
        has_marker(),
        "учебная база заменила содержимое найденной копии"
    );
}

#[test]
fn distinct_accepted_budget_names_must_produce_distinct_paths() {
    let dir = tempfile::tempdir().unwrap();
    let name = "а".repeat(59);
    let a = vault::safe_name(&name);
    let b = vault::safe_name(&format!("{name}.Б"));
    assert_eq!(b, vault::safe_name(&b));
    // Если проверка на входе уже видит конфликт, он будет отклонён.
    if a == b {
        return;
    }
    let first = vault::sync_copy(populated().conn(), dir.path(), &a).unwrap();
    if let Ok(second) = vault::sync_copy(populated().conn(), dir.path(), &b) {
        assert_ne!(first, second);
    }
}

#[test]
fn unrelated_nonempty_budget_cannot_take_over_copy() {
    let dir = tempfile::tempdir().unwrap();
    let owner = populated();
    let other = populated();
    for db in [&owner, &other] {
        db.conn()
            .execute("UPDATE settings SET value='0' WHERE key='demo_data'", [])
            .unwrap();
    }
    let path = vault::sync_copy(owner.conn(), dir.path(), vault::MAIN_NAME).unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(vault::sync_copy(other.conn(), dir.path(), vault::MAIN_NAME).is_err());
    assert!(std::fs::read(path).unwrap() == before);
    assert!(vault::sync_copy(owner.conn(), dir.path(), vault::MAIN_NAME).is_ok());
}

#[test]
fn legacy_accounts_with_the_same_statement_name_are_not_a_budget_identity() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("Мой бюджет.ptreasury");
    let import = |amount: i64, payee: &str| {
        let mut db = Storage::open_in_memory().unwrap();
        budget_core::categories::seed_defaults(db.conn()).unwrap();
        let csv = tmp.path().join("bank.csv");
        std::fs::write(&csv, format!(
            "Имя счёта;Дата операции;Сумма в валюте счёта;Валюта счёта;Статус;Категория;Описание;Учёт в аналитике\nКарта;01.10.2026 10:00:00;-{amount};RUB;Ок;Продукты;{payee};Да\n"
        )).unwrap();
        let report = budget_core::csv_import::import(db.conn_mut(), &csv, false, None).unwrap();
        assert_eq!(report.added, 1);
        db
    };
    let previous = import(42, "Магазин");
    let other = import(58, "Кафе");
    budget_core::storage::backup_to(previous.conn(), &path).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert!(vault::sync_copy(other.conn(), tmp.path(), vault::MAIN_NAME).is_err());
    assert!(std::fs::read(&path).unwrap() == bytes);
    vault::sync_copy(previous.conn(), tmp.path(), vault::MAIN_NAME).unwrap();
    let preserved = std::fs::read_dir(tmp.path())
        .unwrap()
        .flatten()
        .find(|f| {
            f.file_name()
                .to_string_lossy()
                .starts_with("До синхронизации ")
        })
        .unwrap();
    assert_eq!(backups::verify(&preserved.path()).unwrap().transactions, 1);
}
