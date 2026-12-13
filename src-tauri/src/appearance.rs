//! Главное окно передаёт уже разрешённый светлый/тёмный режим, в том числе
//! после смены системной темы. Команда не читает и не изменяет бюджет.

#[cfg(windows)]
mod shortcuts;
#[cfg(windows)]
mod windows_icons;
#[cfg(windows)]
pub(crate) use windows_icons::{apply_current, WindowsAppearance};

struct Variant {
    name: &'static str,
    #[cfg(windows)]
    ico: &'static [u8],
}

macro_rules! variant {
    ($name:literal) => {
        Variant {
            name: $name,
            #[cfg(windows)]
            ico: include_bytes!(concat!("../icons/themes/", $name, ".ico")),
        }
    };
}

const VARIANTS: &[Variant] = &[
    variant!("pulse-light"),
    variant!("pulse-dark"),
    variant!("petrol-light"),
    variant!("petrol-dark"),
    variant!("plum-light"),
    variant!("plum-dark"),
    variant!("cobalt-light"),
    variant!("cobalt-dark"),
];

#[tauri::command]
pub async fn sync_appearance_icon(
    window: tauri::WebviewWindow,
    palette: String,
    theme: String,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Значок может изменить только главное окно.".into());
    }
    let name = format!("{palette}-{theme}");
    let variant = VARIANTS
        .iter()
        .find(|v| v.name == name)
        .ok_or("Неизвестная палитра или тема значка.")?;
    #[cfg(windows)]
    {
        use tauri::Manager;
        let app = window.app_handle().clone();
        tauri::async_runtime::spawn_blocking(move || windows_icons::sync(&app, variant))
            .await
            .map_err(|e| e.to_string())?
    }
    #[cfg(not(windows))]
    {
        let _ = variant;
        Ok(())
    }
}
