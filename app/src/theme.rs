//! Theme files: the look of the app (colours, font, text size, corners) saved to share or keep.
//! The dialogs are opened here, so the web view never gets general file access.

use std::path::{Path, PathBuf};

use luhave_settings::{Appearance, ThemeFile};
use tauri_plugin_dialog::DialogExt;

use crate::clips::blocking;

const FILE_EXTENSION: &str = "luhavetheme";
/// Themes are well under 2 KB; anything large is not one.
const MAX_IMPORT_BYTES: u64 = 64 * 1024;

/// Ask where to save, then write the look from `appearance`. `None` if cancelled.
#[tauri::command]
pub async fn export_theme(
    window: tauri::WebviewWindow,
    appearance: Appearance,
) -> Result<Option<PathBuf>, String> {
    blocking(move || {
        let picked = window
            .dialog()
            .file()
            .set_parent(&window)
            .set_title("Export theme")
            .add_filter("Luhave theme", &[FILE_EXTENSION])
            .set_file_name(format!("My theme.{FILE_EXTENSION}"))
            .blocking_save_file();
        let Some(path) = picked else { return Ok(None) };
        let path = path.into_path().map_err(|e| e.to_string())?;
        write_theme(&path, &appearance)?;
        Ok(Some(path))
    })
    .await
}

/// Ask for a theme file and read it. The UI applies it to the settings. `None` if cancelled.
#[tauri::command]
pub async fn import_theme(window: tauri::WebviewWindow) -> Result<Option<ThemeFile>, String> {
    blocking(move || {
        let picked = window
            .dialog()
            .file()
            .set_parent(&window)
            .set_title("Import theme")
            .add_filter("Luhave theme", &[FILE_EXTENSION])
            .blocking_pick_file();
        let Some(path) = picked else { return Ok(None) };
        let path = path.into_path().map_err(|e| e.to_string())?;
        read_theme(&path).map(Some)
    })
    .await
}

fn write_theme(path: &Path, appearance: &Appearance) -> Result<(), String> {
    let text = ThemeFile::from(appearance)
        .to_toml()
        .map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| format!("Could not write {}: {e}", path.display()))
}

fn read_theme(path: &Path) -> Result<ThemeFile, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let not_theme = || format!("{name} is not a Luhave theme.");
    let cannot_read = |e: std::io::Error| format!("Could not read {name}: {e}");
    if std::fs::metadata(path).map_err(cannot_read)?.len() > MAX_IMPORT_BYTES {
        return Err(not_theme());
    }
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => return Err(not_theme()),
        Err(e) => return Err(cannot_read(e)),
    };
    ThemeFile::parse(&text).map_err(|e| match e {
        luhave_settings::SettingsError::Invalid(issues) => format!(
            "{name} has values Luhave cannot use: {}",
            issues
                .iter()
                .map(|i| i.message.as_str())
                .collect::<Vec<_>>()
                .join("; ")
        ),
        _ => not_theme(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_then_read() {
        let dir = std::env::temp_dir().join(format!("luhave-theme-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.luhavetheme");
        let mut a = Appearance {
            accent: "#22c3a6".into(),
            ..Appearance::default()
        };
        a.colors_light.panel = Some("#fafafa".into());
        write_theme(&path, &a).unwrap();
        let back = read_theme(&path).unwrap();
        let mut b = Appearance::default();
        back.apply_to(&mut b);
        assert_eq!(a, b);

        std::fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        assert!(
            read_theme(&path)
                .unwrap_err()
                .contains("not a Luhave theme")
        );
        std::fs::write(&path, "accent = \"blue\"").unwrap();
        assert!(read_theme(&path).unwrap_err().contains("cannot use"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
