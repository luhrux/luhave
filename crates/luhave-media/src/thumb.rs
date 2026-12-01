//! Clip thumbnails: decode one video frame, scale it, encode it as JPEG with FFmpeg's own
//! MJPEG encoder (no extra image library).

use std::ffi::CString;
use std::path::Path;
use std::ptr;

use ffmpeg_sys_next as ff;

use crate::error::{MediaError, Result, check, ff_err};
use crate::ffi::{CodecContext, Frame, Packet};

struct Sws(*mut ff::SwsContext);

impl Drop for Sws {
    fn drop(&mut self) {
        // SAFETY: we own the scaler (null is fine).
        unsafe { ff::sws_freeContext(self.0) };
    }
}

struct Input(*mut ff::AVFormatContext);

impl Drop for Input {
    fn drop(&mut self) {
        // SAFETY: we own the context.
        unsafe { ff::avformat_close_input(&mut self.0) };
    }
}

/// Write a JPEG of the frame at about `at_secs` (clamped into the clip) to `output`,
/// `width` pixels wide (height keeps the aspect ratio, rounded to even).
pub fn thumbnail(input: &Path, output: &Path, at_secs: f64, width: u32) -> Result<()> {
    crate::log::install_log_bridge();
    let in_c = input
        .to_str()
        .and_then(|s| CString::new(s).ok())
        .ok_or_else(|| MediaError::Unsupported(format!("unsupported path {}", input.display())))?;
    let mut ic: *mut ff::AVFormatContext = ptr::null_mut();
    // SAFETY: out-pointer is a local; path is a valid C string.
    check("opening the clip", unsafe {
        ff::avformat_open_input(&mut ic, in_c.as_ptr(), ptr::null(), ptr::null_mut())
    })?;
    let input_ctx = Input(ic);
    // SAFETY: opened context.
    check("reading the clip", unsafe {
        ff::avformat_find_stream_info(ic, ptr::null_mut())
    })?;

    let mut dec: *const ff::AVCodec = ptr::null();
    // SAFETY: valid context; out-pointer is a local.
    let vi = unsafe {
        ff::av_find_best_stream(ic, ff::AVMediaType::AVMEDIA_TYPE_VIDEO, -1, -1, &mut dec, 0)
    };
    if vi < 0 || dec.is_null() {
        return Err(MediaError::Unsupported(
            "the clip has no decodable video".into(),
        ));
    }
    let dctx =
        CodecContext::new(dec).ok_or_else(|| MediaError::Unsupported("out of memory".into()))?;
    // SAFETY: valid stream index; fresh decoder context.
    unsafe {
        let st = *(*ic).streams.add(vi as usize);
        check(
            "preparing the decoder",
            ff::avcodec_parameters_to_context(dctx.0, (*st).codecpar),
        )?;
        check(
            "opening the decoder",
            ff::avcodec_open2(dctx.0, dec, ptr::null_mut()),
        )?;
        // Seek (to the keyframe before) the requested time, if the clip is long enough.
        let dur_us = (*ic).duration.max(0);
        let target_us = ((at_secs * 1e6) as i64).min(dur_us / 2).max(0);
        if target_us > 0 {
            let _ = ff::av_seek_frame(ic, -1, target_us, ff::AVSEEK_FLAG_BACKWARD);
        }
    }

    // Decode the first frame after the seek point.
    let frame = Frame::new().ok_or_else(|| MediaError::Unsupported("out of memory".into()))?;
    let pkt = Packet::new().ok_or_else(|| MediaError::Unsupported("out of memory".into()))?;
    let mut got = false;
    // SAFETY: valid contexts/packets/frames throughout.
    unsafe {
        'read: loop {
            let r = ff::av_read_frame(ic, pkt.0);
            let eof = r < 0;
            if !eof && (*pkt.0).stream_index != vi {
                ff::av_packet_unref(pkt.0);
                continue;
            }
            let sent = ff::avcodec_send_packet(dctx.0, if eof { ptr::null() } else { pkt.0 });
            if !eof {
                ff::av_packet_unref(pkt.0);
            }
            if sent < 0 && sent != ff::AVERROR(ff::EAGAIN) && !eof {
                return Err(ff_err("decoding the clip", sent));
            }
            loop {
                let r = ff::avcodec_receive_frame(dctx.0, frame.0);
                if r == 0 {
                    got = true;
                    break 'read;
                }
                if r == ff::AVERROR(ff::EAGAIN) {
                    break;
                }
                break 'read; // EOF or error
            }
            if eof {
                break;
            }
        }
    }
    if !got {
        return Err(MediaError::Unsupported("no frame could be decoded".into()));
    }
    drop(input_ctx);

    // Scale to JPEG-range YUV 4:2:0.
    // SAFETY: decoded frame is valid.
    let (sw, sh, sfmt) = unsafe { ((*frame.0).width, (*frame.0).height, (*frame.0).format) };
    let tw = (width.max(16) as i32) & !1;
    let th = (((i64::from(sh) * i64::from(tw)) / i64::from(sw.max(1))) as i32).max(2) & !1;
    // SAFETY: plain constructor; sfmt comes from the decoder.
    let sws = Sws(unsafe {
        ff::sws_getContext(
            sw,
            sh,
            std::mem::transmute::<i32, ff::AVPixelFormat>(sfmt),
            tw,
            th,
            ff::AVPixelFormat::AV_PIX_FMT_YUVJ420P,
            ff::SwsFlags::SWS_BILINEAR as i32,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    });
    if sws.0.is_null() {
        return Err(MediaError::Unsupported(
            "cannot scale this video format".into(),
        ));
    }
    let small = Frame::new().ok_or_else(|| MediaError::Unsupported("out of memory".into()))?;
    // SAFETY: allocate the destination and scale into it.
    unsafe {
        (*small.0).format = ff::AVPixelFormat::AV_PIX_FMT_YUVJ420P as i32;
        (*small.0).width = tw;
        (*small.0).height = th;
        check(
            "allocating the thumbnail",
            ff::av_frame_get_buffer(small.0, 0),
        )?;
        ff::sws_scale(
            sws.0,
            (*frame.0).data.as_ptr() as *const *const u8,
            (*frame.0).linesize.as_ptr(),
            0,
            sh,
            (*small.0).data.as_ptr(),
            (*small.0).linesize.as_ptr(),
        );
        (*small.0).pts = 0;
    }

    // Encode as JPEG.
    // SAFETY: static lookup.
    let jenc = unsafe { ff::avcodec_find_encoder(ff::AVCodecID::AV_CODEC_ID_MJPEG) };
    if jenc.is_null() {
        return Err(MediaError::Unsupported("JPEG encoder missing".into()));
    }
    let ectx =
        CodecContext::new(jenc).ok_or_else(|| MediaError::Unsupported("out of memory".into()))?;
    let out_pkt = Packet::new().ok_or_else(|| MediaError::Unsupported("out of memory".into()))?;
    // SAFETY: fresh encoder context; frame matches its configuration.
    let bytes = unsafe {
        (*ectx.0).width = tw;
        (*ectx.0).height = th;
        (*ectx.0).pix_fmt = ff::AVPixelFormat::AV_PIX_FMT_YUVJ420P;
        (*ectx.0).time_base = ff::AVRational { num: 1, den: 25 };
        (*ectx.0).flags |= ff::AV_CODEC_FLAG_QSCALE as i32;
        (*ectx.0).global_quality = 4 * ff::FF_QP2LAMBDA; // good quality, small file
        (*small.0).quality = (*ectx.0).global_quality;
        check(
            "opening the JPEG encoder",
            ff::avcodec_open2(ectx.0, jenc, ptr::null_mut()),
        )?;
        check(
            "encoding the thumbnail",
            ff::avcodec_send_frame(ectx.0, small.0),
        )?;
        check(
            "encoding the thumbnail",
            ff::avcodec_receive_packet(ectx.0, out_pkt.0),
        )?;
        std::slice::from_raw_parts((*out_pkt.0).data, (*out_pkt.0).size.max(0) as usize).to_vec()
    };
    if let Some(dir) = output.parent() {
        std::fs::create_dir_all(dir).map_err(|e| {
            MediaError::Unsupported(format!("cannot create {}: {e}", dir.display()))
        })?;
    }
    let tmp = output.with_extension("jpg.tmp");
    std::fs::write(&tmp, &bytes)
        .and_then(|()| std::fs::rename(&tmp, output))
        .map_err(|e| MediaError::Unsupported(format!("cannot write {}: {e}", output.display())))?;
    Ok(())
}
