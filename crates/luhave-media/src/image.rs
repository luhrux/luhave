//! Still images (screenshots, thumbnails) with FFmpeg's own PNG and JPEG encoders.

use std::path::Path;
use std::ptr;

use ffmpeg_sys_next as ff;

use crate::error::{MediaError, Result, check};
use crate::ffi::{CodecContext, Frame, Packet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    /// Quality 1 (smallest) to 100 (best).
    Jpeg {
        quality: u8,
    },
}

pub(crate) struct Sws(pub *mut ff::SwsContext);

impl Drop for Sws {
    fn drop(&mut self) {
        // SAFETY: we own the scaler (null is fine).
        unsafe { ff::sws_freeContext(self.0) };
    }
}

/// Save tightly packed BGRX pixels (4 bytes each) as an image file.
pub fn save_image(
    bgrx: &[u8],
    width: u32,
    height: u32,
    format: ImageFormat,
    output: &Path,
) -> Result<()> {
    crate::log::install_log_bridge();
    let invalid = || MediaError::Unsupported("invalid image size".into());
    let (w, h) = match (i32::try_from(width), i32::try_from(height)) {
        (Ok(w @ 1..=32_768), Ok(h @ 1..=32_768)) => (w, h),
        _ => return Err(invalid()),
    };
    if bgrx.len() != width as usize * height as usize * 4 {
        return Err(invalid());
    }
    let (codec, pix_fmt, qscale) = match format {
        ImageFormat::Png => (
            ff::AVCodecID::AV_CODEC_ID_PNG,
            ff::AVPixelFormat::AV_PIX_FMT_RGB24,
            None,
        ),
        // Full color resolution keeps small text sharp.
        ImageFormat::Jpeg { quality } => (
            ff::AVCodecID::AV_CODEC_ID_MJPEG,
            ff::AVPixelFormat::AV_PIX_FMT_YUVJ444P,
            Some(jpeg_qscale(quality)),
        ),
    };
    // SAFETY: plain constructor.
    let sws = Sws(unsafe {
        ff::sws_getContext(
            w,
            h,
            ff::AVPixelFormat::AV_PIX_FMT_BGR0,
            w,
            h,
            pix_fmt,
            ff::SwsFlags::SWS_BILINEAR as i32 | ff::SwsFlags::SWS_ACCURATE_RND as i32,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    });
    if sws.0.is_null() {
        return Err(MediaError::Unsupported("cannot convert the image".into()));
    }
    let frame = Frame::new().ok_or_else(|| MediaError::Unsupported("out of memory".into()))?;
    let src = [bgrx.as_ptr(), ptr::null(), ptr::null(), ptr::null()];
    let src_stride = [w * 4, 0, 0, 0];
    // SAFETY: the source length was checked above; the destination is allocated here with the
    // size and format the scaler was created for.
    unsafe {
        (*frame.0).format = pix_fmt as i32;
        (*frame.0).width = w;
        (*frame.0).height = h;
        check("allocating the image", ff::av_frame_get_buffer(frame.0, 0))?;
        ff::sws_scale(
            sws.0,
            src.as_ptr(),
            src_stride.as_ptr(),
            0,
            h,
            (*frame.0).data.as_ptr(),
            (*frame.0).linesize.as_ptr(),
        );
        (*frame.0).pts = 0;
    }
    write_file(&encode_still(codec, &frame, qscale)?, output)
}

/// FFmpeg's JPEG scale runs from 1 (best) to 31 (worst).
fn jpeg_qscale(quality: u8) -> i32 {
    31 - (i32::from(quality.clamp(1, 100)) - 1) * 30 / 99
}

/// Encode one frame as a complete image file.
pub(crate) fn encode_still(
    codec: ff::AVCodecID,
    frame: &Frame,
    qscale: Option<i32>,
) -> Result<Vec<u8>> {
    // SAFETY: static lookup.
    let enc = unsafe { ff::avcodec_find_encoder(codec) };
    if enc.is_null() {
        return Err(MediaError::Unsupported("image encoder missing".into()));
    }
    let oom = || MediaError::Unsupported("out of memory".into());
    let ctx = CodecContext::new(enc).ok_or_else(oom)?;
    let pkt = Packet::new().ok_or_else(oom)?;
    // SAFETY: fresh encoder context, configured from the (valid) frame it then encodes; the
    // packet owns `size` bytes at `data` once the encoder returned it.
    unsafe {
        (*ctx.0).width = (*frame.0).width;
        (*ctx.0).height = (*frame.0).height;
        (*ctx.0).pix_fmt = std::mem::transmute::<i32, ff::AVPixelFormat>((*frame.0).format);
        (*ctx.0).time_base = ff::AVRational { num: 1, den: 25 };
        if let Some(q) = qscale {
            (*ctx.0).flags |= ff::AV_CODEC_FLAG_QSCALE as i32;
            (*ctx.0).qmin = (*ctx.0).qmin.min(q);
            (*ctx.0).global_quality = q * ff::FF_QP2LAMBDA;
            (*frame.0).quality = (*ctx.0).global_quality;
        }
        check(
            "opening the image encoder",
            ff::avcodec_open2(ctx.0, enc, ptr::null_mut()),
        )?;
        check("encoding the image", ff::avcodec_send_frame(ctx.0, frame.0))?;
        // Flush: an encoder may wait for more frames otherwise.
        check(
            "encoding the image",
            ff::avcodec_send_frame(ctx.0, ptr::null()),
        )?;
        check(
            "encoding the image",
            ff::avcodec_receive_packet(ctx.0, pkt.0),
        )?;
        Ok(std::slice::from_raw_parts((*pkt.0).data, (*pkt.0).size.max(0) as usize).to_vec())
    }
}

/// Write to a temporary file first, so `output` is never half written.
pub(crate) fn write_file(bytes: &[u8], output: &Path) -> Result<()> {
    let fail = |what: &str, p: &Path, e: std::io::Error| {
        MediaError::Unsupported(format!("cannot {what} {}: {e}", p.display()))
    };
    if let Some(dir) = output.parent() {
        std::fs::create_dir_all(dir).map_err(|e| fail("create", dir, e))?;
    }
    let mut tmp = output.as_os_str().to_owned();
    tmp.push(".tmp");
    std::fs::write(&tmp, bytes)
        .and_then(|()| std::fs::rename(&tmp, output))
        .map_err(|e| {
            let _ = std::fs::remove_file(&tmp); // our own incomplete file
            fail("write", output, e)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jpeg_quality_covers_the_whole_scale() {
        assert_eq!((jpeg_qscale(100), jpeg_qscale(1)), (1, 31));
        assert!((1..100).all(|q| jpeg_qscale(q) >= jpeg_qscale(q + 1)));
    }
}
