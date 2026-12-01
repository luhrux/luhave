//! MP4 writer. Recordings are written as *fragmented* MP4 so that a crash or power loss
//! leaves a playable file up to the last fragment.

use std::ffi::CString;
use std::path::Path;
use std::ptr;

use ffmpeg_sys_next as ff;

use crate::error::{MediaError, Result, check};
use crate::ffi::Dict;
use crate::hw::{EncodedPacket, HwVideoEncoder};

pub struct Mp4Muxer {
    oc: *mut ff::AVFormatContext,
    stream_tb: ff::AVRational,
    enc_tb: ff::AVRational,
    finished: bool,
    packets: u64,
    bytes: u64,
}

// SAFETY: the format context is owned and used by one (muxer) thread at a time.
unsafe impl Send for Mp4Muxer {}

impl Mp4Muxer {
    /// Create `path` (fragmented MP4) with one video stream from `video`.
    pub fn create(path: &Path, video: &HwVideoEncoder) -> Result<Self> {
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
            stream_tb: ff::AVRational { num: 1, den: 1 },
            enc_tb: ff::AVRational { num: 1, den: 1 },
            finished: true, // nothing to finalise until the header is written
            packets: 0,
            bytes: 0,
        };
        // SAFETY: oc is valid; the encoder context is open.
        unsafe {
            let st = ff::avformat_new_stream(oc, ptr::null());
            if st.is_null() {
                return Err(MediaError::Unsupported(
                    "could not add the video stream".into(),
                ));
            }
            check(
                "copying encoder parameters",
                ff::avcodec_parameters_from_context((*st).codecpar, video.ctx.0),
            )?;
            (*st).time_base = (*video.ctx.0).time_base;
            (*st).avg_frame_rate = (*video.ctx.0).framerate;
            mux.enc_tb = (*video.ctx.0).time_base;
            check(
                "creating the output file",
                ff::avio_open(&mut (*oc).pb, path_c.as_ptr(), ff::AVIO_FLAG_WRITE),
            )?;
            let mut opts = Dict::new();
            opts.set("movflags", "frag_keyframe+empty_moov+default_base_moof")
                .map_err(MediaError::Unsupported)?;
            check(
                "writing the MP4 header",
                ff::avformat_write_header(oc, &mut opts.0),
            )?;
            mux.stream_tb = (*st).time_base; // may be changed by the muxer
        }
        mux.finished = false;
        Ok(mux)
    }

    pub fn write(&mut self, pkt: EncodedPacket) -> Result<()> {
        let p = pkt.0.0;
        // SAFETY: valid packet and context; the muxer takes over the packet's data reference.
        unsafe {
            ff::av_packet_rescale_ts(p, self.enc_tb, self.stream_tb);
            (*p).stream_index = 0;
            self.bytes += (*p).size.max(0) as u64;
            check(
                "writing video data",
                ff::av_interleaved_write_frame(self.oc, p),
            )?;
        }
        self.packets += 1;
        Ok(())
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
