//! Несколько файлов бюджета («Семья», «Дача», «Бизнес мамы») и переносная версия.
//!
//! Список файлов и текущий файл хранятся в `files.json` в папке данных. Новый
//! файл создаётся в `files/` рядом с основным; любой другой файл Kazna
//! можно открыть с диска. Переключение закрывает текущую базу и открывает
//! другую, журнал отмены очищается.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;

use budget_core::backups;
use budget_core::storage::Storage;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::AppState;
pub mod layout;

/// Основной файл данных в папке данных.
pub const MAIN: &str = "budget.db";
const LIST: &str = "files.json";
/// Файл-признак переносной версии рядом с программой.
pub const PORTABLE_MARK: &str = "portable";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BudgetFile {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Registry {
    #[serde(default)]
    layout_version: u8,
    current: Option<String>,
    files: Vec<BudgetFile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    forgotten: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    previous_vaults: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileRow {
    pub name: String,
    pub path: String,
    pub current: bool,
    /// Файла нет на месте (например, флешка не вставлена).
    pub missing: bool,
    pub main: bool,
}

/// Папка переносной версии: `data` рядом с программой, если там лежит файл `portable`.
pub fn portable_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    dir.join(PORTABLE_MARK).exists().then(|| dir.join("data"))
}

fn main_path(data_dir: &Path) -> PathBuf {
    data_dir.join(MAIN)
}

impl Registry {
    fn map_paths(&mut self, mut map: impl FnMut(&Path) -> PathBuf) {
        for p in self
            .current
            .iter_mut()
            .chain(self.files.iter_mut().map(|f| &mut f.path))
            .chain(&mut self.forgotten)
        {
            *p = map(Path::new(p)).to_string_lossy().into_owned();
        }
    }
}

fn read_registry(data_dir: &Path) -> std::io::Result<Registry> {
    let raw = match fs::read(data_dir.join(LIST)) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Registry::default()),
        Err(e) => return Err(e),
    };
    let mut r: Registry = serde_json::from_slice(&raw)?;
    r.map_paths(|p| data_dir.join(p));
    // Older registries allowed several budgets to share a backup filename.
    for mut entry in std::mem::take(&mut r.files) {
        entry.name = distinct_name(&r, &entry.name);
        r.files.push(entry);
    }
    Ok(r)
}

fn load(data_dir: &Path) -> Registry {
    read_registry(data_dir).unwrap_or_default()
}

pub(crate) fn previous_vaults(data_dir: &Path) -> Vec<PathBuf> {
    load(data_dir)
        .previous_vaults
        .into_iter()
        .map(PathBuf::from)
        .collect()
}

fn store(data_dir: &Path, r: &Registry) -> Result<(), String> {
    let write = || -> Result<(), Box<dyn std::error::Error>> {
        fs::create_dir_all(data_dir)?;
        let mut temp = tempfile::NamedTempFile::new_in(data_dir)?;
        let mut relative = r.clone();
        relative.layout_version = 1;
        relative.map_paths(|p| p.strip_prefix(data_dir).unwrap_or(p).to_owned());
        temp.write_all(&serde_json::to_vec_pretty(&relative)?)?;
        temp.as_file().sync_all()?;
        temp.persist(data_dir.join(LIST))?;
        Ok(())
    };
    write().map_err(|e| format!("не удалось сохранить список файлов: {e}"))
}

/// Файл, который открыть при запуске: последний выбранный, если он на месте.
pub fn startup_path(data_dir: &Path) -> Result<PathBuf, String> {
    let registry = read_registry(data_dir)
        .map_err(|e| format!("Не удалось прочитать список бюджетов: {e}"))?;
    let main = main_path(data_dir);
    match registry.current.map(PathBuf::from) {
        Some(p) if p.is_file() => Ok(p),
        Some(p) => Err(format!(
            "Файл бюджета {} недоступен. Верните файл или подключите диск.",
            p.display()
        )),
        None if !main.is_file() => {
            let mut registry = discover(data_dir).map_err(|e| e.to_string())?;
            let mut present = registry
                .files
                .iter()
                .filter(|f| Path::new(&f.path).is_file());
            if let (Some(file), None) = (present.next(), present.next()) {
                let path = file.path.clone();
                registry.current = Some(path.clone());
                store(data_dir, &registry)?;
                return Ok(PathBuf::from(path));
            }
            Ok(main)
        }
        _ => Ok(main),
    }
}

fn discover(data_dir: &Path) -> std::io::Result<Registry> {
    let mut registry = read_registry(data_dir)?;
    let main = main_path(data_dir);
    let mut paths = layout::budget_files(data_dir)?;
    paths.sort();
    for relative in paths {
        let path = data_dir.join(relative);
        let path_string = path.display().to_string();
        if path != main
            && !registry.files.iter().any(|f| f.path == path_string)
            && !registry.forgotten.contains(&path_string)
            && backups::inspect(&path).is_ok()
        {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            registry.files.push(BudgetFile {
                name: distinct_name(&registry, &stem),
                path: path_string,
            });
        }
    }
    Ok(registry)
}

pub(crate) fn vault_name(data_dir: &Path, current: &Path) -> Result<String, String> {
    if current == main_path(data_dir) {
        return Ok(budget_core::vault::MAIN_NAME.into());
    }
    let registry = discover(data_dir)
        .map_err(|_| "Не удалось прочитать список бюджетов. Копии сохранены без изменений.")?;
    registry
        .files
        .iter()
        .find(|f| Path::new(&f.path) == current)
        .map(|f| budget_core::vault::safe_name(&f.name))
        .ok_or_else(|| "Не удалось определить имя бюджета. Копии сохранены без изменений.".into())
}

pub fn list(data_dir: &Path, current: &Path) -> Vec<FileRow> {
    let r = discover(data_dir).unwrap_or_else(|_| load(data_dir));
    let main = main_path(data_dir);
    let mut rows = vec![FileRow {
        name: "Основной".into(),
        path: main.display().to_string(),
        current: current == main,
        missing: !main.is_file(),
        main: true,
    }];
    for f in r.files.iter().filter(|f| Path::new(&f.path) != main) {
        rows.push(FileRow {
            name: f.name.clone(),
            path: f.path.clone(),
            current: Path::new(&f.path) == current,
            missing: !Path::new(&f.path).exists(),
            main: false,
        });
    }
    rows
}

/// Имя файла из названия: буквы и цифры, остальное — дефис.
fn slug(name: &str) -> String {
    let s: String = name
        .trim()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let s = s.trim_matches('-').to_string();
    if s.is_empty() {
        "budget".into()
    } else {
        s.chars().take(40).collect()
    }
}

/// Imported external budgets have a stable directory per source path. The
/// directory is published with its complete SQLite snapshot in one rename.
/// Even a crash before files.json is saved cannot create a second working copy.
fn local_copy(
    data_dir: &Path,
    source: &Path,
    previous_vaults: &mut Vec<String>,
) -> Result<PathBuf, String> {
    let source = source.canonicalize().map_err(|e| e.to_string())?;
    let canonical_root = data_dir.canonicalize().map_err(|e| e.to_string())?;
    if let Ok(relative) = source.strip_prefix(&canonical_root) {
        let parent = relative.parent().unwrap_or(Path::new(""));
        if source
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("db"))
            && (parent.as_os_str().is_empty()
                || parent == Path::new("files")
                || parent.starts_with("imported"))
        {
            return Ok(data_dir.join(relative));
        }
    }
    let hash = format!(
        "{:x}",
        Sha256::digest(source.as_os_str().as_encoded_bytes())
    );
    let imports = data_dir.join("imported");
    let folder = imports.join(hash);
    let filename = source.file_stem().unwrap_or_default().to_string_lossy();
    let filename = format!("{}.db", slug(&filename));
    let target = folder.join(&filename);
    if !target.is_file() {
        backups::inspect(&source).map_err(|e| e.to_string())?;
        fs::create_dir_all(&imports).map_err(|e| e.to_string())?;
        let stage = tempfile::Builder::new()
            .prefix(".copy-")
            .tempdir_in(&imports)
            .map_err(|e| e.to_string())?;
        if let Some(previous) =
            backups::relocate_budget(&source, &stage.path().join(&filename), true)
                .map_err(|e| e.to_string())?
        {
            if !previous_vaults.contains(&previous) {
                previous_vaults.push(previous);
            }
        }
        if let Err(error) = fs::rename(stage.path(), &folder) {
            if !target.is_file() {
                return Err(error.to_string());
            }
        }
    }
    Ok(target)
}

fn distinct_name(registry: &Registry, base: &str) -> String {
    let mut name = base.to_owned();
    let mut number = 2;
    while name_taken(registry, &name, None) {
        let suffix = format!(" ({number})");
        let prefix: String = base.trim().chars().take(60 - suffix.len()).collect();
        name = format!("{prefix}{suffix}");
        number += 1;
    }
    name
}

fn name_taken(registry: &Registry, name: &str, except: Option<&str>) -> bool {
    let key = budget_core::vault::safe_name(name).to_lowercase();
    key == "основной"
        || key == budget_core::vault::MAIN_NAME.to_lowercase()
        || registry.files.iter().any(|f| {
            Some(f.path.as_str()) != except
                && budget_core::vault::safe_name(&f.name).to_lowercase() == key
        })
}

/// Новый пустой файл в `files/`; открывается мастер первого запуска.
pub fn create(state: &AppState, name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("введите название, например «Дача»".into());
    }
    let mut guard = state.lock_db();
    let dir = state.data_dir.join("files");
    let mut path = dir.join(format!("{}.db", slug(name)));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{}-{n}.db", slug(name)));
        n += 1;
    }
    let mut r = discover(&state.data_dir).map_err(|e| e.to_string())?;
    if name_taken(&r, name, None) {
        return Err(format!(
            "Другой бюджет уже использует имя «{name}» для копий. Выберите другое название."
        ));
    }
    r.files.push(BudgetFile {
        name: name.into(),
        path: path.display().to_string(),
    });
    switch_locked(state, &path, &mut guard, r)?;
    Ok(path.display().to_string())
}

/// Открыть файл Kazna с диска и добавить в список.
pub fn open_existing(state: &AppState, path: &Path) -> Result<(), String> {
    let main = main_path(&state.data_dir);
    let mut guard = state.lock_db();
    let mut r = discover(&state.data_dir).map_err(|e| e.to_string())?;
    let local = local_copy(&state.data_dir, path, &mut r.previous_vaults)?;
    backups::inspect(&local).map_err(|e| e.to_string())?;
    // A budget on a disconnected drive may have remained a legacy registry
    // entry at upgrade. Replace that entry when it becomes available.
    if let Some(f) = r.files.iter_mut().find(|f| Path::new(&f.path) == path) {
        f.path = local.display().to_string();
    }
    let registered = local == main || r.files.iter().any(|f| Path::new(&f.path) == local);
    if !registered {
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "Файл".into());
        r.files.push(BudgetFile {
            name: distinct_name(&r, &name),
            path: local.display().to_string(),
        });
        r.forgotten.retain(|p| Path::new(p) != local);
    }
    switch_locked(state, &local, &mut guard, r)
}

/// Закрыть текущую базу и открыть другую. При ошибке остаётся прежняя.
pub fn switch(state: &AppState, path: &Path) -> Result<(), String> {
    if path != main_path(&state.data_dir) {
        return open_existing(state, path);
    }
    let mut guard = state.lock_db();
    if guard.as_ref().is_ok_and(|db| db.path() == path) {
        return Ok(());
    }
    switch_locked(state, path, &mut guard, load(&state.data_dir))
}

fn switch_locked(
    state: &AppState,
    path: &Path,
    guard: &mut MutexGuard<'_, Result<Storage, String>>,
    mut registry: Registry,
) -> Result<(), String> {
    registry.current = Some(path.display().to_string());
    if guard.as_ref().is_ok_and(|db| db.path() == path) {
        return store(&state.data_dir, &registry);
    }
    let next = Storage::open(path, &state.open_options()).map_err(|e| e.to_string())?;
    // После ошибки реестра интерфейс остаётся в старом бюджете, как и соединение с журналом.
    store(&state.data_dir, &registry)?;
    // 0.26: если при запуске был открыт бюджет со своей папкой, «Документы\P-Treasury»
    // ещё не переименована — переносим, когда открывают бюджет с папкой по умолчанию.
    if let Err(e) = budget_core::vault::migrate_default(next.conn(), &state.vault_default) {
        eprintln!("папка сохранности не переименована, остаётся прежняя: {e}");
    }
    // Старое соединение закрывается здесь, когда его место занимает новое.
    state.replace_data(guard, |slot| {
        *slot = Ok(next);
        Ok(())
    })
}

pub fn rename(state: &AppState, path: &str, name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("введите название".into());
    }
    let _guard = state.lock_db();
    let mut r = discover(&state.data_dir).map_err(|e| e.to_string())?;
    if name_taken(&r, name, Some(path)) {
        return Err(format!(
            "Другой бюджет уже использует имя «{name}» для копий. Выберите другое название."
        ));
    }
    if let Some(f) = r.files.iter_mut().find(|f| f.path == path) {
        f.name = name.into();
    } else if Path::new(path) != main_path(&state.data_dir)
        && backups::inspect(Path::new(path)).is_ok()
    {
        r.files.push(BudgetFile {
            name: name.into(),
            path: path.into(),
        });
    } else {
        return Err("основной файл не переименовывается".into());
    }
    store(&state.data_dir, &r)
}

/// Убрать из списка (сам файл остаётся на диске). Открытый файл убрать нельзя.
pub fn forget(state: &AppState, path: &str) -> Result<(), String> {
    let guard = state.lock_db();
    let open = guard
        .as_ref()
        .ok()
        .map(|db| db.path().display().to_string());
    if open.as_deref() == Some(path) {
        return Err("сейчас открыт этот файл: сначала откройте другой".into());
    }
    let mut r = load(&state.data_dir);
    r.files.retain(|f| f.path != path);
    if Path::new(path).starts_with(&state.data_dir) && !r.forgotten.iter().any(|p| p == path) {
        r.forgotten.push(path.to_string());
    }
    store(&state.data_dir, &r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_keeps_letters() {
        assert_eq!(slug(" Дача / 2027 "), "Дача---2027");
        assert_eq!(slug("***"), "budget");
    }

    #[test]
    fn startup_reports_a_missing_selected_budget() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(startup_path(dir.path()).unwrap(), dir.path().join(MAIN));
        let r = Registry {
            current: Some(dir.path().join("нет.db").display().to_string()),
            ..Registry::default()
        };
        store(dir.path(), &r).unwrap();
        assert!(startup_path(dir.path()).is_err());
        fs::write(dir.path().join(MAIN), b"").unwrap();
        assert!(startup_path(dir.path()).is_err());
        let other = dir.path().join("files").join("Дача.db");
        fs::create_dir_all(other.parent().unwrap()).unwrap();
        fs::write(&other, b"").unwrap();
        store(
            dir.path(),
            &Registry {
                current: Some(other.display().to_string()),
                ..Registry::default()
            },
        )
        .unwrap();
        assert_eq!(startup_path(dir.path()).unwrap(), other);
    }

    #[test]
    fn unreadable_registry_never_assigns_the_main_backup_to_another_budget() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join(LIST), b"bad registry").unwrap();
        assert!(vault_name(root, &root.join("other.db")).is_err());
        assert_eq!(
            vault_name(root, &main_path(root)).unwrap(),
            budget_core::vault::MAIN_NAME
        );
    }

    #[test]
    fn similar_budget_names_keep_separate_backups() {
        use budget_core::{demo, vault};
        let temp = tempfile::tempdir().unwrap();
        let saves = temp.path().join("saves");
        let backups = temp.path().join("backups");
        let opts = budget_core::storage::OpenOptions {
            backup_dir: backups.join("system"),
            keep_backups: 10,
        };
        let main = main_path(&saves);
        let named = saves.join("мой бюджет.db");
        let mut a = Storage::open(&main, &opts).unwrap();
        let mut b = Storage::open(&named, &opts).unwrap();
        demo::seed(a.conn_mut(), "2026-02-01").unwrap();
        demo::seed(b.conn_mut(), "2026-06-01").unwrap();
        let mut registry = discover(&saves).unwrap();
        assert!(name_taken(&registry, "МОЙ БЮДЖЕТ", None));
        let name = &registry.files[0].name;
        let first = vault::sync_copy(a.conn(), &backups, vault::MAIN_NAME).unwrap();
        let second = vault::sync_copy(b.conn(), &backups, &vault::safe_name(name)).unwrap();
        assert_ne!(first, second);
        assert_ne!(
            backups::inspect(&first).unwrap().last_date,
            backups::inspect(&second).unwrap().last_date
        );
        registry.files[0].name = "Мой бюджет".into();
        store(&saves, &registry).unwrap();
        let registry = read_registry(&saves).unwrap();
        assert_eq!(registry.files[0].name, "Мой бюджет (2)");
        assert!(name_taken(&registry, "мой бюджет (2)", None));
    }

    #[test]
    fn failed_registry_write_keeps_active_budget_and_undo() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().to_path_buf();
        let current = main_path(&data_dir);
        let next = data_dir.join("next.db");
        let options = budget_core::storage::OpenOptions {
            backup_dir: data_dir.join("backups"),
            keep_backups: 10,
        };
        let mut db = Storage::open(&current, &options).unwrap();
        let mut undo = budget_core::undo::Journal::default();
        undo.record(db.conn_mut(), "change", |c| {
            c.execute("UPDATE currencies SET name='test' WHERE code='RUB'", [])?;
            Ok(())
        })
        .unwrap();
        drop(Storage::open(&next, &options).unwrap());
        fs::create_dir(data_dir.join(LIST)).unwrap();
        let state = AppState {
            db: std::sync::Mutex::new(Ok(db)),
            budget_generation: Default::default(),
            data_dir: data_dir.clone(),
            system_backups: data_dir.join("backups"),
            beside_app: true,
            storage_warning: None,
            undo: std::sync::Mutex::new(undo),
            portable: true,
            vault_default: data_dir.join("vault"),
        };

        assert!(switch(&state, &next).is_err());
        assert_eq!(state.lock_db().as_ref().unwrap().path(), current);
        assert!(state.lock_undo().state().undo.is_some());
    }
}
