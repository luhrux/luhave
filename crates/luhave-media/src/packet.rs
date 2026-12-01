//! Encoded packets and stream descriptions shared by encoders, muxers and buffers.

use ffmpeg_sys_next as ff;

use crate::error::{MediaError, Result, check};
use crate::ffi::Packet;

/// An encoded packet (refcounted; cheap to keep in a replay buffer).
pub struct EncodedPacket(pub(crate) Packet);

// SAFETY: packets own refcounted buffers. Shared packets (`Arc<EncodedPacket>`) are only
// read; writers take a new reference first (`new_ref`) and modify that copy.
unsafe impl Send for EncodedPacket {}
// SAFETY: see above; no method mutates through `&self`.
unsafe impl Sync for EncodedPacket {}

impl EncodedPacket {
    /// A new packet referencing the same data (no copy).
    pub fn new_ref(&self) -> Option<EncodedPacket> {
        // SAFETY: valid packet; av_packet_clone adds a buffer reference.
        let p = unsafe { ff::av_packet_clone(self.0.0) };
        (!p.is_null()).then(|| EncodedPacket(Packet(p)))
    }

    pub fn pts(&self) -> i64 {
        // SAFETY: valid packet.
        unsafe { (*self.0.0).pts }
    }
    pub fn dts(&self) -> i64 {
        // SAFETY: valid packet.
        unsafe { (*self.0.0).dts }
    }
    pub fn duration(&self) -> i64 {
        // SAFETY: valid packet.
        unsafe { (*self.0.0).duration }
    }
    pub fn is_keyframe(&self) -> bool {
        // SAFETY: valid packet.
        unsafe { (*self.0.0).flags & ff::AV_PKT_FLAG_KEY != 0 }
    }
    pub fn size(&self) -> usize {
        // SAFETY: valid packet.
        unsafe { (*self.0.0).size.max(0) as usize }
    }
}

/// Stream description (codec parameters + time base) owned independently of the encoder.
pub struct StreamParams {
    pub(crate) par: *mut ff::AVCodecParameters,
    pub(crate) time_base: ff::AVRational,
    pub(crate) frame_rate: ff::AVRational,
}

// SAFETY: immutable after creation; only read when creating muxers.
unsafe impl Send for StreamParams {}
// SAFETY: see above.
unsafe impl Sync for StreamParams {}

impl StreamParams {
    /// Copy parameters from an opened encoder context.
    ///
    /// # Safety
    /// `ctx` must be a valid, opened codec context.
    pub(crate) unsafe fn from_ctx(ctx: *const ff::AVCodecContext) -> Result<Self> {
        // SAFETY: plain allocation; ctx is valid per the contract.
        unsafe {
            let par = ff::avcodec_parameters_alloc();
            if par.is_null() {
                return Err(MediaError::Unsupported("out of memory".into()));
            }
            let sp = StreamParams {
                par,
                time_base: (*ctx).time_base,
                frame_rate: (*ctx).framerate,
            };
            check(
                "copying encoder parameters",
                ff::avcodec_parameters_from_context(par, ctx),
            )?;
            Ok(sp)
        }
    }

    /// Time base of packet timestamps, as units per second (e.g. 60 for 1/60, 48000 for audio).
    pub fn units_per_sec(&self) -> i64 {
        i64::from(self.time_base.den) / i64::from(self.time_base.num.max(1))
    }

    /// Convert a timestamp in this stream's time base to microseconds.
    pub fn to_micros(&self, ts: i64) -> i64 {
        // SAFETY: pure arithmetic helper.
        unsafe {
            ff::av_rescale_q(
                ts,
                self.time_base,
                ff::AVRational {
                    num: 1,
                    den: 1_000_000,
                },
            )
        }
    }

    /// Convert microseconds to this stream's time base.
    pub fn from_micros(&self, us: i64) -> i64 {
        // SAFETY: pure arithmetic helper.
        unsafe {
            ff::av_rescale_q(
                us,
                ff::AVRational {
                    num: 1,
                    den: 1_000_000,
                },
                self.time_base,
            )
        }
    }

    pub fn is_audio(&self) -> bool {
        // SAFETY: valid parameters.
        unsafe { (*self.par).codec_type == ff::AVMediaType::AVMEDIA_TYPE_AUDIO }
    }
}

impl Drop for StreamParams {
    fn drop(&mut self) {
        // SAFETY: we own the parameters.
        unsafe { ff::avcodec_parameters_free(&mut self.par) };
    }
}
