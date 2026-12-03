//! Encoder capability probe.
//!
//! For each codec × backend pair this opens a real encoder session at 1080p60 and encodes
//! one frame. Every rate-control mode is then tested the same way, using the exact
//! parameters [`crate::encoders::rate_control_params`] produces for recording. An option the
//! encoder does not recognise counts as a failure; it is never silently ignored.

use std::ffi::{CStr, CString};
use std::os::raw::c_void;
use std::ptr;
use std::time::Instant;

use ffmpeg_sys_next as ff;
use luhave_settings::{EncoderChoice, VideoCodec};
use serde::Serialize;

use crate::encoders::{
    Backend, RcParams, ffmpeg_encoder_name, probe_rate_controls, rate_control_params,
};
use crate::ffi::{CodecContext, Dict, Frame, Packet, cstr, err_string};
use crate::{FfmpegInfo, ffmpeg_info};

const PROBE_W: i32 = 1920;
const PROBE_H: i32 = 1080;
const PROBE_FPS: i32 = 60;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ProbeStatus {
    /// Opened and encoded a frame successfully.
    Available,
    /// Compiled in, but opening/encoding failed on this machine.
    Unavailable { reason: String },
    /// No encoder for this pair exists in the bundled FFmpeg (or none can be bundled).
    NotCompiled { reason: String },
    /// Not tested on this platform; the reason says why.
    NotProbed { reason: String },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RcSupport {
    /// `cbr`, `vbr`, `cqp`, `cq`, `crf`.
    pub mode: &'static str,
    pub supported: bool,
    /// Why it is unsupported (encoder family limitation or FFmpeg's error).
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EncoderProbe {
    pub codec: VideoCodec,
    pub backend: Backend,
    pub ffmpeg_name: Option<String>,
    pub status: ProbeStatus,
    pub rate_controls: Vec<RcSupport>,
    /// Values offered by the encoder's own AVOptions.
    pub presets: Vec<String>,
    pub tunes: Vec<String>,
    pub profiles: Vec<String>,
    pub multipass: Vec<String>,
    pub levels: Vec<String>,
    /// Advanced on/off options this encoder family has.
    pub advanced: crate::setup::AdvancedSupport,
    /// Input pixel formats the encoder accepts.
    pub pixel_formats: Vec<String>,
    pub probe_ms: u64,
}

impl EncoderProbe {
    pub fn is_available(&self) -> bool {
        self.status == ProbeStatus::Available
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ProbeReport {
    pub ffmpeg_version: String,
    pub ffmpeg_license: String,
    pub encoders: Vec<EncoderProbe>,
    pub duration_ms: u64,
}

/// What an encoder choice resolves to for a codec.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Resolved {
    Ok {
        backend: Backend,
        ffmpeg_name: String,
        auto: bool,
    },
    /// The requested encoder cannot be used. Luhave does **not** fall back silently.
    Unavailable { reason: String },
}

impl ProbeReport {
    pub fn find(&self, codec: VideoCodec, backend: Backend) -> Option<&EncoderProbe> {
        self.encoders
            .iter()
            .find(|e| e.codec == codec && e.backend == backend)
    }

    /// Resolve a profile's encoder choice. `Auto` picks the first available backend in
    /// [`Backend::AUTO_ORDER`]; an explicit choice is used only if it is available.
    pub fn resolve(&self, codec: VideoCodec, choice: EncoderChoice) -> Resolved {
        let ok = |e: &EncoderProbe, auto: bool| Resolved::Ok {
            backend: e.backend,
            ffmpeg_name: e.ffmpeg_name.clone().unwrap_or_default(),
            auto,
        };
        match Backend::from_choice(choice) {
            None => Backend::AUTO_ORDER
                .iter()
                .filter_map(|b| self.find(codec, *b))
                .find(|e| e.is_available())
                .map(|e| ok(e, true))
                .unwrap_or_else(|| Resolved::Unavailable {
                    reason: format!(
                        "No working {} encoder was found on this system.",
                        codec_name(codec)
                    ),
                }),
            Some(b) => match self.find(codec, b) {
                Some(e) if e.is_available() => ok(e, false),
                Some(e) => Resolved::Unavailable {
                    reason: match &e.status {
                        ProbeStatus::Unavailable { reason }
                        | ProbeStatus::NotCompiled { reason }
                        | ProbeStatus::NotProbed { reason } => reason.clone(),
                        ProbeStatus::Available => String::new(),
                    },
                },
                None => Resolved::Unavailable {
                    reason: "Encoder was not probed".into(),
                },
            },
        }
    }
}

pub fn codec_name(c: VideoCodec) -> &'static str {
    match c {
        VideoCodec::H264 => "H.264",
        VideoCodec::Hevc => "HEVC",
        VideoCodec::Av1 => "AV1",
    }
}

/// Probe every codec × backend pair. Takes a few seconds; call from a background thread.
pub fn probe_all() -> ProbeReport {
    crate::log::install_log_bridge();
    let start = Instant::now();
    let FfmpegInfo {
        version, license, ..
    } = ffmpeg_info();
    let mut encoders = Vec::new();
    for codec in [VideoCodec::H264, VideoCodec::Hevc, VideoCodec::Av1] {
        for backend in Backend::AUTO_ORDER {
            encoders.push(probe_one(codec, backend));
        }
    }
    let report = ProbeReport {
        ffmpeg_version: version,
        ffmpeg_license: license,
        encoders,
        duration_ms: start.elapsed().as_millis() as u64,
    };
    for e in &report.encoders {
        tracing::info!(
            codec = ?e.codec, backend = ?e.backend, status = ?e.status,
            rc = ?e.rate_controls.iter().filter(|r| r.supported).map(|r| r.mode).collect::<Vec<_>>(),
            ms = e.probe_ms, "encoder probe"
        );
    }
    report
}

fn empty_probe(
    codec: VideoCodec,
    backend: Backend,
    name: Option<&str>,
    status: ProbeStatus,
) -> EncoderProbe {
    EncoderProbe {
        codec,
        backend,
        ffmpeg_name: name.map(str::to_owned),
        status,
        rate_controls: Vec::new(),
        presets: Vec::new(),
        tunes: Vec::new(),
        profiles: Vec::new(),
        multipass: Vec::new(),
        levels: Vec::new(),
        advanced: crate::setup::advanced_support(backend, codec),
        pixel_formats: Vec::new(),
        probe_ms: 0,
    }
}

pub fn probe_one(codec: VideoCodec, backend: Backend) -> EncoderProbe {
    let start = Instant::now();
    let name = match ffmpeg_encoder_name(codec, backend) {
        Ok(n) => n,
        Err(reason) => {
            return empty_probe(
                codec,
                backend,
                None,
                ProbeStatus::NotCompiled {
                    reason: reason.into(),
                },
            );
        }
    };
    if backend.is_hardware() && std::env::var_os(crate::NO_GPU_ENV).is_some() {
        return empty_probe(
            codec,
            backend,
            Some(name),
            ProbeStatus::Unavailable {
                reason: format!("{} is set", crate::NO_GPU_ENV),
            },
        );
    }
    if backend == Backend::Vaapi && cfg!(not(target_os = "linux")) {
        return empty_probe(
            codec,
            backend,
            Some(name),
            ProbeStatus::NotProbed {
                reason: "VA-API is only available on Linux.".into(),
            },
        );
    }
    let Ok(cname) = CString::new(name) else {
        return empty_probe(
            codec,
            backend,
            Some(name),
            ProbeStatus::NotCompiled {
                reason: "invalid name".into(),
            },
        );
    };
    // SAFETY: valid C string; returns a static codec or null.
    let enc = unsafe { ff::avcodec_find_encoder_by_name(cname.as_ptr()) };
    if enc.is_null() {
        return empty_probe(
            codec,
            backend,
            Some(name),
            ProbeStatus::NotCompiled {
                reason: format!("{name} is not included in the bundled FFmpeg build"),
            },
        );
    }

    let mut probe = empty_probe(codec, backend, Some(name), ProbeStatus::Available);
    // SAFETY: enc is a valid static codec.
    unsafe {
        probe.pixel_formats = pixel_formats(enc);
        probe.presets = option_constants(
            enc,
            if backend == Backend::Amf {
                "quality"
            } else {
                "preset"
            },
        );
        probe.tunes = option_constants(enc, "tune");
        probe.profiles = option_constants(enc, "profile");
        probe.multipass = option_constants(enc, "multipass");
        probe.levels = option_constants(enc, "level");
    }
    curate(&mut probe);
    let pix = if backend == Backend::Vaapi {
        Some(ff::AVPixelFormat::AV_PIX_FMT_VAAPI)
    } else {
        input_format(&probe.pixel_formats)
    };
    let Some(pix) = pix else {
        probe.status = ProbeStatus::NotProbed {
            reason: format!("{name} needs GPU input frames; tested together with capture"),
        };
        return probe;
    };

    // Test every rate-control mode with a real encode. Modes the encoder family does not
    // offer are rejected by the mapping without touching the hardware.
    let mut first_runtime_error: Option<String> = None;
    for rc in probe_rate_controls() {
        let result = match rate_control_params(backend, codec, &rc) {
            Ok(params) => test_encode(enc, pix, &params).inspect_err(|e| {
                first_runtime_error.get_or_insert_with(|| e.clone());
            }),
            Err(why) => Err(why),
        };
        probe.rate_controls.push(RcSupport {
            mode: rc.mode_name(),
            supported: result.is_ok(),
            reason: result.err(),
        });
        // A hardware encoder that fails on its first real attempt is almost always missing
        // hardware/driver; don't spend time retrying every mode.
        if backend.is_hardware()
            && first_runtime_error.is_some()
            && !probe.rate_controls.iter().any(|r| r.supported)
        {
            break;
        }
    }

    // Usable if at least one mode works.
    if !probe.rate_controls.iter().any(|r| r.supported) {
        let err =
            first_runtime_error.unwrap_or_else(|| "no rate-control mode could be used".into());
        let reason = if backend.is_hardware() {
            format!(
                "No compatible {} hardware or driver found ({err}).",
                backend.display_name()
            )
        } else {
            err
        };
        probe.status = ProbeStatus::Unavailable { reason };
        probe.rate_controls.clear();
    }
    probe.probe_ms = start.elapsed().as_millis() as u64;
    probe
}

/// Keep only the values that make sense for what Luhave records (8-bit 4:2:0), without
/// aliases. FFmpeg lists every constant it knows, whether or not it fits the input.
fn curate(p: &mut EncoderProbe) {
    // 10-bit, 4:2:2, 4:4:4 and multiview profiles describe other kinds of video.
    const OTHER_VIDEO: [&str; 6] = ["high10", "high422", "high444p", "main10", "rext", "mv"];
    p.profiles.retain(|x| !OTHER_VIDEO.contains(&x.as_str()));
    // "lossless" overrides the rate control (see `setup::advanced_options`).
    p.tunes.retain(|x| x != "lossless");
    if p.backend == Backend::Nvenc {
        // "slow", "medium", "fast" are old names for combinations of p1–p7 and multipass.
        p.presets.retain(|x| x.starts_with('p'));
    }
    // "4" next to "4.0"; "auto" is the same as not setting a level.
    let all = p.levels.clone();
    p.levels
        .retain(|x| x != "auto" && (x.contains('.') || !all.contains(&format!("{x}.0"))));
}

/// Choose a system-memory input format for probing (NV12 preferred).
fn input_format(names: &[String]) -> Option<ff::AVPixelFormat> {
    if names.iter().any(|n| n == "nv12") {
        Some(ff::AVPixelFormat::AV_PIX_FMT_NV12)
    } else if names.iter().any(|n| n == "yuv420p") {
        Some(ff::AVPixelFormat::AV_PIX_FMT_YUV420P)
    } else {
        None
    }
}

/// # Safety
/// `enc` must be a valid codec.
unsafe fn pixel_formats(enc: *const ff::AVCodec) -> Vec<String> {
    let mut out: *const c_void = ptr::null();
    let mut n: i32 = 0;
    // SAFETY: valid codec; out-pointers are valid.
    let r = unsafe {
        ff::avcodec_get_supported_config(
            ptr::null(),
            enc,
            ff::AVCodecConfig::AV_CODEC_CONFIG_PIX_FORMAT,
            0,
            &mut out,
            &mut n,
        )
    };
    if r < 0 || out.is_null() || n <= 0 {
        return Vec::new();
    }
    // SAFETY: FFmpeg returned an array of `n` AVPixelFormat values that lives as long as the codec.
    let fmts = unsafe { std::slice::from_raw_parts(out as *const ff::AVPixelFormat, n as usize) };
    // SAFETY: av_get_pix_fmt_name returns a static string or null.
    fmts.iter()
        .map(|f| unsafe { cstr(ff::av_get_pix_fmt_name(*f)) })
        .filter(|s| !s.is_empty())
        .collect()
}

/// Named constants of an encoder-private option (e.g. all values of `preset`).
///
/// # Safety
/// `enc` must be a valid codec.
unsafe fn option_constants(enc: *const ff::AVCodec, option: &str) -> Vec<String> {
    // SAFETY: valid codec.
    let class = unsafe { (*enc).priv_class };
    if class.is_null() {
        return Vec::new();
    }
    let Ok(name) = CString::new(option) else {
        return Vec::new();
    };
    // AV_OPT_SEARCH_FAKE_OBJ: "obj" is a pointer to an AVClass pointer.
    let fake: *const *const ff::AVClass = &class;
    let obj = fake as *mut c_void;
    // SAFETY: obj is a valid fake object for the duration of this function.
    let opt = unsafe {
        ff::av_opt_find(
            obj,
            name.as_ptr(),
            ptr::null(),
            0,
            ff::AV_OPT_SEARCH_FAKE_OBJ,
        )
    };
    // SAFETY: opt (if non-null) points to a static AVOption.
    if opt.is_null() || unsafe { (*opt).unit.is_null() } {
        return Vec::new();
    }
    // SAFETY: unit is a valid static C string.
    let unit = unsafe { CStr::from_ptr((*opt).unit) };
    let mut out = Vec::new();
    let mut prev: *const ff::AVOption = ptr::null();
    loop {
        // SAFETY: iterating the class's static option table.
        let o = unsafe { ff::av_opt_next(obj, prev) };
        if o.is_null() {
            break;
        }
        // SAFETY: o points to a static AVOption.
        unsafe {
            if (*o).type_ == ff::AVOptionType::AV_OPT_TYPE_CONST
                && !(*o).unit.is_null()
                && CStr::from_ptr((*o).unit) == unit
            {
                out.push(cstr((*o).name));
            }
        }
        prev = o;
    }
    out.dedup();
    out
}

/// Like [`test_encode_inner`], but enriches FFmpeg's (often generic) error code with the
/// first error FFmpeg logged on this thread, which usually names the real cause.
fn test_encode(
    enc: *const ff::AVCodec,
    pix: ff::AVPixelFormat,
    rc: &RcParams,
) -> Result<(), String> {
    crate::log::clear_first_error();
    let result = test_encode_inner(enc, pix, rc);
    let detail = crate::log::take_first_error();
    result.map_err(|e| match detail {
        Some(d) if !d.is_empty() && d != e => format!("{d}: {e}"),
        _ => e,
    })
}

/// Open the encoder with `rc`, encode one 1080p frame, flush, and require output.
fn test_encode_inner(
    enc: *const ff::AVCodec,
    pix: ff::AVPixelFormat,
    rc: &RcParams,
) -> Result<(), String> {
    let ctx = CodecContext::new(enc).ok_or("could not allocate encoder context")?;
    let c = ctx.0;
    // SAFETY: c is a freshly allocated, exclusively owned context.
    unsafe {
        (*c).width = PROBE_W;
        (*c).height = PROBE_H;
        (*c).time_base = ff::AVRational {
            num: 1,
            den: PROBE_FPS,
        };
        (*c).framerate = ff::AVRational {
            num: PROBE_FPS,
            den: 1,
        };
        (*c).pix_fmt = pix;
        (*c).gop_size = PROBE_FPS;
        (*c).max_b_frames = 0;
        (*c).bit_rate = rc.bit_rate;
        (*c).rc_max_rate = rc.max_rate;
        (*c).rc_buffer_size = rc.buffer_size;
        if let Some(q) = rc.global_quality {
            (*c).global_quality = q;
        }
        if rc.qscale_flag {
            (*c).flags |= ff::AV_CODEC_FLAG_QSCALE as i32;
        }
    }
    #[cfg(target_os = "linux")]
    let surfaces = if pix == ff::AVPixelFormat::AV_PIX_FMT_VAAPI {
        let s = crate::vaapi::Surfaces::new((PROBE_W as u32, PROBE_H as u32))
            .map_err(|e| e.to_string())?;
        // SAFETY: fresh context.
        unsafe { s.attach(c) };
        Some(s)
    } else {
        None
    };
    let mut opts = Dict::new();
    for (k, v) in &rc.options {
        opts.set(k, v)?;
    }
    // SAFETY: valid context/codec; opts is a valid (possibly null) dictionary pointer.
    let r = unsafe { ff::avcodec_open2(c, enc, &mut opts.0) };
    if r < 0 {
        return Err(err_string(r));
    }
    let leftover = opts.keys();
    if !leftover.is_empty() {
        return Err(format!(
            "encoder did not accept option(s): {}",
            leftover.join(", ")
        ));
    }

    let frame = Frame::new().ok_or("could not allocate frame")?;
    let f = frame.0;
    // SAFETY: f is a fresh frame; after av_frame_get_buffer the data planes are allocated
    // with the given linesizes for `height` rows (chroma planes: height/2 for 4:2:0).
    unsafe {
        // VA-API frames are copied from this one.
        (*f).format = if pix == ff::AVPixelFormat::AV_PIX_FMT_VAAPI {
            ff::AVPixelFormat::AV_PIX_FMT_NV12 as i32
        } else {
            pix as i32
        };
        (*f).width = PROBE_W;
        (*f).height = PROBE_H;
        let r = ff::av_frame_get_buffer(f, 0);
        if r < 0 {
            return Err(err_string(r));
        }
        ptr::write_bytes(
            (*f).data[0],
            16,
            (*f).linesize[0] as usize * PROBE_H as usize,
        );
        for plane in 1..3 {
            if !(*f).data[plane].is_null() {
                ptr::write_bytes(
                    (*f).data[plane],
                    128,
                    (*f).linesize[plane] as usize * (PROBE_H as usize / 2),
                );
            }
        }
        (*f).pts = 0;
    }

    #[cfg(target_os = "linux")]
    let frame = match &surfaces {
        // SAFETY: a filled NV12 frame.
        Some(s) => unsafe { s.upload(f) }.map_err(|e| e.to_string())?,
        None => frame,
    };
    let f = frame.0;

    let pkt = Packet::new().ok_or("could not allocate packet")?;
    // SAFETY: valid opened context, frame and packet.
    unsafe {
        let r = ff::avcodec_send_frame(c, f);
        if r < 0 {
            return Err(format!("encoding failed: {}", err_string(r)));
        }
        let r = ff::avcodec_send_frame(c, ptr::null());
        if r < 0 {
            return Err(format!("flush failed: {}", err_string(r)));
        }
        let mut packets = 0;
        loop {
            let r = ff::avcodec_receive_packet(c, pkt.0);
            if r == ff::AVERROR_EOF {
                break;
            }
            if r < 0 {
                return Err(format!("encoding failed: {}", err_string(r)));
            }
            packets += 1;
            ff::av_packet_unref(pkt.0);
        }
        if packets == 0 {
            return Err("encoder produced no output".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// There is none for Linux, which is explained like the missing codecs below.
    #[cfg(windows)]
    #[test]
    fn software_h264_always_works() {
        let p = probe_one(VideoCodec::H264, Backend::Software);
        assert_eq!(p.status, ProbeStatus::Available, "{p:?}");
        let cbr = p.rate_controls.iter().find(|r| r.mode == "cbr").unwrap();
        assert!(cbr.supported, "{cbr:?}");
        let vbr = p.rate_controls.iter().find(|r| r.mode == "vbr").unwrap();
        assert!(vbr.supported, "the default profiles need VBR: {vbr:?}");
        let cqp = p.rate_controls.iter().find(|r| r.mode == "cqp").unwrap();
        assert!(!cqp.supported && cqp.reason.is_some(), "{cqp:?}");
    }

    #[test]
    fn other_software_codecs_are_explained() {
        let h264 = cfg!(not(windows)).then_some(VideoCodec::H264);
        for codec in [VideoCodec::Hevc, VideoCodec::Av1].into_iter().chain(h264) {
            let p = probe_one(codec, Backend::Software);
            assert!(matches!(p.status, ProbeStatus::NotCompiled { .. }));
        }
    }

    #[test]
    fn full_probe_and_resolution() {
        let r = probe_all();
        assert_eq!(r.encoders.len(), 15);
        // Auto always resolves for H.264 on Windows (software fallback exists).
        #[cfg(windows)]
        assert!(matches!(
            r.resolve(VideoCodec::H264, EncoderChoice::Auto),
            Resolved::Ok { .. }
        ));
        // An explicit choice that is unavailable must not fall back.
        if let Some(e) = r.find(VideoCodec::H264, Backend::Amf)
            && !e.is_available()
        {
            assert!(matches!(
                r.resolve(VideoCodec::H264, EncoderChoice::Amf),
                Resolved::Unavailable { .. }
            ));
        }
        // Print the matrix for the test log (cargo test -- --nocapture).
        for e in &r.encoders {
            let modes: Vec<_> = e
                .rate_controls
                .iter()
                .filter(|m| m.supported)
                .map(|m| m.mode)
                .collect();
            println!(
                "{:?}/{:?}: {:?} modes={modes:?} presets={:?} ({} ms)",
                e.codec, e.backend, e.status, e.presets, e.probe_ms
            );
        }
    }

    /// Hardware-specific expectations for the development machine (RTX 3060). Opt-in:
    /// `LUHAVE_EXPECT_NVENC=1 cargo test`.
    #[test]
    fn nvenc_expectations_when_requested() {
        if std::env::var_os("LUHAVE_EXPECT_NVENC").is_none() {
            return;
        }
        for codec in [VideoCodec::H264, VideoCodec::Hevc] {
            let p = probe_one(codec, Backend::Nvenc);
            assert_eq!(p.status, ProbeStatus::Available, "{p:?}");
            for mode in ["cbr", "vbr", "cqp", "cq"] {
                let m = p.rate_controls.iter().find(|r| r.mode == mode).unwrap();
                assert!(m.supported, "{codec:?} {mode}: {m:?}");
            }
            assert_eq!(p.presets, ["p1", "p2", "p3", "p4", "p5", "p6", "p7"]);
            assert!(p.profiles.iter().any(|x| x == "main"), "{:?}", p.profiles);
            assert!(!p.profiles.iter().any(|x| x == "main10" || x == "high10"));
            assert!(p.levels.iter().any(|x| x == "4.0") && !p.levels.iter().any(|x| x == "4"));
        }
    }
}
