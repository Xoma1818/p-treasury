//! Папка сохранности: одна видимая папка (по умолчанию `backups`),
//! которую программа сама обновляет при закрытии и раз в день.
//!
//! ```text
//! Kazna\
//!   Мой бюджет.ptreasury      полная копия базы: из неё переносят на другой ПК
//!   Копии\                    прошлые копии, хранятся последние N
//!   Excel\                    зеркало для просмотра без программы
//!     Операции.xlsx, Сводка 2026.xlsx
//!     Все данные.xlsx         все таблицы по листам: из него можно восстановить
//!   Прочти меня.txt
//! ```
//!
//! Рабочая база остаётся в папке данных приложения: в папке лежат только копии.
//! Файл `.ptreasury` — та же база SQLite, поэтому восстанавливается обычным
//! `Storage::restore_from`. «Все данные.xlsx» — запасной путь, если копии нет.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::types::Value;
use rusqlite::Connection;
use rust_xlsxwriter::{Format, Workbook};
use serde::{Deserialize, Serialize};

use crate::error::invalid;
use crate::storage::{OpenOptions, Storage, LATEST_VERSION};
use crate::{backups, export, settings, time, Error, Result};

/// Расширение копии в папке сохранности.
pub const EXT: &str = "ptreasury";
/// Имя основного файла бюджета в папке.
pub const MAIN_NAME: &str = "Мой бюджет";
/// Имя папки сохранности; выбранная пользователем папка получает её внутрь.
pub const FOLDER: &str = "Kazna";
/// Имя папки до 0.26 (программа называлась P-Treasury): её узнаём при поиске
/// данных, а папку по умолчанию переименовываем в [`FOLDER`] (см. [`migrate_default`]).
pub const LEGACY_FOLDER: &str = "P-Treasury";

fn is_vault_name(p: &Path) -> bool {
    matches!(
        p.file_name().and_then(|n| n.to_str()),
        Some(FOLDER | LEGACY_FOLDER)
    )
}

/// 0.26: «Документы\P-Treasury» → «Документы\Kazna». Только для папки по
/// умолчанию и только если новой ещё нет; выбранную пользователем папку
/// (настройка `vault_dir`) не трогаем. Возвращает `true`, если папка переименована.
///
/// Если Windows не даёт переименовать (папку держит проводник или облако), программа
/// остаётся на старой папке: её путь записывается в `vault_dir`, и копии с историей
/// продолжают копиться в одном месте, а не расходятся по двум папкам.
pub fn migrate_default(conn: &Connection, default: &Path) -> Result<bool> {
    migrate_default_with(conn, default, |from, to| fs::rename(from, to))
}

fn migrate_default_with(
    conn: &Connection,
    default: &Path,
    rename: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Result<bool> {
    let chosen = settings::get(conn, "vault_dir")?.unwrap_or_default();
    if !chosen.trim().is_empty() {
        return Ok(false);
    }
    let Some(old) = default.parent().map(|p| p.join(LEGACY_FOLDER)) else {
        return Ok(false);
    };
    if default.file_name().and_then(|n| n.to_str()) != Some(FOLDER) || !old.is_dir() {
        return Ok(false);
    }
    if default.exists() {
        // Пустую «Kazna» (создал сам пользователь или прерванная установка) убираем,
        // чтобы копии с историей переехали, а не остались в двух папках. Папку
        // с файлами не трогаем: старая папка по-прежнему находится при переносе.
        let empty = fs::read_dir(default).is_ok_and(|mut d| d.next().is_none());
        if !empty || fs::remove_dir(default).is_err() {
            return Ok(false);
        }
    }
    if let Err(e) = rename(&old, default) {
        settings::set(conn, "vault_dir", &old.to_string_lossy())?;
        return Err(e.into());
    }
    Ok(true)
}
pub const HISTORY: &str = "Копии";
pub const EXCEL: &str = "Excel";
pub const ALL_DATA: &str = "Все данные.xlsx";
const RESTORE_BOOK_LIMIT: u64 = 128 * 1024 * 1024;
pub const README: &str = "Прочти меня.txt";
/// Первый лист «Всех данных»: версия программы и схемы.
const INFO_SHEET: &str = "О файле";

/// Имя файла без символов, запрещённых в Windows.
pub fn safe_name(name: &str) -> String {
    let s: String = name
        .trim()
        .chars()
        .map(|c| {
            if r#"\/:*?"<>|"#.contains(c) || c.is_control() {
                '-'
            } else {
                c
            }
        })
        .collect();
    // Удалить и точку, которая оказалась последней только после ограничения длины.
    // При повторной нормализации имя обязано остаться тем же.
    let edge = |c: char| c == '.' || c.is_whitespace();
    let short: String = s.trim_matches(edge).chars().take(60).collect();
    let s = short.trim_end_matches(edge);
    if s.is_empty() {
        MAIN_NAME.into()
    } else {
        s.to_owned()
    }
}

/// Папка Excel-зеркала для бюджета: `Excel` для основного, `Excel (Дача)` для других.
pub fn excel_dir(dir: &Path, name: &str) -> PathBuf {
    if name == MAIN_NAME {
        dir.join(EXCEL)
    } else {
        dir.join(format!("{EXCEL} ({name})"))
    }
}

/// Папка, которую выбрал пользователь, или `default`. `None` — папка выключена.
pub fn dir(conn: &Connection, default: &Path) -> Result<Option<PathBuf>> {
    if settings::get(conn, "vault_on")?.as_deref() == Some("0") {
        return Ok(None);
    }
    let chosen = settings::get(conn, "vault_dir")?.unwrap_or_default();
    Ok(Some(effective_dir(conn, default, &chosen)?))
}

fn effective_dir(conn: &Connection, default: &Path, chosen: &str) -> Result<PathBuf> {
    let root = if chosen.trim().is_empty() {
        default.to_path_buf()
    } else {
        PathBuf::from(chosen.trim())
    };
    // Изолировать и Excel, и историю, даже если на новом компьютере ещё нет .ptreasury.
    Ok(if crate::demo::is_demo(conn)? {
        root.join("Пример")
    } else {
        root
    })
}

/// Выбранная папка: если она называется не «Kazna» (или прежняя «P-Treasury»),
/// файлы ложатся в подпапку «Kazna», чтобы не смешаться с другими файлами на диске.
pub fn normalize(chosen: &Path) -> PathBuf {
    if is_vault_name(chosen) {
        chosen.to_path_buf()
    } else {
        chosen.join(FOLDER)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub on: bool,
    /// Папка, куда идут копии сейчас.
    pub dir: String,
    pub default_dir: String,
    /// Выбрана своя папка (облако, флешка), а не папка по умолчанию.
    pub custom: bool,
    pub synced_at: Option<String>,
    /// Что не удалось при последнем обновлении.
    pub error: Option<String>,
    pub keep: String,
    /// Последняя копия, которая прошла проверку восстановления.
    pub verified: Option<backups::Verified>,
    /// Ошибка последней проверки восстановления.
    pub verify_error: Option<String>,
    /// Когда была эта ошибка: проверка относится к копиям, сделанным до неё.
    pub verify_failed_at: Option<String>,
}

pub fn status(conn: &Connection, default: &Path) -> Result<Status> {
    let (verified, verify_error) = backups::last_verified(conn)?;
    let get = |k: &str| -> Result<String> { Ok(settings::get(conn, k)?.unwrap_or_default()) };
    let chosen = get("vault_dir")?;
    let custom = !chosen.trim().is_empty();
    Ok(Status {
        on: get("vault_on")? != "0",
        dir: effective_dir(conn, default, &chosen)?.display().to_string(),
        default_dir: default.display().to_string(),
        custom,
        synced_at: Some(get("vault_synced_at")?).filter(|v| !v.is_empty()),
        error: Some(get("vault_error")?).filter(|v| !v.is_empty()),
        keep: Some(get("autobackup_keep")?)
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "10".into()),
        verified,
        verify_error,
        verify_failed_at: backups::verify_failed_at(conn)?,
    })
}

/// Пора обновить папку: сегодня по местному времени её ещё не обновляли.
pub fn due(conn: &Connection, today: &str) -> Result<bool> {
    let at = settings::get(conn, "vault_synced_at")?.unwrap_or_default();
    Ok(local_date(&at).as_deref() != Some(today))
}

fn local_date(utc: &str) -> Option<String> {
    chrono::DateTime::parse_from_rfc3339(utc).ok().map(|t| {
        t.with_timezone(&chrono::Local)
            .format("%Y-%m-%d")
            .to_string()
    })
}

fn count(conn: &Connection, sql: &str) -> Result<i64> {
    Ok(conn.query_row(sql, [], |r| r.get(0))?)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    pub copy: String,
    /// Excel-файлы, которые не удалось обновить (например, открыты в Excel).
    pub excel_error: Option<String>,
}

/// Обновить папку: копия базы, копия в «Копии», Excel-зеркало, «Прочти меня».
/// Копия базы важнее всего: ошибка Excel не мешает ей и записывается в статус.
pub fn sync(conn: &Connection, dir: &Path, name: &str) -> Result<SyncReport> {
    let result = sync_copy(conn, dir, name).map(|copy| SyncReport {
        excel_error: sync_excel(&copy, dir, name).err().map(|e| e.to_string()),
        copy: copy.display().to_string(),
    });
    record(conn, &result)?;
    result
}

/// Кончилось место — сказать понятно (вместо «database or disk is full» или
/// «os error 112»): прошлая копия при этом цела, недописанные файлы убраны.
fn explain_disk_full(e: Error, dir: &Path) -> Error {
    let full = match &e {
        Error::Io(io) => {
            io.kind() == std::io::ErrorKind::StorageFull
                // Windows: ERROR_HANDLE_DISK_FULL, ERROR_DISK_FULL.
                || matches!(io.raw_os_error(), Some(39 | 112))
        }
        Error::Db(rusqlite::Error::SqliteFailure(f, _)) => f.code == rusqlite::ErrorCode::DiskFull,
        _ => false,
    };
    if !full {
        return e;
    }
    Error::Validation(format!(
        "на диске с папкой сохранности кончилось место ({}). Освободите место или выберите другую папку — прошлая копия цела",
        dir.display()
    ))
}

/// Записать итог обновления в статус папки (его видно в Настройках).
pub fn record(conn: &Connection, result: &Result<SyncReport>) -> Result<()> {
    let error = match result {
        Ok(r) => r.excel_error.clone().unwrap_or_default(),
        Err(e) => e.to_string(),
    };
    settings::set(conn, "vault_error", &error)?;
    if result.is_ok() {
        settings::set(conn, "vault_synced_at", &time::now_utc())?;
    }
    Ok(())
}

/// Первая часть обновления — копия базы, прошлые копии и «Прочти меня».
/// Возвращает путь к свежей копии `.ptreasury`.
pub fn sync_copy(conn: &Connection, dir: &Path, name: &str) -> Result<PathBuf> {
    copy_now(conn, dir, name).map_err(|e| explain_disk_full(e, dir))
}

// Маркер переносится вместе с бюджетом и его копиями. Не используем имя файла
// или число операций как доказательство принадлежности существующей копии.
const OWNER: &str = "vault_owner";

fn guard_destination(conn: &Connection, main: &Path) -> Result<()> {
    let id = settings::get(conn, OWNER)?;
    let mut inherited = None;
    if main.try_exists()? {
        let prior = Connection::open_with_flags(main, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let saved = settings::get(&prior, OWNER)?;
        let prior_demo = crate::demo::is_demo(&prior)?;
        let demo = crate::demo::is_demo(conn)?;
        let retire_demo =
            prior_demo && !demo && saved.is_none() && crate::onboarding::is_done(conn)?;
        let same = match (&id, &saved) {
            (Some(a), Some(b)) => !a.is_empty() && a == b,
            // У старых копий нет маркера. У счетов из выписки id определяется
            // названием и валютой, поэтому учитываем только индивидуальные UUID.
            _ => {
                let mut records = prior
                    .prepare("SELECT id FROM accounts UNION ALL SELECT id FROM transactions")?;
                let mut rows = records.query([])?;
                let mut matches = conn.prepare(
                    "SELECT EXISTS(SELECT 1 FROM accounts WHERE id=?1 UNION ALL SELECT 1 FROM transactions WHERE id=?1)"
                )?;
                let mut known = false;
                while let Some(row) = rows.next()? {
                    let record: String = row.get(0)?;
                    if uuid::Uuid::parse_str(&record).is_ok_and(|v| v.get_version_num() == 7)
                        && matches.query_row([&record], |r| r.get::<_, bool>(0))?
                    {
                        known = true;
                        break;
                    }
                }
                known
            }
        };
        if !retire_demo
            && (!same
                || prior_demo != demo
                || (count(conn, "SELECT COUNT(*) FROM transactions")? == 0
                    && count(&prior, "SELECT COUNT(*) FROM transactions")? > 0))
        {
            return invalid("В папке уже есть копия другого бюджета или данные с другого компьютера. Существующая копия сохранена. Перенесите данные или выберите другую папку.");
        }
        // На первой синхронизации прежнего формата оставляем независимый
        // проверенный исходник. Ротация текущего бюджета его не затронет.
        if saved.is_none() || id.is_none() {
            let rescue =
                main.with_file_name(format!("До синхронизации {}.{EXT}", crate::ids::new_id()));
            crate::storage::backup_to(&prior, &rescue)?;
            backups::verify(&rescue)?;
            if id.is_none() && !retire_demo {
                inherited = saved
                    .filter(|s| uuid::Uuid::parse_str(s).is_ok_and(|v| v.get_version_num() == 7));
            }
        }
    }
    if id.is_none() {
        conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)",
            (OWNER, inherited.unwrap_or_else(crate::ids::new_id)),
        )?;
    }
    Ok(())
}

fn copy_now(conn: &Connection, dir: &Path, name: &str) -> Result<PathBuf> {
    let name = safe_name(name);
    let main = dir.join(format!("{name}.{EXT}"));
    fs::create_dir_all(dir).map_err(|e| {
        Error::Validation(format!(
            "папка сохранности недоступна ({}): {e}. Проверьте флешку или облачный диск",
            dir.display()
        ))
    })?;
    guard_destination(conn, &main)?;
    // Если осталась только книга, до первого нового зеркала сохраняем её отдельно.
    let book = excel_dir(dir, &name).join(ALL_DATA);
    if !main.try_exists()? && book.try_exists()? {
        let rescued = dir.join(format!("До синхронизации {}", crate::ids::new_id()));
        fs::create_dir(&rescued)?;
        fs::copy(&book, rescued.join(ALL_DATA))?;
    }
    backups::backup(conn, &main)?;

    let history = dir.join(HISTORY);
    fs::create_dir_all(&history)?;
    let stamp = chrono::Local::now().format("%Y-%m-%d %H-%M-%S%.9f");
    let old = history.join(format!("{name} - {stamp}.{EXT}"));
    let part = history.join(format!("{name} - {stamp}.{EXT}.part"));
    if old.try_exists()? || part.try_exists()? {
        return invalid("В истории уже есть копия с таким временем. Повторите сохранение.");
    }
    if let Err(e) = fs::copy(&main, &part).and_then(|_| fs::rename(&part, &old)) {
        let _ = fs::remove_file(&part);
        return Err(e.into());
    }
    let keep: usize = settings::get(conn, "autobackup_keep")?
        .and_then(|v| v.parse().ok())
        .unwrap_or(10)
        .max(1);
    if let Some(owner) = settings::get(conn, OWNER)? {
        prune_history(&history, &name, keep.saturating_sub(1), &old, &owner)?;
    }
    fs::write(dir.join(README), readme())?;
    Ok(main)
}

/// Вторая часть — Excel-зеркало. Строится по свежей копии, а не по рабочей
/// базе: на большой базе это секунды, и программа в это время не ждёт.
pub fn sync_excel(copy: &Path, dir: &Path, name: &str) -> Result<()> {
    let conn = Connection::open_with_flags(copy, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    write_excel(&conn, &excel_dir(dir, &safe_name(name))).map_err(|e| explain_disk_full(e, dir))
}

/// Копии бюджета `name` в «Копии»: оставить `keep` самых новых.
/// Имя `<бюджет> - ГГГГ-ММ-ДД чч-мм-сс.ptreasury`, порядок по имени = по времени.
fn prune_history(
    history: &Path,
    name: &str,
    keep: usize,
    latest: &Path,
    owner: &str,
) -> Result<()> {
    let prefix = format!("{name} - ");
    let mut files: Vec<PathBuf> = fs::read_dir(history)?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| p != latest)
        .filter(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                n.strip_prefix(&prefix)
                    .and_then(|rest| rest.strip_suffix(&format!(".{EXT}")))
                    .is_some_and(|stamp| {
                        chrono::NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d %H-%M-%S%.f").is_ok()
                    })
            })
        })
        .collect();
    files.sort();
    // История может быть единственным источником при переносе. Прежние копии
    // без маркера, нечитаемые файлы и копии других бюджетов не ротируем.
    let mut remaining = keep;
    for old in files.iter().rev() {
        let owned = Connection::open_with_flags(old, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .ok()
            .and_then(|db| settings::get(&db, OWNER).ok().flatten());
        if owned.as_deref() != Some(owner) {
            continue;
        }
        if remaining > 0 {
            remaining -= 1;
        } else {
            fs::remove_file(old)?;
        }
    }
    Ok(())
}

fn readme() -> String {
    format!(
        "Папка сохранности Kazna\r\n\
         ============================\r\n\r\n\
         Программа сама обновляет эту папку при закрытии и раз в день.\r\n\r\n\
         *.{EXT}       полная копия всех данных. Из неё переносят данные на другой компьютер.\r\n\
         {HISTORY}\\          прошлые копии (хранятся последние, сколько выбрано в Настройках).\r\n\
         {EXCEL}\\            те же данные в Excel для просмотра. «{ALL_DATA}» — запасной путь:\r\n\
         \x20                 предел восстановления 128 МиБ. Сверьте дату сохранения на листе «О файле».\r\n\r\n\
         Как перенести на другой компьютер\r\n\
         ---------------------------------\r\n\
         1. Установите Kazna на новом компьютере.\r\n\
         2. Скопируйте эту папку как backups рядом с программой или укажите её при восстановлении.\r\n\
         3. На первом экране нажмите «Перенести данные»: программа найдёт папку сама\r\n\
         \x20  или попросит её показать.\r\n\r\n\
         Excel-файлы можно открывать и смотреть. Правки в них программа не подхватывает:\r\n\
         при следующем обновлении папки они перезапишутся.\r\n"
    )
}

// --- Excel-зеркало ---

fn write_excel(conn: &Connection, dir: &Path) -> Result<()> {
    fs::create_dir_all(dir)?;
    let mut failed = Vec::new();
    let mut attempt = |file: &str, r: Result<()>| match r {
        Ok(()) => {}
        Err(Error::Validation(reason)) => failed.push(format!("{file} — {reason}")),
        Err(_) => failed.push(format!(
            "{file} — проверьте доступ к файлу и закройте его в Excel"
        )),
    };
    attempt(
        "Операции.xlsx",
        export::transactions_sheet(conn, &Default::default())
            .and_then(|s| export::write_xlsx(&dir.join("Операции.xlsx"), &[s])),
    );
    let today = time::today_local();
    let summary = format!("Сводка {}.xlsx", &today[..4]);
    attempt(
        &summary,
        export::summary_workbook(conn, &format!("{}-01-01", &today[..4]), &today, &today)
            .and_then(|s| export::write_xlsx(&dir.join(&summary), &s)),
    );
    attempt(ALL_DATA, write_all_data(conn, &dir.join(ALL_DATA)));
    if failed.is_empty() {
        Ok(())
    } else {
        invalid(format!("Не обновлены файлы Excel. {}", failed.join(". ")))
    }
}

/// Таблицы с данными пользователя: без служебных SQLite и поискового индекса заметок.
fn data_tables(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT name, sql FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY rowid",
    )?;
    let rows: Vec<(String, String)> = stmt
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get::<_, Option<String>>(1)?.unwrap_or_default(),
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let virtual_tables: Vec<&String> = rows
        .iter()
        .filter(|(_, sql)| {
            sql.trim_start()
                .to_uppercase()
                .starts_with("CREATE VIRTUAL")
        })
        .map(|(n, _)| n)
        .collect();
    Ok(rows
        .iter()
        .filter(|(n, _)| !virtual_tables.iter().any(|v| n.starts_with(v.as_str())))
        .map(|(n, _)| n.clone())
        .collect())
}

struct Column {
    name: String,
    integer: bool,
    not_null: bool,
    primary_key: bool,
}

fn columns(conn: &Connection, table: &str) -> Result<Vec<Column>> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info(\"{table}\")"))?;
    let cols = stmt
        .query_map([], |r| {
            Ok(Column {
                name: r.get(1)?,
                integer: r.get::<_, String>(2)?.to_uppercase().contains("INT"),
                not_null: r.get::<_, i64>(3)? != 0,
                primary_key: r.get::<_, i64>(5)? != 0,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(cols)
}

fn xlsx_err(e: rust_xlsxwriter::XlsxError) -> Error {
    Error::Validation(format!("не удалось записать файл Excel: {e}"))
}

/// «Все данные.xlsx»: лист «О файле» и по листу на таблицу, в первой строке
/// имена столбцов. Целые длиннее 15 цифр хранятся десятичным текстом.
pub fn write_all_data(conn: &Connection, path: &Path) -> Result<()> {
    write_restorable_book(conn, path, RESTORE_BOOK_LIMIT)
}

fn write_restorable_book(conn: &Connection, path: &Path, limit: u64) -> Result<()> {
    export::write_excel_file(
        path,
        |wb| write_tables(conn, wb),
        |part| {
            if fs::metadata(part)?.len() > limit {
                return invalid(format!(
                    "размер книги превышает предел восстановления {} МиБ. Для восстановления выберите копию .{EXT}.",
                    limit / (1024 * 1024)
                ));
            }
            Ok(())
        },
    )
}

fn write_tables(conn: &Connection, wb: &mut Workbook) -> Result<()> {
    let bold = Format::new().set_bold();
    let info = wb.add_worksheet();
    info.set_name(INFO_SHEET).map_err(xlsx_err)?;
    let about = [
        ("Программа", format!("Kazna {}", env!("CARGO_PKG_VERSION"))),
        ("Версия данных", crate::storage::schema_version(conn)?.to_string()),
        ("Сохранено", time::now_utc()),
        (
            "Как пользоваться",
            "Все данные по листам, для просмотра. Из этого файла Kazna восстанавливает данные, если копии .ptreasury нет. Не меняйте названия листов и первую строку.".into(),
        ),
    ];
    for (r, (k, v)) in about.iter().enumerate() {
        info.write_string_with_format(r as u32, 0, *k, &bold)
            .map_err(xlsx_err)?;
        info.write_string(r as u32, 1, v).map_err(xlsx_err)?;
    }
    info.set_column_width(0, 20).map_err(xlsx_err)?;
    info.set_column_width(1, 90).map_err(xlsx_err)?;

    for table in data_tables(conn)? {
        let cols = columns(conn, &table)?;
        // Достаточно проверить наличие пороговой строки, не считая всю таблицу.
        let large: bool = conn.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM \"{table}\" LIMIT 1 OFFSET ?1)"),
            [export::STREAM_ROWS as i64 - 1],
            |r| r.get(0),
        )?;
        let (ws, mut widths) = export::SheetWidths::start(wb, large)?;
        ws.set_name(&table).map_err(xlsx_err)?;
        for (c, col) in cols.iter().enumerate() {
            ws.write_string_with_format(0, c as u16, &col.name, &bold)
                .map_err(xlsx_err)?;
            widths.text(c as u16, &col.name);
        }
        ws.set_freeze_panes(1, 0).map_err(xlsx_err)?;
        let list = cols
            .iter()
            .map(|c| format!("\"{}\"", c.name))
            .collect::<Vec<_>>()
            .join(", ");
        let mut stmt = conn.prepare(&format!("SELECT {list} FROM \"{table}\" ORDER BY rowid"))?;
        let mut rows = stmt.query([])?;
        let mut r = 1u32;
        while let Some(row) = rows.next()? {
            for c in 0..cols.len() {
                let col = c as u16;
                match row.get::<_, Value>(c)? {
                    Value::Null => {}
                    // Длинные целые Excel округляет до 15 значащих цифр.
                    Value::Integer(n) if n.unsigned_abs() >= 1_000_000_000_000_000 => {
                        ws.write_string(r, col, n.to_string()).map_err(xlsx_err)?;
                        widths.widen(col, 152);
                    }
                    Value::Integer(n) => {
                        ws.write_number(r, col, n as f64).map_err(xlsx_err)?;
                        widths.widen(col, 128);
                    }
                    Value::Real(f) => {
                        ws.write_number(r, col, f).map_err(xlsx_err)?;
                        widths.widen(col, 152);
                    }
                    Value::Text(s) => {
                        ws.write_string(r, col, &s).map_err(xlsx_err)?;
                        widths.text(col, &s);
                    }
                    Value::Blob(_) => {}
                }
            }
            r += 1;
        }
        widths.finish(ws)?;
    }
    Ok(())
}

type Rows = Vec<Vec<calamine::Data>>;

/// Файл Excel читаем один раз. Проверка отпечатка и разбор используют один
/// буфер, даже если исходник в облачной папке успели заменить.
fn excel_bytes(path: &Path) -> Result<Vec<u8>> {
    use std::io::Read;
    let file = fs::File::open(path)?;
    let mut bytes = Vec::new();
    file.take(RESTORE_BOOK_LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > RESTORE_BOOK_LIMIT {
        return invalid(
            "Книга Excel превышает 128 МиБ. Выберите копию бюджета. Текущий бюджет сохранён.",
        );
    }
    Ok(bytes)
}

/// У SQLite колонка INTEGER без STRICT принимает также текст и дробные
/// числа. Проверяем тип до переноса, не полагаясь на приведение в SQLite.
fn book_integer(
    cell: Option<&calamine::Data>,
    col: &Column,
    table: &str,
    row: usize,
) -> Result<Value> {
    use calamine::Data;
    let bad = || {
        Error::Validation(format!(
            "лист «{table}», строка {row}, столбец «{}»: требуется целое число",
            col.name
        ))
    };
    // У INTEGER PRIMARY KEY пропуск назначил бы другой номер.
    let optional = !col.not_null && !col.primary_key;
    match cell {
        None | Some(Data::Empty) if optional => Ok(Value::Null),
        Some(Data::String(s)) if s.is_empty() && optional => Ok(Value::Null),
        Some(Data::String(s)) => s
            .trim()
            .parse::<i64>()
            .map(Value::Integer)
            .map_err(|_| bad()),
        Some(Data::Int(n)) => Ok(Value::Integer(*n)),
        // Верхняя граница исключена: i64::MAX как f64 уже равен 2^63.
        Some(Data::Float(f))
            if f.fract() == 0.0 && (i64::MIN as f64..-(i64::MIN as f64)).contains(f) =>
        {
            Ok(Value::Integer(*f as i64))
        }
        _ => Err(bad()),
    }
}

/// И предпросмотр, и перенос сверяют книгу с чистой схемой её версии.
/// Таблицы в уже обновлённом бюджете не позволяют заметить утерянный лист.
fn read_book(bytes: &[u8]) -> Result<(BTreeMap<String, Rows>, Storage)> {
    use calamine::{Reader, Xlsx};
    let not_ours = || Error::Validation("это не файл «Все данные» Kazna".into());
    let mut book = Xlsx::new(std::io::Cursor::new(bytes)).map_err(|_| not_ours())?;
    let mut sheets = BTreeMap::new();
    for name in book.sheet_names() {
        let range = book.worksheet_range(&name).map_err(|_| not_ours())?;
        if sheets
            .insert(name, range.rows().map(|r| r.to_vec()).collect())
            .is_some()
        {
            return invalid("в книге повторяются имена листов");
        }
    }
    if !sheets.contains_key(INFO_SHEET) {
        return Err(not_ours());
    }
    let version = book_version(&sheets)?;
    let source = Storage::open_in_memory_with(&crate::storage::MIGRATIONS[..version as usize])?;
    let tables = data_tables(source.conn())?;
    let missing: Vec<_> = tables
        .iter()
        .filter(|t| !sheets.contains_key(*t))
        .cloned()
        .collect();
    if !missing.is_empty() {
        return invalid(format!(
            "в книге нет обязательных листов: {}",
            missing.join(", ")
        ));
    }
    if sheets.len() != tables.len() + 1 {
        return invalid(format!(
            "состав листов книги не соответствует версии данных {version}"
        ));
    }
    for table in tables {
        let rows = &sheets[&table];
        let head = header(rows);
        let cols = columns(source.conn(), &table)?;
        let single_key = cols.iter().filter(|c| c.primary_key).count() == 1;
        let mut fields = Vec::new();
        for col in &cols {
            let mut matching = head.iter().enumerate().filter(|(_, h)| **h == col.name);
            let (Some((i, _)), None) = (matching.next(), matching.next()) else {
                return invalid(format!(
                    "лист «{table}»: отсутствует или повторяется столбец «{}»",
                    col.name
                ));
            };
            fields.push((i, col));
        }
        if head.len() != cols.len() {
            return invalid(format!(
                "лист «{table}»: столбцы не соответствуют версии данных {version}"
            ));
        }
        for (n, row) in rows.iter().enumerate().skip(1) {
            if row.iter().all(|c| matches!(c, calamine::Data::Empty)) {
                continue;
            }
            for &(i, col) in &fields {
                let cell = row.get(i);
                if col.integer {
                    book_integer(cell, col, &table, n + 1)?;
                } else if matches!(cell, Some(calamine::Data::Error(_))) {
                    return invalid(format!(
                        "лист «{table}», строка {}, столбец «{}»: ошибка Excel",
                        n + 1,
                        col.name
                    ));
                } else if single_key
                    && col.primary_key
                    && cell
                        .and_then(cell_text)
                        .is_none_or(|key| key.trim().is_empty())
                {
                    // SQLite допускает NULL в TEXT PRIMARY KEY. При этом у
                    // составных ключей старых файлов бывает пустой modified.
                    return invalid(format!(
                        "лист «{table}», строка {}, столбец «{}»: отсутствует ключ записи",
                        n + 1,
                        col.name
                    ));
                }
            }
        }
    }
    check_reference_rows(source.conn(), &sheets)?;
    Ok((sheets, source))
}

fn cell_text(d: &calamine::Data) -> Option<String> {
    use calamine::Data;
    match d {
        Data::Empty | Data::Error(_) => None,
        Data::String(s) => Some(s.clone()),
        Data::Float(f) if f.fract() == 0.0 && f.abs() < 9e15 => Some(format!("{}", *f as i64)),
        Data::Float(f) => Some(f.to_string()),
        Data::Int(i) => Some(i.to_string()),
        Data::Bool(b) => Some(if *b { "1" } else { "0" }.into()),
        // Дату, которую Excel сам превратил в дату при правке, возвращаем строкой ГГГГ-ММ-ДД.
        Data::DateTime(dt) => {
            let (y, m, d, ..) = dt.to_ymd_hms_milli();
            Some(format!("{y:04}-{m:02}-{d:02}"))
        }
        Data::DateTimeIso(s) | Data::DurationIso(s) => Some(s.clone()),
    }
}

fn header(rows: &Rows) -> Vec<String> {
    rows.first()
        .map(|r| r.iter().map(|c| cell_text(c).unwrap_or_default()).collect())
        .unwrap_or_default()
}

fn book_version(book: &BTreeMap<String, Rows>) -> Result<i64> {
    let mut versions = book[INFO_SHEET]
        .iter()
        .filter(|r| r.first().and_then(cell_text).as_deref() == Some("Версия данных"));
    let version = versions
        .next()
        .and_then(|r| r.get(1).and_then(cell_text))
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(0);
    if version < 1 || versions.next().is_some() {
        return invalid("в книге не удалось определить версию данных");
    }
    if version > LATEST_VERSION {
        return invalid(format!("файл сделан более новой версией приложения (схема {version}); сначала обновите приложение"));
    }
    Ok(version)
}

fn book_column(rows: &Rows, name: &str) -> Vec<String> {
    let Some(i) = header(rows).iter().position(|h| h == name) else {
        return Vec::new();
    };
    rows.iter()
        .skip(1)
        .map(|r| r.get(i).and_then(cell_text).unwrap_or_default())
        .collect()
}

/// Пустой служебный лист с верными заголовками может пройти проверку связей
/// и обнулить доли расходов. Сверяем строки с миграциями той же версии.
fn check_reference_rows(conn: &Connection, book: &BTreeMap<String, Rows>) -> Result<()> {
    use std::collections::BTreeSet;
    if let Some(rows) = book.get("spread_steps") {
        let expected = conn
            .prepare("SELECT CAST(k AS TEXT) AS step FROM spread_steps ORDER BY step")?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut steps = book_column(rows, "k");
        steps.sort_unstable();
        if steps != expected {
            return invalid("лист «spread_steps»: нарушен набор номеров долей расхода");
        }
    }

    let keys = book_column(&book["settings"], "key");
    let unique: BTreeSet<_> = keys.iter().map(String::as_str).collect();
    if unique.len() != keys.len() || unique.contains("") {
        return invalid("лист «settings»: пустой или повторяющийся ключ настройки");
    }
    for key in settings::all(conn)?.keys() {
        if !crate::storage::LOCAL_SETTINGS.contains(&key.as_str()) && !unique.contains(key.as_str())
        {
            return invalid(format!(
                "лист «settings»: нет обязательной настройки «{key}»"
            ));
        }
    }

    let currencies = &book["currencies"];
    let units: BTreeMap<_, _> = book_column(currencies, "code")
        .into_iter()
        .zip(book_column(currencies, "minor_units"))
        .collect();
    let mut stmt = conn.prepare("SELECT code, minor_units FROM currencies")?;
    for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
        let (code, expected) = row?;
        if units.get(&code) != Some(&expected.to_string()) {
            return invalid(format!(
                "лист «currencies»: нет валюты {code} или изменено число знаков после запятой"
            ));
        }
    }
    Ok(())
}

/// Что лежит в «Всех данных»: как у копии, чтобы показать перед переносом.
pub fn inspect_excel(path: &Path) -> Result<backups::BackupInfo> {
    inspect_excel_bytes(path, &excel_bytes(path)?)
}

fn inspect_excel_bytes(path: &Path, bytes: &[u8]) -> Result<backups::BackupInfo> {
    let (book, source) = read_book(bytes)?;
    let version = source.schema_version()?;
    Ok(backups::BackupInfo {
        path: path.display().to_string(),
        schema_version: version,
        accounts: book_column(&book["accounts"], "type")
            .iter()
            .filter(|t| *t != "debt")
            .count() as i64,
        transactions: book["transactions"].len().saturating_sub(1) as i64,
        last_date: book_column(&book["transactions"], "date")
            .into_iter()
            .filter(|d| !d.is_empty())
            .max(),
    })
}

/// Загрузить «Все данные» в чистую базу только после успешного обновления.
pub fn import_all_data(conn: &mut Connection, path: &Path) -> Result<usize> {
    let (prepared, total) = prepare_excel(&excel_bytes(path)?)?;
    prepared.copy_into(conn)?;
    Ok(total)
}

fn prepare_excel(bytes: &[u8]) -> Result<(Storage, usize)> {
    use rusqlite::OptionalExtension;
    let (book, mut source) = read_book(bytes)?;
    let conn = source.conn_mut();
    let tables = data_tables(conn)?;
    conn.pragma_update(None, "foreign_keys", "OFF")?;
    let total = {
        let tx = conn.transaction()?;
        let mut total = 0;
        for table in &tables {
            let rows = &book[table];
            let cols = columns(&tx, table)?;
            let head = header(rows);
            let map: Vec<(usize, &Column)> = head
                .iter()
                .enumerate()
                .filter_map(|(i, h)| cols.iter().find(|c| &c.name == h).map(|c| (i, c)))
                .collect();
            // Локальных настроек в переносимой книге может не быть. До
            // подстановки значений этого ПК сохраняем их строки из миграции.
            let on_conflict = if table == "settings" {
                " ON CONFLICT(key) DO UPDATE SET value=excluded.value"
            } else {
                tx.execute(&format!("DELETE FROM \"{table}\""), [])?;
                ""
            };
            let sql = format!(
                "INSERT INTO \"{table}\" ({}) VALUES ({}){on_conflict}",
                map.iter()
                    .map(|(_, c)| format!("\"{}\"", c.name))
                    .collect::<Vec<_>>()
                    .join(", "),
                vec!["?"; map.len()].join(", ")
            );
            let mut stmt = tx.prepare(&sql)?;
            for (n, row) in rows.iter().enumerate().skip(1) {
                if row.iter().all(|c| matches!(c, calamine::Data::Empty)) {
                    continue;
                }
                let values: Vec<Value> = map
                    .iter()
                    .map(|(i, col)| {
                        if col.integer {
                            return book_integer(row.get(*i), col, table, n + 1);
                        }
                        Ok(match row.get(*i).and_then(cell_text) {
                            None if col.not_null => Value::Text(String::new()),
                            None => Value::Null,
                            Some(s) => Value::Text(s),
                        })
                    })
                    .collect::<Result<_>>()?;
                stmt.execute(rusqlite::params_from_iter(values))
                    .map_err(|e| {
                        Error::Validation(format!("лист «{table}», строка {}: {e}", n + 1))
                    })?;
                total += 1;
            }
        }
        let broken: Option<String> = tx
            .query_row(
                "SELECT \"table\" FROM pragma_foreign_key_check LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(t) = broken {
            return invalid(format!(
                "в листе «{t}» есть ссылки на строки, которых нет в файле; восстановите из копии .{EXT} или исправьте файл"
            ));
        }
        tx.commit()?;
        total
    };
    conn.pragma_update(None, "foreign_keys", "ON")?;
    // В том числе поправки счётчиков, собственных переводов и старых возвратов.
    crate::storage::migrate(conn, crate::storage::MIGRATIONS)?;
    Ok((source, total))
}

/// Восстановить открытую базу из «Всех данных»: файл собирается во временную
/// базу, а та заменяет текущие данные как обычная копия (со страховкой).
pub fn restore_excel(db: &mut Storage, path: &Path, opts: &OpenOptions) -> Result<PathBuf> {
    let (prepared, _) = prepare_excel(&excel_bytes(path)?)?;
    db.restore_prepared(prepared, path, opts)
}

// --- Поиск данных для переноса ---

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub path: String,
    pub name: String,
    /// `copy` — файл `.ptreasury` или `.db`; `excel` — «Все данные.xlsx».
    pub kind: String,
    pub accounts: i64,
    pub transactions: i64,
    pub last_date: Option<String>,
    /// Когда файл сохранён (местное время, `ГГГГ-ММ-ДД чч:мм`).
    pub saved_at: Option<String>,
    /// Папка сохранности, в которой лежит файл: после переноса копии пойдут туда же.
    pub folder: Option<String>,
}

fn saved_at(path: &Path) -> Option<String> {
    let t = fs::metadata(path).ok()?.modified().ok()?;
    Some(
        chrono::DateTime::<chrono::Local>::from(t)
            .format("%Y-%m-%d %H:%M")
            .to_string(),
    )
}

/// Описать файл, который показал пользователь: копию или «Все данные».
pub fn inspect_file(path: &Path) -> Result<Found> {
    let is_xlsx = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("xlsx"));
    let info = if is_xlsx {
        inspect_excel(path)?
    } else {
        backups::inspect(path)?
    };
    Ok(describe_file(path, is_xlsx, info))
}

/// Список кандидатов не подтверждает замену бюджета. Для выбранного
/// элемента получаем новое описание и отпечаток одного и того же снимка.
pub fn review_file(path: &Path) -> Result<backups::Reviewed<Found>> {
    let is_xlsx = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("xlsx"));
    let reviewed = if is_xlsx {
        let bytes = excel_bytes(path)?;
        backups::Reviewed {
            info: inspect_excel_bytes(path, &bytes)?,
            file_digest: backups::snapshot_digest(path, "xlsx", &bytes),
        }
    } else {
        backups::review(path)?
    };
    Ok(backups::Reviewed {
        info: describe_file(path, is_xlsx, reviewed.info),
        file_digest: reviewed.file_digest,
    })
}

pub fn restore_reviewed(
    db: &mut Storage,
    reviewed: &backups::Reviewed<Found>,
    opts: &OpenOptions,
) -> Result<PathBuf> {
    let path = Path::new(&reviewed.info.path);
    match reviewed.info.kind.as_str() {
        "copy" => backups::restore_reviewed(db, path, &reviewed.file_digest, opts),
        "excel" => {
            let bytes = excel_bytes(path)?;
            backups::check_digest(
                &reviewed.file_digest,
                &backups::snapshot_digest(path, "xlsx", &bytes),
            )?;
            let (prepared, _) = prepare_excel(&bytes)?;
            db.restore_prepared(prepared, path, opts)
        }
        _ => invalid("Неизвестный формат копии. Выберите файл заново."),
    }
}

fn describe_file(path: &Path, is_xlsx: bool, info: backups::BackupInfo) -> Found {
    let parent = path.parent();
    let (name, folder) = if is_xlsx {
        let excel = parent
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("");
        let name = excel
            .strip_prefix(&format!("{EXCEL} ("))
            .and_then(|r| r.strip_suffix(')'))
            .unwrap_or_else(|| {
                if excel.starts_with("До синхронизации ") {
                    excel
                } else {
                    MAIN_NAME
                }
            })
            .to_string();
        (name, parent.and_then(Path::parent))
    } else {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(MAIN_NAME);
        (stem.to_string(), parent)
    };
    let in_vault = |f: &Path| {
        f.join(README).exists()
            || is_vault_name(f)
            || f.file_name().is_some_and(|n| n == "backups")
            || f.parent()
                .and_then(Path::file_name)
                .is_some_and(|n| n == "archive")
    };
    Found {
        path: path.display().to_string(),
        name,
        kind: if is_xlsx { "excel" } else { "copy" }.into(),
        accounts: info.accounts,
        transactions: info.transactions,
        last_date: info.last_date,
        saved_at: saved_at(path),
        folder: folder
            .filter(|f| in_vault(f))
            .map(|f| f.display().to_string()),
    }
}

/// Найти данные в папках: копии `.ptreasury`, а если копии бюджета нет —
/// «Все данные.xlsx» из его Excel-папки. Папка может быть самой папкой
/// сохранности, её Excel-папкой или папкой, внутри которой лежит «Kazna»
/// (или «P-Treasury» с компьютера, где стоит версия до 0.26).
pub fn scan(dirs: &[PathBuf]) -> Vec<Found> {
    let mut found: Vec<Found> = Vec::new();
    let mut seen = Vec::new();
    for d in dirs {
        let mut candidates = Vec::new();
        for root in [
            d.clone(),
            d.join("backups"),
            d.join(FOLDER),
            d.join(LEGACY_FOLDER),
        ] {
            candidates.push(root.clone());
            if root.file_name().is_some_and(|n| n == "backups") {
                candidates.push(root.join(HISTORY));
                candidates.push(root.join("system"));
                if let Ok(entries) = fs::read_dir(root.join("archive")) {
                    for entry in entries.flatten().filter(|e| {
                        !e.file_name().to_string_lossy().starts_with('.')
                            && e.file_type().is_ok_and(|t| t.is_dir())
                    }) {
                        candidates.push(entry.path());
                        candidates.push(entry.path().join(HISTORY));
                    }
                }
            }
        }
        for dir in candidates {
            let Ok(canon) = fs::canonicalize(&dir) else {
                continue;
            };
            if seen.contains(&canon) || !canon.is_dir() {
                continue;
            }
            seen.push(canon);
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            let mut entries: Vec<PathBuf> =
                entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
            entries.sort();
            for p in entries.iter().filter(|p| {
                p.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case(EXT) || e.eq_ignore_ascii_case("db"))
            }) {
                if let Ok(f) = inspect_file(p) {
                    found.push(f);
                }
            }
            let mut excel: Vec<PathBuf> = entries
                .iter()
                .filter(|p| {
                    p.is_dir()
                        && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                            n.starts_with(EXCEL) || n.starts_with("До синхронизации ")
                        })
                })
                .map(|p| p.join(ALL_DATA))
                .collect();
            excel.push(dir.join(ALL_DATA));
            for x in excel.iter().filter(|x| x.exists()) {
                if let Ok(f) = inspect_file(x) {
                    if !found
                        .iter()
                        .any(|c| c.kind == "copy" && c.name == f.name && c.folder == f.folder)
                    {
                        found.push(f);
                    }
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::{self, AccountInput};
    use crate::transactions::{self, TxnInput};

    fn opts(dir: &Path) -> OpenOptions {
        OpenOptions {
            backup_dir: dir.join("backups"),
            keep_backups: 10,
        }
    }

    fn sample(c: &Connection) {
        crate::categories::seed_defaults(c).unwrap();
        settings::set(c, "onboarding_done", "1").unwrap();
        let card = accounts::create(
            c,
            &AccountInput {
                name: "Карта".into(),
                kind: "debit".into(),
                currency_code: "RUB".into(),
                opening_balance: 1_000_000,
                opening_date: "2026-10-01".into(),
                credit_limit: None,
                include_in_total: true,
                invest_kind: None,
            },
        )
        .unwrap();
        let cat: String = c
            .query_row(
                "SELECT id FROM categories WHERE name = 'Питание'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        for (date, amount, payee) in [
            ("2026-10-02", 234_050, "Пятёрочка"),
            ("2026-10-05", 1_10, "1.10"),
            ("2026-10-07", 99_999, "=СУММ(A1)"),
        ] {
            transactions::create(
                c,
                &TxnInput {
                    kind: "expense".into(),
                    date: date.into(),
                    account_id: card.clone(),
                    amount,
                    category_id: Some(cat.clone()),
                    to_account_id: None,
                    to_amount: None,
                    payee: Some(payee.into()),
                    note: None,
                },
            )
            .unwrap();
        }
        crate::notes::create(
            c,
            &crate::notes::NoteInput {
                body: "Купить подарок маме".into(),
                date: Some("2026-10-05".into()),
                transaction_id: None,
                account_id: None,
                debt_id: None,
                budget_id: None,
            },
        )
        .unwrap();
    }

    fn dump(c: &Connection) -> Vec<String> {
        let mut out = Vec::new();
        for t in data_tables(c).unwrap() {
            if t == "settings" {
                continue;
            }
            let mut stmt = c
                .prepare(&format!("SELECT * FROM \"{t}\" ORDER BY 1"))
                .unwrap();
            let n = stmt.column_count();
            let rows = stmt
                .query_map([], |r| {
                    (0..n)
                        .map(|i| r.get::<_, Value>(i).map(|v| format!("{v:?}")))
                        .collect::<rusqlite::Result<Vec<_>>>()
                })
                .unwrap();
            for r in rows {
                out.push(format!("{t}: {}", r.unwrap().join(" | ")));
            }
        }
        out
    }

    #[test]
    fn sync_writes_copy_history_excel_and_readme() {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join("Документы/Kazna");
        let db = Storage::open_in_memory().unwrap();
        sample(db.conn());
        settings::set(db.conn(), "autobackup_keep", "2").unwrap();
        let r = sync(db.conn(), &vault, MAIN_NAME).unwrap();
        assert_eq!(r.excel_error, None);
        let main = vault.join("Мой бюджет.ptreasury");
        assert_eq!(backups::inspect(&main).unwrap().transactions, 3);
        for f in ["Операции.xlsx", ALL_DATA] {
            assert!(vault.join(EXCEL).join(f).exists(), "{f}");
        }
        assert!(vault.join(README).exists());
        let st = status(db.conn(), &vault).unwrap();
        assert!(st.on && !st.custom && st.synced_at.is_some() && st.error.is_none());
        assert!(!due(db.conn(), &time::today_local()).unwrap());

        // В «Копиях» хранится не больше выбранного числа.
        let history = vault.join(HISTORY);
        for i in 1..=3 {
            fs::copy(
                &main,
                history.join(format!("Мой бюджет - 2026-01-0{i} 10-00-00.ptreasury")),
            )
            .unwrap();
        }
        fs::write(history.join("Дача - 2026-01-01 10-00-00.ptreasury"), b"").unwrap();
        sync(db.conn(), &vault, MAIN_NAME).unwrap();
        let mut names: Vec<String> = fs::read_dir(&history)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names.len(), 3, "{names:?}");
        assert_eq!(
            names[0], "Дача - 2026-01-01 10-00-00.ptreasury",
            "чужие копии не трогаем"
        );
        assert!(names[1..].iter().all(|n| n.starts_with("Мой бюджет - ")));
        assert!(
            !names
                .iter()
                .any(|n| n.contains("2026-01-01 10") && n.starts_with("Мой")),
            "старые копии удалены: {names:?}"
        );
        assert!(
            names.iter().any(|n| !n.contains("2026-01-0")),
            "свежая копия на месте"
        );
    }

    #[test]
    fn integer_cells_enforce_nullability_and_signed_limits() {
        use calamine::Data;
        let mut column = Column {
            name: "amount".into(),
            integer: true,
            not_null: false,
            primary_key: false,
        };
        assert_eq!(book_integer(None, &column, "t", 2).unwrap(), Value::Null);
        for invalid in [
            Data::String("9223372036854775808".into()),
            Data::String("-9223372036854775809".into()),
            Data::Bool(true),
            Data::Float(f64::NAN),
            Data::Float(f64::INFINITY),
            Data::Float(i64::MAX as f64),
        ] {
            assert!(book_integer(Some(&invalid), &column, "t", 2).is_err());
        }
        column.primary_key = true;
        assert!(book_integer(Some(&Data::Empty), &column, "t", 2).is_err());
        column.primary_key = false;
        column.not_null = true;
        assert!(book_integer(None, &column, "t", 2).is_err());
    }

    #[test]
    fn oversized_book_keeps_previous_restore_point() {
        let db = Storage::open_in_memory().unwrap();
        sample(db.conn());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(ALL_DATA);
        write_all_data(db.conn(), &path).unwrap();
        let previous = fs::read(&path).unwrap();
        settings::set(db.conn(), "autobackup_keep", "2").unwrap();
        // Уменьшаем порог только для этой записи, чтобы не создавать 128 МиБ.
        let err = write_restorable_book(db.conn(), &path, 1).unwrap_err();
        assert!(err.to_string().contains(".ptreasury"));
        assert_eq!(fs::read(&path).unwrap(), previous);
        assert!(!path.with_extension("xlsx.part").exists());
        inspect_excel(&path).unwrap();
    }

    #[test]
    fn streamed_excel_restores_transactions_exactly() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let card =
            accounts::create(c, &accounts::tests::input("Карта", "debit", "RUB", 0)).unwrap();
        let first = "  Чай & кофе <торговый центр>  ";
        let last = "=СУММ(A1)\nЗаказ № 5 · \"ёж\" > 3";
        c.execute(
            "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n < ?1)
             INSERT INTO transactions (id, type, date, account_id, amount, category_id, payee, created_at, updated_at)
             SELECT 'row-' || n, 'expense', '2026-10-10', ?2,
                    CASE WHEN n = ?1 THEN 1000000000000001 ELSE n END,
                    (SELECT id FROM categories WHERE kind='expense' LIMIT 1),
                    CASE n WHEN 1 THEN ?3 WHEN ?1 THEN ?4 ELSE 'Строка ' || n END,
                    '2026-10-10', '2026-10-10' FROM seq ORDER BY n",
            rusqlite::params![export::STREAM_ROWS as i64, card, first, last],
        ).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(ALL_DATA);
        write_all_data(c, &path).unwrap();
        let mut restored = Storage::open_in_memory().unwrap();
        import_all_data(restored.conn_mut(), &path).unwrap();
        let edge = |n: usize| {
            restored
                .conn()
                .query_row(
                    "SELECT payee, amount FROM transactions WHERE id=?1",
                    [format!("row-{n}")],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
                )
                .unwrap()
        };
        assert_eq!(edge(1), (first.into(), 1));
        assert_eq!(
            edge(export::STREAM_ROWS),
            (last.into(), 1_000_000_000_000_001)
        );
        assert_eq!(dump(restored.conn()), dump(c));
    }

    #[test]
    fn excel_restores_everything_exactly() {
        let dir = tempfile::tempdir().unwrap();
        let db = Storage::open_in_memory().unwrap();
        sample(db.conn());
        let xlsx = dir.path().join(ALL_DATA);
        write_all_data(db.conn(), &xlsx).unwrap();
        let info = inspect_excel(&xlsx).unwrap();
        assert_eq!((info.accounts, info.transactions), (1, 3));
        assert_eq!(info.last_date.as_deref(), Some("2026-10-07"));

        let new_dir = dir.path().join("new");
        let mut new = Storage::open(&new_dir.join("budget.db"), &opts(&new_dir)).unwrap();
        let safety = restore_excel(&mut new, &xlsx, &opts(&new_dir)).unwrap();
        assert!(safety.exists());
        assert_eq!(dump(new.conn()), dump(db.conn()));
        assert_eq!(
            settings::get(new.conn(), "onboarding_done")
                .unwrap()
                .as_deref(),
            Some("1")
        );
        // Поиск по заметкам работает: индекс заполнен заново.
        let n: i64 = new
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM notes_fts WHERE notes_fts MATCH 'подарок'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let had: i64 = db
            .conn()
            .query_row("SELECT COUNT(*) FROM notes", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, had);
        // Временная база убрана.
        assert!(!fs::read_dir(new_dir.join("backups")).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("from-excel")));
    }

    #[test]
    fn broken_excel_is_rejected_and_data_stays() {
        let dir = tempfile::tempdir().unwrap();
        let src = Storage::open_in_memory().unwrap();
        sample(src.conn());
        // Счёт удалили из файла руками: операции ссылаются в никуда.
        src.conn()
            .execute_batch("PRAGMA foreign_keys = OFF; DELETE FROM accounts;")
            .unwrap();
        let xlsx = dir.path().join(ALL_DATA);
        write_all_data(src.conn(), &xlsx).unwrap();
        let mut db = Storage::open(&dir.path().join("budget.db"), &opts(dir.path())).unwrap();
        sample(db.conn());
        let err = restore_excel(&mut db, &xlsx, &opts(dir.path())).unwrap_err();
        assert!(err.to_string().contains("ссылки"), "{err}");
        assert_eq!(
            dump(db.conn())
                .iter()
                .filter(|r| r.starts_with("transactions:"))
                .count(),
            3
        );
        let junk = dir.path().join("junk.xlsx");
        export::write_xlsx(&junk, &[]).ok();
        fs::write(&junk, b"not excel").unwrap();
        assert!(inspect_excel(&junk).is_err());
    }

    #[test]
    fn new_computer_does_not_overwrite_data_from_old_one() {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join(FOLDER);
        let old = Storage::open_in_memory().unwrap();
        sample(old.conn());
        sync(old.conn(), &vault, MAIN_NAME).unwrap();
        let fresh = Storage::open_in_memory().unwrap();
        let err = sync(fresh.conn(), &vault, MAIN_NAME).unwrap_err();
        assert!(err.to_string().contains("другого компьютера"), "{err}");
        assert!(status(fresh.conn(), &vault).unwrap().error.is_some());
        assert_eq!(
            backups::inspect(&vault.join("Мой бюджет.ptreasury"))
                .unwrap()
                .transactions,
            3
        );
    }

    #[test]
    fn scan_finds_copies_and_excel_only_budgets() {
        let dir = tempfile::tempdir().unwrap();
        let cloud = dir.path().join("YandexDisk");
        let vault = cloud.join(FOLDER);
        let db = Storage::open_in_memory().unwrap();
        sample(db.conn());
        sync(db.conn(), &vault, MAIN_NAME).unwrap();
        sync(db.conn(), &vault, "Дача").unwrap();
        // У «Дачи» осталось только Excel-зеркало.
        fs::remove_file(vault.join("Дача.ptreasury")).unwrap();
        // Ищем по папке облака: «Kazna» внутри находится сама.
        let found = scan(&[cloud.clone(), vault.clone()]);
        let kinds: Vec<(String, String)> = found
            .iter()
            .map(|f| (f.name.clone(), f.kind.clone()))
            .collect();
        assert_eq!(
            kinds,
            [
                ("Мой бюджет".to_string(), "copy".to_string()),
                ("Дача".to_string(), "excel".to_string())
            ]
        );
        assert!(found
            .iter()
            .all(|f| f.folder.as_deref() == Some(vault.to_str().unwrap())));
        assert_eq!(found[0].transactions, 3);
        assert!(scan(&[dir.path().join("нет такой")]).is_empty());
    }

    #[test]
    fn scan_offers_valid_manual_db_backups() {
        let root = tempfile::tempdir().unwrap();
        let vault = root.path().join("backups");
        fs::create_dir(&vault).unwrap();
        let db = Storage::open_in_memory().unwrap();
        sample(db.conn());
        let path = vault.join("Моя ручная копия.db");
        backups::backup(db.conn(), &path).unwrap();
        fs::write(vault.join("другая.db"), b"unrelated").unwrap();
        let found = scan(&[root.path().to_owned(), vault.clone()]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "Моя ручная копия");
        assert_eq!(found[0].transactions, 3);
        assert_eq!(found[0].folder.as_deref(), vault.to_str());
    }

    #[test]
    fn names_and_folders() {
        assert_eq!(safe_name(" Дача: 2026/27 "), "Дача- 2026-27");
        assert_eq!(safe_name(" .. "), MAIN_NAME);
        assert_eq!(safe_name(".\u{00a0}Дача\u{00a0}."), "Дача");
        assert_eq!(
            normalize(Path::new("/m/YandexDisk")),
            Path::new("/m/YandexDisk/Kazna")
        );
        assert_eq!(normalize(Path::new("/m/Kazna")), Path::new("/m/Kazna"));
        assert_eq!(
            excel_dir(Path::new("/v"), "Дача"),
            Path::new("/v/Excel (Дача)")
        );
        let db = Storage::open_in_memory().unwrap();
        let def = Path::new("/home/Документы/Kazna");
        assert_eq!(dir(db.conn(), def).unwrap().as_deref(), Some(def));
        settings::set(db.conn(), "vault_dir", "/flash/Kazna").unwrap();
        assert_eq!(
            dir(db.conn(), def).unwrap().unwrap(),
            Path::new("/flash/Kazna")
        );
        settings::set(db.conn(), "vault_on", "0").unwrap();
        assert_eq!(dir(db.conn(), def).unwrap(), None);
    }

    #[test]
    fn old_autobackup_folder_becomes_vault_folder() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("budget.db");
        let six = &crate::storage::MIGRATIONS[..7];
        {
            let db = Storage::open_with(&path, &opts(dir.path()), six).unwrap();
            settings::set(db.conn(), "autobackup_dir", "D:/Яндекс.Диск/Копии").unwrap();
        }
        let db = Storage::open(&path, &opts(dir.path())).unwrap();
        let st = status(db.conn(), Path::new("/default")).unwrap();
        assert_eq!(
            (st.dir.as_str(), st.custom, st.on),
            ("D:/Яндекс.Диск/Копии", true, true)
        );
    }

    #[test]
    fn default_folder_moves_from_old_name_once() {
        let db = Storage::open_in_memory().unwrap();
        let docs = tempfile::tempdir().unwrap();
        let old = docs.path().join(LEGACY_FOLDER);
        fs::create_dir_all(old.join(HISTORY)).unwrap();
        fs::write(old.join("Мой бюджет.ptreasury"), b"x").unwrap();
        let new = docs.path().join(FOLDER);
        assert!(migrate_default(db.conn(), &new).unwrap());
        assert!(
            new.join("Мой бюджет.ptreasury").exists()
                && new.join(HISTORY).is_dir()
                && !old.exists()
        );
        // Второй раз и при уже существующей новой папке ничего не делаем.
        fs::create_dir_all(&old).unwrap();
        assert!(!migrate_default(db.conn(), &new).unwrap());
        assert!(old.exists());
    }

    #[test]
    fn empty_new_folder_does_not_block_the_move() {
        let db = Storage::open_in_memory().unwrap();
        let docs = tempfile::tempdir().unwrap();
        let old = docs.path().join(LEGACY_FOLDER);
        fs::create_dir_all(old.join(HISTORY)).unwrap();
        let new = docs.path().join(FOLDER);
        fs::create_dir_all(&new).unwrap();
        assert!(migrate_default(db.conn(), &new).unwrap());
        assert!(new.join(HISTORY).is_dir() && !old.exists());
        // «Kazna» с файлами не трогаем, старая папка остаётся как есть.
        fs::create_dir_all(old.join(HISTORY)).unwrap();
        assert!(!migrate_default(db.conn(), &new).unwrap());
        assert!(old.join(HISTORY).is_dir() && new.join(HISTORY).is_dir());
    }

    #[test]
    fn blocked_rename_keeps_the_old_folder() {
        let db = Storage::open_in_memory().unwrap();
        let docs = tempfile::tempdir().unwrap();
        let old = docs.path().join(LEGACY_FOLDER);
        fs::create_dir_all(old.join(HISTORY)).unwrap();
        let new = docs.path().join(FOLDER);
        let busy = || Err(std::io::Error::other("папка занята"));
        assert!(migrate_default_with(db.conn(), &new, |_, _| busy()).is_err());
        // Программа остаётся на старой папке, и история копий не раздваивается.
        let st = status(db.conn(), &new).unwrap();
        assert_eq!(PathBuf::from(&st.dir), old);
        assert!(!new.exists());
        // При следующем запуске перенос больше не пробуем: папка теперь выбранная.
        assert!(!migrate_default(db.conn(), &new).unwrap());
        assert!(old.join(HISTORY).is_dir());
    }

    #[test]
    fn chosen_folder_is_not_moved() {
        let db = Storage::open_in_memory().unwrap();
        let docs = tempfile::tempdir().unwrap();
        let old = docs.path().join(LEGACY_FOLDER);
        fs::create_dir_all(&old).unwrap();
        settings::set(db.conn(), "vault_dir", old.to_str().unwrap()).unwrap();
        assert!(!migrate_default(db.conn(), &docs.path().join(FOLDER)).unwrap());
        assert!(old.exists());
        // Старое имя узнаётся как папка сохранности: подпапка не добавляется.
        assert_eq!(normalize(&old), old);
    }
}
