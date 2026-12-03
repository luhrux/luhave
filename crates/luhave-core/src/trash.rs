//! Moving files to the Recycle Bin or trash. Luhave never deletes media permanently by itself.

use std::io;
use std::path::Path;

/// Move `path` to the Recycle Bin (Windows) or the trash (Linux).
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

/// The freedesktop.org trash, which the file managers of all common desktops use.
#[cfg(not(windows))]
mod imp {
    use std::fs;
    use std::io::{self, Write};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    use std::path::{Path, PathBuf};

    use crate::time::LocalTime;

    pub fn move_to_trash(path: &Path) -> io::Result<()> {
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
        let dir = fs::canonicalize(parent.unwrap_or(Path::new(".")))?;
        let name = path
            .file_name()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        let file = dir.join(name);
        let device = fs::symlink_metadata(&file)?.dev();

        let home = directories::BaseDirs::new()
            .map(|d| d.data_dir().join("Trash"))
            .ok_or_else(|| io::Error::other("there is no home folder"))?;
        make_dir(&home)?;
        if fs::metadata(&home)?.dev() == device {
            return move_into(&file, &file, &home);
        }
        // Another drive has its own trash, so that the file does not have to be copied.
        let top = dir
            .ancestors()
            .take_while(|d| fs::metadata(d).is_ok_and(|m| m.dev() == device))
            .last()
            .unwrap_or(&dir);
        // SAFETY: cannot fail.
        let user = unsafe { libc::getuid() };
        let trash = top.join(format!(".Trash-{user}"));
        make_dir(&trash)?;
        // A link could lead anywhere.
        if !fs::symlink_metadata(&trash)?.is_dir() {
            return Err(io::Error::other("the trash of this drive is not usable"));
        }
        move_into(&file, file.strip_prefix(top).unwrap_or(&file), &trash)
    }

    fn make_dir(dir: &Path) -> io::Result<()> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
    }

    /// Move `file` into `trash`, noting `origin` as the place to restore it to.
    fn move_into(file: &Path, origin: &Path, trash: &Path) -> io::Result<()> {
        let (files, infos) = (trash.join("files"), trash.join("info"));
        make_dir(&files)?;
        make_dir(&infos)?;
        let t = LocalTime::now();
        let text = format!(
            "[Trash Info]\nPath={}\nDeletionDate={:04}-{:02}-{:02}T{:02}:{:02}:{:02}\n",
            encode(origin),
            t.year,
            t.month,
            t.day,
            t.hour,
            t.minute,
            t.second
        );
        for n in 1..10_000 {
            let name = numbered(file, n);
            let mut info_name = name.as_os_str().to_owned();
            info_name.push(".trashinfo");
            let info = infos.join(info_name);
            // Creating this file reserves the name.
            let mut f = match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&info)
            {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            };
            let target = files.join(&name);
            if fs::symlink_metadata(&target).is_ok() {
                let _ = fs::remove_file(&info);
                continue;
            }
            return f
                .write_all(text.as_bytes())
                .and_then(|()| fs::rename(file, &target))
                .inspect_err(|_| {
                    let _ = fs::remove_file(&info);
                });
        }
        Err(io::Error::other(
            "too many files with this name are in the trash",
        ))
    }

    /// `clip.mp4`, then `clip 2.mp4`, …
    fn numbered(file: &Path, n: u32) -> PathBuf {
        let mut name = file.file_stem().unwrap_or_default().to_owned();
        if n > 1 {
            name.push(format!(" {n}"));
        }
        if let Some(e) = file.extension() {
            name.push(".");
            name.push(e);
        }
        name.into()
    }

    /// Percent-encoded, as the trash specification wants it.
    fn encode(path: &Path) -> String {
        path.as_os_str()
            .as_bytes()
            .iter()
            .map(|b| match b {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                    char::from(*b).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn files_keep_their_content_and_origin() {
            let tmp = tempfile::tempdir().unwrap();
            let trash = tmp.path().join("Trash");
            for (n, name) in ["My clip.mp4", "My clip 2.mp4"].iter().enumerate() {
                let file = tmp.path().join("My clip.mp4");
                fs::write(&file, n.to_string()).unwrap();
                move_into(&file, &file, &trash).unwrap();
                assert!(!file.exists());
                let moved = fs::read_to_string(trash.join("files").join(name)).unwrap();
                assert_eq!(moved, n.to_string());
                let info = trash.join("info").join(format!("{name}.trashinfo"));
                let info = fs::read_to_string(info).unwrap();
                assert!(info.contains("/My%20clip.mp4\nDeletionDate="), "{info}");
            }
        }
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
