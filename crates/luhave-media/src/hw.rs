//! Hardware video encoding from D3D11 GPU surfaces (Windows).
//!
//! [`D3d11Frames`] is an FFmpeg pool of NV12 texture-array slices on the capture device.
//! The capture side renders into a slice ([`HwFrame::texture`]/[`HwFrame::slice`]) and the
//! frame goes to [`HwVideoEncoder`] without ever touching system memory.

use std::os::raw::c_void;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use ffmpeg_sys_next as ff;
use luhave_settings::{AdvancedVideo, RateControl, VideoCodec};

use crate::encoders::{Backend, ffmpeg_encoder_name, rate_control_params};
use crate::error::{MediaError, Result, check, ff_err};
use crate::ffi::{CodecContext, Dict, Frame, Packet};

/// `D3D11_BIND_RENDER_TARGET`: the GPU video processor writes into pool surfaces.
const D3D11_BIND_RENDER_TARGET: u32 = 0x20;

/// Release a COM object given as a raw pointer (IUnknown vtable slot 2).
///
/// # Safety
/// `p` must be a valid COM interface pointer that the caller owns a reference to.
unsafe fn com_release(p: *mut c_void) {
    type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
    // SAFETY: every COM interface starts with a pointer to a vtable whose third entry is Release.
    unsafe {
        let vtbl = *(p as *const *const ReleaseFn);
        (*vtbl.add(2))(p);
    }
}

/// Pool of GPU encoder input surfaces on a given D3D11 device.
pub struct D3d11Frames {
    frames: *mut ff::AVBufferRef,
    width: u32,
    height: u32,
    /// Surfaces currently referenced by `HwFrame`s (hard cap = `max_in_flight`).
    in_use: Arc<AtomicUsize>,
    max_in_flight: usize,
}

// SAFETY: AVBufferRef-based frame pools are thread-safe (FFmpeg's buffer pool locks
// internally); the context is never mutated after initialisation.
unsafe impl Send for D3d11Frames {}
// SAFETY: see above.
unsafe impl Sync for D3d11Frames {}

impl D3d11Frames {
    /// Create a pool of NV12 surfaces; at most `max_in_flight` frame references may exist
    /// at once (each surface costs ~3 MB at 1080p).
    ///
    /// # Safety
    /// `device` must be an owned reference to a valid `ID3D11Device*` (FFmpeg takes
    /// ownership and releases it). The device must have multithread protection enabled.
    pub unsafe fn new(
        device: *mut c_void,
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
            width,
            height,
            in_use: Arc::default(),
            max_in_flight: max_in_flight.max(2) as usize,
        })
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
        // SAFETY: valid frames context and fresh frame.
        check("taking a GPU surface", unsafe {
            ff::av_hwframe_get_buffer(self.frames, frame.0, 0)
        })?;
        Ok(HwFrame::counted(frame, &self.in_use))
    }
}

impl Drop for D3d11Frames {
    fn drop(&mut self) {
        // SAFETY: we own one reference.
        unsafe { ff::av_buffer_unref(&mut self.frames) };
    }
}

/// One GPU surface (a D3D11 texture, or a slice of a texture array) holding an NV12 picture.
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

    /// The `ID3D11Texture2D*` (texture array) backing this frame.
    pub fn texture(&self) -> *mut c_void {
        // SAFETY: D3D11 hw frames store the texture in data[0].
        unsafe { (*self.0.0).data[0] as *mut c_void }
    }

    /// Array slice index within [`Self::texture`].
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

/// Encoder configuration, taken from a recording profile.
#[derive(Debug, Clone)]
pub struct VideoEncoderSettings {
    pub codec: VideoCodec,
    pub backend: Backend,
    pub fps: u32,
    pub rate_control: RateControl,
    pub keyframe_interval_ms: u32,
    pub advanced: AdvancedVideo,
}

/// An encoded packet (refcounted; cheap to keep in a replay buffer).
pub struct EncodedPacket(pub(crate) Packet);

/// Stream description (codec parameters + time base) owned independently of the encoder.
pub struct StreamParams {
    pub(crate) par: *mut ff::AVCodecParameters,
    pub(crate) time_base: ff::AVRational,
    pub(crate) frame_rate: ff::AVRational,
}

// SAFETY: immutable after creation; only read when creating muxers.
unsafe impl Send for StreamParams {}
// SAFETY: see above.
unsafe impl Sync for StreamParams {}

impl StreamParams {
    /// Time base of packet timestamps, as units per second (e.g. 60 for 1/60).
    pub fn units_per_sec(&self) -> i64 {
        i64::from(self.time_base.den) / i64::from(self.time_base.num.max(1))
    }
}

impl Drop for StreamParams {
    fn drop(&mut self) {
        // SAFETY: we own the parameters.
        unsafe { ff::avcodec_parameters_free(&mut self.par) };
    }
}

// SAFETY: packets own refcounted buffers. Shared packets (`Arc<EncodedPacket>`) are only
// read; writers take a new reference first (`new_ref`) and modify that copy.
unsafe impl Send for EncodedPacket {}
// SAFETY: see above; no method mutates through `&self`.
unsafe impl Sync for EncodedPacket {}

impl EncodedPacket {
    /// A new packet referencing the same data (no copy).
    pub fn new_ref(&self) -> Option<EncodedPacket> {
        // SAFETY: valid packet; av_packet_clone adds a buffer reference.
        let p = unsafe { ff::av_packet_clone(self.0.0) };
        (!p.is_null()).then(|| EncodedPacket(Packet(p)))
    }

    pub fn pts(&self) -> i64 {
        // SAFETY: valid packet.
        unsafe { (*self.0.0).pts }
    }
    pub fn dts(&self) -> i64 {
        // SAFETY: valid packet.
        unsafe { (*self.0.0).dts }
    }
    pub fn is_keyframe(&self) -> bool {
        // SAFETY: valid packet.
        unsafe { (*self.0.0).flags & ff::AV_PKT_FLAG_KEY != 0 }
    }
    pub fn size(&self) -> usize {
        // SAFETY: valid packet.
        unsafe { (*self.0.0).size.max(0) as usize }
    }
}

pub struct HwVideoEncoder {
    pub(crate) ctx: CodecContext,
    name: &'static str,
    fps: u32,
}

// SAFETY: the codec context is used by one thread at a time (moved, not shared).
unsafe impl Send for HwVideoEncoder {}

impl HwVideoEncoder {
    /// Open a hardware encoder fed from `frames`. Every requested setting is applied or
    /// the call fails; nothing is silently dropped.
    pub fn new(s: &VideoEncoderSettings, frames: &D3d11Frames) -> Result<Self> {
        if !s.backend.is_hardware() {
            return Err(MediaError::Unsupported(
                "Software encoding from GPU capture needs a GPU→CPU readback path, which is not implemented yet. Choose a hardware encoder.".into(),
            ));
        }
        if s.backend == Backend::Vaapi {
            return Err(MediaError::Unsupported("VA-API is Linux-only".into()));
        }
        let name = ffmpeg_encoder_name(s.codec, s.backend)
            .map_err(|e| MediaError::Unsupported(e.into()))?;
        let rc = rate_control_params(s.backend, s.codec, &s.rate_control)
            .map_err(MediaError::Unsupported)?;
        for (field, set) in [
            ("lookahead", s.advanced.lookahead_frames.is_some()),
            ("spatial AQ", s.advanced.spatial_aq.is_some()),
            ("temporal AQ", s.advanced.temporal_aq.is_some()),
            ("psycho-visual tuning", s.advanced.psy_tuning.is_some()),
            ("codec level", s.advanced.level.is_some()),
        ] {
            if set {
                return Err(MediaError::Unsupported(format!(
                    "The advanced option \"{field}\" is not applied by this version yet; clear it to record."
                )));
            }
        }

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
        // SAFETY: c is a fresh context we own; frames.frames is a valid frames context.
        unsafe {
            (*c).width = w as i32;
            (*c).height = h as i32;
            (*c).time_base = ff::AVRational {
                num: 1,
                den: fps as i32,
            };
            (*c).framerate = ff::AVRational {
                num: fps as i32,
                den: 1,
            };
            (*c).pix_fmt = ff::AVPixelFormat::AV_PIX_FMT_D3D11;
            (*c).sw_pix_fmt = ff::AVPixelFormat::AV_PIX_FMT_NV12;
            (*c).hw_frames_ctx = ff::av_buffer_ref(frames.frames);
            (*c).gop_size =
                (u64::from(fps) * u64::from(s.keyframe_interval_ms) / 1000).max(1) as i32;
            if let Some(b) = s.advanced.b_frames {
                (*c).max_b_frames = i32::from(b);
            }
            (*c).flags |= ff::AV_CODEC_FLAG_GLOBAL_HEADER as i32; // MP4 needs out-of-band headers
            (*c).colorspace = ff::AVColorSpace::AVCOL_SPC_BT709;
            (*c).color_primaries = ff::AVColorPrimaries::AVCOL_PRI_BT709;
            (*c).color_trc = ff::AVColorTransferCharacteristic::AVCOL_TRC_BT709;
            (*c).color_range = ff::AVColorRange::AVCOL_RANGE_MPEG;
            (*c).bit_rate = rc.bit_rate;
            (*c).rc_max_rate = rc.max_rate;
            (*c).rc_min_rate = rc.min_rate;
            (*c).rc_buffer_size = rc.buffer_size;
            if let Some(q) = rc.global_quality {
                (*c).global_quality = q;
            }
            if rc.qscale_flag {
                (*c).flags |= ff::AV_CODEC_FLAG_QSCALE as i32;
            }
        }
        let mut opts = Dict::new();
        let opt_err = |e: String| MediaError::Unsupported(e);
        for (k, v) in &rc.options {
            opts.set(k, v).map_err(opt_err)?;
        }
        let a = &s.advanced;
        let preset_key = if s.backend == Backend::Amf {
            "quality"
        } else {
            "preset"
        };
        for (k, v) in [
            (preset_key, &a.preset),
            ("tune", &a.tune),
            ("profile", &a.profile),
            ("multipass", &a.multipass),
        ] {
            if let Some(v) = v {
                opts.set(k, v).map_err(opt_err)?;
            }
        }
        // SAFETY: valid context/codec/dictionary.
        check("opening the video encoder", unsafe {
            ff::avcodec_open2(c, enc, &mut opts.0)
        })?;
        let leftover = opts.keys();
        if !leftover.is_empty() {
            return Err(MediaError::Unsupported(format!(
                "{name} did not accept: {}",
                leftover.join(", ")
            )));
        }
        tracing::info!(
            encoder = name,
            width = w,
            height = h,
            fps,
            rc = s.rate_control.mode_name(),
            "video encoder opened"
        );
        Ok(Self { ctx, name, fps })
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    /// Codec parameters (incl. SPS/PPS extradata) and timing, for muxers that outlive or
    /// run apart from the encoder (e.g. saving a replay).
    pub fn stream_params(&self) -> Result<StreamParams> {
        // SAFETY: plain allocation; filled from an open context.
        unsafe {
            let par = ff::avcodec_parameters_alloc();
            if par.is_null() {
                return Err(MediaError::Unsupported("out of memory".into()));
            }
            let sp = StreamParams {
                par,
                time_base: (*self.ctx.0).time_base,
                frame_rate: (*self.ctx.0).framerate,
            };
            check(
                "copying encoder parameters",
                ff::avcodec_parameters_from_context(par, self.ctx.0),
            )?;
            Ok(sp)
        }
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
        out: &mut Vec<EncodedPacket>,
    ) -> Result<()> {
        let fptr = match &frame {
            Some(f) => {
                // SAFETY: we own this frame reference.
                unsafe { (*f.0.0).pts = pts };
                f.0.0 as *const ff::AVFrame
            }
            None => ptr::null(),
        };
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
            out.push(EncodedPacket(pkt));
        }
    }
}
