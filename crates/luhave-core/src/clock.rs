//! The engine clock: one monotonic timeline (µs since an epoch) shared by video frames
//! (`Instant`) and audio buffers (QPC timestamps from WASAPI, in 100 ns units).
//! Both are derived from the same hardware counter on Windows, so audio and video
//! timestamps are directly comparable.

use std::time::Instant;

#[derive(Debug, Clone, Copy)]
pub struct Clock {
    epoch: Instant,
    /// QPC value at `epoch`, converted to 100 ns units (Windows); 0 elsewhere.
    epoch_qpc_100ns: i64,
}

impl Clock {
    pub fn new() -> Self {
        let epoch = Instant::now();
        Self {
            epoch,
            epoch_qpc_100ns: qpc_100ns(),
        }
    }

    /// Microseconds since the epoch for an `Instant`.
    pub fn micros(&self, t: Instant) -> i64 {
        match t.checked_duration_since(self.epoch) {
            Some(d) => d.as_micros() as i64,
            None => -(self.epoch.duration_since(t).as_micros() as i64),
        }
    }

    pub fn now_micros(&self) -> i64 {
        self.micros(Instant::now())
    }

    /// Microseconds since the epoch for a QPC timestamp in 100 ns units (as returned by
    /// WASAPI `GetBuffer`).
    pub fn micros_from_qpc_100ns(&self, qpc_100ns: i64) -> i64 {
        (qpc_100ns - self.epoch_qpc_100ns) / 10
    }
}

impl Default for Clock {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(windows)]
fn qpc_100ns() -> i64 {
    use windows_sys::Win32::System::Performance::{
        QueryPerformanceCounter, QueryPerformanceFrequency,
    };
    let (mut count, mut freq) = (0i64, 0i64);
    // SAFETY: out-pointers are valid locals; these calls cannot fail on XP and later.
    unsafe {
        QueryPerformanceCounter(&mut count);
        QueryPerformanceFrequency(&mut freq);
    }
    if freq <= 0 {
        return 0;
    }
    // Same conversion WASAPI uses for its QPC positions.
    ((count as i128) * 10_000_000 / freq as i128) as i64
}

#[cfg(not(windows))]
fn qpc_100ns() -> i64 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instant_and_qpc_agree() {
        let c = Clock::new();
        std::thread::sleep(std::time::Duration::from_millis(50));
        let a = c.now_micros();
        let q = c.micros_from_qpc_100ns(qpc_100ns());
        assert!(a >= 50_000);
        if cfg!(windows) {
            assert!((a - q).abs() < 2_000, "instant {a} µs vs qpc {q} µs");
        }
    }
}
