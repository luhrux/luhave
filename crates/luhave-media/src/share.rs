//! The lighter copy of a clip that is uploaded for a share link: at most 720 lines and 60 frames
//! per second, H.264 (plays everywhere), with the first sound track copied unchanged. The first
//! track is the mix of all sound (game and microphone); browsers only play one track.
//!
//! The original file is only read. Frames are decoded on the processor, scaled, and encoded with
//! the encoder the caller chose (from the encoder probe), at a fixed average bitrate so the size
//! can be told before the work starts.

use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};

use ffmpeg_sys_next as ff;
use luhave_settings::{AdvancedVideo, RateControl, VideoCodec};

use crate::encoders::Backend;
use crate::error::{MediaError, Result, check, ff_err};
use crate::ffi::{CodecContext, Dict, Frame, Packet};
use crate::hw::{FramePool, HwFrame, VideoEncoder, VideoEncoderSettings};
use crate::image::Sws;
use crate::remux::{Input, OutputCtx, c_path};

const MICROS: ff::AVRational = ff::AVRational {
    num: 1,
    den: 1_000_000,
};

/// How the copy is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShareSpec {
    /// H.264 encoder to use (must be available in the encoder probe).
    pub backend: Backend,
    /// Highest picture height; smaller clips keep their size.
    pub max_height: u32,
    /// Highest frame rate; clips with fewer frames per second keep theirs.
    pub max_fps: u32,
    /// Average video bitrate.
    pub video_kbps: u32,
    /// Highest video bitrate for short moments. Equal to `video_kbps` for a constant bitrate.
    pub peak_kbps: u32,
}

impl ShareSpec {
    /// 720p, 60 fps: about 10 MB for 30 seconds with the sound.
    pub fn hd720(backend: Backend, vbr: bool) -> Self {
        Self {
            backend,
            max_height: 720,
            max_fps: 60,
            video_kbps: 2_500,
            peak_kbps: if vbr { 4_500 } else { 2_500 },
        }
    }
}

/// What the copy of a clip will be, known before it is made.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SharePlan {
    pub duration_ms: i64,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Bitrate of the sound track that is copied (0 if the clip has no sound).
    pub audio_kbps: u32,
    /// Expected size of the copy, from the average bitrates.
    pub estimated_bytes: u64,
}

/// Size of the copy: the same shape, at most `max_height` lines, even numbers (encoders need them).
pub fn scaled_size(width: u32, height: u32, max_height: u32) -> (u32, u32) {
    let even = |v: u64| (v.max(2) as u32) & !1;
    if height <= max_height || height == 0 {
        return (even(u64::from(width)), even(u64::from(height)));
    }
    let w = (u64::from(width) * u64::from(max_height) + u64::from(height) / 2) / u64::from(height);
    (even(w), even(u64::from(max_height)))
}

/// Bytes of a file with these bitrates (plus about 1% for the MP4 container).
pub fn estimate_bytes(duration_ms: i64, video_kbps: u32, audio_kbps: u32) -> u64 {
    let bits = duration_ms.max(0) as u64 * u64::from(video_kbps + audio_kbps); // kbit/s * ms = bit
    bits / 8 * 101 / 100
}

/// Look at a clip and tell what its copy will be.
pub fn plan(input: &Path, spec: &ShareSpec) -> Result<SharePlan> {
    let src = Input::open(input)?;
    let (vs, audio) = pick_streams(&src)?;
    // SAFETY: valid streams of an open input.
    unsafe {
        let par = (*vs).codecpar;
        let (width, height) = scaled_size(
            (*par).width.max(0) as u32,
            (*par).height.max(0) as u32,
            spec.max_height,
        );
        let fps = out_fps(vs, spec.max_fps);
        let audio_kbps = audio.map_or(0, |a| ((*(*a).codecpar).bit_rate.max(0) / 1000) as u32);
        let duration_ms = duration_ms(&src, vs);
        Ok(SharePlan {
            duration_ms,
            width,
            height,
            fps,
            audio_kbps,
            estimated_bytes: estimate_bytes(duration_ms, spec.video_kbps, audio_kbps),
        })
    }
}

/// Make the copy. `progress` gets values from 0 to 1. Setting `cancel` stops soon after (the
/// result is then an error, and `output` is left half-written for the caller to delete).
pub fn make_copy(
    input: &Path,
    output: &Path,
    spec: &ShareSpec,
    progress: &mut dyn FnMut(f32),
    cancel: &AtomicBool,
) -> Result<SharePlan> {
    let src = Input::open(input)?;
    let (vs, audio) = pick_streams(&src)?;
    let plan = plan(input, spec)?;
    let (w, h) = (plan.width, plan.height);
    let fps = plan.fps;

    // SAFETY: valid streams of an open input.
    let (vtb, vindex, zero_us) = unsafe {
        let start = (*vs).start_time;
        let zero = if start == ff::AV_NOPTS_VALUE {
            0
        } else {
            ff::av_rescale_q(start, (*vs).time_base, MICROS)
        };
        ((*vs).time_base, (*vs).index, zero)
    };
    let mut decoder = open_decoder(vs)?;

    let pool = FramePool::in_memory(w, h, 64)?;
    let mut encoder = VideoEncoder::new(
        &VideoEncoderSettings {
            codec: VideoCodec::H264,
            backend: spec.backend,
            fps,
            rate_control: if spec.peak_kbps > spec.video_kbps {
                RateControl::Vbr {
                    target_kbps: spec.video_kbps,
                    max_kbps: spec.peak_kbps,
                    min_kbps: None,
                }
            } else {
                RateControl::Cbr {
                    bitrate_kbps: spec.video_kbps,
                }
            },
            keyframe_interval_ms: 2_000,
            advanced: AdvancedVideo::default(),
        },
        &pool,
    )?;
    let video_params = encoder.stream_params()?;

    // Output: video from the encoder, sound copied.
    let out_c = c_path(output)?;
    let mut oc: *mut ff::AVFormatContext = ptr::null_mut();
    // SAFETY: out-pointer is a local; strings are valid.
    check("creating the copy", unsafe {
        ff::avformat_alloc_output_context2(&mut oc, ptr::null(), c"mp4".as_ptr(), out_c.as_ptr())
    })?;
    let out = OutputCtx(oc);
    // SAFETY: valid output context; parameters are valid.
    let (vout_tb, audio_map) = unsafe {
        let os = ff::avformat_new_stream(out.0, ptr::null());
        if os.is_null() {
            return Err(MediaError::Unsupported("could not add the video".into()));
        }
        check(
            "copying video parameters",
            ff::avcodec_parameters_copy((*os).codecpar, video_params.par),
        )?;
        (*os).time_base = video_params.time_base;
        (*os).avg_frame_rate = video_params.frame_rate;
        let audio_map = match audio {
            Some(a) => {
                let os = ff::avformat_new_stream(out.0, ptr::null());
                if os.is_null() {
                    return Err(MediaError::Unsupported("could not add the sound".into()));
                }
                check(
                    "copying sound parameters",
                    ff::avcodec_parameters_copy((*os).codecpar, (*a).codecpar),
                )?;
                (*(*os).codecpar).codec_tag = 0;
                (*os).time_base = (*a).time_base;
                Some(((*a).index, (*a).time_base))
            }
            None => None,
        };
        check(
            "creating the copy",
            ff::avio_open(&mut (*out.0).pb, out_c.as_ptr(), ff::AVIO_FLAG_WRITE),
        )?;
        let mut opts = Dict::new();
        opts.set("movflags", "+faststart")
            .map_err(MediaError::Unsupported)?;
        check(
            "writing the header of the copy",
            ff::avformat_write_header(out.0, &mut opts.0),
        )?;
        ((**(*out.0).streams).time_base, audio_map)
    };
    // SAFETY: the header was written, so the stream time bases are final.
    let aout_tb = audio_map.map(|_| unsafe { (**(*out.0).streams.add(1)).time_base });

    let mut video = VideoOut {
        encoder: &mut encoder,
        pool: &pool,
        sws: None,
        sws_input: (0, 0, -1, false),
        size: (w, h),
        fps,
        enc_tb: video_params.time_base,
        out_tb: vout_tb,
        out: out.0,
        next: 0,
        last: None,
        packets: Vec::new(),
    };
    let duration_us = (plan.duration_ms * 1000).max(1);
    let mut reported = -1.0f32;
    let pkt = Packet::new().ok_or_else(|| MediaError::Unsupported("out of memory".into()))?;
    let frame = Frame::new().ok_or_else(|| MediaError::Unsupported("out of memory".into()))?;

    let mut on_frame = |video: &mut VideoOut, f: *mut ff::AVFrame| -> Result<()> {
        // SAFETY: a decoded frame.
        let ts = unsafe { (*f).best_effort_timestamp };
        if ts == ff::AV_NOPTS_VALUE {
            return Ok(()); // cannot be placed in time
        }
        // SAFETY: arithmetic helper.
        let t_us = unsafe { ff::av_rescale_q(ts, vtb, MICROS) } - zero_us;
        video.push(f, t_us)?;
        let p = (t_us as f32 / duration_us as f32).clamp(0.0, 1.0);
        if p - reported >= 0.01 {
            reported = p;
            progress(p);
        }
        Ok(())
    };

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(MediaError::Unsupported("cancelled".into()));
        }
        // SAFETY: valid input context and packet.
        let r = unsafe { ff::av_read_frame(src.0, pkt.0) };
        if r == ff::AVERROR_EOF {
            break;
        }
        if r < 0 {
            // A damaged end: use what could be read, like the player does.
            crate::log::clear_first_error();
            break;
        }
        // SAFETY: the packet was just filled.
        let idx = unsafe { (*pkt.0).stream_index };
        if idx == vindex {
            // SAFETY: valid decoder and packet.
            let r = unsafe { ff::avcodec_send_packet(decoder.0, pkt.0) };
            // SAFETY: the decoder copied or referenced what it needs.
            unsafe { ff::av_packet_unref(pkt.0) };
            if r < 0 && r != ff::AVERROR(ff::EAGAIN) {
                crate::log::clear_first_error();
                continue; // one damaged packet: skip it, as players do
            }
            receive_frames(&mut decoder, &frame, &mut video, &mut on_frame)?;
        } else if let (Some((aindex, atb)), Some(otb)) = (audio_map, aout_tb)
            && idx == aindex
        {
            // SAFETY: the packet was just filled; output context is open.
            unsafe {
                let zero = ff::av_rescale_q(zero_us, MICROS, atb);
                let p = pkt.0;
                if (*p).pts == ff::AV_NOPTS_VALUE || (*p).pts < zero {
                    ff::av_packet_unref(p);
                    continue; // sound from before the first picture
                }
                (*p).pts -= zero;
                if (*p).dts != ff::AV_NOPTS_VALUE {
                    (*p).dts -= zero;
                }
                ff::av_packet_rescale_ts(p, atb, otb);
                (*p).stream_index = 1;
                (*p).pos = -1;
                check("writing the copy", ff::av_interleaved_write_frame(out.0, p))?;
            }
        } else {
            // SAFETY: we own the packet's data.
            unsafe { ff::av_packet_unref(pkt.0) };
        }
    }
    // Pictures still inside the decoder, then inside the encoder.
    // SAFETY: valid decoder; null flushes.
    unsafe { ff::avcodec_send_packet(decoder.0, ptr::null()) };
    receive_frames(&mut decoder, &frame, &mut video, &mut on_frame)?;
    video.finish()?;
    // SAFETY: the header was written.
    check("finishing the copy", unsafe { ff::av_write_trailer(out.0) })?;
    progress(1.0);
    Ok(plan)
}

/// The video and the first sound track.
fn pick_streams(src: &Input) -> Result<(*mut ff::AVStream, Option<*mut ff::AVStream>)> {
    let mut video = None;
    let mut audio = None;
    for &st in src.streams() {
        // SAFETY: valid stream of an open input.
        let kind = unsafe { (*(*st).codecpar).codec_type };
        match kind {
            ff::AVMediaType::AVMEDIA_TYPE_VIDEO if video.is_none() => video = Some(st),
            ff::AVMediaType::AVMEDIA_TYPE_AUDIO if audio.is_none() => audio = Some(st),
            _ => {}
        }
    }
    let video = video.ok_or_else(|| MediaError::Unsupported("the clip has no video".into()))?;
    Ok((video, audio))
}

/// Frames per second of the copy: the clip's own, at most `max`.
///
/// # Safety
/// `vs` must be a valid stream.
unsafe fn out_fps(vs: *mut ff::AVStream, max: u32) -> u32 {
    // SAFETY: per the contract.
    let rate = unsafe {
        let r = (*vs).avg_frame_rate;
        if r.num > 0 && r.den > 0 {
            r
        } else {
            (*vs).r_frame_rate
        }
    };
    if rate.num <= 0 || rate.den <= 0 {
        return max.max(1);
    }
    let fps = (f64::from(rate.num) / f64::from(rate.den)).round() as u32;
    fps.clamp(1, max.max(1))
}

fn duration_ms(src: &Input, vs: *mut ff::AVStream) -> i64 {
    // SAFETY: valid open input and stream.
    unsafe {
        let d = (*src.0).duration;
        if d > 0 && d != ff::AV_NOPTS_VALUE {
            return d / 1000;
        }
        if (*vs).duration > 0 {
            return ff::av_rescale_q((*vs).duration, (*vs).time_base, MICROS) / 1000;
        }
    }
    0
}

fn open_decoder(vs: *mut ff::AVStream) -> Result<CodecContext> {
    // SAFETY: valid stream; the context is ours.
    unsafe {
        let par = (*vs).codecpar;
        let dec = ff::avcodec_find_decoder((*par).codec_id);
        if dec.is_null() {
            return Err(MediaError::Unsupported(format!(
                "no decoder for {}",
                crate::ffi::cstr(ff::avcodec_get_name((*par).codec_id))
            )));
        }
        let ctx = CodecContext::new(dec)
            .ok_or_else(|| MediaError::Unsupported("out of memory".into()))?;
        check(
            "reading the video format",
            ff::avcodec_parameters_to_context(ctx.0, par),
        )?;
        (*ctx.0).pkt_timebase = (*vs).time_base;
        (*ctx.0).thread_count = 0; // as many as the processor has
        check(
            "opening the video decoder",
            ff::avcodec_open2(ctx.0, dec, ptr::null_mut()),
        )?;
        Ok(ctx)
    }
}

fn receive_frames(
    decoder: &mut CodecContext,
    frame: &Frame,
    video: &mut VideoOut,
    on_frame: &mut dyn FnMut(&mut VideoOut, *mut ff::AVFrame) -> Result<()>,
) -> Result<()> {
    loop {
        // SAFETY: valid decoder and frame.
        let r = unsafe { ff::avcodec_receive_frame(decoder.0, frame.0) };
        if r == ff::AVERROR(ff::EAGAIN) || r == ff::AVERROR_EOF {
            return Ok(());
        }
        if r < 0 {
            return Err(ff_err("decoding the clip", r));
        }
        let result = on_frame(video, frame.0);
        // SAFETY: we own the frame's references.
        unsafe { ff::av_frame_unref(frame.0) };
        result?;
    }
}

/// Scales decoded pictures, puts them on a fixed frame rate, encodes and writes them.
struct VideoOut<'a> {
    encoder: &'a mut VideoEncoder,
    pool: &'a FramePool,
    sws: Option<Sws>,
    /// Input of the scaler: width, height, pixel format, full range.
    sws_input: (i32, i32, i32, bool),
    size: (u32, u32),
    fps: u32,
    enc_tb: ff::AVRational,
    out_tb: ff::AVRational,
    out: *mut ff::AVFormatContext,
    /// Index of the next output frame.
    next: i64,
    /// The last picture, repeated where the clip has gaps.
    last: Option<HwFrame>,
    packets: Vec<crate::packet::EncodedPacket>,
}

impl VideoOut<'_> {
    fn push(&mut self, f: *mut ff::AVFrame, t_us: i64) -> Result<()> {
        let index = (t_us * i64::from(self.fps) + 500_000).div_euclid(1_000_000);
        if index < self.next && self.last.is_some() {
            return Ok(()); // more pictures than the copy's frame rate: leave this one out
        }
        let picture = self.scale(f)?;
        // Gaps (the game froze, or a variable frame rate): show the previous picture meanwhile.
        while self.next < index {
            let Some(again) = self.last.as_ref().and_then(HwFrame::new_ref) else {
                break;
            };
            self.encode(Some(again))?;
        }
        self.last = picture.new_ref();
        self.encode(Some(picture))
    }

    fn scale(&mut self, f: *mut ff::AVFrame) -> Result<HwFrame> {
        // SAFETY: a decoded frame.
        let (w, h, fmt, full) = unsafe {
            (
                (*f).width,
                (*f).height,
                (*f).format,
                (*f).color_range == ff::AVColorRange::AVCOL_RANGE_JPEG,
            )
        };
        if self.sws.is_none() || self.sws_input != (w, h, fmt, full) {
            // SAFETY: plain constructor; the format number comes from the decoder.
            let ctx = unsafe {
                ff::sws_getContext(
                    w,
                    h,
                    std::mem::transmute::<i32, ff::AVPixelFormat>(fmt),
                    self.size.0 as i32,
                    self.size.1 as i32,
                    ff::AVPixelFormat::AV_PIX_FMT_NV12,
                    ff::SwsFlags::SWS_LANCZOS as i32,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null(),
                )
            };
            if ctx.is_null() {
                return Err(MediaError::Unsupported(format!(
                    "cannot scale pictures of {w}x{h} (format {fmt})"
                )));
            }
            // SAFETY: valid scaler; the coefficient tables are static.
            unsafe {
                let bt709 = ff::sws_getCoefficients(ff::SWS_CS_ITU709);
                ff::sws_setColorspaceDetails(
                    ctx,
                    bt709,
                    i32::from(full),
                    bt709,
                    0,
                    0,
                    1 << 16,
                    1 << 16,
                );
            }
            self.sws = Some(Sws(ctx));
            self.sws_input = (w, h, fmt, full);
        }
        let out = self.pool.get()?;
        let (planes, strides) = out
            .memory_planes(self.size)
            .ok_or_else(|| MediaError::Unsupported("not a frame in memory".into()))?;
        let sws = self.sws.as_ref().map_or(ptr::null_mut(), |s| s.0);
        // SAFETY: valid scaler set up for this frame; the output planes are writable NV12 of the
        // output size.
        unsafe {
            let dst = [planes[0], planes[1], ptr::null_mut(), ptr::null_mut()];
            let dst_stride = [strides[0], strides[1], 0, 0];
            check(
                "scaling a picture",
                ff::sws_scale(
                    sws,
                    (*f).data.as_ptr() as *const *const u8,
                    (*f).linesize.as_ptr(),
                    0,
                    h,
                    dst.as_ptr(),
                    dst_stride.as_ptr(),
                ),
            )?;
        }
        Ok(out)
    }

    fn encode(&mut self, picture: Option<HwFrame>) -> Result<()> {
        let flush = picture.is_none();
        self.encoder
            .encode(picture, self.next, false, &mut self.packets)?;
        if !flush {
            self.next += 1;
        }
        for p in self.packets.drain(..) {
            // SAFETY: an encoded packet we own; the output context is open.
            unsafe {
                let pkt = p.0.0;
                ff::av_packet_rescale_ts(pkt, self.enc_tb, self.out_tb);
                (*pkt).stream_index = 0;
                check(
                    "writing the copy",
                    ff::av_interleaved_write_frame(self.out, pkt),
                )?;
            }
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<()> {
        self.last = None;
        self.encode(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_keep_their_shape_and_are_at_most_720_lines() {
        assert_eq!(scaled_size(1920, 1080, 720), (1280, 720));
        assert_eq!(scaled_size(2560, 1440, 720), (1280, 720));
        assert_eq!(scaled_size(3440, 1440, 720), (1720, 720));
        assert_eq!(scaled_size(1920, 1200, 720), (1152, 720));
        assert_eq!(scaled_size(1080, 1920, 720), (404, 720)); // upright phone video
        assert_eq!(scaled_size(1280, 720, 720), (1280, 720));
        assert_eq!(scaled_size(853, 479, 720), (852, 478)); // smaller: kept, made even
    }

    #[test]
    fn thirty_seconds_are_about_ten_megabytes() {
        let bytes = estimate_bytes(30_000, 2_500, 160);
        assert!((9_900_000..10_200_000).contains(&bytes), "{bytes}");
        assert_eq!(estimate_bytes(-5, 2_500, 160), 0);
    }
}
