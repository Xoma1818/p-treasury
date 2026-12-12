//! Копии файла базы через SQLite backup API.
//!
//! Копия пишется во временный файл и затем переименовывается, чтобы в
//! облачную папку (например, Яндекс.Диск) не попала недописанная копия.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::backup::Backup;
use rusqlite::Connection;

use super::{OpenOptions, PRE_MIGRATION_PREFIX};
use crate::Result;

pub fn backup_to(conn: &Connection, dest: &Path) -> Result<()> {
    if let Some(dir) = dest.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut tmp_name = dest.as_os_str().to_owned();
    tmp_name.push(".part");
    let tmp = Path::new(&tmp_name);
    // Остатки копии, прерванной падением или выключением компьютера.
    remove_part(tmp)?;
    let written = (|| -> Result<()> {
        let mut target = Connection::open(tmp)?;
        let backup = Backup::new(conn, &mut target)?;
        backup.run_to_completion(256, Duration::from_millis(10), None)?;
        drop(backup);
        // Копия — один самостоятельный файл: без режима WAL её открытие (проверка
        // перед восстановлением) не оставит рядом файлов -wal и -shm.
        target.pragma_update_and_check(None, "journal_mode", "DELETE", |_| Ok(()))?;
        Ok(())
    })()
    .and_then(|()| fs::rename(tmp, dest).map_err(Into::into));
    if written.is_err() {
        // Кончилось место или пропал диск: недописанный файл только занимает место,
        // а прошлая копия `dest` остаётся нетронутой.
        let _ = remove_part(tmp);
    }
    written
}

/// Удалить недописанную копию вместе со служебными файлами SQLite.
fn remove_part(tmp: &Path) -> Result<()> {
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let mut name = tmp.as_os_str().to_owned();
        name.push(suffix);
        let p = Path::new(&name);
        if p.exists() {
            fs::remove_file(p)?;
        }
    }
    Ok(())
}

/// Системные страховки разных бюджетов пишутся в одну папку. Независимые
/// имена нужны и готовым копиям, и их временным файлам во время записи.
pub(super) fn safety_copy(
    conn: &Connection,
    opts: &OpenOptions,
    schema: Option<i64>,
    stamp: &str,
    source: &Path,
) -> Result<PathBuf> {
    let (prefix, version) = match schema {
        Some(v) => (PRE_MIGRATION_PREFIX, format!("v{v}-")),
        None => ("before-restore", String::new()),
    };
    write_safety(conn, opts, prefix, &version, stamp, source)
}

pub fn backup_before_install(conn: &Connection, opts: &OpenOptions) -> Result<PathBuf> {
    write_safety(
        conn,
        opts,
        "before-app-update",
        "",
        &crate::time::file_stamp(),
        Path::new(conn.path().unwrap_or_default()),
    )
}

fn write_safety(
    conn: &Connection,
    opts: &OpenOptions,
    prefix: &str,
    version: &str,
    stamp: &str,
    source: &Path,
) -> Result<PathBuf> {
    let id = uuid::Uuid::now_v7().simple();
    let path = opts
        .backup_dir
        .join(format!("{prefix}-{version}{stamp}-{id}.db"));
    if path.try_exists()? {
        return crate::error::invalid("имя страховочной копии уже занято");
    }
    backup_to(conn, &path)?;
    fs::File::open(&path)?;
    // Даже при переводе часов назад или нулевом лимите нельзя начать
    // миграцию без только что созданной страховки. Исходник не ротируем.
    prune(
        &opts.backup_dir,
        prefix,
        opts.keep_backups.saturating_sub(1),
        &[&path, source, Path::new(conn.path().unwrap_or_default())],
    )?;
    fs::File::open(&path)?;
    Ok(path)
}

/// Старые имена оканчиваются на метку времени, новые содержат ещё UUIDv7.
/// Версия схемы не входит в ключ сортировки.
fn sort_key(name: &str, prefix: &str) -> Option<(chrono::NaiveDateTime, Option<uuid::Uuid>)> {
    let mut rest = name
        .strip_prefix(prefix)?
        .strip_prefix('-')?
        .strip_suffix(".db")?;
    if prefix == PRE_MIGRATION_PREFIX {
        let (version, tail) = rest.strip_prefix('v')?.split_once('-')?;
        if !version.bytes().all(|b| b.is_ascii_digit()) || version.parse::<i64>().ok()? < 1 {
            return None;
        }
        rest = tail;
    }
    let date = rest.get(..15)?;
    let time = chrono::NaiveDateTime::parse_from_str(date, "%Y%m%d-%H%M%S").ok()?;
    let id = if rest.len() == 15 {
        None
    } else {
        let tail = rest[15..].strip_prefix('-')?;
        let value = uuid::Uuid::parse_str(tail).ok()?;
        if tail.len() != 32 || value.get_version_num() != 7 {
            return None;
        }
        Some(value)
    };
    Some((time, id))
}

/// Оставить `keep` самых новых системных копий по дате в имени.
pub fn prune_backups(dir: &Path, prefix: &str, keep: usize) -> Result<()> {
    prune(dir, prefix, keep, &[])
}

fn prune(dir: &Path, prefix: &str, keep: usize, protected: &[&Path]) -> Result<()> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        // Сравниваем только имя. Пути к рабочей базе и источнику могут
        // отличаться регистром или проходить через ссылку на эту папку.
        if protected.iter().any(|file| {
            file.file_name()
                .is_some_and(|protected| protected.eq_ignore_ascii_case(name))
        }) {
            continue;
        }
        let path = entry.path();
        if let Some(part) = name.strip_suffix(".part") {
            // Соседний процесс может ещё писать свою копию.
            if sort_key(part, prefix).is_some()
                && entry
                    .metadata()?
                    .modified()?
                    .elapsed()
                    .is_ok_and(|age| age.as_secs() > 86_400)
            {
                remove_part(&path)?;
            }
        } else if let Some(key) = sort_key(name, prefix) {
            files.push((key, path));
        }
    }
    files.sort();
    let excess = files.len().saturating_sub(keep);
    for (_, old) in &files[..excess] {
        fs::remove_file(old)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{Storage, MIGRATIONS};

    #[test]
    fn install_snapshots_rotate_only_after_a_new_copy() {
        let dir = tempfile::tempdir().unwrap();
        let opts = OpenOptions {
            backup_dir: dir.path().to_path_buf(),
            keep_backups: 2,
        };
        let db = Storage::open_in_memory().unwrap();
        let unrelated = dir.path().join("before-app-update-personal.db");
        fs::write(&unrelated, "untouched").unwrap();
        let first = backup_before_install(db.conn(), &opts).unwrap();
        let second = backup_before_install(db.conn(), &opts).unwrap();
        assert_ne!(first, second);
        assert!(first.exists() && second.exists());
        let latest = backup_before_install(db.conn(), &opts).unwrap();
        crate::backups::verify(&latest).unwrap();
        assert_eq!(fs::read_to_string(unrelated).unwrap(), "untouched");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);
    }

    #[test]
    fn unavailable_safety_folder_stops_migration_and_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let opts = OpenOptions {
            backup_dir: dir.path().join("blocked"),
            keep_backups: 10,
        };
        fs::write(&opts.backup_dir, "occupied").unwrap();
        let path = dir.path().join("old.db");
        drop(Storage::open_with(&path, &opts, &MIGRATIONS[..43]).unwrap());
        assert!(Storage::open(&path, &opts).is_err());
        assert_eq!(crate::backups::inspect(&path).unwrap().schema_version, 43);

        let mut live = Storage::open_in_memory().unwrap();
        let conn = live.conn();
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('test', 'unchanged')",
            [],
        )
        .unwrap();
        assert!(live.restore_from(&path, &opts).is_err());
        assert_eq!(
            crate::settings::get(live.conn(), "test")
                .unwrap()
                .as_deref(),
            Some("unchanged")
        );
        assert_eq!(fs::read_to_string(&opts.backup_dir).unwrap(), "occupied");
    }

    #[test]
    fn fixed_second_keeps_both_budgets_and_the_legacy_copy() {
        let dir = tempfile::tempdir().unwrap();
        let opts = OpenOptions {
            backup_dir: dir.path().to_owned(),
            keep_backups: 3,
        };
        let stamp = "20261212-120000";
        let legacy = dir.path().join(format!("before-update-v43-{stamp}.db"));
        fs::write(&legacy, "legacy").unwrap();
        let a = Connection::open_in_memory().unwrap();
        let b = Connection::open_in_memory().unwrap();
        a.execute_batch("CREATE TABLE totals AS SELECT 1275 AS cents;")
            .unwrap();
        b.execute_batch("CREATE TABLE totals AS SELECT 935 AS cents;")
            .unwrap();
        for schema in [Some(43), None] {
            let first = safety_copy(&a, &opts, schema, stamp, Path::new("a.db")).unwrap();
            let second = safety_copy(&b, &opts, schema, stamp, Path::new("b.db")).unwrap();
            assert_ne!(first, second);
            for (file, cents) in [(first, 1275), (second, 935)] {
                let db = Connection::open(file).unwrap();
                let saved: i64 = db
                    .query_row("SELECT cents FROM totals", [], |r| r.get(0))
                    .unwrap();
                assert_eq!(saved, cents);
            }
        }
        assert_eq!(fs::read_to_string(legacy).unwrap(), "legacy");
    }

    #[test]
    fn rotation_uses_dates_and_pins_the_written_copy_even_after_a_clock_change() {
        let dir = tempfile::tempdir().unwrap();
        let mut opts = OpenOptions {
            backup_dir: dir.path().to_owned(),
            keep_backups: 2,
        };
        let older = dir.path().join("before-update-v9-20250101-120000.db");
        let newer = dir.path().join("before-update-v40-20260101-120000.db");
        let personal = dir
            .path()
            .join("before-update-v1-20200101-000000-personal.db");
        let other = dir.path().join("before-update-personal.db.part");
        for path in [&older, &newer, &personal, &other] {
            fs::write(path, "existing").unwrap();
        }
        let db = Connection::open_in_memory().unwrap();
        let first =
            safety_copy(&db, &opts, Some(43), "20230101-000000", Path::new("a.db")).unwrap();
        assert!(!older.exists());
        assert!(newer.exists() && first.exists());
        opts.keep_backups = 0;
        let second = safety_copy(&db, &opts, Some(43), "20220101-000000", &first).unwrap();
        assert!(first.is_file() && second.is_file());
        assert!(!newer.exists());
        assert!(personal.is_file() && other.is_file());
    }
}
