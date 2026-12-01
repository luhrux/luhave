//! AAC audio encoding (FFmpeg's native, LGPL `aac` encoder): 48 kHz stereo, float planar.

use std::ptr;

use ffmpeg_sys_next as ff;

use crate::error::{MediaError, Result, check, ff_err};
use crate::ffi::{CodecContext, Frame, Packet};
use crate::packet::{EncodedPacket, StreamParams};

pub const SAMPLE_RATE: u32 = 48_000;

pub struct AacEncoder {
    ctx: CodecContext,
    frame_size: usize,
}

// SAFETY: the context is used by one thread at a time (moved, not shared).
unsafe impl Send for AacEncoder {}

impl AacEncoder {
    /// Stereo AAC-LC at `bitrate_kbps`. Timestamps are in samples (time base 1/48000).
    pub fn new(bitrate_kbps: u32) -> Result<Self> {
        crate::log::install_log_bridge();
        // SAFETY: static lookup.
        let enc = unsafe { ff::avcodec_find_encoder(ff::AVCodecID::AV_CODEC_ID_AAC) };
        if enc.is_null() {
            return Err(MediaError::Unsupported(
                "the AAC encoder is not in the bundled FFmpeg".into(),
            ));
        }
        let ctx = CodecContext::new(enc)
            .ok_or_else(|| MediaError::Unsupported("out of memory".into()))?;
        let c = ctx.0;
        // SAFETY: fresh context we own.
        unsafe {
            (*c).sample_fmt = ff::AVSampleFormat::AV_SAMPLE_FMT_FLTP;
            (*c).sample_rate = SAMPLE_RATE as i32;
            ff::av_channel_layout_default(&mut (*c).ch_layout, 2);
            (*c).bit_rate = i64::from(bitrate_kbps) * 1000;
            (*c).time_base = ff::AVRational {
                num: 1,
                den: SAMPLE_RATE as i32,
            };
            (*c).flags |= ff::AV_CODEC_FLAG_GLOBAL_HEADER as i32; // MP4
            check(
                "opening the AAC encoder",
                ff::avcodec_open2(c, enc, ptr::null_mut()),
            )?;
        }
        // SAFETY: opened context.
        let frame_size = unsafe { (*c).frame_size }.max(1) as usize;
        Ok(Self { ctx, frame_size })
    }

    /// Samples per channel the encoder expects per frame (1024 for AAC-LC).
    pub fn frame_size(&self) -> usize {
        self.frame_size
    }

    pub fn stream_params(&self) -> Result<StreamParams> {
        // SAFETY: opened context.
        unsafe { StreamParams::from_ctx(self.ctx.0) }
    }

    /// Encode one frame of `frame_size()` stereo samples (`left`, `right`) starting at
    /// sample position `pts`. Encoded packets are appended to `out`.
    pub fn encode(
        &mut self,
        left: &[f32],
        right: &[f32],
        pts: i64,
        out: &mut Vec<EncodedPacket>,
    ) -> Result<()> {
        let n = left.len().min(right.len());
        if n == 0 || n > self.frame_size {
            return Err(MediaError::Unsupported(format!(
                "audio frame of {n} samples (expected ≤ {})",
                self.frame_size
            )));
        }
        let frame = Frame::new().ok_or_else(|| MediaError::Unsupported("out of memory".into()))?;
        let f = frame.0;
        // SAFETY: fresh frame; planes are allocated for `n` float samples each.
        unsafe {
            (*f).format = ff::AVSampleFormat::AV_SAMPLE_FMT_FLTP as i32;
            (*f).sample_rate = SAMPLE_RATE as i32;
            (*f).nb_samples = n as i32;
            check(
                "audio frame layout",
                ff::av_channel_layout_copy(&mut (*f).ch_layout, &(*self.ctx.0).ch_layout),
            )?;
            check("allocating an audio frame", ff::av_frame_get_buffer(f, 0))?;
            ptr::copy_nonoverlapping(left.as_ptr(), (*f).data[0] as *mut f32, n);
            ptr::copy_nonoverlapping(right.as_ptr(), (*f).data[1] as *mut f32, n);
            (*f).pts = pts;
        }
        self.send(f, out)
    }

    /// Flush buffered audio at the end of a stream.
    pub fn flush(&mut self, out: &mut Vec<EncodedPacket>) -> Result<()> {
        self.send(ptr::null_mut(), out)
    }

    fn send(&mut self, f: *mut ff::AVFrame, out: &mut Vec<EncodedPacket>) -> Result<()> {
        // SAFETY: open context; f is a valid frame or null (flush).
        let r = unsafe { ff::avcodec_send_frame(self.ctx.0, f) };
        if r < 0 && !(f.is_null() && r == ff::AVERROR_EOF) {
            return Err(ff_err("encoding audio", r));
        }
        loop {
            let pkt =
                Packet::new().ok_or_else(|| MediaError::Unsupported("out of memory".into()))?;
            // SAFETY: open context and fresh packet.
            let r = unsafe { ff::avcodec_receive_packet(self.ctx.0, pkt.0) };
            if r == ff::AVERROR(ff::EAGAIN) || r == ff::AVERROR_EOF {
                return Ok(());
            }
            if r < 0 {
                return Err(ff_err("receiving encoded audio", r));
            }
            out.push(EncodedPacket(pkt));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_a_tone() {
        let mut enc = AacEncoder::new(160).unwrap();
        assert_eq!(enc.frame_size(), 1024);
        let mut out = Vec::new();
        for f in 0..50 {
            let l: Vec<f32> = (0..1024)
                .map(|i| {
                    ((f * 1024 + i) as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5
                })
                .collect();
            enc.encode(&l, &l, f as i64 * 1024, &mut out).unwrap();
        }
        enc.flush(&mut out).unwrap();
        assert!(out.len() >= 48, "{} packets", out.len());
        let sp = enc.stream_params().unwrap();
        assert!(sp.is_audio());
        assert_eq!(sp.units_per_sec(), 48_000);
        assert_eq!(sp.to_micros(48_000), 1_000_000);
        // Bitrate roughly as requested (50 frames ≈ 1.07 s).
        let bytes: usize = out.iter().map(EncodedPacket::size).sum();
        let kbps = bytes as f64 * 8.0 / 1.066 / 1000.0;
        assert!((100.0..220.0).contains(&kbps), "{kbps} kbps");
    }
}
