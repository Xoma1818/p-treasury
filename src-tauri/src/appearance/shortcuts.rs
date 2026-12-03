use super::{Variant, VARIANTS};
use std::{
    ffi::OsString,
    fs,
    io::{self, Write},
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr,
};
use windows::{
    core::{Interface, GUID, HSTRING, PCWSTR},
    Win32::{
        Globalization::{CompareStringOrdinal, CSTR_EQUAL},
        Storage::FileSystem::{ReplaceFileW, REPLACE_FILE_FLAGS},
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STGM_READ,
        },
        UI::Shell::{
            FOLDERID_Desktop, FOLDERID_Programs, IShellLinkW, SHChangeNotify, SHGetKnownFolderPath,
            ShellLink, KF_FLAG_DONT_VERIFY, SHCNE_UPDATEITEM, SHCNF_FLUSHNOWAIT, SHCNF_PATHW,
            SLGP_RAWPATH,
        },
    },
};

pub(super) enum Scope {
    Installed(PathBuf),
    Isolated(PathBuf),
    Disabled,
}

impl Scope {
    pub(super) fn new(data_dir: PathBuf, isolated: bool, portable: bool) -> Self {
        if isolated {
            Self::Isolated(data_dir)
        } else if portable || crate::test_browser_args().is_some() {
            Self::Disabled
        } else {
            Self::Installed(data_dir)
        }
    }

    pub(super) fn sync(&self, variant: &Variant) -> Result<(), String> {
        let data_dir = match self {
            Self::Installed(dir) | Self::Isolated(dir) => dir,
            Self::Disabled => return Ok(()),
        };
        let _com = ComApartment::new().map_err(|e| e.to_string())?;
        let folders = match self {
            Self::Isolated(dir) => [Ok(dir.join("Desktop")), Ok(dir.join("Programs"))],
            _ => [
                known_folder(&FOLDERID_Desktop),
                known_folder(&FOLDERID_Programs),
            ],
        };
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let cache = std::path::absolute(data_dir)
            .map_err(|e| e.to_string())?
            .join("appearance-icons");
        let icon = cache.join(format!("{}.ico", variant.name));
        let changed = cache_icon(&icon, variant.ico).map_err(|e| e.to_string())?;
        // A read-only or unavailable Desktop should not prevent the Start link
        // from getting its icon. Keep the first failure so a retry is possible.
        let mut result = Ok(());
        for folder in folders {
            let update = folder.map_err(|e| e.to_string()).and_then(|folder| {
                let path = folder.join("Kazna.lnk");
                update_link(&path, &exe, &cache, &icon, changed)
                    .map_err(|e| format!("Ярлык {}: {e}", path.display()))
            });
            result = result.and(update);
        }
        result
    }
}

struct ComApartment;

impl ComApartment {
    fn new() -> windows::core::Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        }
        Ok(Self)
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

fn known_folder(id: &GUID) -> windows::core::Result<PathBuf> {
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None)?;
        let result = OsString::from_wide(path.as_wide());
        CoTaskMemFree(Some(path.0.cast()));
        Ok(result.into())
    }
}

fn cache_icon(path: &Path, bytes: &[u8]) -> io::Result<bool> {
    match fs::read(path) {
        Ok(old) if old == bytes => return Ok(false),
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let dir = path.parent().expect("icon has cache directory");
    fs::create_dir_all(dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(bytes)?;
    temp.persist(path)?;
    Ok(true)
}

fn equal_path(value: &[u16], path: &Path) -> bool {
    unsafe { CompareStringOrdinal(value, &HSTRING::from(path), true) == CSTR_EQUAL }
}

fn nul_terminated(buffer: &[u16]) -> &[u16] {
    &buffer[..buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len())]
}

fn update_link(
    path: &Path,
    exe: &Path,
    cache: &Path,
    icon: &Path,
    changed: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() => {}
        Ok(_) => return Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    }
    let path_wide = HSTRING::from(path);
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let file: IPersistFile = link.cast()?;
        file.Load(&path_wide, STGM_READ)?;
        let mut buffer = vec![0u16; 32_768];
        link.GetPath(&mut buffer, ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
        if !equal_path(nul_terminated(&buffer), exe) {
            return Ok(());
        }
        let mut index = 0;
        buffer.fill(0);
        link.GetIconLocation(&mut buffer, &mut index)?;
        let old = nul_terminated(&buffer);
        if index != 0 {
            return Ok(());
        }
        if equal_path(old, icon) {
            if !changed {
                return Ok(());
            }
        } else {
            let managed = old.is_empty()
                || equal_path(old, exe)
                || equal_path(old, &exe.with_file_name("kazna-fold.ico"))
                || VARIANTS
                    .iter()
                    .any(|v| equal_path(old, &cache.join(format!("{}.ico", v.name))));
            if !managed {
                return Ok(());
            }
            link.SetIconLocation(&HSTRING::from(icon), 0)?;
            // Serialize all ShellLink metadata to a sibling first. ReplaceFile
            // keeps the original ACL and fails if the owner removed the link.
            let tmp = tempfile::Builder::new()
                .suffix(".lnk")
                .tempfile_in(path.parent().expect("link has a parent"))?
                .into_temp_path();
            let tmp_wide = HSTRING::from(tmp.as_ref() as &Path);
            file.Save(&tmp_wide, false)?;
            ReplaceFileW(
                &path_wide,
                &tmp_wide,
                PCWSTR::null(),
                REPLACE_FILE_FLAGS(0),
                None,
                None,
            )?;
        }
        SHChangeNotify(
            SHCNE_UPDATEITEM,
            SHCNF_PATHW | SHCNF_FLUSHNOWAIT,
            Some(path_wide.as_ptr().cast()),
            None,
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    fn write_link(path: &Path, target: &Path, index: i32) -> windows::core::Result<()> {
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(target))?;
            link.SetIconLocation(&HSTRING::from(target), index)?;
            let file: IPersistFile = link.cast()?;
            file.Save(&HSTRING::from(path), true)
        }
    }

    #[test]
    fn preserves_other_targets_and_custom_indices() -> Result<(), Box<dyn std::error::Error>> {
        let _com = ComApartment::new()?;
        let temp = tempfile::tempdir()?;
        let exe = std::env::current_exe()?;
        let other = temp.path().join("Другая программа.exe");
        fs::write(&other, b"fixture")?;
        let scope = Scope::Isolated(temp.path().into());
        for (dir, target, index) in [("Desktop", &other, 0), ("Programs", &exe, 1)] {
            let folder = temp.path().join(dir);
            fs::create_dir(&folder)?;
            write_link(&folder.join("Kazna.lnk"), target, index)?;
        }
        let desktop = temp.path().join("Desktop/Kazna.lnk");
        let programs = temp.path().join("Programs/Kazna.lnk");
        let before = (fs::read(&desktop)?, fs::read(&programs)?);
        scope.sync(&VARIANTS[0])?;
        assert_eq!((fs::read(desktop)?, fs::read(programs)?), before);
        Ok(())
    }

    #[test]
    fn locked_desktop_allows_start_update_and_retry() -> Result<(), Box<dyn std::error::Error>> {
        let _com = ComApartment::new()?;
        let temp = tempfile::tempdir()?;
        let exe = std::env::current_exe()?;
        let scope = Scope::Isolated(temp.path().into());
        let desktop = temp.path().join("Desktop/Kazna.lnk");
        let programs = temp.path().join("Programs/Kazna.lnk");
        for path in [&desktop, &programs] {
            fs::create_dir(path.parent().unwrap())?;
            write_link(path, &exe, 0)?;
        }
        let desktop_before = fs::read(&desktop)?;
        let programs_before = fs::read(&programs)?;
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&desktop)?;
        assert!(scope.sync(&VARIANTS[1]).is_err());
        drop(lock);
        assert_eq!(fs::read(&desktop)?, desktop_before);
        let programs_after = fs::read(&programs)?;
        assert_ne!(programs_after, programs_before);

        scope.sync(&VARIANTS[1])?;
        assert_ne!(fs::read(&desktop)?, desktop_before);
        assert_eq!(fs::read(&programs)?, programs_after);
        fs::rename(&desktop, desktop.with_file_name("Мой бюджет.lnk"))?;
        scope.sync(&VARIANTS[2])?;
        assert!(!desktop.exists());
        Ok(())
    }
}
