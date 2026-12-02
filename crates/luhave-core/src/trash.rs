//! Moving files to the Recycle Bin. Luhave never deletes media permanently by itself.

use std::io;
use std::path::Path;

/// Move `path` to the Recycle Bin.
///
/// If Windows cannot recycle the file (no Recycle Bin on that drive, or the file is too
/// large for it), Windows itself asks the user before deleting permanently; declining
/// returns an error and leaves the file in place.
pub fn move_to_trash(path: &Path) -> io::Result<()> {
    if !path.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "the file does not exist",
        ));
    }
    imp::move_to_trash(path)
}

#[cfg(windows)]
mod imp {
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows_sys::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
        FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW, SHFileOperationW,
    };

    pub fn move_to_trash(path: &Path) -> io::Result<()> {
        // The shell needs an absolute path (a relative one is deleted permanently).
        let abs = std::path::absolute(path)?;
        // A list of paths: each NUL-terminated, the list ends with an extra NUL.
        let from: Vec<u16> = abs.as_os_str().encode_wide().chain([0, 0]).collect();
        // SAFETY: the all-zero struct is a valid "nothing set" value.
        let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
        op.wFunc = FO_DELETE as _;
        op.pFrom = from.as_ptr();
        op.fFlags =
            (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOF_WANTNUKEWARNING)
                as _;
        // SAFETY: `op` and the double-NUL-terminated `from` outlive the call.
        let code = unsafe { SHFileOperationW(&mut op) };
        if code != 0 {
            return Err(io::Error::other(format!(
                "Windows could not move the file to the Recycle Bin (code {code:#x}); it may be open in another program"
            )));
        }
        if op.fAnyOperationsAborted != 0 || path.exists() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "the file was not deleted",
            ));
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod imp {
    use std::io;
    use std::path::Path;

    pub fn move_to_trash(_path: &Path) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "moving files to the trash is not implemented on this platform yet",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_is_an_error() {
        let e = move_to_trash(Path::new("luhave-does-not-exist.mp4")).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
    }
}
