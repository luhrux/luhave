//! Video encoding from D3D11 GPU surfaces (Windows), or from system memory.
//!
//! On Linux, frames are always in system memory for now.
//!
//! On Windows, [`FramePool`] is an FFmpeg pool of NV12 texture-array slices on the capture device.
//! The capture side renders into a slice ([`HwFrame::texture`]/[`HwFrame::slice`]) and the
//! frame goes to [`VideoEncoder`] without ever touching system memory. Exceptions that copy
//! each frame: Quick Sync (FFmpeg's encoder does not take D3D11 surfaces), an encoder on another
//! graphics card than the one the screen is captured on, and encoding on the processor.
//!
//! Without a usable graphics card, the pool holds frames in system memory from the start
//! ([`FramePool::in_memory`]).

#[cfg(windows)]
use std::os::raw::c_void;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use ffmpeg_sys_next as ff;

use crate::encoders::{Backend, ffmpeg_encoder_name};
use crate::error::{MediaError, Result, check, ff_err};
use crate::ffi::{CodecContext, Frame, Packet};
use crate::setup::{configure, open};
use crate::timing::{DecodeTimes, reorder_delay};

/// `D3D11_BIND_RENDER_TARGET`: the GPU video processor writes into pool surfaces.
#[cfg(windows)]
const D3D11_BIND_RENDER_TARGET: u32 = 0x20;

/// Release a COM object given as a raw pointer (IUnknown vtable slot 2).
///
/// # Safety
/// `p` must be a valid COM interface pointer that the caller owns a reference to.
#[cfg(windows)]
unsafe fn com_release(p: *mut c_void) {
    type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
    // SAFETY: every COM interface starts with a pointer to a vtable whose third entry is Release.
    unsafe {
        let vtbl = *(p as *const *const ReleaseFn);
        (*vtbl.add(2))(p);
    }
}

/// Pool of encoder input frames: surfaces on a given D3D11 device, or system memory.
pub struct FramePool {
    /// Null if the frames are in system memory.
    frames: *mut ff::AVBufferRef,
    /// Null if the frames are on the GPU.
    memory: *mut ff::AVBufferPool,
    /// PCI vendor of the graphics card the surfaces are on.
    vendor: u32,
    width: u32,
    height: u32,
    /// Surfaces currently referenced by `HwFrame`s (hard cap = `max_in_flight`).
    in_use: Arc<AtomicUsize>,
    max_in_flight: usize,
}

// SAFETY: AVBufferRef-based frame pools are thread-safe (FFmpeg's buffer pool locks
// internally); the context is never mutated after initialisation.
unsafe impl Send for FramePool {}
// SAFETY: see above.
unsafe impl Sync for FramePool {}

impl FramePool {
    /// Create a pool of NV12 surfaces; at most `max_in_flight` frame references may exist
    /// at once (each surface costs ~3 MB at 1080p). `vendor` is the PCI vendor id of the device.
    ///
    /// # Safety
    /// `device` must be an owned reference to a valid `ID3D11Device*` (FFmpeg takes
    /// ownership and releases it). The device must have multithread protection enabled.
    #[cfg(windows)]
    pub unsafe fn new(
        device: *mut c_void,
        vendor: u32,
        width: u32,
        height: u32,
        max_in_flight: u32,
    ) -> Result<Self> {
        crate::log::install_log_bridge();
        if width == 0 || height == 0 || !width.is_multiple_of(2) || !height.is_multiple_of(2) {
            // SAFETY: we own the reference.
            unsafe { com_release(device) };
            return Err(MediaError::Unsupported(format!(
                "invalid encoder size {width}x{height}"
            )));
        }
        // SAFETY: plain allocation.
        let mut dev =
            unsafe { ff::av_hwdevice_ctx_alloc(ff::AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA) };
        if dev.is_null() {
            // SAFETY: we own the reference.
            unsafe { com_release(device) };
            return Err(MediaError::Unsupported(
                "FFmpeg has no D3D11 support".into(),
            ));
        }
        // SAFETY: dev is a fresh D3D11VA device context; FFmpeg now owns `device`.
        unsafe {
            let hwdev = (*dev).data as *mut ff::AVHWDeviceContext;
            let d3d = (*hwdev).hwctx as *mut ff::AVD3D11VADeviceContext;
            (*d3d).device = device as *mut ff::ID3D11Device;
        }
        // SAFETY: dev is valid; on error we unref it (which releases the device).
        if let Err(e) = check("initialising the D3D11 device for FFmpeg", unsafe {
            ff::av_hwdevice_ctx_init(dev)
        }) {
            unsafe { ff::av_buffer_unref(&mut dev) };
            return Err(e);
        }
        // SAFETY: initialised D3D11VA device context.
        unsafe {
            let d3d = (*((*dev).data as *mut ff::AVHWDeviceContext)).hwctx
                as *mut ff::AVD3D11VADeviceContext;
            tracing::debug!(
                bind = (*d3d).BindFlags,
                misc = (*d3d).MiscFlags,
                "FFmpeg D3D11 device default texture flags"
            );
        }

        // SAFETY: dev is an initialised device context.
        let mut frames = unsafe { ff::av_hwframe_ctx_alloc(dev) };
        // The frames context holds its own device reference.
        // SAFETY: we drop our reference only.
        unsafe { ff::av_buffer_unref(&mut dev) };
        if frames.is_null() {
            return Err(MediaError::Unsupported(
                "could not allocate GPU frame pool".into(),
            ));
        }
        // SAFETY: frames is a fresh frames context of a D3D11VA device.
        unsafe {
            let fc = (*frames).data as *mut ff::AVHWFramesContext;
            (*fc).format = ff::AVPixelFormat::AV_PIX_FMT_D3D11;
            (*fc).sw_format = ff::AVPixelFormat::AV_PIX_FMT_NV12;
            (*fc).width = width as i32;
            (*fc).height = height as i32;
            // 0 = individual textures allocated on demand and recycled by FFmpeg's buffer
            // pool. A preallocated NV12 *texture array* with D3D11_BIND_RENDER_TARGET is
            // rejected by drivers (E_INVALIDARG, seen on NVIDIA). The number of surfaces in
            // use is bounded by the pipeline instead (see `max_in_flight`).
            (*fc).initial_pool_size = 0;
            let hw = (*fc).hwctx as *mut ff::AVD3D11VAFramesContext;
            (*hw).BindFlags = D3D11_BIND_RENDER_TARGET;
            (*hw).MiscFlags = 0;
        }
        // SAFETY: frames is valid.
        if let Err(e) = check("creating the GPU frame pool", unsafe {
            ff::av_hwframe_ctx_init(frames)
        }) {
            unsafe { ff::av_buffer_unref(&mut frames) };
            return Err(e);
        }
        Ok(Self {
            frames,
            memory: ptr::null_mut(),
            vendor,
            width,
            height,
            in_use: Arc::default(),
            max_in_flight: max_in_flight.max(2) as usize,
        })
    }

    /// A pool of NV12 frames in system memory; at most `max_in_flight` may be in use at once.
    pub fn in_memory(width: u32, height: u32, max_in_flight: u32) -> Result<Self> {
        crate::log::install_log_bridge();
        let ok = |v: u32| v.is_multiple_of(2) && (2..=32_768).contains(&v);
        if !ok(width) || !ok(height) {
            return Err(MediaError::Unsupported(format!(
                "invalid encoder size {width}x{height}"
            )));
        }
        let bytes = Self::stride(width) * height as usize * 3 / 2 + 64;
        // SAFETY: plain constructor; no allocator selects the default one.
        let memory = unsafe { ff::av_buffer_pool_init(bytes, None) };
        if memory.is_null() {
            return Err(MediaError::Unsupported("out of memory".into()));
        }
        Ok(Self {
            frames: ptr::null_mut(),
            memory,
            vendor: 0,
            width,
            height,
            in_use: Arc::default(),
            max_in_flight: max_in_flight.max(2) as usize,
        })
    }

    /// Bytes per row of a frame in system memory.
    fn stride(width: u32) -> usize {
        (width as usize).next_multiple_of(64)
    }

    fn is_in_memory(&self) -> bool {
        !self.memory.is_null()
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Take a free surface from the pool. Fails when all surfaces are in use (the
    /// encoder is behind): callers drop the frame (bounded memory, explicit backpressure).
    pub fn get(&self) -> Result<HwFrame> {
        if self.in_use.load(Ordering::Acquire) >= self.max_in_flight {
            return Err(MediaError::Unsupported(
                "all encoder surfaces are in use".into(),
            ));
        }
        let frame = Frame::new().ok_or_else(|| MediaError::Unsupported("out of memory".into()))?;
        if self.is_in_memory() {
            let stride = Self::stride(self.width);
            // SAFETY: the pool's buffers hold both planes (see `in_memory`); the frame takes
            // ownership of the buffer reference.
            unsafe {
                let buf = ff::av_buffer_pool_get(self.memory);
                if buf.is_null() {
                    return Err(MediaError::Unsupported("out of memory".into()));
                }
                let f = frame.0;
                (*f).buf[0] = buf;
                (*f).format = ff::AVPixelFormat::AV_PIX_FMT_NV12 as i32;
                (*f).width = self.width as i32;
                (*f).height = self.height as i32;
                (*f).data[0] = (*buf).data;
                (*f).data[1] = (*buf).data.add(stride * self.height as usize);
                (*f).linesize[0] = stride as i32;
                (*f).linesize[1] = stride as i32;
            }
            return Ok(HwFrame::counted(frame, &self.in_use));
        }
        // SAFETY: valid frames context and fresh frame.
        check("taking a GPU surface", unsafe {
            ff::av_hwframe_get_buffer(self.frames, frame.0, 0)
        })?;
        Ok(HwFrame::counted(frame, &self.in_use))
    }
}

impl Drop for FramePool {
    fn drop(&mut self) {
        // SAFETY: we own one reference to each (null is fine). Buffers in use stay valid.
        unsafe {
            ff::av_buffer_unref(&mut self.frames);
            ff::av_buffer_pool_uninit(&mut self.memory);
        }
    }
}

/// One NV12 picture: a GPU surface (a D3D11 texture, or a slice of a texture array) or a frame
/// in system memory.
pub struct HwFrame(Frame, Arc<AtomicUsize>);

// SAFETY: the frame only holds refcounted buffers; it is used by one thread at a time.
unsafe impl Send for HwFrame {}

impl Drop for HwFrame {
    fn drop(&mut self) {
        self.1.fetch_sub(1, Ordering::AcqRel);
    }
}

impl HwFrame {
    fn counted(frame: Frame, in_use: &Arc<AtomicUsize>) -> Self {
        in_use.fetch_add(1, Ordering::AcqRel);
        Self(frame, in_use.clone())
    }

    fn is_in_memory(&self) -> bool {
        // SAFETY: valid frame.
        unsafe { (*self.0.0).format == ff::AVPixelFormat::AV_PIX_FMT_NV12 as i32 }
    }

    /// The writable planes and their bytes per row, if this is a frame of `size` in system memory.
    pub(crate) fn memory_planes(&self, size: (u32, u32)) -> Option<([*mut u8; 2], [i32; 2])> {
        let f = self.0.0;
        // SAFETY: valid frame.
        unsafe {
            let same = ((*f).width as u32, (*f).height as u32) == size;
            (self.is_in_memory() && same).then(|| {
                (
                    [(*f).data[0], (*f).data[1]],
                    [(*f).linesize[0], (*f).linesize[1]],
                )
            })
        }
    }

    /// Copy the picture into a new NV12 frame in system memory. Waits for the GPU to finish
    /// drawing it.
    fn to_system_memory(&self) -> Result<Frame> {
        let out = Frame::new().ok_or_else(|| MediaError::Unsupported("out of memory".into()))?;
        // SAFETY: both frames are valid; FFmpeg allocates the destination in the given format.
        unsafe {
            (*out.0).format = ff::AVPixelFormat::AV_PIX_FMT_NV12 as i32;
            check(
                "copying a frame from the graphics card",
                ff::av_hwframe_transfer_data(out.0, self.0.0, 0),
            )?;
            check(
                "copying frame properties",
                ff::av_frame_copy_props(out.0, self.0.0),
            )?;
        }
        Ok(out)
    }

    /// The `ID3D11Texture2D*` (texture array) backing this frame.
    #[cfg(windows)]
    pub fn texture(&self) -> *mut c_void {
        // SAFETY: D3D11 hw frames store the texture in data[0].
        unsafe { (*self.0.0).data[0] as *mut c_void }
    }

    /// Array slice index within [`Self::texture`].
    #[cfg(windows)]
    pub fn slice(&self) -> u32 {
        // SAFETY: D3D11 hw frames store the slice index in data[1].
        unsafe { (*self.0.0).data[1] as usize as u32 }
    }

    /// A new reference to the same surface (no copy). Used to repeat a frame when the
    /// screen did not change.
    pub fn new_ref(&self) -> Option<HwFrame> {
        // SAFETY: valid frame; av_frame_clone adds references.
        let p = unsafe { ff::av_frame_clone(self.0.0) };
        (!p.is_null()).then(|| HwFrame::counted(Frame(p), &self.1))
    }
}

pub use crate::packet::{EncodedPacket, StreamParams};
pub use crate::setup::VideoEncoderSettings;

pub struct VideoEncoder {
    pub(crate) ctx: CodecContext,
    name: &'static str,
    fps: u32,
    /// The encoder takes frames from system memory.
    copy_frames: bool,
    /// Replaces the encoder's own decode times if they cannot be trusted.
    decode_times: Option<DecodeTimes>,
    /// The encoder takes surfaces that frames are copied into.
    #[cfg(target_os = "linux")]
    surfaces: Option<crate::vaapi::Surfaces>,
}

/// PCI vendor of the graphics cards an encoder runs on.
fn vendor_of(backend: Backend) -> Option<u32> {
    match backend {
        Backend::Nvenc => Some(0x10DE),
        Backend::Amf => Some(0x1002),
        Backend::Qsv => Some(0x8086),
        _ => None,
    }
}

/// Whether the encoder needs its frames in system memory: the processor and Quick Sync always, the
/// others if the screen is captured on another maker's graphics card (laptops with two of them).
fn needs_copy(backend: Backend, capture_vendor: u32) -> bool {
    matches!(backend, Backend::Qsv | Backend::Software)
        || vendor_of(backend).is_some_and(|v| v != capture_vendor)
}

/// `LUHAVE_COPY_FRAMES=1` makes every encoder behave like Quick Sync (frames copied to system
/// memory, decode times rebuilt), to test that path without Intel hardware.
fn like_quick_sync() -> bool {
    std::env::var_os("LUHAVE_COPY_FRAMES").is_some_and(|v| v == "1")
}

// SAFETY: the codec context is used by one thread at a time (moved, not shared).
unsafe impl Send for VideoEncoder {}

impl VideoEncoder {
    /// Open an encoder fed from `frames`. Every requested setting is applied or
    /// the call fails; nothing is silently dropped.
    pub fn new(s: &VideoEncoderSettings, frames: &FramePool) -> Result<Self> {
        if s.backend == Backend::Vaapi && cfg!(not(target_os = "linux")) {
            return Err(MediaError::Unsupported("VA-API is Linux-only".into()));
        }
        if frames.is_in_memory() || like_quick_sync() || needs_copy(s.backend, frames.vendor) {
            return Self::open(s, frames, true);
        }
        if s.backend == Backend::Amf {
            // How well AMD drivers take our GPU surfaces differs, and errors can come as late
            // as the first frames. Copied frames are what the encoder check already tested.
            if let Err(e) = Self::open(s, frames, false).and_then(|enc| enc.try_out(frames)) {
                tracing::warn!(error = %e, "cannot encode straight from the graphics card; copying frames instead");
                return Self::open(s, frames, true);
            }
        }
        Self::open(s, frames, false)
    }

    /// Encode a few empty GPU surfaces and throw the result away.
    fn try_out(mut self, frames: &FramePool) -> Result<()> {
        const FRAMES: usize = 8;
        let mut out = Vec::new();
        for pts in 0..FRAMES {
            self.encode(Some(frames.get()?), pts as i64, false, &mut out)?;
        }
        self.encode(None, 0, false, &mut out)?;
        if out.len() == FRAMES {
            Ok(())
        } else {
            Err(MediaError::Unsupported(format!(
                "{} of {FRAMES} test frames came back",
                out.len()
            )))
        }
    }

    fn open(s: &VideoEncoderSettings, frames: &FramePool, copy_frames: bool) -> Result<Self> {
        let name = ffmpeg_encoder_name(s.codec, s.backend)
            .map_err(|e| MediaError::Unsupported(e.into()))?;
        let cname = std::ffi::CString::new(name)
            .map_err(|_| MediaError::Unsupported("bad encoder name".into()))?;
        // SAFETY: valid C string.
        let enc = unsafe { ff::avcodec_find_encoder_by_name(cname.as_ptr()) };
        if enc.is_null() {
            return Err(MediaError::Unsupported(format!(
                "{name} is not in the bundled FFmpeg"
            )));
        }
        let ctx = CodecContext::new(enc)
            .ok_or_else(|| MediaError::Unsupported("out of memory".into()))?;
        let c = ctx.0;
        let (w, h) = frames.size();
        let fps = s.fps.max(1);
        #[cfg(target_os = "linux")]
        let surfaces = (s.backend == Backend::Vaapi)
            .then(|| crate::vaapi::Surfaces::new((w, h)))
            .transpose()?;
        // SAFETY: c is a fresh context we own; frames.frames is a valid frames context.
        unsafe {
            let opts = configure(c, s, (w, h))?;
            if copy_frames {
                (*c).pix_fmt = ff::AVPixelFormat::AV_PIX_FMT_NV12;
            } else {
                (*c).pix_fmt = ff::AVPixelFormat::AV_PIX_FMT_D3D11;
                (*c).sw_pix_fmt = ff::AVPixelFormat::AV_PIX_FMT_NV12;
                (*c).hw_frames_ctx = ff::av_buffer_ref(frames.frames);
            }
            #[cfg(target_os = "linux")]
            if let Some(s) = &surfaces {
                s.attach(c);
            }
            open(c, enc, name, opts)?;
        }
        let timing_like = if like_quick_sync() {
            Backend::Qsv
        } else {
            s.backend
        };
        let decode_times =
            reorder_delay(timing_like, s.codec, s.advanced.b_frames).map(DecodeTimes::new);
        tracing::info!(
            encoder = name,
            width = w,
            height = h,
            fps,
            rc = s.rate_control.mode_name(),
            copy_frames,
            own_decode_times = decode_times.is_some(),
            "video encoder opened"
        );
        Ok(Self {
            ctx,
            name,
            fps,
            copy_frames,
            decode_times,
            #[cfg(target_os = "linux")]
            surfaces,
        })
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    /// Codec parameters (incl. SPS/PPS extradata) and timing, for muxers that outlive or
    /// run apart from the encoder (e.g. saving a replay).
    pub fn stream_params(&self) -> Result<StreamParams> {
        // SAFETY: the context is open.
        unsafe { StreamParams::from_ctx(self.ctx.0) }
    }

    pub fn fps(&self) -> u32 {
        self.fps
    }

    /// Submit a frame with presentation time `pts` (in frames, time base 1/fps), or
    /// `None` to flush. Encoded packets are appended to `out`.
    pub fn encode(
        &mut self,
        frame: Option<HwFrame>,
        pts: i64,
        keyframe: bool,
        out: &mut Vec<EncodedPacket>,
    ) -> Result<()> {
        let copy = match &frame {
            Some(f) if self.copy_frames && !f.is_in_memory() => Some(f.to_system_memory()?),
            _ => None,
        };
        let fptr = match copy.as_ref().or(frame.as_ref().map(|f| &f.0)) {
            Some(f) => {
                // SAFETY: we own this frame reference.
                unsafe {
                    (*f.0).pts = pts;
                    (*f.0).pict_type = if keyframe {
                        ff::AVPictureType::AV_PICTURE_TYPE_I
                    } else {
                        ff::AVPictureType::AV_PICTURE_TYPE_NONE
                    };
                    // Quick Sync asks for this flag as well.
                    (*f.0).flags &= !(ff::AV_FRAME_FLAG_KEY);
                    if keyframe {
                        (*f.0).flags |= ff::AV_FRAME_FLAG_KEY;
                    }
                }
                f.0 as *const ff::AVFrame
            }
            None => ptr::null(),
        };
        #[cfg(target_os = "linux")]
        let uploaded = match &self.surfaces {
            // SAFETY: frames are in system memory on Linux.
            Some(s) if !fptr.is_null() => Some(unsafe { s.upload(fptr) }?),
            _ => None,
        };
        #[cfg(target_os = "linux")]
        let fptr = uploaded.as_ref().map_or(fptr, |u| u.0 as *const _);
        loop {
            // SAFETY: valid open context; fptr is a valid frame or null (flush).
            let r = unsafe { ff::avcodec_send_frame(self.ctx.0, fptr) };
            if r == ff::AVERROR(ff::EAGAIN) {
                // Output must be drained before more input is accepted.
                self.drain(out)?;
                continue;
            }
            if r == ff::AVERROR_EOF && fptr.is_null() {
                break; // already flushed
            }
            check("encoding a video frame", r)?;
            if !fptr.is_null()
                && let Some(t) = &mut self.decode_times
            {
                t.sent(pts);
            }
            break;
        }
        self.drain(out)
    }

    fn drain(&mut self, out: &mut Vec<EncodedPacket>) -> Result<()> {
        loop {
            let pkt =
                Packet::new().ok_or_else(|| MediaError::Unsupported("out of memory".into()))?;
            // SAFETY: valid context and packet.
            let r = unsafe { ff::avcodec_receive_packet(self.ctx.0, pkt.0) };
            if r == ff::AVERROR(ff::EAGAIN) || r == ff::AVERROR_EOF {
                return Ok(());
            }
            if r < 0 {
                return Err(ff_err("receiving encoded video", r));
            }
            if let Some(dts) = self.decode_times.as_mut().and_then(DecodeTimes::next) {
                // SAFETY: we own the packet.
                unsafe { (*pkt.0).dts = dts };
            }
            out.push(EncodedPacket(pkt));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_copied_only_where_needed() {
        let (nvidia, amd, intel) = (0x10DE, 0x1002, 0x8086);
        assert!(!needs_copy(Backend::Nvenc, nvidia));
        assert!(!needs_copy(Backend::Amf, amd));
        // Laptops: the screen hangs on the processor's graphics.
        assert!(needs_copy(Backend::Nvenc, intel));
        assert!(needs_copy(Backend::Nvenc, amd));
        assert!(needs_copy(Backend::Amf, intel));
        assert!(needs_copy(Backend::Qsv, intel));
        assert!(needs_copy(Backend::Software, nvidia));
    }
}
