//! Instant-replay ring buffer of *encoded* packets.
//!
//! Invariants:
//! - The oldest retained packet is always a video keyframe, so every snapshot is decodable
//!   from its first frame.
//! - Eviction happens only in whole GOPs (keyframe to keyframe).
//! - Memory is bounded by both duration and a byte cap. If the cap wins, the buffer
//!   simply holds less time, and [`ReplayRing::buffered_secs`] reports the real length.
//!
//! Packets are reference-counted (`Arc`), so a snapshot for saving is a cheap copy of
//! pointers taken under a short lock; capture and encoding are never blocked by saving.

use std::collections::VecDeque;
use std::sync::Arc;

/// What the ring needs to know about a packet.
pub trait RingPacket {
    /// Presentation timestamp in ring time-base units.
    fn ts(&self) -> i64;
    fn is_keyframe(&self) -> bool;
    fn byte_size(&self) -> usize;
}

pub struct ReplayRing<P> {
    packets: VecDeque<Arc<P>>,
    /// Absolute sequence number of `packets[0]` (so keyframe positions survive eviction).
    base_seq: u64,
    /// Sequence numbers of keyframes currently in the buffer, oldest first.
    keyframes: VecDeque<u64>,
    bytes: usize,
    /// Highest timestamp seen. Streams (video/audio) arrive slightly out of time order, so
    /// the last packet is not necessarily the newest.
    newest: i64,
    /// Time base: `ts` units per second.
    units_per_sec: i64,
    max_units: i64,
    max_bytes: usize,
}

impl<P: RingPacket> ReplayRing<P> {
    /// `units_per_sec`: e.g. 60 for a 1/60 time base. Retains at least `max_secs` when memory allows.
    pub fn new(units_per_sec: i64, max_secs: f64, max_bytes: usize) -> Self {
        Self {
            packets: VecDeque::new(),
            base_seq: 0,
            keyframes: VecDeque::new(),
            bytes: 0,
            newest: i64::MIN,
            units_per_sec: units_per_sec.max(1),
            max_units: (max_secs * units_per_sec as f64).ceil() as i64,
            max_bytes,
        }
    }

    pub fn push(&mut self, p: Arc<P>) {
        if self.packets.is_empty() && !p.is_keyframe() {
            return; // never start the buffer mid-GOP
        }
        if p.is_keyframe() {
            self.keyframes
                .push_back(self.base_seq + self.packets.len() as u64);
        }
        self.bytes += p.byte_size();
        self.newest = self.newest.max(p.ts());
        self.packets.push_back(p);
        self.evict();
    }

    fn newest_ts(&self) -> i64 {
        if self.packets.is_empty() {
            0
        } else {
            self.newest
        }
    }

    fn ts_at_seq(&self, seq: u64) -> i64 {
        self.packets[(seq - self.base_seq) as usize].ts()
    }

    /// Drop whole GOPs from the front while the remaining buffer is still long enough, or
    /// while over the byte cap (always keeping at least one GOP).
    fn evict(&mut self) {
        while self.keyframes.len() >= 2 {
            let second = self.keyframes[1];
            let remaining_after = self.newest_ts() - self.ts_at_seq(second);
            let too_long = remaining_after >= self.max_units;
            let too_big = self.bytes > self.max_bytes;
            if !(too_long || too_big) {
                break;
            }
            let n = (second - self.base_seq) as usize;
            for p in self.packets.drain(..n) {
                self.bytes -= p.byte_size();
            }
            self.base_seq = second;
            self.keyframes.pop_front();
        }
    }

    pub fn len(&self) -> usize {
        self.packets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.packets.is_empty()
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Length of video currently buffered, in seconds.
    pub fn buffered_secs(&self) -> f64 {
        match self.packets.front() {
            Some(a) => (self.newest - a.ts() + 1) as f64 / self.units_per_sec as f64,
            None => 0.0,
        }
    }

    /// Packets covering (at least) the last `secs` seconds, starting at a keyframe.
    /// If less is buffered, returns everything.
    pub fn snapshot(&self, secs: f64) -> Vec<Arc<P>> {
        if self.packets.is_empty() {
            return Vec::new();
        }
        let cutoff = self.newest_ts() - (secs * self.units_per_sec as f64).round() as i64 + 1;
        // Latest keyframe at or before the cutoff; else the oldest keyframe (= front).
        let start_seq = self
            .keyframes
            .iter()
            .rev()
            .find(|&&k| self.ts_at_seq(k) <= cutoff)
            .copied()
            .unwrap_or(self.base_seq);
        self.packets
            .range((start_seq - self.base_seq) as usize..)
            .cloned()
            .collect()
    }

    /// Packets from the most recent keyframe to now (to start a recording that shares this
    /// encoder without waiting for the next keyframe).
    pub fn since_last_keyframe(&self) -> Vec<Arc<P>> {
        match self.keyframes.back() {
            Some(&k) => self
                .packets
                .range((k - self.base_seq) as usize..)
                .cloned()
                .collect(),
            None => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct T {
        ts: i64,
        key: bool,
        size: usize,
    }
    impl RingPacket for T {
        fn ts(&self) -> i64 {
            self.ts
        }
        fn is_keyframe(&self) -> bool {
            self.key
        }
        fn byte_size(&self) -> usize {
            self.size
        }
    }

    /// 60 fps, keyframe every 60 frames (1 s), 1000 bytes per frame.
    fn feed(ring: &mut ReplayRing<T>, frames: std::ops::Range<i64>) {
        for i in frames {
            ring.push(Arc::new(T {
                ts: i,
                key: i % 60 == 0,
                size: 1000,
            }));
        }
    }

    #[test]
    fn keeps_requested_duration_and_starts_on_keyframe() {
        let mut r = ReplayRing::new(60, 30.0, usize::MAX);
        feed(&mut r, 0..60 * 100); // 100 s of video
        assert!(r.packets.front().unwrap().key);
        let secs = r.buffered_secs();
        assert!((30.0..=31.0).contains(&secs), "buffered {secs}");
        assert_eq!(r.bytes(), r.len() * 1000);
    }

    #[test]
    fn snapshot_starts_at_keyframe_before_cutoff() {
        let mut r = ReplayRing::new(60, 120.0, usize::MAX);
        feed(&mut r, 0..60 * 50 + 30); // 50.5 s
        let s = r.snapshot(10.0);
        assert!(s[0].key);
        let len = (s.last().unwrap().ts - s[0].ts + 1) as f64 / 60.0;
        assert!((10.0..=11.0).contains(&len), "snapshot {len}s");
        // Asking for more than buffered returns everything.
        assert_eq!(r.snapshot(1000.0).len(), r.len());
    }

    #[test]
    fn byte_cap_shortens_buffer_but_keeps_one_gop() {
        // 30 s requested but only 10 GOPs fit in 600 kB.
        let mut r = ReplayRing::new(60, 30.0, 600_000);
        feed(&mut r, 0..60 * 100);
        assert!(r.bytes() <= 600_000 + 60_000, "{}", r.bytes());
        assert!(
            r.buffered_secs() >= 9.0 && r.buffered_secs() < 11.0,
            "{}",
            r.buffered_secs()
        );
        // Tiny cap: still at least one GOP.
        let mut r = ReplayRing::new(60, 30.0, 1);
        feed(&mut r, 0..60 * 5 + 10);
        assert!(r.packets.front().unwrap().key);
        assert!(r.len() >= 10);
    }

    #[test]
    fn ignores_packets_before_first_keyframe() {
        let mut r = ReplayRing::new(60, 30.0, usize::MAX);
        feed(&mut r, 10..200);
        assert_eq!(r.packets.front().unwrap().ts, 60);
    }

    #[test]
    fn since_last_keyframe() {
        let mut r = ReplayRing::new(60, 30.0, usize::MAX);
        feed(&mut r, 0..150);
        let s = r.since_last_keyframe();
        assert_eq!(s[0].ts, 120);
        assert_eq!(s.len(), 30);
    }

    #[test]
    fn snapshot_is_independent_of_later_eviction() {
        let mut r = ReplayRing::new(60, 2.0, usize::MAX);
        feed(&mut r, 0..180);
        let snap = r.snapshot(2.0);
        let first = snap[0].ts;
        feed(&mut r, 180..600); // evicts everything the snapshot refers to
        assert_eq!(snap[0].ts, first, "snapshot keeps its packets alive");
    }
}
