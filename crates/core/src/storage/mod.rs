//! Хранение: подключение к SQLite, миграции, резервные копии.
//!
//! Это единственное место, которое открывает базу. Остальные модули ядра
//! получают `&Connection` или `&Transaction` отсюда.

mod backup;
mod migrations;

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

pub use backup::{backup_before_install, backup_to, prune_backups};
pub use migrations::{migrate, Migration, LATEST_VERSION, MIGRATIONS};

use crate::{time, Error, Result};

/// Префикс имени копии, которая делается перед миграцией.
pub const PRE_MIGRATION_PREFIX: &str = "before-update";

pub struct OpenOptions {
    /// Куда класть копию перед миграцией (папка данных приложения).
    pub backup_dir: PathBuf,
    /// Сколько копий перед миграцией хранить.
    pub keep_backups: usize,
}

pub struct Storage {
    conn: Connection,
    path: PathBuf,
    /// Копия, сделанная перед миграцией при этом открытии (если была).
    pre_migration_backup: Option<PathBuf>,
}

impl Storage {
    /// Открыть файл данных: настроить SQLite, проверить версию схемы,
    /// при необходимости сделать копию и применить миграции.
    pub fn open(path: &Path, opts: &OpenOptions) -> Result<Self> {
        Self::open_with(path, opts, MIGRATIONS)
    }

    pub fn open_with(path: &Path, opts: &OpenOptions, migrations: &[Migration]) -> Result<Self> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let existed = fs::metadata(path).map(|m| m.len() > 0).unwrap_or(false);
        let mut conn = Connection::open(path)?;
        configure(&conn)?;

        let supported = migrations.last().map_or(0, |m| m.version);
        let current = schema_version(&conn)?;
        if current > supported {
            return Err(Error::SchemaTooNew {
                found: current,
                supported,
            });
        }

        let mut pre_migration_backup = None;
        if current < supported && existed && current > 0 {
            pre_migration_backup = Some(backup::safety_copy(
                &conn,
                opts,
                Some(current),
                &time::file_stamp(),
                path,
            )?);
        }

        migrate(&mut conn, migrations).map_err(|e| match e {
            Error::Migration {
                version, source, ..
            } => Error::Migration {
                version,
                backup: pre_migration_backup.clone(),
                source,
            },
            other => other,
        })?;
        ensure_indexes(&conn)?;

        Ok(Self {
            conn,
            path: path.to_path_buf(),
            pre_migration_backup,
        })
    }

    /// База в памяти для тестов.
    pub fn open_in_memory() -> Result<Self> {
        Self::open_in_memory_with(MIGRATIONS)
    }

    /// Для книги старой версии сначала нужна исходная схема, без новых полей.
    pub(crate) fn open_in_memory_with(migrations: &[Migration]) -> Result<Self> {
        let mut conn = Connection::open_in_memory()?;
        configure(&conn)?;
        migrate(&mut conn, migrations)?;
        ensure_indexes(&conn)?;
        Ok(Self {
            conn,
            path: PathBuf::from(":memory:"),
            pre_migration_backup: None,
        })
    }

    /// Пробное восстановление: копия `src` загружается в базу в памяти и
    /// проходит те же миграции, что и при настоящем восстановлении. Рабочие
    /// данные и файл копии не меняются.
    pub fn rehearse_restore(src: &Path) -> Result<Self> {
        Self::upgrade_snapshot(Self::read_snapshot(src)?)
    }

    /// Читаем согласованное состояние SQLite, включая подтверждённые страницы WAL.
    /// Предпросмотр, пробная проверка и восстановление используют один путь.
    pub(crate) fn read_snapshot(src: &Path) -> Result<Connection> {
        let mut source =
            Connection::open_with_flags(src, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let tx = source.transaction()?;
        let mut conn = Connection::open_in_memory()?;
        {
            let backup = rusqlite::backup::Backup::new(&tx, &mut conn)?;
            backup.run_to_completion(256, std::time::Duration::from_millis(0), None)?;
        }
        Ok(conn)
    }

    /// Размер и страницы берём из одного снимка с учётом подтверждённого WAL.
    /// Пустая база назначения сохраняет размер страниц источника.
    pub(crate) fn working_copy(&self, memory_limit: i64) -> Result<Connection> {
        let source = self.conn.unchecked_transaction()?;
        let bytes: i64 = source.query_row(
            "SELECT page_count * page_size FROM pragma_page_count, pragma_page_size",
            [],
            |r| r.get(0),
        )?;
        let mut copy = if bytes <= memory_limit {
            let conn = Connection::open_in_memory()?;
            conn.pragma_update(None, "temp_store", "MEMORY")?;
            conn
        } else {
            // Пустое имя — личная временная база SQLite. Страницы сверх кеша
            // уходят на диск. SQLite удаляет файл при закрытии, в том числе
            // при выходе по ошибке. Размер кеша задаём в КиБ.
            let conn = Connection::open("")?;
            conn.pragma_update(None, "temp_store", "FILE")?;
            conn.pragma_update(None, "cache_size", -8192)?;
            conn
        };
        self.copy_into(&mut copy)?;
        source.rollback()?;
        Ok(Self::upgrade_snapshot(copy)?.conn)
    }

    pub(crate) fn upgrade_snapshot(mut conn: Connection) -> Result<Self> {
        configure(&conn)?;
        let version = schema_version(&conn)?;
        if !(1..=LATEST_VERSION).contains(&version) {
            return crate::error::invalid("неподдерживаемая версия данных в копии");
        }
        migrate(&mut conn, MIGRATIONS)?;
        ensure_indexes(&conn)?;
        migrations::check_restored_schema(&conn)?;
        Ok(Self {
            conn,
            path: PathBuf::from(":memory:"),
            pre_migration_backup: None,
        })
    }

    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    pub fn conn_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn schema_version(&self) -> Result<i64> {
        schema_version(&self.conn)
    }

    /// Восстановить данные из копии `src` в открытую базу. Текущие данные
    /// перед этим сохраняются в `backup_dir` (`before-restore-*.db`); копия
    /// из старой версии проходит миграции. Возвращает путь к этой страховке.
    ///
    /// Копия сначала проверяется на целостность и обновляется до текущей
    /// схемы в памяти; рабочая база заменяется только готовым результатом
    /// одним шагом. Повреждённая копия или сбой миграции оставляют рабочие
    /// данные как были. Настройки папки сохранности ([`LOCAL_SETTINGS`])
    /// относятся к этому компьютеру и после восстановления остаются прежними.
    pub fn restore_from(&mut self, src: &Path, opts: &OpenOptions) -> Result<PathBuf> {
        crate::backups::inspect(src)?;
        crate::backups::check_integrity(src)?;
        let prepared = Self::rehearse_restore(src).map_err(|e| {
            Error::Validation(format!(
                "копию не удалось обновить до текущей версии, данные не изменены: {e}"
            ))
        })?;
        self.restore_prepared(prepared, src, opts)
    }

    /// Общий путь для проверенного файла SQLite и книги после миграций.
    pub(crate) fn restore_prepared(
        &mut self,
        mut prepared: Self,
        src: &Path,
        opts: &OpenOptions,
    ) -> Result<PathBuf> {
        let violations: i64 = prepared.conn.query_row(
            "SELECT count(*) FROM pragma_foreign_key_check",
            [],
            |row| row.get(0),
        )?;
        if violations != 0 {
            return Err(Error::Validation(
                "копия содержит нарушенные связи, данные не изменены".into(),
            ));
        }
        {
            let local = local_settings(&self.conn)?;
            let tx = prepared.conn.transaction()?;
            for key in LOCAL_SETTINGS {
                match local.iter().find(|(k, _)| k == key) {
                    Some((_, value)) => crate::settings::set(&tx, key, value)?,
                    // Здесь такой настройки нет — не берём её и из копии.
                    None => {
                        tx.execute("DELETE FROM settings WHERE key = ?1", [key])?;
                    }
                }
            }
            tx.commit()?;
        }
        // Рабочая база в режиме WAL принимает копию только с тем же размером
        // страницы; у копии старой версии или другого ПК он может быть другим.
        // Тогда на время замены база переходит в обычный журнал (замена так же
        // идёт одной транзакцией), а `configure` ниже возвращает WAL.
        let page: i64 = self
            .conn
            .pragma_query_value(None, "page_size", |r| r.get(0))?;
        let theirs: i64 = prepared
            .conn
            .pragma_query_value(None, "page_size", |r| r.get(0))?;
        let other_page = page != theirs;
        let safety = backup::safety_copy(&self.conn, opts, None, &time::file_stamp(), src)?;
        if other_page {
            self.conn
                .pragma_update_and_check(None, "journal_mode", "DELETE", |_| Ok(()))?;
        }
        prepared.copy_into(&mut self.conn)?;
        configure(&self.conn)?;
        migrate(&mut self.conn, MIGRATIONS)?;
        ensure_indexes(&self.conn)?;
        Ok(safety)
    }

    /// Все страницы переносятся под одной блокировкой записи и фиксируются
    /// в конце. При ошибке целевая база не меняется.
    pub(crate) fn copy_into(&self, dest: &mut Connection) -> Result<()> {
        let backup = rusqlite::backup::Backup::new(&self.conn, dest)?;
        match backup.step(-1)? {
            rusqlite::backup::StepResult::Done => Ok(()),
            _ => {
                crate::error::invalid("рабочая база занята, данные не изменены. Повторите попытку")
            }
        }
    }

    pub fn pre_migration_backup(&self) -> Option<&Path> {
        self.pre_migration_backup.as_deref()
    }
}

/// Настройки этого компьютера: папка сохранности и её состояние. Копия с
/// другого компьютера или старая копия не должна выключить копирование или
/// указать на чужую папку (флешку, которой нет).
pub const LOCAL_SETTINGS: &[&str] = &["vault_on", "vault_dir", "vault_synced_at", "vault_error"];

fn local_settings(conn: &Connection) -> Result<Vec<(String, String)>> {
    let mut out = Vec::new();
    for key in LOCAL_SETTINGS {
        if let Some(v) = crate::settings::get(conn, key)? {
            out.push((key.to_string(), v));
        }
    }
    Ok(out)
}

fn configure(conn: &Connection) -> Result<()> {
    conn.pragma_update(None, "foreign_keys", "ON")?;
    // Для базы в памяти SQLite оставит режим 'memory', это нормально.
    let _mode: String = conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))?;
    conn.pragma_update(None, "busy_timeout", 5000)?;
    Ok(())
}

/// Индексы только для скорости. Они не меняют данные и версию схемы, поэтому
/// создаются при открытии, а не миграцией: файл остаётся открываемым прежними
/// версиями программы (например, копия, перенесённая на другой компьютер).
fn ensure_indexes(conn: &Connection) -> Result<()> {
    // Список операций «новые сверху» (Операции, Главная) без сортировки всей таблицы.
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_transactions_date_id ON transactions(date, id);",
    )?;
    Ok(())
}

pub fn schema_version(conn: &Connection) -> Result<i64> {
    Ok(conn.pragma_query_value(None, "user_version", |r| r.get(0))?)
}
