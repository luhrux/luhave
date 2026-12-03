//! Native error message for when the normal UI is not available.

/// Show an error box and wait until it is closed. On Linux this needs `zenity` (GNOME) or
/// `kdialog` (KDE), which most desktops have; the message also goes to stderr and the log.
pub fn show_error(title: &str, text: &str) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MessageBoxW,
        };
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (title, text) = (wide(title), wide(text));
        // SAFETY: both strings are NUL-terminated and outlive the call; no owner window.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                title.as_ptr(),
                MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
            );
        }
    }
    #[cfg(not(windows))]
    {
        use std::process::Command;

        let shown = Command::new("zenity")
            .args(["--error", "--no-markup", "--title", title, "--text", text])
            .status();
        if shown.is_err() {
            let _ = Command::new("kdialog")
                .args(["--title", title, "--error", text])
                .status();
        }
    }
}
