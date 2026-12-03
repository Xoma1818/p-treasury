use super::{shortcuts, Variant};
use std::{
    collections::HashMap,
    io::Cursor,
    path::PathBuf,
    sync::{Mutex, PoisonError},
};
use tauri::{image::Image, AppHandle, Manager, WebviewWindow};
use windows::Win32::{
    Foundation::{LPARAM, WPARAM},
    UI::WindowsAndMessaging::{
        CreateIconFromResourceEx, DestroyIcon, SendMessageW, HICON, ICON_BIG, LR_DEFAULTCOLOR,
        WM_SETICON,
    },
};

pub(crate) struct WindowsAppearance {
    windows: Mutex<WindowIcons>,
    shortcuts: shortcuts::Scope,
}

#[derive(Default)]
struct WindowIcons {
    loaded: HashMap<&'static str, LoadedIcon>,
    current: Option<&'static str>,
}

impl WindowsAppearance {
    pub(crate) fn new(data_dir: PathBuf, isolated: bool, portable: bool) -> Self {
        Self {
            windows: Mutex::default(),
            shortcuts: shortcuts::Scope::new(data_dir, isolated, portable),
        }
    }
}

struct LoadedIcon {
    small: Image<'static>,
    // Win32 borrows the HICON until the window closes or receives its next
    // WM_SETICON. Keep one handle per variant in application state.
    large: isize,
}

impl Drop for LoadedIcon {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyIcon(HICON(self.large as _));
        }
    }
}

impl LoadedIcon {
    fn new(variant: &Variant) -> Result<Self, String> {
        let dir = ico::IconDir::read(Cursor::new(variant.ico)).map_err(|e| e.to_string())?;
        let frame = |size| {
            dir.entries()
                .iter()
                .find(|entry| entry.width() == size && entry.height() == size)
                .ok_or_else(|| format!("В значке {} отсутствует размер {size}.", variant.name))
        };
        let small = frame(32)?.decode().map_err(|e| e.to_string())?;
        let large = unsafe {
            CreateIconFromResourceEx(
                frame(48)?.data(),
                true,
                0x0003_0000,
                48,
                48,
                LR_DEFAULTCOLOR,
            )
        }
        .map_err(|e| e.to_string())?;
        Ok(Self {
            small: Image::new_owned(small.into_rgba_data(), 32, 32),
            large: large.0 as isize,
        })
    }

    fn set_window(&self, window: &WebviewWindow) -> tauri::Result<()> {
        window.set_icon(self.small.clone())?;
        // Tao sets ICON_SMALL only. Windows uses ICON_BIG for Alt+Tab and
        // the taskbar when using the running window's icon.
        unsafe {
            SendMessageW(
                window.hwnd()?,
                WM_SETICON,
                Some(WPARAM(ICON_BIG as usize)),
                Some(LPARAM(self.large)),
            );
        }
        Ok(())
    }
}

pub(crate) fn apply_current(window: &WebviewWindow) -> tauri::Result<()> {
    let state = window.state::<WindowsAppearance>();
    let icons = state.windows.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(icon) = icons.current.and_then(|name| icons.loaded.get(name)) {
        icon.set_window(window)?;
    }
    Ok(())
}

pub(super) fn sync(app: &AppHandle, variant: &'static Variant) -> Result<(), String> {
    let state = app.state::<WindowsAppearance>();
    let mut result = Ok(());
    {
        let mut icons = state.windows.lock().unwrap_or_else(PoisonError::into_inner);
        let icon = match icons.loaded.entry(variant.name) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(LoadedIcon::new(variant)?)
            }
        };
        for window in app.webview_windows().values() {
            let update = icon
                .set_window(window)
                .map_err(|e| format!("Значок окна {}: {e}", window.label()));
            result = result.and(update);
        }
        if let Some(tray) = app.tray_by_id(crate::background::MAIN_TRAY_ID) {
            if let Err(e) = tray.set_icon(Some(icon.small.clone())) {
                // On a desktop without an Explorer notification area, the
                // tray object can exist while Shell_NotifyIconW fails.
                eprintln!("Не удалось обновить значок в трее: {e}");
            }
        }
        icons.current = Some(variant.name);
    }
    result.and(state.shortcuts.sync(variant))
}
