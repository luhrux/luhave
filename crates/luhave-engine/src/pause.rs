//! Cutting the paused parts out of a recording.
//!
//! The encoders keep running while a recording is paused; their packets are just not written.
//! What follows moves forward by the length of the pause, so the file plays on without a gap.
//!
//! Encoders return pictures late and in coding order. So a stretch ends and begins at a keyframe
//! made for that: everything that comes before it belongs to the time before it.
//!
//! Sound reaches the file later than the picture, so each sound packet is judged by its own time,
//! not by whether the recording is paused when it arrives.

use std::collections::HashMap;

/// AAC frames, in samples. Sound only moves by whole frames, which keeps it free of gaps and at
/// most half a frame (11 ms) off; the error does not add up over several pauses.
const AUDIO_FRAME: i64 = 1024;

/// A recorded stretch, in engine time (µs).
#[derive(Debug)]
struct Stretch {
    from_us: i64,
    /// `None` while it is still going on.
    to_us: Option<i64>,
    /// Paused time before it.
    cut_us: i64,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Write it, this much earlier (in units of the packet's own timestamps).
    Write(i64),
    Drop,
    /// Not known yet. Ask again after the next picture.
    Later,
}

#[derive(Debug)]
pub(crate) struct Cutter {
    /// Whether pictures are being written.
    running: bool,
    /// The first keyframe from this time on ends the stretch (µs).
    pause_at: Option<i64>,
    /// The first keyframe from this time on begins the next one.
    resume_at: Option<i64>,
    fps: i64,
    sample_rate: i64,
    /// Timestamp and time after the last written picture.
    end: Option<(i64, i64)>,
    cut_frames: i64,
    stretches: Vec<Stretch>,
    /// Last written timestamp per sound track.
    last_audio: HashMap<u8, i64>,
}

impl Cutter {
    pub fn new(fps: i64, sample_rate: i64) -> Self {
        Self {
            running: false,
            pause_at: None,
            resume_at: Some(i64::MIN),
            fps: fps.max(1),
            sample_rate: sample_rate.max(1),
            end: None,
            cut_frames: 0,
            stretches: Vec::new(),
            last_audio: HashMap::new(),
        }
    }

    /// Ask the encoder for a keyframe after this.
    pub fn set_paused(&mut self, paused: bool, now_us: i64) {
        if paused {
            self.resume_at = None;
            if self.running {
                self.pause_at.get_or_insert(now_us);
            }
        } else if !self.running || self.pause_at.is_some() {
            self.resume_at.get_or_insert(now_us);
        }
    }

    /// A picture with timestamp `pts` (in frames) at `t_us`.
    pub fn video(&mut self, pts: i64, t_us: i64, keyframe: bool) -> Verdict {
        if self.running && keyframe && self.pause_at.is_some_and(|p| t_us >= p) {
            self.running = false;
            self.pause_at = None;
            if let (Some(s), Some((_, us))) = (self.stretches.last_mut(), self.end) {
                s.to_us = Some(us);
            }
        }
        if !self.running {
            if !keyframe || self.resume_at.is_none_or(|r| t_us < r) {
                return Verdict::Drop;
            }
            self.running = true;
            self.resume_at = None;
            if let Some((end, _)) = self.end {
                self.cut_frames += pts - end;
            }
            self.stretches.push(Stretch {
                from_us: t_us,
                to_us: None,
                cut_us: self.cut_frames * 1_000_000 / self.fps,
            });
        }
        // Pictures from before the keyframe cannot be decoded without the ones left out.
        if self.stretches.last().is_some_and(|s| t_us < s.from_us) {
            return Verdict::Drop;
        }
        if self.end.is_none_or(|(end, _)| pts >= end) {
            self.end = Some((pts + 1, t_us + 1_000_000 / self.fps));
        }
        Verdict::Write(self.cut_frames)
    }

    /// A sound packet with timestamp `pts` (in samples) at `t_us`.
    pub fn audio(&mut self, track: u8, pts: i64, t_us: i64) -> Verdict {
        let half = AUDIO_FRAME * 500_000 / self.sample_rate;
        let Some(i) = self
            .stretches
            .iter()
            .rposition(|s| t_us >= s.from_us - half)
        else {
            // Before the first picture, or that has not arrived yet.
            return if self.stretches.is_empty() {
                Verdict::Later
            } else {
                Verdict::Drop
            };
        };
        let s = &self.stretches[i];
        if s.to_us.is_none() && self.pause_at.is_some_and(|p| t_us >= p) {
            return Verdict::Later;
        }
        if s.to_us.is_some_and(|to| t_us >= to) {
            // In a pause. If that is the last one, it may have ended right here.
            return if i + 1 == self.stretches.len() {
                Verdict::Later
            } else {
                Verdict::Drop
            };
        }
        // The first stretch keeps its sound as it is.
        let frame = AUDIO_FRAME * 1_000_000;
        let cut = (s.cut_us * self.sample_rate + frame / 2) / frame * AUDIO_FRAME;
        let last = self.last_audio.entry(track).or_insert(i64::MIN);
        if pts - cut <= *last {
            return Verdict::Drop;
        }
        *last = pts - cut;
        Verdict::Write(cut)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Written = Vec<(i64, i64)>;

    /// 60 FPS video and sound that arrives 150 ms later, with pauses. Returns what is written, as
    /// (time in the file, original time), both in µs.
    fn run(pauses: &[(i64, i64)], secs: i64, key_every: i64) -> (Written, Written) {
        let mut c = Cutter::new(60, 48_000);
        let (mut video, mut audio) = (Vec::new(), Vec::new());
        let mut waiting: Vec<i64> = Vec::new();
        let mut next_audio = 0;
        // Keyframes are made when the recording stops and goes on.
        let mut force = false;
        for n in 0..secs * 60 {
            let t = n * 1_000_000 / 60;
            for &(from, to) in pauses {
                if n == from {
                    c.set_paused(true, t);
                    force = true;
                }
                if n == to {
                    c.set_paused(false, t);
                    force = true;
                }
            }
            if let Verdict::Write(cut) = c.video(n, t, n % key_every == 0 || force) {
                video.push(((n - cut) * 1_000_000 / 60, t));
            }
            force = false;
            while next_audio * 1_000_000 / 48_000 < t - 150_000 {
                waiting.push(next_audio);
                next_audio += 1024;
            }
            waiting.retain(|&pts| {
                let t = pts * 1_000_000 / 48_000;
                match c.audio(0, pts, t) {
                    Verdict::Write(cut) => {
                        audio.push(((pts - cut) * 1_000_000 / 48_000, t));
                        false
                    }
                    Verdict::Drop => false,
                    Verdict::Later => true,
                }
            });
        }
        (video, audio)
    }

    #[test]
    fn pauses_leave_no_gap_and_sound_stays_with_the_picture() {
        for pauses in [
            vec![],
            vec![(100, 230)],
            vec![(100, 103), (110, 300), (333, 400), (401, 402)],
        ] {
            let (video, audio) = run(&pauses, 10, 120);
            let paused: i64 = pauses.iter().map(|(a, b)| b - a).sum();
            assert_eq!(video.len() as i64, 600 - paused, "{pauses:?}");
            for (n, w) in video.iter().enumerate() {
                assert_eq!(w.0, n as i64 * 1_000_000 / 60);
            }
            for w in audio.windows(2) {
                assert!((w[1].0 - w[0].0 - 21_333).abs() <= 1, "{pauses:?}: {w:?}");
            }
            // Each sound packet was recorded with the picture shown next to it.
            for (at, original) in audio {
                let v = video
                    .iter()
                    .min_by_key(|(t, _)| (t - at).abs())
                    .expect("video");
                // Half a sound frame, half a picture, and a whole frame at the joints.
                let off = ((original - v.1) - (at - v.0)).abs();
                assert!(
                    off <= 11_000 || !pauses.is_empty() && near_joint(&video, at),
                    "{off}"
                );
            }
        }
    }

    fn near_joint(video: &[(i64, i64)], at: i64) -> bool {
        video
            .windows(2)
            .any(|w| w[1].1 - w[0].1 > 20_000 && (w[1].0 - at).abs() < 35_000)
    }

    #[test]
    fn waits_for_a_keyframe() {
        let mut c = Cutter::new(30, 48_000);
        assert_eq!(c.audio(0, 0, 0), Verdict::Later);
        assert_eq!(c.video(4, 133_333, false), Verdict::Drop);
        assert_eq!(c.video(5, 166_666, true), Verdict::Write(0));
        assert_eq!(c.audio(0, 0, 0), Verdict::Drop, "before the first picture");
        c.set_paused(true, 195_000);
        c.set_paused(true, 196_000);
        // Pictures the encoder still had, and the keyframe that ends them.
        assert_eq!(c.audio(0, 9600, 200_000), Verdict::Later);
        assert_eq!(c.video(6, 200_000, true), Verdict::Drop);
        c.set_paused(false, 220_000);
        assert_eq!(c.video(7, 233_333, false), Verdict::Drop);
        // A keyframe with a B-frame that belongs before it.
        assert_eq!(c.video(10, 333_333, true), Verdict::Write(4));
        assert_eq!(c.video(9, 300_000, false), Verdict::Drop);
        assert_eq!(c.video(11, 366_666, false), Verdict::Write(4));
    }

    #[test]
    fn paused_from_the_start() {
        let mut c = Cutter::new(30, 48_000);
        c.set_paused(true, 0);
        assert_eq!(c.video(0, 0, true), Verdict::Drop);
        c.set_paused(false, 900_000);
        assert_eq!(c.video(30, 1_000_000, true), Verdict::Write(0));
        assert_eq!(c.audio(0, 48_128, 1_002_666), Verdict::Write(0));
    }

    #[test]
    fn changing_ones_mind_costs_nothing() {
        let mut c = Cutter::new(30, 48_000);
        assert_eq!(c.video(0, 0, true), Verdict::Write(0));
        c.set_paused(true, 10_000);
        c.set_paused(false, 11_000);
        assert_eq!(c.video(1, 33_333, true), Verdict::Write(0));
        c.set_paused(false, 40_000);
        assert_eq!(c.video(2, 66_666, false), Verdict::Write(0));
        c.set_paused(true, 70_000);
        c.set_paused(false, 71_000);
        c.set_paused(true, 72_000);
        assert_eq!(c.video(3, 100_000, true), Verdict::Drop);
        assert_eq!(c.video(4, 133_333, true), Verdict::Drop);
    }
}
