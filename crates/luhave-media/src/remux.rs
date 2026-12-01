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

fn c_path(path: &Path) -> Result<CString> {
    path.to_str()
        .and_then(|s| CString::new(s).ok())
        .ok_or_else(|| MediaError::Unsupported(format!("unsupported path {}", path.display())))
}

/// An opened input file; closes itself.
struct Input(*mut ff::AVFormatContext);

impl Input {
    fn open(path: &Path) -> Result<Self> {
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

    fn streams(&self) -> &[*mut ff::AVStream] {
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

    let pkt = Packet::new().ok_or_else(|| MediaError::Unsupported("out of memory".into()))?;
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

struct OutputCtx(*mut ff::AVFormatContext);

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
