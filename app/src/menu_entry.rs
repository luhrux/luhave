//! Linux: Luhave's entry in the applications menu, when it runs from an AppImage (the packages of
//! distributions have their own). GNOME gives shortcuts only to programs with one.

use std::io;
use std::path::{Path, PathBuf};

use tauri::AppHandle;
use tauri::Manager;

use crate::state::AppState;

/// So that only our own entry is ever replaced or deleted.
const MARK: &str = "X-Luhave-AppImage=true";
const ICON: &[u8] = include_bytes!("../icons/128x128@2x.png");
const TEMPLATE: &str = include_str!("../../packaging/linux/luhave.desktop");

/// The file the user starts; none if Luhave is not packed into one, or keeps to its own folder.
pub fn appimage(app: &AppHandle) -> Option<PathBuf> {
    let own_folder = app.state::<AppState>().paths.self_contained;
    std::env::var_os("APPIMAGE")
        .filter(|p| !p.is_empty() && !own_folder)
        .map(PathBuf::from)
}

/// Create, update or remove the entry, as the settings say.
pub fn apply(app: &AppHandle) {
    let Some(image) = appimage(app) else { return };
    let Ok(data) = app.path().data_dir() else {
        return;
    };
    let wanted = app.state::<AppState>().settings().general.menu_entry;
    if let Err(e) = write(&data, &image, wanted) {
        tracing::warn!(error = %e, "could not change the entry in the applications menu");
    }
}

fn write(data: &Path, image: &Path, wanted: bool) -> io::Result<()> {
    let entry = data.join("applications/app.luhave.desktop.desktop");
    let icon = data.join("icons/hicolor/256x256/apps/app.luhave.desktop.png");
    let old = std::fs::read_to_string(&entry).ok();
    if old.as_ref().is_some_and(|o| !o.contains(MARK)) {
        return Ok(()); // Somebody made their own.
    }
    if !wanted {
        for f in [&entry, &icon] {
            match std::fs::remove_file(f) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        return Ok(());
    }
    let new = text(image).ok_or_else(|| io::Error::other("the path cannot be written there"))?;
    if old.as_ref() == Some(&new) && icon.exists() {
        return Ok(());
    }
    for (file, content) in [(&icon, ICON), (&entry, new.as_bytes())] {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(file, content)?;
    }
    tracing::info!(entry = %entry.display(), "Luhave is in the applications menu");
    Ok(())
}

fn text(image: &Path) -> Option<String> {
    let path = image.to_str().filter(|p| !p.contains('\n'))?;
    // First the quoting of commands, then that of the file.
    let quoted: String = path
        .chars()
        .flat_map(|c| match c {
            '"' | '`' | '$' | '\\' => vec!['\\', c],
            '%' => vec!['%', '%'],
            c => vec![c],
        })
        .collect();
    let exec = format!("Exec=\"{}\"", quoted.replace('\\', "\\\\"));
    let lines = TEMPLATE.lines().map(|l| match l.split('=').next() {
        Some("Exec") => exec.clone(),
        Some("Icon") => "Icon=app.luhave.desktop".into(),
        _ => l.into(),
    });
    let try_exec = format!("TryExec={}", path.replace('\\', "\\\\"));
    let all: Vec<String> = lines.chain([try_exec, MARK.into()]).collect();
    Some(all.join("\n") + "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_file_and_leaves_other_entries_alone() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("applications/app.luhave.desktop.desktop");
        let image = Path::new("/home/a b/50% $x\\y.AppImage");
        write(dir.path(), image, true).unwrap();
        let t = std::fs::read_to_string(&entry).unwrap();
        assert!(t.starts_with("[Desktop Entry]\n") && t.contains("\nIcon=app.luhave.desktop\n"));
        assert!(
            t.contains("\nExec=\"/home/a b/50%% \\\\$x\\\\\\\\y.AppImage\"\n"),
            "{t}"
        );
        assert!(
            t.contains("\nTryExec=/home/a b/50% $x\\\\y.AppImage\n"),
            "{t}"
        );

        write(dir.path(), Path::new("/new"), true).unwrap();
        let t = std::fs::read_to_string(&entry).unwrap();
        assert!(t.contains("\nExec=\"/new\"\n") && !t.contains("a b"));
        write(dir.path(), Path::new("/new"), false).unwrap();
        assert!(!entry.exists());
        write(dir.path(), Path::new("/new"), false).unwrap();

        std::fs::write(&entry, "[Desktop Entry]\nExec=mine\n").unwrap();
        for wanted in [true, false] {
            write(dir.path(), image, wanted).unwrap();
            assert!(std::fs::read_to_string(&entry).unwrap().contains("mine"));
        }
    }
}
