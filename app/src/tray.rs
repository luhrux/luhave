//! The tray icon: opens the window, and quits Luhave from its menu.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{build, visible};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{build, visible};

/// Whether the desktop shows the tray icon. Without it, the only way back to the window is to start
/// Luhave again.
#[tauri::command]
pub async fn tray_visible() -> bool {
    visible()
}

#[tauri::command]
pub async fn quit(app: tauri::AppHandle) {
    app.exit(0);
}
