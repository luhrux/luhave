//! Local wall-clock time for file names and titles (no date library needed).

use std::time::{SystemTime, UNIX_EPOCH};

/// Local date and time, to the second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl LocalTime {
    pub fn now() -> Self {
        imp::now()
    }

    /// `2026-12-01 20-15-30`: sortable and valid in file names on every OS.
    pub fn file_stamp(&self) -> String {
        format!(
            "{:04}-{:02}-{:02} {:02}-{:02}-{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }
}

/// Milliseconds since the Unix epoch (UTC).
pub fn unix_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(windows)]
mod imp {
    use super::LocalTime;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;

    pub fn now() -> LocalTime {
        // SAFETY: GetLocalTime fills the struct and cannot fail.
        let t = unsafe {
            let mut t = std::mem::zeroed();
            GetLocalTime(&mut t);
            t
        };
        LocalTime {
            year: i32::from(t.wYear),
            month: u32::from(t.wMonth),
            day: u32::from(t.wDay),
            hour: u32::from(t.wHour),
            minute: u32::from(t.wMinute),
            second: u32::from(t.wSecond),
        }
    }
}

#[cfg(unix)]
mod imp {
    use super::LocalTime;

    pub fn now() -> LocalTime {
        // SAFETY: time() with a null pointer only returns; localtime_r writes into `tm`.
        let tm = unsafe {
            let t = libc::time(std::ptr::null_mut());
            let mut tm: libc::tm = std::mem::zeroed();
            libc::localtime_r(&t, &mut tm);
            tm
        };
        LocalTime {
            year: tm.tm_year + 1900,
            month: (tm.tm_mon + 1) as u32,
            day: tm.tm_mday as u32,
            hour: tm.tm_hour as u32,
            minute: tm.tm_min as u32,
            second: tm.tm_sec as u32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plausible_now() {
        let t = LocalTime::now();
        assert!(t.year >= 2024);
        assert!((1..=12).contains(&t.month) && (1..=31).contains(&t.day));
        assert!(t.hour < 24 && t.minute < 60 && t.second < 61);
        let s = t.file_stamp();
        assert_eq!(s.len(), 19);
        assert!(!s.contains(':'), "no colons: invalid in Windows file names");
        assert!(unix_millis() > 1_700_000_000_000);
    }
}
