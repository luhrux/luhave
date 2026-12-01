//! A per-source buffer of stereo samples placed by *absolute* sample index on the engine
//! clock (48 kHz). Writers place each captured block at the index given by its timestamp;
//! gaps become silence, late data for already-consumed time is dropped. Re-anchoring every
//! block on its own timestamp also absorbs device-clock drift.

use std::collections::VecDeque;

pub const RATE: i64 = 48_000;

/// Engine-clock microseconds → absolute sample index.
pub fn sample_index(micros: i64) -> i64 {
    (micros as i128 * RATE as i128 / 1_000_000) as i64
}

/// Absolute sample index → engine-clock microseconds.
pub fn sample_micros(index: i64) -> i64 {
    (index as i128 * 1_000_000 / RATE as i128) as i64
}

pub struct SampleTimeline {
    /// Absolute index of the first buffered sample (`None` until the first write).
    base: Option<i64>,
    left: VecDeque<f32>,
    right: VecDeque<f32>,
    /// Hard cap (samples) so a stalled consumer cannot grow memory without bound.
    max_len: usize,
    /// Samples dropped because they arrived for time that was already consumed.
    pub late_samples: u64,
}

impl SampleTimeline {
    /// `max_secs`: most audio kept waiting for the mixer.
    pub fn new(max_secs: f64) -> Self {
        Self {
            base: None,
            left: VecDeque::new(),
            right: VecDeque::new(),
            max_len: (max_secs * RATE as f64) as usize,
            late_samples: 0,
        }
    }

    /// Place `left`/`right` starting at absolute sample `start` (overwrites overlaps).
    pub fn write(&mut self, start: i64, left: &[f32], right: &[f32]) {
        let n = left.len().min(right.len());
        if n == 0 {
            return;
        }
        let base = *self.base.get_or_insert(start);
        let mut skip = 0usize;
        if start < base {
            skip = ((base - start) as usize).min(n);
            self.late_samples += skip as u64;
        }
        if skip == n {
            return;
        }
        let first = (start + skip as i64 - base) as usize;
        let end = first + (n - skip);
        if self.left.len() < end {
            self.left.resize(end, 0.0);
            self.right.resize(end, 0.0);
        }
        for i in skip..n {
            let pos = first + i - skip;
            self.left[pos] = left[i];
            self.right[pos] = right[i];
        }
        if self.left.len() > self.max_len {
            let excess = self.left.len() - self.max_len;
            self.left.drain(..excess);
            self.right.drain(..excess);
            self.base = Some(base + excess as i64);
        }
    }

    /// Copy samples `[from, from + out.len())` into `out_l`/`out_r` (silence where nothing
    /// was captured) and discard everything before `from + len`.
    pub fn take(&mut self, from: i64, out_l: &mut [f32], out_r: &mut [f32]) {
        let len = out_l.len().min(out_r.len());
        out_l[..len].fill(0.0);
        out_r[..len].fill(0.0);
        let Some(base) = self.base else {
            self.base = Some(from + len as i64);
            return;
        };
        for i in 0..len {
            let idx = from + i as i64 - base;
            if idx >= 0 && (idx as usize) < self.left.len() {
                out_l[i] = self.left[idx as usize];
                out_r[i] = self.right[idx as usize];
            }
        }
        let new_base = from + len as i64;
        if new_base > base {
            let drop_n = ((new_base - base) as usize).min(self.left.len());
            self.left.drain(..drop_n);
            self.right.drain(..drop_n);
            self.base = Some(new_base);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn take(t: &mut SampleTimeline, from: i64, n: usize) -> Vec<f32> {
        let (mut l, mut r) = (vec![9.0; n], vec![9.0; n]);
        t.take(from, &mut l, &mut r);
        l
    }

    #[test]
    fn places_blocks_by_timestamp_with_silent_gaps() {
        let mut t = SampleTimeline::new(5.0);
        t.write(100, &[1.0; 4], &[1.0; 4]);
        t.write(108, &[2.0; 2], &[2.0; 2]); // gap 104..108
        let out = take(&mut t, 98, 14);
        assert_eq!(
            out,
            [
                0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 2.0, 2.0, 0.0, 0.0
            ]
        );
    }

    #[test]
    fn late_data_is_dropped_and_counted() {
        let mut t = SampleTimeline::new(5.0);
        t.write(0, &[1.0; 10], &[1.0; 10]);
        take(&mut t, 0, 10);
        t.write(5, &[3.0; 10], &[3.0; 10]); // 5..10 already consumed
        assert_eq!(t.late_samples, 5);
        assert_eq!(take(&mut t, 10, 5), [3.0; 5]);
    }

    #[test]
    fn take_before_any_write_is_silence() {
        let mut t = SampleTimeline::new(5.0);
        assert_eq!(take(&mut t, 1000, 4), [0.0; 4]);
        t.write(1002, &[1.0; 4], &[1.0; 4]); // partly late
        assert_eq!(t.late_samples, 2);
        assert_eq!(take(&mut t, 1004, 3), [1.0, 1.0, 0.0]);
    }

    #[test]
    fn capped_memory() {
        let mut t = SampleTimeline::new(0.001); // 48 samples
        t.write(0, &[1.0; 1000], &[1.0; 1000]);
        assert!(t.left.len() <= 48);
    }

    #[test]
    fn index_conversions() {
        assert_eq!(sample_index(1_000_000), 48_000);
        assert_eq!(sample_micros(48_000), 1_000_000);
        assert_eq!(sample_index(sample_micros(123_456)), 123_456);
    }
}
