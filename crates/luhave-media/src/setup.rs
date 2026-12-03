//! Applying a profile's video settings to an encoder, and checking whether a profile works
//! on this computer.
//!
//! [`configure`] is the only place that writes a profile's video settings into an encoder.
//! Recording (`hw`) and [`check_settings`] both use it, so a profile that passes the check is
//! opened with the same parameters when recording.

use std::ffi::CString;
use std::ptr;
use std::time::{Duration, Instant};

use ffmpeg_sys_next as ff;
use luhave_settings::{AdvancedVideo, RateControl, VideoCodec};
use serde::Serialize;

use crate::encoders::{Backend, ffmpeg_encoder_name, rate_control_params};
use crate::error::{MediaError, Result, check};
use crate::ffi::{CodecContext, Dict, Frame, Packet};

/// Encoder configuration, taken from a recording profile.
#[derive(Debug, Clone)]
pub struct VideoEncoderSettings {
    pub codec: VideoCodec,
    pub backend: Backend,
    pub fps: u32,
    pub rate_control: RateControl,
    pub keyframe_interval_ms: u32,
    pub advanced: AdvancedVideo,
}

/// Translate the advanced options that were set into encoder options. `Err` explains an
/// option the encoder family does not have; nothing is dropped silently.
/// (`b_frames` is a context field, see [`configure`], except for AMF, which ignores that field.)
pub fn advanced_options(
    backend: Backend,
    codec: VideoCodec,
    a: &AdvancedVideo,
) -> std::result::Result<Vec<(&'static str, String)>, String> {
    let mut o: Vec<(&'static str, String)> = Vec::new();
    let no = |what: &str| Err(format!("{} does not offer {what}", backend.display_name()));
    let flag = |b: bool| if b { "1" } else { "0" }.to_string();

    if backend == Backend::Software {
        // Windows' encoder takes none of these through FFmpeg.
        for (what, set) in [
            ("presets", a.preset.is_some()),
            ("tunings", a.tune.is_some()),
            ("a choice of profile", a.profile.is_some()),
            ("multipass", a.multipass.is_some()),
            ("B-frames", a.b_frames.is_some_and(|b| b > 0)),
        ] {
            if set {
                return no(what);
            }
        }
    }
    if backend == Backend::Amf
        && let Some(b) = a.b_frames
    {
        match codec {
            VideoCodec::Hevc if b > 0 => return no("B-frames for HEVC"),
            VideoCodec::Hevc => {}
            _ if b > 3 => return no("more than 3 B-frames"),
            _ => o.push(("bf", b.to_string())),
        }
    }
    if let Some(v) = &a.preset {
        let key = if backend == Backend::Amf {
            "quality"
        } else {
            "preset"
        };
        o.push((key, v.clone()));
    }
    for (key, v) in [
        ("tune", &a.tune),
        ("profile", &a.profile),
        ("multipass", &a.multipass),
    ] {
        if let Some(v) = v {
            o.push((key, v.clone()));
        }
    }
    if a.tune.as_deref() == Some("lossless") {
        return Err(
            "The lossless tuning ignores the chosen bitrate or quality. Use a low CQP value instead."
                .into(),
        );
    }
    if let Some(v) = &a.level {
        match backend {
            Backend::Nvenc | Backend::Amf => o.push(("level", v.clone())),
            _ => return no("a codec level setting"),
        }
    }
    if let Some(n) = a.lookahead_frames {
        match (backend, codec) {
            (Backend::Nvenc, _) => o.push(("rc-lookahead", n.to_string())),
            (Backend::Amf, _) => {
                o.push(("preanalysis", flag(n > 0)));
                if n > 0 {
                    o.push(("pa_lookahead_buffer_depth", n.to_string()));
                }
            }
            (Backend::Qsv, VideoCodec::H264) => {
                o.push(("look_ahead", flag(n > 0)));
                o.push(("look_ahead_depth", n.to_string()));
            }
            (Backend::Qsv, _) => {
                // HEVC/AV1 lookahead needs the extended bitrate control.
                o.push(("extbrc", flag(n > 0)));
                o.push(("look_ahead_depth", n.to_string()));
            }
            _ => return no("lookahead"),
        }
    }
    if let Some(on) = a.spatial_aq {
        match (backend, codec) {
            (Backend::Nvenc, _) => o.push(("spatial-aq", flag(on))),
            (Backend::Amf, VideoCodec::Av1) => {
                o.push(("aq_mode", if on { "caq" } else { "none" }.into()));
            }
            (Backend::Amf, _) => o.push(("vbaq", flag(on))),
            _ => return no("spatial adaptive quantization"),
        }
    }
    if let Some(on) = a.temporal_aq {
        match (backend, codec) {
            (Backend::Nvenc, _) => o.push(("temporal-aq", flag(on))),
            _ => return no("temporal adaptive quantization"),
        }
    }
    if a.psy_tuning.is_some() {
        return no("psycho-visual tuning");
    }
    Ok(o)
}

/// Which advanced on/off options an encoder family has. (Presets, tunes, profiles, multipass
/// modes and levels are lists read from the encoder itself.)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct AdvancedSupport {
    pub lookahead: bool,
    pub spatial_aq: bool,
    pub temporal_aq: bool,
}

pub fn advanced_support(backend: Backend, codec: VideoCodec) -> AdvancedSupport {
    let ok = |a: AdvancedVideo| advanced_options(backend, codec, &a).is_ok();
    AdvancedSupport {
        lookahead: ok(AdvancedVideo {
            lookahead_frames: Some(8),
            ..Default::default()
        }),
        spatial_aq: ok(AdvancedVideo {
            spatial_aq: Some(true),
            ..Default::default()
        }),
        temporal_aq: ok(AdvancedVideo {
            temporal_aq: Some(true),
            ..Default::default()
        }),
    }
}

/// Write all video settings into a fresh encoder context and return the private options to
/// open it with. The caller sets the pixel format (and hardware frames).
///
/// # Safety
/// `c` must be a valid codec context that has not been opened.
pub(crate) unsafe fn configure(
    c: *mut ff::AVCodecContext,
    s: &VideoEncoderSettings,
    size: (u32, u32),
) -> Result<Dict> {
    let rc = rate_control_params(s.backend, s.codec, &s.rate_control)
        .map_err(MediaError::Unsupported)?;
    let advanced =
        advanced_options(s.backend, s.codec, &s.advanced).map_err(MediaError::Unsupported)?;
    let fps = s.fps.max(1) as i32;
    let gop = u64::from(s.fps.max(1)) * u64::from(s.keyframe_interval_ms) / 1000;
    // SAFETY: valid, unopened context per the contract.
    unsafe {
        (*c).width = size.0 as i32;
        (*c).height = size.1 as i32;
        (*c).time_base = ff::AVRational { num: 1, den: fps };
        (*c).framerate = ff::AVRational { num: fps, den: 1 };
        (*c).gop_size = gop.max(1) as i32;
        if let Some(b) = s.advanced.b_frames {
            (*c).max_b_frames = i32::from(b);
        }
        (*c).flags |= ff::AV_CODEC_FLAG_GLOBAL_HEADER as i32; // MP4 needs out-of-band headers
        (*c).colorspace = ff::AVColorSpace::AVCOL_SPC_BT709;
        (*c).color_primaries = ff::AVColorPrimaries::AVCOL_PRI_BT709;
        (*c).color_trc = ff::AVColorTransferCharacteristic::AVCOL_TRC_BT709;
        (*c).color_range = ff::AVColorRange::AVCOL_RANGE_MPEG;
        (*c).bit_rate = rc.bit_rate;
        (*c).rc_max_rate = rc.max_rate;
        (*c).rc_buffer_size = rc.buffer_size;
        if s.backend == Backend::Software {
            // Otherwise FFmpeg asks Windows' encoder for the Baseline profile.
            (*c).profile = ff::AV_PROFILE_H264_HIGH;
        }
        if let Some(q) = rc.global_quality {
            (*c).global_quality = q;
        }
        if rc.qscale_flag {
            (*c).flags |= ff::AV_CODEC_FLAG_QSCALE as i32;
        }
    }
    // Keyframes asked for (see `VideoEncoder::encode`) must be complete starting points.
    let always: &[(&'static str, String)] = match s.backend {
        Backend::Nvenc => &[
            ("forced-idr", "1".into()),
            ("delay", nvenc_delay(&s.advanced).to_string()),
        ],
        Backend::Amf => &[("forced_idr", "1".into())],
        _ => &[],
    };
    let mut opts = Dict::new();
    for (k, v) in rc.options.iter().chain(&advanced).chain(always) {
        opts.set(k, v).map_err(MediaError::Unsupported)?;
    }
    Ok(opts)
}

/// Pictures the encoder looks ahead with these settings.
pub fn lookahead_frames(backend: Backend, a: &AdvancedVideo) -> u32 {
    a.lookahead_frames.map_or_else(
        || match (backend, a.preset.as_deref()) {
            // What these presets use on their own (measured with driver and SDK of 2026).
            (Backend::Nvenc, Some("p6")) => 16,
            (Backend::Nvenc, Some("p7")) => 28,
            _ => 0,
        },
        u32::from,
    )
}

/// Pictures NVENC may hold back. By default FFmpeg uses all it has room for: the last half second
/// of a replay. Lookahead needs some; with fewer, FFmpeg switches it off. That is also the only
/// way to switch off the one of a preset.
fn nvenc_delay(a: &AdvancedVideo) -> u32 {
    match lookahead_frames(Backend::Nvenc, a) {
        0 => 4,
        // Presets use up to 3 B-frames.
        n => n + u32::from(a.b_frames.unwrap_or(3)) + 5,
    }
}

/// Open a configured context. Options the encoder does not know are an error.
///
/// # Safety
/// `c` must be a valid, unopened context created for `enc`.
pub(crate) unsafe fn open(
    c: *mut ff::AVCodecContext,
    enc: *const ff::AVCodec,
    name: &str,
    mut opts: Dict,
) -> Result<()> {
    crate::log::clear_first_error();
    // SAFETY: per the contract; opts is a valid dictionary.
    check("opening the video encoder", unsafe {
        ff::avcodec_open2(c, enc, &mut opts.0)
    })?;
    let leftover = opts.keys();
    if leftover.is_empty() {
        Ok(())
    } else {
        Err(MediaError::Unsupported(format!(
            "{name} did not accept: {}",
            leftover.join(", ")
        )))
    }
}

/// What an encoder reported after being opened with a profile's settings.
#[derive(Debug, Clone, Serialize)]
pub struct CheckedSettings {
    pub encoder: &'static str,
    /// Frames per second this encoder managed at this size with these settings. Includes
    /// uploading test frames from memory, which recording does not need. An otherwise busy
    /// GPU (a game, a running replay buffer) lowers it.
    pub speed_fps: u32,
    /// Warnings the encoder logged, e.g. about a value it adjusted.
    pub warnings: Vec<String>,
}

/// Frames to encode in a check: enough for a steady speed…
const CHECK_FRAMES: i64 = 120;
/// …but slow settings stop here once [`CHECK_TIME`] is over.
const CHECK_MIN_FRAMES: i64 = 20;
const CHECK_TIME: Duration = Duration::from_millis(1500);

/// Open a real encoder session with exactly these settings and encode test frames.
pub fn check_settings(s: &VideoEncoderSettings, size: (u32, u32)) -> Result<CheckedSettings> {
    crate::log::install_log_bridge();
    #[cfg(target_os = "linux")]
    if s.backend == Backend::Vaapi {
        // Its warnings are not about these settings.
        let _ = crate::vaapi::card();
    }
    crate::log::start_collecting_warnings();
    let result = test_encode(s, size, CHECK_TIME, |luma, _, n| luma.fill(16 + n as u8));
    let mut warnings = crate::log::take_warnings();
    if s.advanced.lookahead_frames == Some(0) {
        // Exactly what was asked for.
        warnings.retain(|w| !w.contains("Lookahead not enabled"));
    }
    match result {
        Ok(t) => Ok(CheckedSettings {
            encoder: t.encoder,
            speed_fps: (t.frames as f64 / t.secs).round() as u32,
            warnings,
        }),
        // For a value beyond the hardware's limits, NVENC's error is only "No capable devices
        // found"; the limit itself is in a warning logged before it.
        Err(e) if !warnings.is_empty() => {
            let limits = warnings.join("; ");
            Err(MediaError::Unsupported(
                if e.to_string().contains("No capable devices found") {
                    format!("This is more than the encoder supports: {limits}")
                } else {
                    format!("{limits}: {e}")
                },
            ))
        }
        Err(e) => Err(e),
    }
}

struct TestEncode {
    encoder: &'static str,
    frames: i64,
    /// Size of the encoded test; only the bitrate test needs it.
    #[cfg_attr(not(test), expect(dead_code))]
    bytes: u64,
    secs: f64,
}

/// Encode test pictures; `fill(luma, bytes_per_row, frame)` draws each one's brightness plane.
fn test_encode(
    s: &VideoEncoderSettings,
    size: (u32, u32),
    time_limit: Duration,
    fill: impl Fn(&mut [u8], usize, i64),
) -> Result<TestEncode> {
    let unsupported = |m: String| MediaError::Unsupported(m);
    let oom = || MediaError::Unsupported("out of memory".into());
    let name = ffmpeg_encoder_name(s.codec, s.backend).map_err(|e| unsupported(e.into()))?;
    let cname = CString::new(name).map_err(|_| unsupported("bad encoder name".into()))?;
    // SAFETY: valid C string; returns a static codec or null.
    let enc = unsafe { ff::avcodec_find_encoder_by_name(cname.as_ptr()) };
    if enc.is_null() {
        return Err(unsupported(format!("{name} is not in the bundled FFmpeg")));
    }
    let ctx = CodecContext::new(enc).ok_or_else(oom)?;
    let c = ctx.0;
    #[cfg(target_os = "linux")]
    let surfaces = (s.backend == Backend::Vaapi)
        .then(|| crate::vaapi::Surfaces::new(size))
        .transpose()?;
    // SAFETY: fresh context that we own.
    unsafe {
        let opts = configure(c, s, size)?;
        (*c).pix_fmt = ff::AVPixelFormat::AV_PIX_FMT_NV12;
        #[cfg(target_os = "linux")]
        if let Some(s) = &surfaces {
            s.attach(c);
        }
        open(c, enc, name, opts)?;
    }

    let pkt = Packet::new().ok_or_else(oom)?;
    let (w, h) = (size.0 as i32, size.1 as i32);
    let started = Instant::now();
    let (mut packets, mut frames, mut bytes) = (0i64, 0i64, 0u64);
    let mut flushed = false;
    while !flushed {
        let n = frames;
        flushed = n >= CHECK_FRAMES || (n >= CHECK_MIN_FRAMES && started.elapsed() >= time_limit);
        let frame = Frame::new().ok_or_else(oom)?;
        let f = frame.0;
        // SAFETY: NV12 planes hold linesize*height and linesize*height/2 bytes; the context,
        // frame and packet are valid and exclusively ours.
        unsafe {
            let input: *const ff::AVFrame = if !flushed {
                (*f).format = ff::AVPixelFormat::AV_PIX_FMT_NV12 as i32;
                (*f).width = w;
                (*f).height = h;
                check("allocating a test frame", ff::av_frame_get_buffer(f, 0))?;
                let rows = h as usize;
                let stride = (*f).linesize[0] as usize;
                // Initialised first: a slice must not cover uninitialised memory.
                ptr::write_bytes((*f).data[0], 16, stride * rows);
                let luma = std::slice::from_raw_parts_mut((*f).data[0], stride * rows);
                fill(luma, stride, n);
                ptr::write_bytes((*f).data[1], 128, (*f).linesize[1] as usize * (rows / 2));
                (*f).pts = n;
                frames += 1;
                f
            } else {
                ptr::null() // flush
            };
            #[cfg(target_os = "linux")]
            let uploaded = match &surfaces {
                Some(s) if !input.is_null() => Some(s.upload(input)?),
                _ => None,
            };
            #[cfg(target_os = "linux")]
            let input = uploaded.as_ref().map_or(input, |u| u.0 as *const _);
            loop {
                let sent = ff::avcodec_send_frame(c, input);
                let retry = sent == ff::AVERROR(ff::EAGAIN);
                if !retry {
                    check("encoding a test frame", sent)?;
                }
                loop {
                    let r = ff::avcodec_receive_packet(c, pkt.0);
                    if r == ff::AVERROR(ff::EAGAIN) || r == ff::AVERROR_EOF {
                        break;
                    }
                    check("encoding a test frame", r)?;
                    packets += 1;
                    bytes += (*pkt.0).size.max(0) as u64;
                    ff::av_packet_unref(pkt.0);
                }
                if !retry {
                    break;
                }
            }
        }
    }
    let secs = started.elapsed().as_secs_f64().max(1e-6);
    if packets != frames {
        return Err(unsupported(format!(
            "the encoder returned {packets} of {frames} test frames"
        )));
    }
    Ok(TestEncode {
        encoder: name,
        frames,
        bytes,
        secs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODECS: [VideoCodec; 3] = [VideoCodec::H264, VideoCodec::Hevc, VideoCodec::Av1];

    #[test]
    fn unset_options_add_nothing() {
        for b in Backend::AUTO_ORDER {
            assert_eq!(
                advanced_options(b, VideoCodec::H264, &AdvancedVideo::default()),
                Ok(vec![])
            );
        }
    }

    #[test]
    fn options_an_encoder_lacks_are_refused_by_name() {
        let a = AdvancedVideo {
            temporal_aq: Some(true),
            ..Default::default()
        };
        let e = advanced_options(Backend::Qsv, VideoCodec::H264, &a).unwrap_err();
        assert!(e.contains("Quick Sync"), "{e}");
        assert!(!advanced_support(Backend::Qsv, VideoCodec::H264).spatial_aq);
        assert!(advanced_support(Backend::Nvenc, VideoCodec::Hevc).temporal_aq);
    }

    /// Every option name we might send must exist in the bundled FFmpeg, including the AMD
    /// and Intel ones that cannot be opened on a machine without that hardware.
    #[test]
    fn option_names_exist_in_ffmpeg() {
        let own = if cfg!(windows) {
            Backend::Amf
        } else {
            Backend::Vaapi
        };
        for backend in [Backend::Nvenc, own, Backend::Qsv] {
            for codec in CODECS {
                let sup = advanced_support(backend, codec);
                let a = AdvancedVideo {
                    preset: (backend != Backend::Vaapi).then(|| "x".into()),
                    // FFmpeg's av1_nvenc has no profile option.
                    profile: ((backend, codec) != (Backend::Nvenc, VideoCodec::Av1))
                        .then(|| "x".into()),
                    level: matches!(backend, Backend::Nvenc | Backend::Amf).then(|| "x".into()),
                    lookahead_frames: sup.lookahead.then_some(8),
                    spatial_aq: sup.spatial_aq.then_some(true),
                    temporal_aq: sup.temporal_aq.then_some(true),
                    ..Default::default()
                };
                // Sent as an option only to AMF.
                let a = AdvancedVideo {
                    b_frames: ((backend, codec) != (Backend::Amf, VideoCodec::Hevc)).then_some(2),
                    ..a
                };
                let name = CString::new(ffmpeg_encoder_name(codec, backend).unwrap()).unwrap();
                for (key, _) in advanced_options(backend, codec, &a).unwrap() {
                    let k = CString::new(key).unwrap();
                    // SAFETY: static codec; its private class is searched as a fake object.
                    let found = unsafe {
                        let enc = ff::avcodec_find_encoder_by_name(name.as_ptr());
                        assert!(!enc.is_null());
                        let class = (*enc).priv_class;
                        let fake: *const *const ff::AVClass = &class;
                        !ff::av_opt_find(
                            fake as *mut _,
                            k.as_ptr(),
                            ptr::null(),
                            0,
                            ff::AV_OPT_SEARCH_FAKE_OBJ,
                        )
                        .is_null()
                    };
                    assert!(found, "{name:?} has no option {key}");
                }
            }
        }
    }

    /// Opt-in (needs a VA-API encoder): `LUHAVE_EXPECT_VAAPI=1 cargo test`, with HEVC `=hevc`. (In WSL,
    /// with LIBVA_DRIVER_NAME and GALLIUM_DRIVER=d3d12, HEVC hangs in the driver, also with ffmpeg.)
    #[cfg(target_os = "linux")]
    #[test]
    fn vaapi_encodes_with_the_usual_settings() {
        let Some(expect) = std::env::var_os("LUHAVE_EXPECT_VAAPI") else {
            return;
        };
        let hevc = (expect == "hevc").then_some(VideoCodec::Hevc);
        for codec in [VideoCodec::H264].into_iter().chain(hevc) {
            for rate_control in [
                nvenc(codec, AdvancedVideo::default()).rate_control,
                RateControl::Cbr {
                    bitrate_kbps: 12_000,
                },
                RateControl::Cqp { qp: 22 },
            ] {
                let s = VideoEncoderSettings {
                    backend: Backend::Vaapi,
                    rate_control,
                    ..nvenc(codec, AdvancedVideo::default())
                };
                let r = check_settings(&s, (1920, 1080));
                println!("{s:?}: {r:?}");
                assert!(r.is_ok_and(|r| r.warnings.is_empty()));
            }
        }
    }

    fn nvenc(codec: VideoCodec, advanced: AdvancedVideo) -> VideoEncoderSettings {
        VideoEncoderSettings {
            codec,
            backend: Backend::Nvenc,
            fps: 60,
            rate_control: RateControl::Vbr {
                target_kbps: 12_000,
                max_kbps: 18_000,
                min_kbps: None,
            },
            keyframe_interval_ms: 2000,
            advanced,
        }
    }

    /// The bitrate setting is what comes out, measured with pictures that need every bit.
    /// Opt-in (needs an NVIDIA GPU): `LUHAVE_EXPECT_NVENC=1 cargo test`.
    #[test]
    fn nvenc_bitrates_are_met() {
        if std::env::var_os("LUHAVE_EXPECT_NVENC").is_none() {
            return;
        }
        // Random brightness per 8x8 block, different in every frame. A higher contrast needs
        // more bits; too much for the target and even the worst quality exceeds it.
        let noise = |contrast: u32| {
            move |luma: &mut [u8], stride: usize, n: i64| {
                let mut row = vec![0u8; stride];
                for (y, line) in luma.chunks_exact_mut(stride).enumerate() {
                    if y % 8 == 0 {
                        let mut x = (n as u32 + 1).wrapping_mul(0x9E37_79B9) ^ (y as u32 + 1);
                        for block in row.chunks_mut(8) {
                            x ^= x << 13;
                            x ^= x >> 17;
                            x ^= x << 5;
                            block.fill(60 + (x % contrast) as u8);
                        }
                    }
                    line.copy_from_slice(&row);
                }
            }
        };
        let mbps = |codec, rate_control, contrast| {
            let mut s = nvenc(codec, AdvancedVideo::default());
            s.rate_control = rate_control;
            let t =
                test_encode(&s, (1920, 1080), Duration::from_secs(60), noise(contrast)).unwrap();
            t.bytes as f64 * 8.0 / (t.frames as f64 / 60.0) / 1e6
        };
        for codec in [VideoCodec::H264, VideoCodec::Hevc] {
            for (target, contrast) in [(25u32, 48), (50, 120), (80, 160)] {
                let cbr = mbps(
                    codec,
                    RateControl::Cbr {
                        bitrate_kbps: target * 1000,
                    },
                    contrast,
                );
                let vbr = mbps(
                    codec,
                    RateControl::Vbr {
                        target_kbps: target * 1000,
                        max_kbps: target * 1500,
                        min_kbps: None,
                    },
                    contrast,
                );
                println!("{codec:?} target {target}: CBR {cbr:.1} VBR {vbr:.1} Mbps");
                let t = f64::from(target);
                // The one-second rate buffer allows some overshoot in a clip this short.
                // Encoders stop spending once the picture is nearly perfect, so only the lowest
                // target is certain to be used up.
                let used = |x: f64| x > t * 0.8 || target > 25;
                assert!(used(cbr) && cbr < t * 1.2, "{codec:?} CBR {target}: {cbr}");
                assert!(used(vbr) && vbr < t * 1.5, "{codec:?} VBR {target}: {vbr}");
            }
            let cq = |max_kbps| {
                mbps(
                    codec,
                    RateControl::Cq {
                        quality: 10,
                        max_kbps,
                    },
                    120,
                )
            };
            let (free, capped) = (cq(None), cq(Some(30_000)));
            println!("{codec:?} CQ 10: {free:.1}, capped at 30: {capped:.1} Mbps");
            // The cap works, and no cap is not limited by the encoder either.
            assert!(free > capped * 1.1 && capped < 34.0);
        }
    }

    /// Opt-in (needs an NVIDIA GPU): `LUHAVE_EXPECT_NVENC=1 cargo test`.
    #[test]
    fn nvenc_accepts_every_offered_option() {
        if std::env::var_os("LUHAVE_EXPECT_NVENC").is_none() {
            return;
        }
        type Set = fn(&mut AdvancedVideo);
        let cases: [(&str, Set); 12] = [
            ("preset", |a| a.preset = Some("p7".into())),
            ("tune", |a| a.tune = Some("hq".into())),
            ("multipass", |a| a.multipass = Some("fullres".into())),
            ("profile", |a| a.profile = Some("main".into())),
            ("level", |a| a.level = Some("5.1".into())),
            ("bf0", |a| a.b_frames = Some(0)),
            ("bf2", |a| a.b_frames = Some(2)),
            ("lookahead off", |a| a.lookahead_frames = Some(0)),
            ("lookahead", |a| a.lookahead_frames = Some(20)),
            ("lookahead max", |a| a.lookahead_frames = Some(32)),
            ("spatial aq", |a| a.spatial_aq = Some(true)),
            ("temporal aq", |a| a.temporal_aq = Some(true)),
        ];
        for codec in [VideoCodec::H264, VideoCodec::Hevc] {
            for (what, set) in cases {
                let mut a = AdvancedVideo::default();
                set(&mut a);
                let r = check_settings(&nvenc(codec, a), (1920, 1080));
                println!("{codec:?} {what}: {r:?}");
                let r = r.unwrap_or_else(|e| panic!("{codec:?} {what}: {e}"));
                assert!(r.warnings.is_empty(), "{codec:?} {what}: {:?}", r.warnings);
            }
        }
        // Lookahead stays on in every combination, although few pictures are held back.
        for codec in [VideoCodec::H264, VideoCodec::Hevc] {
            for preset in ["p4", "p5", "p6", "p7"] {
                for lookahead_frames in [None, Some(0), Some(1), Some(32)] {
                    for b_frames in [None, Some(0), Some(4)] {
                        let a = AdvancedVideo {
                            preset: Some(preset.into()),
                            lookahead_frames,
                            b_frames,
                            ..Default::default()
                        };
                        let r = check_settings(&nvenc(codec, a.clone()), (640, 360));
                        let r = r.unwrap_or_else(|e| panic!("{codec:?} {a:?}: {e}"));
                        assert!(r.warnings.is_empty(), "{codec:?} {a:?}: {:?}", r.warnings);
                    }
                }
            }
        }
        // Impossible values fail with a reason instead of being adjusted.
        for a in [
            AdvancedVideo {
                tune: Some("lossless".into()),
                ..Default::default()
            },
            AdvancedVideo {
                level: Some("1.0".into()),
                ..Default::default()
            },
            AdvancedVideo {
                preset: Some("nonsense".into()),
                ..Default::default()
            },
            AdvancedVideo {
                b_frames: Some(16),
                ..Default::default()
            },
        ] {
            let r = check_settings(&nvenc(VideoCodec::H264, a.clone()), (1920, 1080));
            println!("{a:?}: {r:?}");
            assert!(r.is_err(), "{a:?} was accepted");
        }
        let too_big = check_settings(
            &nvenc(VideoCodec::H264, AdvancedVideo::default()),
            (7680, 4320),
        );
        println!("8K H.264: {too_big:?}");
        assert!(too_big.is_err());
    }
}
