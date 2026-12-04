//! The two working directories are owned by Kazna. Existing databases are
//! snapshotted into a staging directory before changing the active location.
use super::{distinct_name, local_copy, read_registry, store, BudgetFile, Registry, LIST, MAIN};
use budget_core::{backups, vault};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

const SAVES: &str = "saves";
const BACKUPS: &str = "backups";
const LOCATION: &str = "budget-location.json";

pub(crate) struct Layout {
    pub saves: PathBuf,
    pub backups: PathBuf,
    pub system: PathBuf,
    pub beside_app: bool,
    pub warning: Option<String>,
}

impl Layout {
    fn new(root: &Path, beside_app: bool) -> Self {
        let backups = root.join(BACKUPS);
        Self {
            saves: root.join(SAVES),
            system: backups.join("system"),
            backups,
            beside_app,
            warning: None,
        }
    }

    pub fn isolated(dir: PathBuf) -> Self {
        Self {
            system: dir.join(BACKUPS),
            backups: dir.join(vault::FOLDER),
            saves: dir,
            beside_app: false,
            warning: None,
        }
    }
}

fn writable(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    tempfile::NamedTempFile::new_in(dir)?.close()
}

fn populated(dir: &Path) -> io::Result<bool> {
    for name in [MAIN, LIST] {
        if dir.join(name).try_exists()? {
            return Ok(true);
        }
    }
    Ok(!budget_files(dir)?.is_empty())
}

fn entries(dir: &Path) -> io::Result<Vec<fs::DirEntry>> {
    match fs::read_dir(dir) {
        Ok(entries) => entries.collect(),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(vec![]),
        Err(err) => Err(err),
    }
}

pub(super) fn budget_files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut paths = vec![];
    let mut subdirs = vec![PathBuf::new(), PathBuf::from("files")];
    for imported in entries(&dir.join("imported"))? {
        let name = imported.file_name();
        if imported.file_type()?.is_dir()
            && name.to_string_lossy().len() == 64
            && name
                .to_string_lossy()
                .bytes()
                .all(|b| b.is_ascii_hexdigit())
        {
            subdirs.push(Path::new("imported").join(name));
        }
    }
    for sub in subdirs {
        for entry in entries(&dir.join(&sub))? {
            if entry.file_type()?.is_file()
                && entry
                    .path()
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("db"))
            {
                paths.push(sub.join(entry.file_name()));
            }
        }
    }
    Ok(paths)
}

fn read_location(path: &Path) -> io::Result<Option<PathBuf>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(serde_json::from_slice::<PathBuf>(&bytes)?)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

fn remember(profile: &Path, saves: &Path) -> io::Result<()> {
    let path = profile.join(LOCATION);
    if read_location(&path)?.as_deref() == Some(saves) {
        return Ok(());
    }
    fs::create_dir_all(profile)?;
    let mut tmp = tempfile::NamedTempFile::new_in(profile)?;
    tmp.write_all(&serde_json::to_vec(saves)?)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}

/// Never start a new timeline in the profile if an existing application
/// directory can no longer be written, or a previously selected root vanished.
pub fn prepare(
    app_dir: &Path,
    profile: &Path,
    documents: Option<&Path>,
    portable: bool,
) -> io::Result<Layout> {
    prepare_with_probe(app_dir, profile, documents, portable, writable)
}

fn prepare_with_probe(
    app_dir: &Path,
    profile: &Path,
    documents: Option<&Path>,
    portable: bool,
    check_write: impl Fn(&Path) -> io::Result<()>,
) -> io::Result<Layout> {
    let adjacent = Layout::new(app_dir, true);
    let established = populated(&adjacent.saves)?;
    let can_write = if established {
        check_write(&adjacent.saves).map(|()| true)?
    } else {
        check_write(app_dir).is_ok()
    };
    if !can_write && portable {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied,
            "Папка переносной Kazna недоступна для записи. Перенесите всю папку программы в доступное место."));
    }
    let mut layout = if can_write {
        adjacent
    } else {
        Layout::new(profile, false)
    };
    let prior = if portable {
        None
    } else {
        read_location(&profile.join(LOCATION))?
    };
    let existing = read_registry(&layout.saves)?;
    if existing.layout_version == 0 {
        let has_local_current = match existing.current.as_deref() {
            Some(path) if Path::new(path).starts_with(&layout.saves) => {
                budget_files(&layout.saves)?
                    .iter()
                    .any(|relative| layout.saves.join(relative) == Path::new(path))
                    && backups::inspect(Path::new(path)).is_ok()
            }
            None if layout.saves.join(LIST).is_file() => {
                backups::inspect(&layout.saves.join(MAIN)).is_ok()
            }
            _ => false,
        };
        let source = match prior.as_ref() {
            Some(prev) if prev == &layout.saves && populated(prev)? => None,
            Some(prev) if populated(prev)? => Some((prev.to_owned(), false)),
            Some(_) if has_local_current => None,
            Some(prev) => {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!(
                    "Не найдены сохранённые бюджеты в {}. Подключите диск или верните папку saves.",
                    prev.display()
                ),
                ))
            }
            None if portable => Some((app_dir.join("data"), true)),
            None => Some((profile.to_owned(), true)),
        };
        if let Some((old, legacy)) = source {
            let mut warning = None;
            migrate(
                &old,
                &layout,
                legacy,
                if portable { Some(app_dir) } else { documents },
                has_local_current,
                &mut warning,
            )?;
            layout.warning = warning;
        } else {
            store(&layout.saves, &existing).map_err(io::Error::other)?;
        }
    }
    fs::create_dir_all(&layout.backups)?;
    writable(&layout.saves)?;
    let mut stored = read_registry(&layout.saves)?;
    if import_registered(&layout.saves, &mut stored, &mut layout.warning)? {
        store(&layout.saves, &stored).map_err(io::Error::other)?;
    }
    for vault in stored.previous_vaults {
        if let Err(error) = archive_vault(Path::new(&vault), &layout.backups) {
            let warning = format!("Не все прежние копии из {vault} перенесены в backups. Kazna повторит перенос при следующем запуске. {error}");
            eprintln!("{warning}");
            layout.warning.get_or_insert(warning);
        }
    }
    if !portable {
        remember(profile, &layout.saves)?;
    }
    Ok(layout)
}

fn migrate(
    old: &Path,
    layout: &Layout,
    legacy: bool,
    previous_vault_parent: Option<&Path>,
    keep_current: bool,
    warning: &mut Option<String>,
) -> io::Result<()> {
    let root = layout.saves.parent().expect("saves is a child directory");
    fs::create_dir_all(root)?;
    let stage = tempfile::Builder::new()
        .prefix(".kazna-saves-")
        .tempdir_in(root)?;
    let mut registry = read_registry(old)?;
    if legacy && old == root.join("data") {
        rebase_portable_registry(old, &mut registry)?;
    }
    let merging = !entries(&layout.saves)?.is_empty();
    let dest_dir = if merging {
        layout.saves.as_path()
    } else {
        stage.path()
    };
    let mut relocated = std::collections::HashMap::new();
    for relative in budget_files(old)? {
        let source = old.join(&relative);
        let active = registry
            .current
            .as_ref()
            .map_or(relative == Path::new(MAIN), |p| Path::new(p) == source);
        // User-created directories next to the old default database can also
        // contain databases of other applications.
        if relative != Path::new(MAIN)
            && !active
            && !registry.files.iter().any(|f| Path::new(&f.path) == source)
            && backups::inspect(&source).is_err()
        {
            continue; // Other applications' .db files.
        }
        let copied = if merging {
            local_copy(dest_dir, &source, &mut registry.previous_vaults)
        } else {
            let dest = stage.path().join(&relative);
            backups::relocate_budget(&source, &dest, legacy)
                .map(|custom| {
                    if let Some(custom) = custom {
                        if !registry.previous_vaults.contains(&custom) {
                            registry.previous_vaults.push(custom);
                        }
                    }
                    dest
                })
                .map_err(|e| e.to_string())
        };
        match copied {
            Ok(copy) => {
                relocated.insert(source, copy);
            }
            Err(error) => {
                record_copy_failure(&source, &error, active && !keep_current, warning)?;
                if !registry.files.iter().any(|f| Path::new(&f.path) == source) {
                    registry.files.push(BudgetFile {
                        name: distinct_name(
                            &registry,
                            &relative.file_stem().unwrap_or_default().to_string_lossy(),
                        ),
                        path: source.display().to_string(),
                    });
                }
            }
        }
    }
    if !legacy {
        let previous = old.parent().unwrap_or(old).join(BACKUPS);
        registry
            .previous_vaults
            .push(previous.display().to_string());
        // Archives remain flat after a subsequent relocation.
        for entry in entries(&previous.join("archive")).unwrap_or_default() {
            if entry.file_type()?.is_dir() {
                registry
                    .previous_vaults
                    .push(entry.path().display().to_string());
            }
        }
    } else if let Some(parent) = previous_vault_parent {
        for name in [vault::FOLDER, vault::LEGACY_FOLDER] {
            let old_vault = parent.join(name);
            if old_vault.is_dir() {
                registry
                    .previous_vaults
                    .push(old_vault.display().to_string());
            }
        }
    }
    registry.previous_vaults.sort();
    registry.previous_vaults.dedup();
    registry.map_paths(|p| relocated.get(p).cloned().unwrap_or_else(|| p.to_owned()));
    if merging {
        let mut existing = read_registry(dest_dir)?;
        if let Some(main) = relocated.get(&old.join(MAIN)) {
            let path = main.display().to_string();
            if registry.current.is_none() {
                registry.current = Some(path.clone());
            }
            if !registry.files.iter().any(|f| f.path == path) {
                registry.files.push(BudgetFile {
                    name: "Основной (прежний)".into(),
                    path,
                });
            }
        }
        for mut file in registry.files {
            if !existing.files.iter().any(|f| f.path == file.path) {
                file.name = distinct_name(&existing, &file.name);
                existing.files.push(file);
            }
        }
        if !keep_current {
            existing.current = registry.current.or(existing.current);
        }
        existing.previous_vaults.extend(registry.previous_vaults);
        existing.forgotten.extend(registry.forgotten);
        registry = existing;
    }
    import_registered(dest_dir, &mut registry, warning)?;
    let old_system = if legacy {
        old.join("backups")
    } else {
        old.parent().unwrap_or(old).join("backups/system")
    };
    if old_system != layout.system {
        for entry in entries(&old_system)? {
            let filename = entry.file_name();
            if !entry.file_type()?.is_file()
                || !filename.to_string_lossy().starts_with("before-")
                || !entry.path().extension().is_some_and(|e| e == "db")
            {
                continue;
            }
            fs::create_dir_all(&layout.system)?;
            let mut dest = layout.system.join(&filename);
            if dest.try_exists()? {
                let digest = |file: &Path| -> io::Result<String> {
                    let mut sum = Sha256::new();
                    io::copy(&mut fs::File::open(file)?, &mut sum)?;
                    Ok(format!("{:x}", sum.finalize()))
                };
                let source_hash = digest(&entry.path())?;
                if source_hash == digest(&dest)? {
                    continue;
                }
                dest.set_extension(format!("{source_hash}.db"));
            }
            if !dest.try_exists()? {
                let mut temp = tempfile::NamedTempFile::new_in(&layout.system)?;
                io::copy(&mut fs::File::open(entry.path())?, temp.as_file_mut())?;
                temp.as_file().sync_all()?;
                temp.persist_noclobber(dest)?;
            }
        }
    }
    // A pre-created empty saves folder can receive the staged result. Never
    // overwrite a non-empty directory, including one filled concurrently.
    store(dest_dir, &registry).map_err(io::Error::other)?;
    if !merging {
        if layout.saves.try_exists()? {
            fs::remove_dir(&layout.saves)?;
        }
        fs::rename(stage.path(), &layout.saves)?;
    }
    Ok(())
}

fn portable_root(path: &Path) -> Option<&Path> {
    let parent = path.parent()?;
    if path.file_name()? == MAIN && parent.ends_with("data") {
        Some(parent)
    } else if parent.ends_with("data/files") {
        parent.parent()
    } else {
        None
    }
}

/// A 0.50 registry can name someone else's portable data/files as well as its
/// own. Rebase at most one source root, never two budgets by filename alone.
fn rebase_portable_registry(data: &Path, registry: &mut Registry) -> io::Result<()> {
    let mut roots: std::collections::BTreeSet<&Path> = registry
        .current
        .iter()
        .chain(registry.files.iter().map(|f| &f.path))
        .filter_map(|p| portable_root(Path::new(p)))
        .collect();
    // 0.50 never put its own main budget into files. A listed data/budget.db
    // is an external portable budget, even if its drive is unplugged.
    for file in &registry.files {
        let path = Path::new(&file.path);
        if path.ends_with("data/budget.db") {
            roots.remove(path.parent().expect("data/budget.db has a parent"));
        }
    }
    if roots.is_empty() || roots.contains(data) {
        return Ok(());
    }
    let saved = fs::read(data.join(LIST))?;
    let mut matching = roots
        .iter()
        .copied()
        .filter(|dir| fs::read(dir.join(LIST)).is_ok_and(|original| original == saved));
    let previous = match (matching.next(), matching.next()) {
        (Some(dir), None) => dir,
        (None, _) if roots.len() == 1 && !roots.first().unwrap().try_exists().unwrap_or(true) => {
            roots.first().unwrap()
        }
        _ => return Ok(()), // Ambiguous or external: preserve each registered source.
    }
    .to_owned();
    registry.map_paths(|p| {
        if portable_root(p) == Some(&previous) {
            let local = data.join(p.strip_prefix(&previous).expect("matched portable root"));
            if local.is_file() {
                return local;
            }
        }
        p.to_owned()
    });
    Ok(())
}

fn record_copy_failure(
    path: &Path,
    error: &str,
    active: bool,
    warning: &mut Option<String>,
) -> io::Result<()> {
    let message = format!(
        "Не удалось перенести бюджет {}: {error}. Проверьте файл и доступ к диску.",
        path.display()
    );
    if active {
        return Err(io::Error::other(message));
    }
    warning.get_or_insert(message);
    Ok(())
}

fn import_registered(
    dir: &Path,
    registry: &mut Registry,
    warning: &mut Option<String>,
) -> io::Result<bool> {
    let mut changed = false;
    if let Some(current) = &registry.current {
        let path = Path::new(current);
        if !path.starts_with(dir) && !registry.files.iter().any(|f| &f.path == current) {
            registry.files.push(BudgetFile {
                name: distinct_name(
                    registry,
                    &path.file_stem().unwrap_or_default().to_string_lossy(),
                ),
                path: current.clone(),
            });
            changed = true;
        }
    }
    for file in &mut registry.files {
        let source = Path::new(&file.path);
        if source.starts_with(dir) {
            continue;
        }
        let path = match local_copy(dir, source, &mut registry.previous_vaults) {
            Ok(p) => p.display().to_string(),
            Err(error) => {
                record_copy_failure(
                    source,
                    &error,
                    registry.current.as_ref() == Some(&file.path),
                    warning,
                )?;
                continue;
            }
        };
        if registry.current.as_deref() == Some(&file.path) {
            registry.current = Some(path.clone());
        }
        file.path = path;
        changed = true;
    }
    Ok(changed)
}

/// Copy only Kazna recovery files. Sources may be user-owned cloud folders
/// which also contain unrelated documents. Each source has a separate archive
/// so two vaults named "Мой бюджет" never overwrite one another.
fn archive_vault(source: &Path, backups: &Path) -> io::Result<()> {
    if !source.is_dir() || source == backups {
        return Ok(());
    }
    let canonical = source.canonicalize()?;
    if canonical.starts_with(backups.canonicalize()?) {
        return Ok(());
    }
    let archived_key = source.file_name().and_then(|n| n.to_str()).filter(|n| {
        source
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|d| d == "archive")
            && n.len() == 64
            && n.bytes().all(|b| b.is_ascii_hexdigit())
    });
    let key = archived_key.map(str::to_owned).unwrap_or_else(|| {
        format!(
            "{:x}",
            Sha256::digest(canonical.as_os_str().as_encoded_bytes())
        )
    });
    let archive = backups.join("archive");
    let destination = archive.join(key);
    if destination.try_exists()? {
        return Ok(());
    }
    let mut files = vec![];
    for sub in [Path::new(""), Path::new(vault::HISTORY)] {
        for entry in entries(&source.join(sub))? {
            if entry.file_type()?.is_file()
                && entry
                    .path()
                    .extension()
                    .is_some_and(|e| e == vault::EXT || e.eq_ignore_ascii_case("db"))
            {
                // Inaccessible cloud placeholders must be retried; unrelated
                // files using the suffix shouldn't be copied into the archive.
                fs::File::open(entry.path())?;
                if backups::inspect(&entry.path()).is_ok() {
                    files.push(sub.join(entry.file_name()));
                }
            }
        }
    }
    for entry in entries(source)? {
        let name = entry.file_name();
        let folder = name.to_string_lossy();
        if !entry.file_type()?.is_dir()
            || !(folder == vault::EXCEL || (folder.starts_with("Excel (") && folder.ends_with(')')))
        {
            continue;
        }
        let mirror = entry.path().join(vault::ALL_DATA);
        if files.is_empty() && vault::inspect_file(&mirror).is_err() {
            continue;
        }
        for file in entries(&entry.path())? {
            let filename = file.file_name();
            let text = filename.to_string_lossy();
            let summary = text
                .strip_prefix("Сводка ")
                .and_then(|n| n.strip_suffix(".xlsx"))
                .is_some_and(|year| year.len() == 4 && year.bytes().all(|c| c.is_ascii_digit()));
            if file.file_type()?.is_file()
                && (text == vault::ALL_DATA || text == "Операции.xlsx" || summary)
            {
                files.push(Path::new(&name).join(filename));
            }
        }
    }
    if files.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(&archive)?;
    let stage = tempfile::Builder::new()
        .prefix(".copy-")
        .tempdir_in(&archive)?;
    for relative in files {
        let destination = stage.path().join(&relative);
        fs::create_dir_all(destination.parent().expect("file inside stage"))?;
        fs::copy(source.join(relative), destination)?;
    }
    fs::rename(stage.path(), destination)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::{self, BudgetFile, Registry};
    use budget_core::{
        settings,
        storage::{OpenOptions, Storage},
    };

    fn open(path: &Path, temp: &Path) -> Storage {
        Storage::open(
            path,
            &OpenOptions {
                backup_dir: temp.join("rescue"),
                keep_backups: 10,
            },
        )
        .unwrap()
    }

    #[test]
    fn upgrade_keeps_wal_active_budget_and_archives_and_survives_folder_move() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let profile = root.join("profile");
        let app = root.join("install");
        let custom = root.join("Cloud").join(vault::FOLDER);
        let old_named = profile.join("files/Дача.db");
        let main = open(&profile.join(MAIN), root);
        let old = open(&old_named, root);
        settings::set(old.conn(), "hide_amounts", "1").unwrap();
        settings::set(old.conn(), "vault_dir", custom.to_str().unwrap()).unwrap();
        vault::sync(old.conn(), &custom, "Дача").unwrap();
        budget_core::storage::backup_to(old.conn(), &custom.join("p-treasury-manual.db")).unwrap();
        fs::write(custom.join("личное.txt"), b"unrelated").unwrap();
        let old_system = profile.join("backups/before-restore-existing.db");
        budget_core::storage::backup_to(main.conn(), &old_system).unwrap();
        let external = root.join("external.db");
        let _external = open(&external, root);
        // Use the exact absolute registry format written by 0.50.
        fs::write(
            profile.join(LIST),
            serde_json::to_vec(&Registry {
                current: Some(old_named.display().to_string()),
                files: vec![
                    BudgetFile {
                        name: "Дача".into(),
                        path: old_named.display().to_string(),
                    },
                    BudgetFile {
                        name: "Внешний".into(),
                        path: external.display().to_string(),
                    },
                ],
                ..Default::default()
            })
            .unwrap(),
        )
        .unwrap();
        let layout = prepare(&app, &profile, None, false).unwrap();
        assert!(layout.beside_app);
        assert_eq!(layout.saves, app.join("saves"));
        assert!(layout.system.join("before-restore-existing.db").is_file());
        let named = layout.saves.join("files/Дача.db");
        assert_eq!(files::startup_path(&layout.saves).unwrap(), named);
        let db = open(&named, root);
        assert_eq!(
            settings::get(db.conn(), "hide_amounts").unwrap().as_deref(),
            Some("1")
        );
        assert_eq!(
            settings::get(db.conn(), "vault_dir").unwrap().as_deref(),
            Some("")
        );
        assert_eq!(
            settings::get(old.conn(), "vault_dir").unwrap().as_deref(),
            custom.to_str()
        );
        drop(db);
        assert!(read_registry(&layout.saves)
            .unwrap()
            .files
            .iter()
            .any(|row| row.name == "Внешний"
                && Path::new(&row.path).starts_with(layout.saves.join("imported"))));
        let copies = vault::scan(std::slice::from_ref(&layout.backups));
        assert!(copies
            .iter()
            .any(|c| c.name == "Дача"
                && Path::new(&c.path).starts_with(layout.backups.join("archive"))));
        assert!(copies.iter().any(|c| c.name == "before-restore-existing"));
        let folders = entries(&layout.backups.join("archive")).unwrap();
        assert_eq!(folders.len(), 1);
        assert!(folders[0].path().join("p-treasury-manual.db").is_file());
        assert!(!folders[0].path().join("личное.txt").exists());
        assert!(folders[0]
            .path()
            .join("Excel (Дача)")
            .join(vault::ALL_DATA)
            .is_file());
        assert!(folders[0].path().join(vault::HISTORY).is_dir());
        prepare(&app, &profile, None, false).unwrap();
        assert_eq!(entries(&layout.backups.join("archive")).unwrap().len(), 1);
        let moved = root.join("new-location");
        fs::rename(&app, &moved).unwrap();
        let moved = prepare(&moved, &profile, None, false).unwrap();
        assert_eq!(
            files::startup_path(&moved.saves).unwrap(),
            moved.saves.join("files/Дача.db")
        );
        assert!(old_named.exists() && external.exists());
    }

    #[test]
    fn damaged_source_does_not_publish_an_empty_budget_or_replace_source() {
        let temp = tempfile::tempdir().unwrap();
        let app = temp.path().join("portable");
        let old_data = app.join("data");
        fs::create_dir_all(&old_data).unwrap();
        fs::write(old_data.join(MAIN), b"damaged").unwrap();
        assert!(prepare(&app, temp.path(), None, true).is_err());
        assert!(!app.join("saves").exists());
        assert_eq!(fs::read(old_data.join(MAIN)).unwrap(), b"damaged");
    }

    #[test]
    fn new_portable_uses_its_own_folder_and_detects_a_copied_save() {
        let temp = tempfile::tempdir().unwrap();
        let profile = temp.path().join("profile");
        let _other = open(&profile.join(MAIN), temp.path());
        let app = temp.path().join("portable");
        let layout = prepare(&app, &profile, None, true).unwrap();
        assert_eq!(layout.saves, app.join("saves"));
        assert_eq!(layout.backups, app.join("backups"));
        assert!(!layout.saves.join(MAIN).exists());
        let manually_copied = layout.saves.join("Дом.db");
        open(&manually_copied, temp.path());
        assert_eq!(files::startup_path(&layout.saves).unwrap(), manually_copied);
        assert!(!profile.join(LOCATION).exists());
    }

    #[test]
    fn upgrading_a_copied_050_portable_opens_the_copy_even_if_original_still_exists() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let original = root.join("old/data/files/Дача.db");
        let original_db = open(&original, root);
        let relative = Path::new("files/Дача.db");
        let app = root.join("copied");
        let data = app.join("data");
        let copy = data.join(relative);
        budget_core::storage::backup_to(original_db.conn(), &copy).unwrap();
        settings::set(open(&copy, root).conn(), "hide_amounts", "1").unwrap();
        let registry = serde_json::to_vec(&serde_json::json!({
            "current": original,
            "files": [{"name": "Дача", "path": original}]
        }))
        .unwrap();
        fs::write(
            original.parent().unwrap().parent().unwrap().join(LIST),
            &registry,
        )
        .unwrap();
        fs::write(data.join(LIST), &registry).unwrap();
        let layout = prepare(&app, root, None, true).unwrap();
        assert_eq!(
            files::startup_path(&layout.saves).unwrap(),
            layout.saves.join(relative)
        );
        assert_eq!(budget_files(&layout.saves).unwrap().len(), 1);
        assert_eq!(
            settings::get(
                open(&layout.saves.join(relative), root).conn(),
                "hide_amounts"
            )
            .unwrap()
            .as_deref(),
            Some("1")
        );
        assert_eq!(
            settings::get(original_db.conn(), "hide_amounts")
                .unwrap()
                .as_deref(),
            Some("0")
        );
    }

    #[test]
    fn portable_budgets_with_the_same_filename_keep_both_sources_and_the_selected_one() {
        let temp = tempfile::tempdir().unwrap();
        for relative in [Path::new("files/Дача.db"), Path::new(MAIN)] {
            let root = temp.path().join(relative.file_stem().unwrap());
            let app = root.join("A");
            let data = app.join("data");
            let local = data.join(relative);
            let other = root.join("B/data").join(relative);
            drop(open(&local, &root));
            settings::set(open(&other, &root).conn(), "hide_amounts", "1").unwrap();
            // 0.50 only registered named or externally opened files; the
            // ordinary main budget was implicit.
            let mut rows = vec![serde_json::json!({"name": "Из B", "path": other})];
            if relative != Path::new(MAIN) {
                rows.push(serde_json::json!({"name": "Из A", "path": local}));
            }
            let registry = serde_json::json!({"current": other, "files": rows});
            fs::write(data.join(LIST), serde_json::to_vec(&registry).unwrap()).unwrap();
            let disconnected = root.join("disconnected");
            fs::rename(root.join("B"), &disconnected).unwrap();
            assert!(prepare(&app, &root, None, true).is_err());
            assert!(!app.join(SAVES).exists());
            fs::rename(disconnected, root.join("B")).unwrap();
            let layout = prepare(&app, &root, None, true).unwrap();
            let active = files::startup_path(&layout.saves).unwrap();
            assert!(active.starts_with(layout.saves.join("imported")));
            assert_eq!(budget_files(&layout.saves).unwrap().len(), 2);
            assert_eq!(
                settings::get(open(&active, &root).conn(), "hide_amounts")
                    .unwrap()
                    .as_deref(),
                Some("1")
            );
            assert_eq!(
                settings::get(
                    open(&layout.saves.join(relative), &root).conn(),
                    "hide_amounts"
                )
                .unwrap()
                .as_deref(),
                Some("0")
            );
        }
    }

    #[test]
    fn unversioned_registry_keeps_its_active_implicit_main_when_merging() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let app = root.join("app");
        drop(open(&app.join("data").join(MAIN), root));
        let saves = app.join(SAVES);
        let current = saves.join(MAIN);
        settings::set(open(&current, root).conn(), "hide_amounts", "1").unwrap();
        fs::write(saves.join(LIST), br#"{"current":null,"files":[]}"#).unwrap();
        let layout = prepare(&app, root, None, true).unwrap();
        assert_eq!(files::startup_path(&layout.saves).unwrap(), current);
        assert_eq!(budget_files(&saves).unwrap().len(), 2);
        let registry = read_registry(&saves).unwrap();
        assert_eq!(registry.files.len(), 1);
        assert_eq!(
            settings::get(open(&current, root).conn(), "hide_amounts")
                .unwrap()
                .as_deref(),
            Some("1")
        );
        assert_eq!(
            settings::get(
                open(Path::new(&registry.files[0].path), root).conn(),
                "hide_amounts"
            )
            .unwrap()
            .as_deref(),
            Some("0")
        );
    }

    #[test]
    fn moved_portable_with_unversioned_active_save_keeps_newer_work_and_archives_050_budget() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let app = root.join("relocated");
        let data = app.join("data");
        let saves = app.join("saves");
        let relative = Path::new("files/Учебный.db");
        let stale = root.join("legacy/data").join(relative);
        drop(open(&data.join(relative), root));
        fs::write(
            data.join(LIST),
            serde_json::to_vec(&serde_json::json!({
                "current": stale,
                "files": [{"name": "Учебный", "path": stale}]
            }))
            .unwrap(),
        )
        .unwrap();
        let current = saves.join(relative);
        settings::set(open(&current, root).conn(), "hide_amounts", "1").unwrap();
        fs::write(
            saves.join(LIST),
            serde_json::to_vec(&serde_json::json!({
                "current": relative,
                "files": [{"name": "Учебный", "path": relative}]
            }))
            .unwrap(),
        )
        .unwrap();
        for _ in 0..2 {
            let layout = prepare(&app, root, None, true).unwrap();
            assert!(layout.warning.is_none());
            assert_eq!(files::startup_path(&saves).unwrap(), current);
            assert_eq!(
                settings::get(open(&current, root).conn(), "hide_amounts")
                    .unwrap()
                    .as_deref(),
                Some("1")
            );
            let registry = read_registry(&saves).unwrap();
            assert_eq!(registry.files.len(), 2);
            let prior = registry
                .files
                .iter()
                .find(|f| Path::new(&f.path).starts_with(saves.join("imported")))
                .unwrap();
            assert_eq!(
                settings::get(open(Path::new(&prior.path), root).conn(), "hide_amounts")
                    .unwrap()
                    .as_deref(),
                Some("0")
            );
            assert_eq!(budget_files(&saves).unwrap().len(), 2);
        }
    }

    #[test]
    fn protected_install_preserves_profile_data_and_refuses_to_fork_an_existing_budget() {
        let temp = tempfile::tempdir().unwrap();
        let profile = temp.path().join("profile");
        let app = temp.path().join("protected");
        let old = open(&profile.join(MAIN), temp.path());
        settings::set(old.conn(), "hide_amounts", "1").unwrap();
        let denied = |_: &Path| Err(io::Error::from(io::ErrorKind::PermissionDenied));
        let local = prepare_with_probe(&app, &profile, None, false, denied).unwrap();
        assert_eq!(local.saves, profile.join("saves"));
        assert_eq!(local.backups, profile.join("backups"));
        assert!(!local.beside_app);
        assert_eq!(
            settings::get(
                open(&local.saves.join(MAIN), temp.path()).conn(),
                "hide_amounts"
            )
            .unwrap()
            .as_deref(),
            Some("1")
        );
        assert!(prepare_with_probe(&app, &profile, None, true, denied).is_err());
        // If the folder later becomes writable, continue from the current
        // saves, including edits made after migration, not the stale legacy DB.
        let active = open(&local.saves.join(MAIN), temp.path());
        settings::set(active.conn(), "hide_amounts", "0").unwrap();
        let beside = prepare(&app, &profile, None, false).unwrap();
        assert!(beside.beside_app);
        assert_eq!(
            settings::get(
                open(&beside.saves.join(MAIN), temp.path()).conn(),
                "hide_amounts"
            )
            .unwrap()
            .as_deref(),
            Some("0")
        );
        assert!(prepare_with_probe(&app, &profile, None, false, denied).is_err());
    }

    #[test]
    fn prefilled_saves_do_not_hide_the_live_profile_or_overwrite_other_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let profile = root.join("profile");
        let app = root.join("install");
        let old = open(&profile.join(MAIN), root);
        settings::set(old.conn(), "hide_amounts", "1").unwrap();
        let saves = app.join("saves");
        fs::create_dir_all(&saves).unwrap();
        fs::write(saves.join(MAIN), b"other data").unwrap();
        drop(open(&saves.join("Копия.db"), root));
        let layout = prepare(&app, &profile, None, false).unwrap();
        let active = files::startup_path(&saves).unwrap();
        assert!(active.starts_with(saves.join("imported")));
        assert_eq!(
            settings::get(open(&active, root).conn(), "hide_amounts")
                .unwrap()
                .as_deref(),
            Some("1")
        );
        assert_eq!(fs::read(saves.join(MAIN)).unwrap(), b"other data");
        assert!(files::list(&saves, &active)
            .iter()
            .any(|f| f.name == "Копия"));
        let before = budget_files(&layout.saves).unwrap().len();
        prepare(&app, &profile, None, false).unwrap();
        assert_eq!(budget_files(&saves).unwrap().len(), before);
        assert_eq!(files::startup_path(&saves).unwrap(), active);
    }

    #[test]
    fn opening_external_budgets_twice_uses_the_same_local_copy_and_separates_names() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let saves = root.join("app/saves");
        let current = open(&saves.join(MAIN), root);
        let first = root.join("app/backups/Один.db");
        let second = root.join("usb/Один.db");
        let original = open(&first, root);
        drop(open(&second, root));
        let state = crate::AppState {
            data_dir: saves.clone(),
            system_backups: root.join("system"),
            beside_app: true,
            storage_warning: None,
            db: std::sync::Mutex::new(Ok(current)),
            undo: Default::default(),
            portable: false,
            vault_default: root.join("backups"),
            budget_generation: Default::default(),
        };
        files::open_existing(&state, &first).unwrap();
        let imported = files::startup_path(&saves).unwrap();
        assert!(imported.starts_with(saves.join("imported")));
        settings::set(
            state.lock_db().as_ref().unwrap().conn(),
            "hide_amounts",
            "1",
        )
        .unwrap();
        files::open_existing(&state, &second).unwrap();
        assert_ne!(files::startup_path(&saves).unwrap(), imported);
        files::open_existing(&state, &first).unwrap();
        assert_eq!(files::startup_path(&saves).unwrap(), imported);
        assert_eq!(
            settings::get(state.lock_db().as_ref().unwrap().conn(), "hide_amounts")
                .unwrap()
                .as_deref(),
            Some("1")
        );
        assert_eq!(
            settings::get(original.conn(), "hide_amounts")
                .unwrap()
                .as_deref(),
            Some("0")
        );
        assert_eq!(budget_files(&saves).unwrap().len(), 3);
        let files = read_registry(&saves).unwrap().files;
        assert_eq!(files.len(), 2);
        assert_ne!(files[0].name, files[1].name);
    }

    #[test]
    fn damaged_inactive_budgets_remain_pending_and_are_imported_after_repair() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let profile = root.join("profile");
        let app = root.join("app");
        let active = open(&profile.join(MAIN), root);
        let internal = profile.join("files/Повреждённый.db");
        fs::create_dir_all(internal.parent().unwrap()).unwrap();
        let external = root.join("Внешний.db");
        fs::write(&internal, b"invalid").unwrap();
        fs::write(&external, b"invalid").unwrap();
        let registry = Registry {
            current: Some(profile.join(MAIN).display().to_string()),
            files: vec![
                BudgetFile {
                    name: "Внешний".into(),
                    path: external.display().to_string(),
                },
                BudgetFile {
                    name: "Второй".into(),
                    path: internal.display().to_string(),
                },
            ],
            ..Default::default()
        };
        fs::write(profile.join(LIST), serde_json::to_vec(&registry).unwrap()).unwrap();
        let layout = prepare(&app, &profile, None, false).unwrap();
        assert!(layout.warning.is_some());
        assert_eq!(
            files::startup_path(&layout.saves).unwrap(),
            layout.saves.join(MAIN)
        );
        assert_eq!(read_registry(&layout.saves).unwrap().files, registry.files);
        assert!(prepare(&app, &profile, None, false)
            .unwrap()
            .warning
            .is_some());
        for path in [&internal, &external] {
            budget_core::storage::backup_to(active.conn(), path).unwrap();
        }
        assert!(prepare(&app, &profile, None, false)
            .unwrap()
            .warning
            .is_none());
        let repaired = read_registry(&layout.saves).unwrap();
        assert!(repaired
            .files
            .iter()
            .all(|f| Path::new(&f.path).starts_with(layout.saves.join("imported"))));
        assert_eq!(repaired.files.len(), 2);
    }

    #[test]
    fn disconnected_selected_external_path_never_falls_back_to_another_budget() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let profile = root.join("profile");
        let app = root.join("install");
        let db = open(&profile.join(MAIN), root);
        let external = root.join("offline/Бюджет.db");
        let current = external.display().to_string();
        let registry = Registry {
            current: Some(current.clone()),
            files: vec![BudgetFile {
                name: "Личный".into(),
                path: current,
            }],
            ..Default::default()
        };
        fs::write(profile.join(LIST), serde_json::to_vec(&registry).unwrap()).unwrap();
        assert!(prepare(&app, &profile, None, false).is_err());
        assert!(!app.join("saves").exists());
        budget_core::storage::backup_to(db.conn(), &external).unwrap();
        let layout = prepare(&app, &profile, None, false).unwrap();
        let active = files::startup_path(&layout.saves).unwrap();
        assert!(active.starts_with(layout.saves.join("imported")));
        assert_ne!(active, layout.saves.join(MAIN));
    }
}
