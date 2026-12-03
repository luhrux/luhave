//! Decode timestamps for encoders whose own ones cannot be trusted.
//!
//! Intel's driver computes decode times itself, and with some GOP structures gives two frames
//! the same one, which MP4 does not allow. Decode times are only a counter in coding order, so
//! they are rebuilt here from the timestamps of the frames that went in.

use std::collections::VecDeque;

use luhave_settings::VideoCodec;

use crate::encoders::Backend;

pub(crate) struct DecodeTimes {
    /// How many frames the decode times run ahead of the display times, so that a frame is
    /// never decoded after it has to be shown.
    delay: usize,
    /// Display times of the frames sent to the encoder, in order.
    sent: VecDeque<i64>,
    /// Decode times before the first display time; used up first.
    lead: VecDeque<i64>,
    started: bool,
}

impl DecodeTimes {
    pub fn new(delay: usize) -> Self {
        Self {
            delay,
            sent: VecDeque::new(),
            lead: VecDeque::new(),
            started: false,
        }
    }

    /// A frame with this display time goes into the encoder (strictly increasing).
    pub fn sent(&mut self, pts: i64) {
        if !self.started {
            self.started = true;
            self.lead = (1..=self.delay as i64).rev().map(|i| pts - i).collect();
        }
        self.sent.push_back(pts);
    }

    /// The decode time of the next frame that comes out. `None` if more frames come out than
    /// went in.
    pub fn next(&mut self) -> Option<i64> {
        self.lead.pop_front().or_else(|| self.sent.pop_front())
    }
}

/// How far an encoder can reorder frames, or `None` if its own decode times are correct.
///
/// B-frames are coded as a pyramid at most, so `b` of them in a row need log2(b + 1) frames.
pub(crate) fn reorder_delay(
    backend: Backend,
    codec: VideoCodec,
    b_frames: Option<u8>,
) -> Option<usize> {
    let unset = match backend {
        // Without a setting the driver chooses; the most it can use is 15 in a row.
        Backend::Qsv => 15,
        // AMD has no HEVC B-frames and at most 3 for the others.
        Backend::Amf if codec == VideoCodec::Hevc => 0,
        Backend::Amf => 3,
        _ => return None,
    };
    let b = u32::from(b_frames.unwrap_or(unset));
    Some((b + 1).next_power_of_two().trailing_zeros() as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Display times in coding order: keyframe, then groups of `b` B-frames with their
    /// reference frame first and the rest halved recursively (the deepest pyramid).
    fn coding_order(groups: i64, b: i64) -> Vec<i64> {
        fn middle(lo: i64, hi: i64, out: &mut Vec<i64>) {
            if hi - lo > 1 {
                let m = (lo + hi) / 2;
                out.push(m);
                middle(lo, m, out);
                middle(m, hi, out);
            }
        }
        let mut out = vec![0];
        for g in 0..groups {
            let (lo, hi) = (g * (b + 1), (g + 1) * (b + 1));
            out.push(hi);
            middle(lo, hi, &mut out);
        }
        out
    }

    #[test]
    fn always_increasing_and_never_after_display() {
        for b in 0..=15u8 {
            let order = coding_order(6, i64::from(b));
            for setting in [Some(b), None] {
                let delay = reorder_delay(Backend::Qsv, VideoCodec::H264, setting).unwrap();
                let mut t = DecodeTimes::new(delay);
                let mut last = i64::MIN;
                // Frames go in with a gap, as after skipped ticks.
                let time = |n: i64| 100 + n + if n > 20 { 7 } else { 0 };
                (0..order.len() as i64).for_each(|n| t.sent(time(n)));
                for &pts in &order {
                    let dts = t.next().unwrap();
                    assert!(dts > last, "b={b}: {dts} after {last}");
                    assert!(
                        dts <= time(pts),
                        "b={b}: decoded at {dts}, shown at {}",
                        time(pts)
                    );
                    last = dts;
                }
            }
        }
    }

    #[test]
    fn frames_that_are_not_reordered_need_no_delay() {
        let mut t =
            DecodeTimes::new(reorder_delay(Backend::Qsv, VideoCodec::H264, Some(0)).unwrap());
        assert_eq!(t.next(), None);
        t.sent(5);
        t.sent(6);
        assert_eq!((t.next(), t.next(), t.next()), (Some(5), Some(6), None));
        assert_eq!(reorder_delay(Backend::Amf, VideoCodec::Hevc, None), Some(0));
        assert_eq!(reorder_delay(Backend::Amf, VideoCodec::H264, None), Some(2));
        assert_eq!(reorder_delay(Backend::Nvenc, VideoCodec::H264, None), None);
    }
}
