//! File inspection and stream-copy remuxing (no re-encoding, no quality loss).
//!
//! Used to repair recordings interrupted by a crash: the fragmented MP4 is copied packet
//! by packet into a clean MP4 with the index at the front (`faststart`). Reading stops at
//! the first truncated packet, so the damaged tail never reaches the output.

use std::ffi::CString;
use std::path::Path;
use std::ptr;

use ffmpeg_sys_next as ff;

use crate::error::{MediaError, Result, check};
use crate::ffi::{Dict, Packet, cstr};

pub(crate) fn c_path(path: &Path) -> Result<CString> {
    path.to_str()
        .and_then(|s| CString::new(s).ok())
        .ok_or_else(|| MediaError::Unsupported(format!("unsupported path {}", path.display())))
}

/// An opened input file; closes itself.
pub(crate) struct Input(pub(crate) *mut ff::AVFormatContext);

impl Input {
    pub(crate) fn open(path: &Path) -> Result<Self> {
        crate::log::install_log_bridge();
        let p = c_path(path)?;
        let mut ic: *mut ff::AVFormatContext = ptr::null_mut();
        // SAFETY: out-pointer is a local; path is a valid C string.
        check("opening the media file", unsafe {
            ff::avformat_open_input(&mut ic, p.as_ptr(), ptr::null(), ptr::null_mut())
        })?;
        let input = Self(ic);
        // SAFETY: ic was opened successfully.
        check("reading stream information", unsafe {
            ff::avformat_find_stream_info(input.0, ptr::null_mut())
        })?;
        Ok(input)
    }

    pub(crate) fn streams(&self) -> &[*mut ff::AVStream] {
        // SAFETY: nb_streams entries are valid for the lifetime of the context.
        unsafe {
            if (*self.0).streams.is_null() {
                &[]
            } else {
                std::slice::from_raw_parts((*self.0).streams, (*self.0).nb_streams as usize)
            }
        }
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        // SAFETY: we own the context; avformat_close_input nulls the pointer.
        unsafe { ff::avformat_close_input(&mut self.0) };
    }
}

/// Basic facts about a media file.
#[derive(Debug, Clone, PartialEq)]
pub struct FileInfo {
    pub duration_ms: i64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub video_codec: Option<String>,
    pub audio_tracks: u32,
}

/// Read duration, video size/rate/codec and the number of audio tracks.
pub fn inspect(path: &Path) -> Result<FileInfo> {
    let input = Input::open(path)?;
    let mut info = FileInfo {
        duration_ms: 0,
        width: None,
        height: None,
        fps: None,
        video_codec: None,
        audio_tracks: 0,
    };
    // SAFETY: valid open context.
    let container_us = unsafe { (*input.0).duration };
    if container_us > 0 && container_us != ff::AV_NOPTS_VALUE {
        info.duration_ms = container_us / 1000;
    }
    for &st in input.streams() {
        // SAFETY: valid stream with codec parameters.
        unsafe {
            let par = (*st).codecpar;
            match (*par).codec_type {
                ff::AVMediaType::AVMEDIA_TYPE_VIDEO if info.video_codec.is_none() => {
                    info.width = Some((*par).width.max(0) as u32);
                    info.height = Some((*par).height.max(0) as u32);
                    let r = (*st).avg_frame_rate;
                    if r.num > 0 && r.den > 0 {
                        info.fps = Some(f64::from(r.num) / f64::from(r.den));
                    }
                    info.video_codec = Some(cstr(ff::avcodec_get_name((*par).codec_id)));
                    if info.duration_ms == 0 && (*st).duration > 0 {
                        let tb = (*st).time_base;
                        info.duration_ms =
                            (*st).duration * 1000 * i64::from(tb.num) / i64::from(tb.den.max(1));
                    }
                }
                ff::AVMediaType::AVMEDIA_TYPE_AUDIO => info.audio_tracks += 1,
                _ => {}
            }
        }
    }
    Ok(info)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemuxStats {
    /// Packets copied to the output.
    pub packets: u64,
    /// True if reading stopped at damaged/truncated data before the normal end of file.
    pub truncated: bool,
}

/// Copy all audio/video streams of `input` into a new MP4 at `output` without re-encoding.
/// Stops at the first corrupt or unreadable packet (see module docs). `output` is
/// overwritten if it exists.
pub fn remux_to_mp4(input: &Path, output: &Path) -> Result<RemuxStats> {
    let src = Input::open(input)?;
    let (out, map, tbs) = open_copy_output(&src, output)?;
    let pkt = Packet::new().ok_or_else(|| MediaError::Unsupported("out of memory".into()))?;
    remux_packets(&src, &out, &map, &tbs, &pkt)
}

/// Stream index map and (input, output) time bases for a stream copy.
type CopyMap = (
    OutputCtx,
    Vec<Option<i32>>,
    Vec<(ff::AVRational, ff::AVRational)>,
);

/// Create a faststart MP4 at `output` with a copy of every audio/video stream of `src`.
fn open_copy_output(src: &Input, output: &Path) -> Result<CopyMap> {
    let out_c = c_path(output)?;
    let mut oc: *mut ff::AVFormatContext = ptr::null_mut();
    // SAFETY: out-pointer is a local; strings are valid.
    check("creating the repaired file", unsafe {
        ff::avformat_alloc_output_context2(&mut oc, ptr::null(), c"mp4".as_ptr(), out_c.as_ptr())
    })?;
    let out = OutputCtx(oc);

    // Map input stream index → output stream index (only audio/video are kept).
    let mut map: Vec<Option<i32>> = Vec::new();
    let mut tbs: Vec<(ff::AVRational, ff::AVRational)> = Vec::new();
    let mut next = 0;
    for &st in src.streams() {
        // SAFETY: valid input stream; output context is valid.
        unsafe {
            let par = (*st).codecpar;
            let keep = matches!(
                (*par).codec_type,
                ff::AVMediaType::AVMEDIA_TYPE_VIDEO | ff::AVMediaType::AVMEDIA_TYPE_AUDIO
            );
            if !keep {
                map.push(None);
                tbs.push(((*st).time_base, (*st).time_base));
                continue;
            }
            let os = ff::avformat_new_stream(out.0, ptr::null());
            if os.is_null() {
                return Err(MediaError::Unsupported(
                    "could not add a stream to the repaired file".into(),
                ));
            }
            check(
                "copying stream parameters",
                ff::avcodec_parameters_copy((*os).codecpar, par),
            )?;
            (*(*os).codecpar).codec_tag = 0;
            (*os).time_base = (*st).time_base;
            (*os).avg_frame_rate = (*st).avg_frame_rate;
            map.push(Some(next));
            tbs.push(((*st).time_base, ff::AVRational { num: 0, den: 0 }));
            next += 1;
        }
    }
    if next == 0 {
        return Err(MediaError::Unsupported(
            "the file contains no audio or video".into(),
        ));
    }
    // SAFETY: valid output context.
    unsafe {
        check(
            "creating the repaired file",
            ff::avio_open(&mut (*out.0).pb, out_c.as_ptr(), ff::AVIO_FLAG_WRITE),
        )?;
        let mut opts = Dict::new();
        opts.set("movflags", "+faststart")
            .map_err(MediaError::Unsupported)?;
        check(
            "writing the repaired file header",
            ff::avformat_write_header(out.0, &mut opts.0),
        )?;
        // Output time bases are final after the header.
        for (i, m) in map.iter().enumerate() {
            if let Some(o) = m {
                tbs[i].1 = (**(*out.0).streams.add(*o as usize)).time_base;
            }
        }
    }
    Ok((out, map, tbs))
}

/// Copy every packet (repair mode: stop at the first truncated/corrupt one) and finalise.
fn remux_packets(
    src: &Input,
    out: &OutputCtx,
    map: &[Option<i32>],
    tbs: &[(ff::AVRational, ff::AVRational)],
    pkt: &Packet,
) -> Result<RemuxStats> {
    let mut stats = RemuxStats {
        packets: 0,
        truncated: false,
    };
    loop {
        // SAFETY: valid input context and packet.
        let r = unsafe { ff::av_read_frame(src.0, pkt.0) };
        if r == ff::AVERROR_EOF {
            break;
        }
        if r < 0 {
            stats.truncated = true;
            crate::log::clear_first_error();
            break;
        }
        // SAFETY: packet was just filled by av_read_frame.
        unsafe {
            if (*pkt.0).flags & ff::AV_PKT_FLAG_CORRUPT != 0 {
                // Short read: the file ends inside this packet.
                stats.truncated = true;
                ff::av_packet_unref(pkt.0);
                break;
            }
            let idx = (*pkt.0).stream_index as usize;
            let Some(Some(o)) = map.get(idx) else {
                ff::av_packet_unref(pkt.0);
                continue;
            };
            let (itb, otb) = tbs[idx];
            ff::av_packet_rescale_ts(pkt.0, itb, otb);
            (*pkt.0).stream_index = *o;
            (*pkt.0).pos = -1;
            check(
                "writing the repaired file",
                ff::av_interleaved_write_frame(out.0, pkt.0),
            )?;
        }
        stats.packets += 1;
    }
    // SAFETY: header was written.
    unsafe {
        check("finalising the repaired file", ff::av_write_trailer(out.0))?;
    }
    Ok(stats)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrimStats {
    /// Where the copy actually starts in the source (µs): the keyframe at or before the
    /// requested start.
    pub start_us: i64,
    /// Length of the output (µs, video).
    pub duration_us: i64,
    pub packets: u64,
}

/// Copy `[start_us, end_us]` of `input` to a new faststart MP4 without re-encoding.
///
/// The copy starts at the video keyframe at or before `start_us` (so it is decodable and
/// lossless); audio before that keyframe is dropped. Timestamps start at zero.
pub fn trim_to_mp4(input: &Path, output: &Path, start_us: i64, end_us: i64) -> Result<TrimStats> {
    if end_us <= start_us {
        return Err(MediaError::Unsupported(
            "the end must be after the start".into(),
        ));
    }
    let src = Input::open(input)?;
    let mut dec: *const ff::AVCodec = ptr::null();
    // SAFETY: valid context.
    let vi = unsafe {
        ff::av_find_best_stream(
            src.0,
            ff::AVMediaType::AVMEDIA_TYPE_VIDEO,
            -1,
            -1,
            &mut dec,
            0,
        )
    };
    if vi < 0 {
        return Err(MediaError::Unsupported("the clip has no video".into()));
    }
    let (out, map, tbs) = open_copy_output(&src, output)?;
    // SAFETY: valid context; µs is AV_TIME_BASE when stream_index is -1.
    if start_us > 0 {
        check("seeking in the clip", unsafe {
            ff::av_seek_frame(src.0, -1, start_us, ff::AVSEEK_FLAG_BACKWARD)
        })?;
    }
    let micros = ff::AVRational {
        num: 1,
        den: 1_000_000,
    };
    let pkt = Packet::new().ok_or_else(|| MediaError::Unsupported("out of memory".into()))?;
    let mut base_us: Option<i64> = None;
    let mut last_video_us = 0i64;
    let mut packets = 0u64;
    let mut video_done = false;
    let mut newest_video_us = i64::MIN;
    loop {
        // SAFETY: valid input context and packet.
        let r = unsafe { ff::av_read_frame(src.0, pkt.0) };
        if r < 0 {
            break; // EOF (or damaged tail: copy what is readable)
        }
        // SAFETY: packet just filled; all stream indices come from the demuxer.
        unsafe {
            let idx = (*pkt.0).stream_index as usize;
            let is_video = idx as i32 == vi;
            let (itb, otb) = tbs[idx];
            let ts = if (*pkt.0).pts != ff::AV_NOPTS_VALUE {
                (*pkt.0).pts
            } else {
                (*pkt.0).dts
            };
            let ts_us = ff::av_rescale_q(ts, itb, micros);
            let keep = match (map.get(idx).copied().flatten(), base_us) {
                (None, _) => false,
                // Start at the first video keyframe after the seek.
                (Some(_), None) => {
                    if is_video && (*pkt.0).flags & ff::AV_PKT_FLAG_KEY != 0 {
                        base_us = Some(ts_us);
                        true
                    } else {
                        false
                    }
                }
                // Video is stored in decode order. With B-frames, a frame shown before the end
                // can depend on one shown after it, so copy until all frames up to the end are
                // complete: the first packet that starts a new reference past the end stops it.
                (Some(_), Some(b)) if is_video => {
                    video_done |= ts_us > newest_video_us && newest_video_us >= end_us;
                    !video_done && ts_us >= b
                }
                (Some(_), Some(b)) => ts_us >= b && ts_us <= end_us,
            };
            if is_video && keep {
                newest_video_us = newest_video_us.max(ts_us);
            }
            if keep && let (Some(o), Some(b)) = (map[idx], base_us) {
                let offset = ff::av_rescale_q(b, micros, itb);
                if (*pkt.0).pts != ff::AV_NOPTS_VALUE {
                    (*pkt.0).pts -= offset;
                }
                if (*pkt.0).dts != ff::AV_NOPTS_VALUE {
                    (*pkt.0).dts -= offset;
                }
                if is_video {
                    last_video_us =
                        last_video_us.max(ts_us + ff::av_rescale_q((*pkt.0).duration, itb, micros));
                }
                ff::av_packet_rescale_ts(pkt.0, itb, otb);
                (*pkt.0).stream_index = o;
                (*pkt.0).pos = -1;
                check(
                    "writing the trimmed clip",
                    ff::av_interleaved_write_frame(out.0, pkt.0),
                )?;
                packets += 1;
            } else {
                ff::av_packet_unref(pkt.0);
            }
            // Audio is interleaved slightly behind video; stop once both are past the end.
            if video_done && ts_us > end_us + 500_000 {
                break;
            }
        }
    }
    let Some(base) = base_us else {
        return Err(MediaError::Unsupported(
            "no keyframe found in the selected range".into(),
        ));
    };
    // SAFETY: header was written.
    unsafe { check("finalising the trimmed clip", ff::av_write_trailer(out.0))? };
    Ok(TrimStats {
        start_us: base,
        duration_us: (last_video_us - base).max(0),
        packets,
    })
}

pub(crate) struct OutputCtx(pub(crate) *mut ff::AVFormatContext);

impl Drop for OutputCtx {
    fn drop(&mut self) {
        // SAFETY: we own the context; close the file if it was opened.
        unsafe {
            if !(*self.0).pb.is_null() {
                ff::avio_closep(&mut (*self.0).pb);
            }
            ff::avformat_free_context(self.0);
        }
    }
}
