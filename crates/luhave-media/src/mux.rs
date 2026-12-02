//! MP4 writer for one video stream plus any number of audio streams.
//!
//! - [`MuxLayout::Fragmented`] for live recordings: a crash leaves a playable file up to the
//!   last fragment. A clean finish adds a normal index without rewriting the media data
//!   (FFmpeg's "hybrid" mode), because players must scan a purely fragmented file from start
//!   to end before opening it (measured: 20 s for a one-hour recording, 0.25 s with the index).
//! - [`MuxLayout::Faststart`] for files written in one go (saved replays): index at the
//!   front, so players start instantly.
//!
//! Timing: every packet comes with `origin_us`, the engine-clock time (µs) of timestamp 0
//! of its stream. The file starts at the first packet written (normally a video keyframe);
//! each stream gets a constant offset in its own time base, so timestamps stay exactly
//! monotonic. Packets that would start before the file start (e.g. audio captured slightly
//! before the first keyframe) are skipped.

use std::ffi::CString;
use std::path::Path;
use std::ptr;

use ffmpeg_sys_next as ff;

use crate::error::{MediaError, Result, check};
use crate::ffi::Dict;
use crate::packet::{EncodedPacket, StreamParams};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MuxLayout {
    Fragmented,
    Faststart,
}

struct OutStream {
    codec_tb: ff::AVRational,
    stream_tb: ff::AVRational,
    /// Offset (codec time base) added to timestamps; set from the file start.
    offset: Option<i64>,
}

pub struct Mp4Muxer {
    oc: *mut ff::AVFormatContext,
    streams: Vec<OutStream>,
    /// Engine-clock time (µs) of the file's time zero.
    start_us: Option<i64>,
    finished: bool,
    packets: u64,
    bytes: u64,
}

// SAFETY: the format context is owned and used by one thread at a time.
unsafe impl Send for Mp4Muxer {}

const MICROS: ff::AVRational = ff::AVRational {
    num: 1,
    den: 1_000_000,
};

impl Mp4Muxer {
    /// Create `path` with the given streams (stream index = position in `streams`).
    pub fn create(path: &Path, streams: &[&StreamParams], layout: MuxLayout) -> Result<Self> {
        if streams.is_empty() {
            return Err(MediaError::Unsupported("no streams to write".into()));
        }
        let path_c = path
            .to_str()
            .and_then(|s| CString::new(s).ok())
            .ok_or_else(|| {
                MediaError::Unsupported(format!("unsupported output path {}", path.display()))
            })?;
        let mut oc: *mut ff::AVFormatContext = ptr::null_mut();
        // SAFETY: out-pointer is a local; strings are valid C strings.
        check("creating the MP4 container", unsafe {
            ff::avformat_alloc_output_context2(
                &mut oc,
                ptr::null(),
                c"mp4".as_ptr(),
                path_c.as_ptr(),
            )
        })?;
        let mut mux = Self {
            oc,
            streams: Vec::new(),
            start_us: None,
            finished: true,
            packets: 0,
            bytes: 0,
        };
        // SAFETY: oc is valid; every StreamParams holds valid parameters.
        unsafe {
            for sp in streams {
                let st = ff::avformat_new_stream(oc, ptr::null());
                if st.is_null() {
                    return Err(MediaError::Unsupported("could not add a stream".into()));
                }
                check(
                    "copying stream parameters",
                    ff::avcodec_parameters_copy((*st).codecpar, sp.par),
                )?;
                (*st).time_base = sp.time_base;
                if !sp.is_audio() {
                    (*st).avg_frame_rate = sp.frame_rate;
                }
                mux.streams.push(OutStream {
                    codec_tb: sp.time_base,
                    stream_tb: sp.time_base,
                    offset: None,
                });
            }
            check(
                "creating the output file",
                ff::avio_open(&mut (*oc).pb, path_c.as_ptr(), ff::AVIO_FLAG_WRITE),
            )?;
            let mut opts = Dict::new();
            let flags = match layout {
                MuxLayout::Fragmented => {
                    "hybrid_fragmented+frag_keyframe+empty_moov+default_base_moof"
                }
                MuxLayout::Faststart => "+faststart",
            };
            opts.set("movflags", flags)
                .map_err(MediaError::Unsupported)?;
            check(
                "writing the MP4 header",
                ff::avformat_write_header(oc, &mut opts.0),
            )?;
            for (i, s) in mux.streams.iter_mut().enumerate() {
                s.stream_tb = (**(*oc).streams.add(i)).time_base; // may be changed by the muxer
            }
        }
        mux.finished = false;
        Ok(mux)
    }

    /// Engine-clock time (µs) at which the file starts, once the first packet was written.
    pub fn start_us(&self) -> Option<i64> {
        self.start_us
    }

    /// Write a packet of stream `stream` whose timestamp 0 is at engine time `origin_us`.
    /// Returns `false` if the packet was skipped because it lies before the file start.
    pub fn write(&mut self, stream: usize, pkt: &EncodedPacket, origin_us: i64) -> Result<bool> {
        let Some(s) = self.streams.get_mut(stream) else {
            return Err(MediaError::Unsupported(format!(
                "stream {stream} does not exist"
            )));
        };
        // SAFETY: pure arithmetic.
        let pts_us = origin_us + unsafe { ff::av_rescale_q(pkt.pts(), s.codec_tb, MICROS) };
        let start_us = *self.start_us.get_or_insert(pts_us);
        // SAFETY: pure arithmetic.
        let offset = *s.offset.get_or_insert_with(|| unsafe {
            ff::av_rescale_q(origin_us - start_us, MICROS, s.codec_tb)
        });
        let new_pts = pkt.pts() + offset;
        if new_pts < 0 {
            return Ok(false);
        }
        let own = pkt
            .new_ref()
            .ok_or_else(|| MediaError::Unsupported("out of memory".into()))?;
        let p = own.0.0;
        // SAFETY: `own` is our private reference; valid context.
        unsafe {
            (*p).pts = new_pts;
            if (*p).dts != ff::AV_NOPTS_VALUE {
                (*p).dts += offset;
            }
            ff::av_packet_rescale_ts(p, s.codec_tb, s.stream_tb);
            (*p).stream_index = stream as i32;
            (*p).pos = -1;
            self.bytes += (*p).size.max(0) as u64;
            check(
                "writing media data",
                ff::av_interleaved_write_frame(self.oc, p),
            )?;
        }
        self.packets += 1;
        Ok(true)
    }

    /// Write the trailer and close the file.
    pub fn finish(mut self) -> Result<MuxStats> {
        self.finish_inner()?;
        Ok(MuxStats {
            packets: self.packets,
            bytes: self.bytes,
        })
    }

    fn finish_inner(&mut self) -> Result<()> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        // SAFETY: header was written; pb is open.
        unsafe {
            let r = ff::av_write_trailer(self.oc);
            ff::avio_closep(&mut (*self.oc).pb);
            check("finalising the MP4 file", r)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MuxStats {
    pub packets: u64,
    pub bytes: u64,
}

impl Drop for Mp4Muxer {
    fn drop(&mut self) {
        if let Err(e) = self.finish_inner() {
            tracing::error!(error = %e, "could not finalise MP4 on drop");
        }
        // SAFETY: we own the context; pb is closed (or was never opened).
        unsafe {
            if !(*self.oc).pb.is_null() {
                ff::avio_closep(&mut (*self.oc).pb);
            }
            ff::avformat_free_context(self.oc);
        }
    }
}
