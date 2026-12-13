//! Только метаданные. Не используем поиск бюджетов и проверку восстановления:
//! они могут открывать SQLite или искать данные за пределами папок Kazna.
use std::collections::HashSet;
use std::fs::{self, Metadata};
use std::io;
use std::path::{Component, Path};

use budget_core::vault;
use serde::Serialize;

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageFootprint {
    budget_bytes: Option<u64>,
    backup_bytes: u64,
    backup_count: u64,
    temporary_bytes: u64,
    temporary_count: u64,
    total_bytes: u64,
    partial: bool,
    issues: Vec<&'static str>,
}

#[derive(Default)]
struct Counter {
    result: StorageFootprint,
    // Учитываем файл один раз, в том числе при жёстких ссылках и совпадении папок.
    seen: HashSet<(u64, u64)>,
}

#[derive(Clone, Copy)]
enum File {
    Budget,
    Backup,
    Temporary,
}

#[derive(Clone, Copy)]
enum Folder {
    Vault,
    System,
    History,
    Excel,
    Archives,
    ArchivedVault,
    ArchivedHistory,
}

const LINK: &str = "Ссылки и точки перенаправления пропущены.";
const UNREADABLE: &str = "Часть файлов или папок Kazna недоступна.";
const VAULT: &str = "Не удалось учесть выбранную папку сохранности.";
const BUDGET: &str = "Не удалось узнать размер файла бюджета.";

fn local_path(path: &Path) -> bool {
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return false;
    }
    // Путь из открытой копии не должен создавать подключение к удалённому
    // компьютеру или обращаться к пространству имён устройств.
    #[cfg(windows)]
    {
        use std::path::Prefix;
        matches!(path.components().next(), Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
    }
    #[cfg(not(windows))]
    true
}

fn redirected(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // В том числе соединения каталогов (junction), обычная проверка ссылки их не видит.
        use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
    }
    #[cfg(not(windows))]
    meta.file_type().is_symlink()
}

#[cfg(unix)]
fn identity(_: &Path, meta: &Metadata) -> io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    Ok((meta.dev(), meta.ino()))
}

#[cfg(windows)]
fn identity(path: &Path, _: &Metadata) -> io::Result<(u64, u64)> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FLAG_OPEN_REPARSE_POINT,
    };
    // Нулевые права доступа к содержимому. Не переходим по ссылке, даже если
    // вместо файла она появилась уже после чтения метаданных.
    let file = fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: дескриптор принадлежит file до конца вызова, info доступен для записи.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
        .map_err(|_| io::Error::last_os_error())?;
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    Ok((u64::from(info.dwVolumeSerialNumber), index))
}

fn excel_name(name: &str) -> bool {
    matches!(name, vault::ALL_DATA | "Операции.xlsx")
        || name
            .strip_prefix("Сводка ")
            .and_then(|s| s.strip_suffix(".xlsx"))
            .is_some_and(|s| s.len() == 4 && s.bytes().all(|c| c.is_ascii_digit()))
}

fn subfolder(folder: Folder, name: &str) -> Option<Folder> {
    use Folder::*;
    match (folder, name) {
        (Vault, vault::HISTORY) => Some(History),
        (Vault, "Пример") => Some(ArchivedVault),
        (ArchivedVault, vault::HISTORY) => Some(ArchivedHistory),
        (Vault, "archive") => Some(Archives),
        (Archives, s) if s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) => {
            Some(ArchivedVault)
        }
        (Vault | ArchivedVault, s)
            if s == vault::EXCEL
                || (s.starts_with("Excel (") && s.ends_with(')'))
                || s.starts_with("До синхронизации ") =>
        {
            Some(Excel)
        }
        _ => None,
    }
}

fn managed_file(folder: Folder, name: &str) -> Option<File> {
    use Folder::*;
    let base = ["-wal", "-shm", "-journal"]
        .iter()
        .find_map(|s| name.strip_suffix(s))
        .unwrap_or(name);
    let main = base.strip_suffix(".part").unwrap_or(base);
    let managed = match folder {
        Vault => main
            .strip_suffix(".ptreasury")
            .is_some_and(|stem| !stem.is_empty() && vault::safe_name(stem) == stem),
        History => main
            .strip_suffix(".ptreasury")
            .and_then(|n| n.rsplit_once(" - "))
            .is_some_and(|(stem, stamp)| {
                !stem.is_empty()
                    && chrono::NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d %H-%M-%S%.f").is_ok()
            }),
        System => {
            if main.starts_with("from-excel-") && main.ends_with(".db") {
                return Some(File::Temporary);
            }
            main.ends_with(".db")
                && ["before-restore-", "before-update-", "before-app-update-"]
                    .iter()
                    .any(|prefix| main.starts_with(prefix))
        }
        // При переносе сюда попадают проверенные рабочие копии прошлого хранилища.
        ArchivedVault | ArchivedHistory => main.ends_with(".ptreasury") || main.ends_with(".db"),
        Excel => base == name && excel_name(main),
        Archives => false,
    };
    managed.then_some(if main == name {
        File::Backup
    } else {
        File::Temporary
    })
}

impl Counter {
    fn issue(&mut self, message: &'static str) {
        self.result.partial = true;
        if !self.result.issues.contains(&message) {
            self.result.issues.push(message);
        }
    }

    fn file(&mut self, path: &Path, kind: File, optional: bool) {
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) if redirected(&meta) => return self.issue(LINK),
            Ok(meta) if meta.is_file() => meta,
            Err(e) if optional && e.kind() == io::ErrorKind::NotFound => return,
            _ => return self.issue(UNREADABLE),
        };
        let Ok(id) = identity(path, &meta) else {
            return self.issue(UNREADABLE);
        };
        if !self.seen.insert(id) {
            return;
        }
        let size = meta.len();
        if size > (1 << 53) - 1 - self.result.total_bytes {
            return self.issue("Размер части файлов слишком велик для точного подсчёта.");
        }
        self.result.total_bytes += size;
        match kind {
            File::Budget => self.result.budget_bytes = Some(size),
            File::Backup => {
                self.result.backup_bytes += size;
                self.result.backup_count += 1;
            }
            File::Temporary => {
                self.result.temporary_bytes += size;
                self.result.temporary_count += 1;
            }
        }
    }

    /// Проверяем корень и каждый промежуточный каталог сверху вниз. Проверка
    /// только последней части пути не исключает ссылку выше по дереву.
    fn directory(&mut self, path: &Path, optional: bool) -> bool {
        if !local_path(path) {
            self.issue(UNREADABLE);
            return false;
        }
        for dir in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
            match fs::symlink_metadata(dir) {
                Ok(meta) if redirected(&meta) => self.issue(LINK),
                Ok(meta) if meta.is_dir() => continue,
                Err(e) if optional && e.kind() == io::ErrorKind::NotFound => return false,
                _ => self.issue(UNREADABLE),
            }
            return false;
        }
        true
    }

    /// Не рекурсивный поиск по диску. Переходы ограничены структурой папки
    /// сохранности, самый длинный путь — archive/<хеш>/Копии.
    fn folder(&mut self, path: &Path, folder: Folder, optional: bool) {
        if !self.directory(path, optional) {
            return;
        }
        let Ok(entries) = fs::read_dir(path) else {
            return self.issue(UNREADABLE);
        };
        for entry in entries {
            let Ok(entry) = entry else {
                self.issue(UNREADABLE);
                continue;
            };
            let filename = entry.file_name();
            let Some(name) = filename.to_str() else {
                continue;
            };
            if let Some(sub) = subfolder(folder, name) {
                self.folder(&entry.path(), sub, false);
            } else if let Some(kind) = managed_file(folder, name) {
                self.file(&entry.path(), kind, false);
            }
        }
    }
}

pub(super) fn measure(
    budget: &Path,
    system: &Path,
    default: &Path,
    custom: Result<Option<&Path>, ()>,
) -> StorageFootprint {
    let mut counter = Counter::default();
    if budget.parent().is_some_and(|p| counter.directory(p, false)) {
        counter.file(budget, File::Budget, false);
        for suffix in ["-wal", "-shm", "-journal", ".part"] {
            let mut path = budget.as_os_str().to_owned();
            path.push(suffix);
            counter.file(Path::new(&path), File::Temporary, true);
        }
    }
    if counter.result.budget_bytes.is_none() {
        counter.issue(BUDGET);
    }
    if matches!(
        system.file_name().and_then(|n| n.to_str()),
        Some("system" | "backups")
    ) {
        counter.folder(system, Folder::System, true);
    } else {
        counter.issue(UNREADABLE);
    }
    if matches!(
        default.file_name().and_then(|n| n.to_str()),
        Some("backups" | "vault" | vault::FOLDER | vault::LEGACY_FOLDER)
    ) {
        counter.folder(default, Folder::Vault, true);
    } else {
        counter.issue(VAULT);
    }
    match custom {
        Ok(None) => {}
        Ok(Some(path)) if path == default => {}
        // Настройка из восстановленной базы не даёт разрешения на обход
        // произвольной папки. Приложение всегда добавляет имя Kazna.
        Ok(Some(path)) if path.is_absolute() && vault::normalize(path) == path => {
            counter.folder(path, Folder::Vault, false);
        }
        _ => counter.issue(VAULT),
    }
    counter.result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, size: usize) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![1; size]).unwrap();
    }

    #[test]
    fn counts_only_managed_files_once_and_leaves_them_intact() {
        let sandbox = tempfile::tempdir().unwrap();
        let root = sandbox.path();
        let budget = root.join("saves/budget.db");
        let default = root.join("backups");
        let system = default.join("system");
        let custom = root.join("usb/Kazna");
        write(&budget, 101);
        write(&root.join("saves/budget.db-wal"), 13);
        write(&root.join("saves/budget.db-shm"), 17);
        write(&root.join("saves/budget.db.part"), 19);
        write(&default.join("Мой бюджет.ptreasury"), 211);
        write(
            &default.join("Копии/Дом - 2026-11-28 10-25-00.ptreasury"),
            223,
        );
        write(&default.join("Excel/Все данные.xlsx"), 227);
        write(&system.join("before-update-v42-20261128-102500.db"), 229);
        let archive = default.join("archive").join("a".repeat(64));
        write(&archive.join("Прошлый бюджет.db"), 233);
        write(&custom.join("Дача.ptreasury"), 239);
        write(&custom.join("Дача.ptreasury.part"), 23);
        write(&system.join("before-restore-20261128-102500.db.part"), 29);
        let mirror = custom.join("Excel (Дача)/Сводка 2026.xlsx.part");
        write(&mirror, 31);
        fs::hard_link(&budget, default.join("Ссылка.ptreasury")).unwrap();
        for other in [
            "saves/Другой.db",
            "saves/Другой.db-wal",
            "backups/документ.part",
            "backups/system/сторонняя.db",
            "backups/Копии/без даты.ptreasury",
            "backups/Excel/личный файл.xlsx",
            "backups/archive/другая папка/архив.db",
            "usb/Kazna/документы/архив.ptreasury",
        ] {
            write(&root.join(other), 500);
        }
        for _ in 0..2 {
            let result = measure(&budget, &system, &default, Ok(Some(&custom)));
            assert!(!result.partial, "{result:?}");
            assert_eq!(result.budget_bytes, Some(101));
            assert_eq!((result.backup_bytes, result.backup_count), (1_362, 6));
            assert_eq!((result.temporary_bytes, result.temporary_count), (132, 6));
            assert_eq!(result.total_bytes, 1_595);
        }
        assert_eq!(fs::read(mirror).unwrap(), vec![1; 31]);
        assert_eq!(fs::read(budget).unwrap(), vec![1; 101]);
    }

    #[test]
    fn untrusted_or_missing_locations_give_explicit_partial_sizes() {
        let sandbox = tempfile::tempdir().unwrap();
        let root = sandbox.path();
        let budget = root.join("saves/budget.db");
        let default = root.join("backups");
        let system = default.join("system");
        write(&budget, 80);
        write(&default.join("Дом.ptreasury"), 120);
        write(&root.join("Документы/Посторонний.ptreasury"), 500);
        let regular = measure(&budget, &system, &default, Ok(Some(&default)));
        assert!(!regular.partial);
        assert_eq!(regular.total_bytes, 200);
        for dir in ["Документы", "отключённый диск/Kazna", "другая/../Kazna"]
        {
            let partial = measure(&budget, &system, &default, Ok(Some(&root.join(dir))));
            assert!(partial.partial);
            assert!(!partial.issues.is_empty());
            assert_eq!(partial.total_bytes, 200);
        }
        let missing = measure(&root.join("нет.db"), &system, &default, Err(()));
        assert_eq!(missing.budget_bytes, None);
        assert_eq!(missing.total_bytes, 120);
        assert!(missing.issues.contains(&BUDGET));
    }

    #[cfg(unix)]
    #[test]
    fn skips_file_directory_and_ancestor_symlinks() {
        use std::os::unix::fs::symlink;
        let sandbox = tempfile::tempdir().unwrap();
        let root = sandbox.path();
        let default = root.join("backups");
        let outside = root.join("outside");
        let budget = root.join("saves/budget.db");
        write(&budget, 11);
        write(&default.join("Дом.ptreasury"), 13);
        write(&outside.join("Все данные.xlsx"), 37);
        write(&outside.join("Kazna/Дача.ptreasury"), 41);
        symlink(&outside, default.join("Excel")).unwrap();
        symlink(&outside, root.join("alias")).unwrap();
        symlink(
            outside.join("Все данные.xlsx"),
            default.join("Чужая.ptreasury"),
        )
        .unwrap();
        let custom = root.join("alias/Kazna");
        let result = measure(
            &budget,
            &default.join("system"),
            &default,
            Ok(Some(&custom)),
        );
        assert_eq!(result.issues, [LINK]);
        assert_eq!(result.total_bytes, 24);
    }
}
