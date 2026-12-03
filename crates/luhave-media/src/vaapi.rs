//! VA-API (Linux): the interface of AMD's and Intel's open graphics drivers. Its encoders only take
//! surfaces on the graphics card, so each frame is copied there first.

use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::OnceLock;

use ffmpeg_sys_next as ff;

use crate::error::{MediaError, Result, check};
use crate::ffi::{CodecContext, Frame};

/// Copies NV12 frames from system memory to the graphics card.
pub(crate) struct Surfaces(*mut ff::AVBufferRef);

// SAFETY: FFmpeg's frame pools lock internally, and the context is never changed after `on`.
unsafe impl Send for Surfaces {}

impl Surfaces {
    /// Surfaces on the graphics card that can encode.
    pub fn new(size: (u32, u32)) -> Result<Self> {
        let card = card().ok_or_else(|| {
            MediaError::Unsupported("no graphics card with a VA-API encoder was found".into())
        })?;
        Self::on(card, size)
    }

    fn on(card: &Card, (width, height): (u32, u32)) -> Result<Self> {
        // SAFETY: valid device; the frames context takes its own reference.
        let frames = unsafe { ff::av_hwframe_ctx_alloc(card.0) };
        if frames.is_null() {
            return Err(MediaError::Unsupported("out of memory".into()));
        }
        let out = Self(frames);
        // SAFETY: fresh frames context of a VA-API device.
        check("creating VA-API surfaces", unsafe {
            let fc = (*frames).data as *mut ff::AVHWFramesContext;
            (*fc).format = ff::AVPixelFormat::AV_PIX_FMT_VAAPI;
            (*fc).sw_format = ff::AVPixelFormat::AV_PIX_FMT_NV12;
            (*fc).width = width as i32;
            (*fc).height = height as i32;
            // Some drivers want to know them when the encoder is opened. What the encoder can hold
            // back for B-frames and lookahead, and some more.
            (*fc).initial_pool_size = 32;
            ff::av_hwframe_ctx_init(frames)
        })?;
        Ok(out)
    }

    /// Make an encoder take these surfaces.
    ///
    /// # Safety
    /// `c` must be a valid context that has not been opened.
    pub unsafe fn attach(&self, c: *mut ff::AVCodecContext) {
        // SAFETY: per the contract; the context owns its reference.
        unsafe {
            (*c).pix_fmt = ff::AVPixelFormat::AV_PIX_FMT_VAAPI;
            (*c).sw_pix_fmt = ff::AVPixelFormat::AV_PIX_FMT_NV12;
            (*c).hw_frames_ctx = ff::av_buffer_ref(self.0);
        }
    }

    /// Copy a valid NV12 frame, with its time and keyframe request.
    ///
    /// # Safety
    /// `from` must be a valid frame in system memory.
    pub unsafe fn upload(&self, from: *const ff::AVFrame) -> Result<Frame> {
        let out = Frame::new().ok_or_else(|| MediaError::Unsupported("out of memory".into()))?;
        // SAFETY: valid frames context and frames.
        unsafe {
            check(
                "taking a graphics card surface",
                ff::av_hwframe_get_buffer(self.0, out.0, 0),
            )?;
            check(
                "copying a frame to the graphics card",
                ff::av_hwframe_transfer_data(out.0, from, 0),
            )?;
            check(
                "copying frame properties",
                ff::av_frame_copy_props(out.0, from),
            )?;
        }
        Ok(out)
    }
}

impl Drop for Surfaces {
    fn drop(&mut self) {
        // SAFETY: we own the reference; surfaces in use stay valid.
        unsafe { ff::av_buffer_unref(&mut self.0) };
    }
}

/// An open graphics card.
pub(crate) struct Card(*mut ff::AVBufferRef);

// SAFETY: VA-API displays may be used by several threads, and FFmpeg's reference counts are atomic.
unsafe impl Send for Card {}
// SAFETY: as above; the pointer itself never changes.
unsafe impl Sync for Card {}

impl Card {
    fn open(path: &Path) -> Result<Self> {
        let path = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| MediaError::Unsupported("invalid device path".into()))?;
        let mut device = ptr::null_mut();
        // SAFETY: valid out-pointer and C string.
        check("opening the VA-API device", unsafe {
            ff::av_hwdevice_ctx_create(
                &mut device,
                ff::AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI,
                path.as_ptr(),
                ptr::null_mut(),
                0,
            )
        })?;
        Ok(Self(device))
    }
}

impl Drop for Card {
    fn drop(&mut self) {
        // SAFETY: we own the reference; surfaces hold their own.
        unsafe { ff::av_buffer_unref(&mut self.0) };
    }
}

/// The graphics card to use. The first call tries them, which logs FFmpeg warnings. It stays open:
/// closing it unloads the driver, and some crash when a thread that used them ends after that.
pub(crate) fn card() -> Option<&'static Card> {
    static CARD: OnceLock<Option<Card>> = OnceLock::new();
    CARD.get_or_init(|| {
        for path in cards() {
            match Card::open(&path) {
                Ok(card) if can_encode(&card) => {
                    tracing::info!(card = %path.display(), "VA-API");
                    return Some(card);
                }
                Ok(_) => tracing::info!(card = %path.display(), "VA-API without an encoder"),
                Err(e) => tracing::info!(card = %path.display(), error = %e, "no VA-API"),
            }
        }
        None
    })
    .as_ref()
}

fn cards() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir("/dev/dri")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().as_bytes().starts_with(b"renderD"))
        .map(|e| e.path())
        .collect();
    out.sort();
    out
}

/// Laptops have two cards, and NVIDIA's VA-API driver can only decode.
fn can_encode(card: &Card) -> bool {
    let size = (640, 368);
    [c"h264_vaapi", c"hevc_vaapi", c"av1_vaapi"]
        .iter()
        .any(|name| {
            let Ok(surfaces) = Surfaces::on(card, size) else {
                return false;
            };
            // SAFETY: valid C string; a fresh context that is freed afterwards.
            unsafe {
                let enc = ff::avcodec_find_encoder_by_name(name.as_ptr());
                if enc.is_null() {
                    return false;
                }
                let Some(ctx) = CodecContext::new(enc) else {
                    return false;
                };
                (*ctx.0).width = size.0 as i32;
                (*ctx.0).height = size.1 as i32;
                (*ctx.0).time_base = ff::AVRational { num: 1, den: 60 };
                surfaces.attach(ctx.0);
                ff::avcodec_open2(ctx.0, enc, ptr::null_mut()) >= 0
            }
        })
}
