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
                // delay_moov: the header is written together with the first fragment, because only
                // then are the start times of all streams known. Without it, streams that start
                // at different times (always so with B-frames) are moved to the same start.
                MuxLayout::Fragmented => {
                    "hybrid_fragmented+frag_keyframe+delay_moov+default_base_moof"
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
    pub fn write(
        &mut self,
        stream: usize,
        pkt: &EncodedPacket,
        origin_us: i64,
        cut: i64,
    ) -> Result<bool> {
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
        // `cut` is time left out before this packet.
        let offset = offset - cut;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffi::Packet;

    fn params(video: bool) -> StreamParams {
        // SAFETY: fresh parameters filled in here; extradata is an av_malloc'd buffer.
        unsafe {
            let par = ff::avcodec_parameters_alloc();
            let tb = if video {
                (*par).codec_type = ff::AVMediaType::AVMEDIA_TYPE_VIDEO;
                (*par).codec_id = ff::AVCodecID::AV_CODEC_ID_MPEG4;
                (*par).width = 64;
                (*par).height = 64;
                60
            } else {
                (*par).codec_type = ff::AVMediaType::AVMEDIA_TYPE_AUDIO;
                (*par).codec_id = ff::AVCodecID::AV_CODEC_ID_AAC;
                (*par).sample_rate = 48_000;
                (*par).frame_size = 1024;
                ff::av_channel_layout_default(&mut (*par).ch_layout, 2);
                (*par).extradata = ff::av_mallocz(66) as *mut u8;
                (*par).extradata_size = 2;
                ptr::copy_nonoverlapping([0x11u8, 0x90].as_ptr(), (*par).extradata, 2);
                48_000
            };
            StreamParams {
                par,
                time_base: ff::AVRational { num: 1, den: tb },
                frame_rate: ff::AVRational { num: tb, den: 1 },
            }
        }
    }

    /// Large enough that the write buffer (32 KB) does not hide what is on the disk.
    const SIZE: i32 = 4096;

    fn packet(pts: i64, dts: i64, duration: i64, key: bool) -> EncodedPacket {
        let p = Packet::new().unwrap();
        // SAFETY: fresh packet with room for SIZE bytes.
        unsafe {
            assert_eq!(ff::av_new_packet(p.0, SIZE), 0);
            ptr::write_bytes((*p.0).data, 0, SIZE as usize);
            (*p.0).pts = pts;
            (*p.0).dts = dts;
            (*p.0).duration = duration;
            (*p.0).flags = if key { ff::AV_PKT_FLAG_KEY } else { 0 };
        }
        EncodedPacket(p)
    }

    /// First and last display time (s) of a stream, as a player sees them.
    fn times(path: &Path, stream: &str) -> (f64, f64) {
        let exe = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../third_party/ffmpeg/sdk/bin/ffprobe")
            .with_extension(std::env::consts::EXE_EXTENSION);
        let out = std::process::Command::new(exe)
            .args(["-v", "error", "-select_streams", stream])
            .args(["-show_entries", "packet=pts_time", "-of", "csv=p=0"])
            .arg(path)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| l.trim().trim_end_matches(',').parse::<f64>().ok())
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), t| {
                (lo.min(t), hi.max(t))
            })
    }

    /// Sound keeps its place relative to the picture, also when the decode times run ahead
    /// of the display times (B-frames) and when the sound starts a little later.
    #[test]
    fn sound_keeps_its_place() {
        let dir = tempfile::tempdir().unwrap();
        for layout in [MuxLayout::Fragmented, MuxLayout::Faststart] {
            for delay in [0i64, 2, 4] {
                let path = dir.path().join(format!("{layout:?}-{delay}.mp4"));
                let (v, a) = (params(true), params(false));
                let mut mux = Mp4Muxer::create(&path, &[&v, &a], layout).unwrap();
                // Audio time 0 is 15 ms after video time 0; both run for 3 s.
                let (video_origin, audio_origin) = (1_000_000, 1_015_000);
                let mut audio = 0;
                for n in 0..180 {
                    mux.write(0, &packet(n, n - delay, 1, n % 60 == 0), video_origin, 0)
                        .unwrap();
                    while audio * 1024 * 60 < n * 48_000 {
                        mux.write(
                            1,
                            &packet(audio * 1024, audio * 1024, 1024, true),
                            audio_origin,
                            0,
                        )
                        .unwrap();
                        audio += 1;
                    }
                }
                if layout == MuxLayout::Fragmented {
                    // What a crash would leave behind: the finished fragments, sound in place.
                    let cut = dir.path().join("cut.mp4");
                    std::fs::copy(&path, &cut).unwrap();
                    let (v, a) = (times(&cut, "v"), times(&cut, "a"));
                    assert!(v.1 > 1.9, "delay {delay}: only {} s survive", v.1);
                    assert!(
                        (a.0 - v.0 - 0.015).abs() < 0.002,
                        "delay {delay}: {v:?} {a:?}"
                    );
                }
                mux.finish().unwrap();
                let (tv, ta) = (times(&path, "v").0, times(&path, "a").0);
                assert!(
                    (ta - tv - 0.015).abs() < 0.002,
                    "{layout:?}, delay {delay}: video {tv}, sound {ta}"
                );
                assert!(tv < 0.002, "{layout:?}, delay {delay}: starts at {tv}");
            }
        }
    }
}
