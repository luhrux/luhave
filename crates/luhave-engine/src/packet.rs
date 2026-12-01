//! Packets as they flow through the engine: which stream they belong to, and where they
//! sit on the engine clock.

use std::sync::Arc;

use luhave_media::packet::{EncodedPacket, StreamParams};

/// The streams of an output file, in file order.
pub type StreamList = Vec<(StreamKey, Arc<StreamParams>)>;

use crate::ring::RingPacket;

/// Stream identity inside Luhave's output files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StreamKey {
    Video,
    /// Audio track index (0 = mix of all sources, then one per source if separate).
    Audio(u8),
}

pub struct TimedPacket {
    pub key: StreamKey,
    pub pkt: EncodedPacket,
    /// Engine-clock time (µs) of timestamp 0 of this packet's stream.
    pub origin_us: i64,
    /// Engine-clock presentation time of this packet (µs).
    pub t_us: i64,
}

impl RingPacket for TimedPacket {
    fn ts(&self) -> i64 {
        self.t_us
    }
    fn is_keyframe(&self) -> bool {
        // Every AAC packet is "key"; only video keyframes are valid starting points.
        self.key == StreamKey::Video && self.pkt.is_keyframe()
    }
    fn byte_size(&self) -> usize {
        self.pkt.size()
    }
}
