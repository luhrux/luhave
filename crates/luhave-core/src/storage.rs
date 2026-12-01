//! Disk space queries.

use std::io;
use std::path::Path;

/// Free and total space of the volume containing a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskSpace {
    /// Bytes available to the current user.
    pub available: u64,
    /// Total size of the volume.
    pub total: u64,
}

/// Query disk space for the volume holding `path`.
///
/// `path` does not need to exist: the nearest existing ancestor is used, so this works
/// for a configured clips directory that has not been created yet.
pub fn disk_space(path: &Path) -> io::Result<DiskSpace> {
    let existing = path
        .ancestors()
        .find(|p| !p.as_os_str().is_empty() && p.exists())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no existing ancestor"))?;
    imp::disk_space(existing)
}

#[cfg(windows)]
mod imp {
    use super::DiskSpace;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    pub fn disk_space(path: &Path) -> io::Result<DiskSpace> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut available = 0u64;
        let mut total = 0u64;
        // SAFETY: `wide` is a valid NUL-terminated UTF-16 string that outlives the call;
        // the out-pointers point to valid, writable u64s.
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut available,
                &mut total,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(DiskSpace { available, total })
    }
}

#[cfg(unix)]
mod imp {
    use super::DiskSpace;
    use std::ffi::CString;
    use std::io;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    pub fn disk_space(path: &Path) -> io::Result<DiskSpace> {
        let c = CString::new(path.as_os_str().as_bytes())
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        let mut st = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
        // SAFETY: `c` is a valid NUL-terminated path; `st` is a valid out-pointer.
        let rc = unsafe { libc::statvfs(c.as_ptr(), st.as_mut_ptr()) };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: statvfs returned success, so the struct is initialised.
        let st = unsafe { st.assume_init() };
        let frsize = st.f_frsize as u64;
        Ok(DiskSpace {
            available: st.f_bavail as u64 * frsize,
            total: st.f_blocks as u64 * frsize,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_space_for_temp_dir() {
        let tmp = std::env::temp_dir();
        let s = disk_space(&tmp).unwrap();
        assert!(s.total > 0);
        assert!(s.available <= s.total);
    }

    #[test]
    fn nonexistent_child_uses_ancestor() {
        let p = std::env::temp_dir()
            .join("luhave-does-not-exist")
            .join("deeper");
        assert!(disk_space(&p).is_ok());
    }
}
