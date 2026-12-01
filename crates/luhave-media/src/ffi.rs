//! Minimal RAII wrappers around FFmpeg objects. Everything `unsafe` about ownership is
//! here so the rest of the crate deals with values that free themselves.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};
use std::ptr;

use ffmpeg_sys_next as ff;

/// Human-readable text for an FFmpeg error code.
pub(crate) fn err_string(code: c_int) -> String {
    let mut buf = [0 as c_char; 256];
    // SAFETY: buf is writable for its full length; av_strerror always NUL-terminates.
    unsafe { ff::av_strerror(code, buf.as_mut_ptr(), buf.len()) };
    // SAFETY: NUL-terminated by av_strerror.
    unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}

/// Convert a C string owned by FFmpeg (static or longer-lived than this call).
///
/// # Safety
/// `p` must be null or a valid NUL-terminated string.
pub(crate) unsafe fn cstr(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: guaranteed by caller.
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

/// Owned `AVCodecContext`.
pub(crate) struct CodecContext(pub(crate) *mut ff::AVCodecContext);

impl CodecContext {
    pub(crate) fn new(codec: *const ff::AVCodec) -> Option<Self> {
        // SAFETY: codec is a valid codec pointer (or null, which FFmpeg accepts).
        let p = unsafe { ff::avcodec_alloc_context3(codec) };
        (!p.is_null()).then_some(Self(p))
    }
}

impl Drop for CodecContext {
    fn drop(&mut self) {
        // SAFETY: we own the context; avcodec_free_context nulls the pointer.
        unsafe { ff::avcodec_free_context(&mut self.0) };
    }
}

/// Owned `AVFrame`.
pub(crate) struct Frame(pub(crate) *mut ff::AVFrame);

impl Frame {
    pub(crate) fn new() -> Option<Self> {
        // SAFETY: plain allocation.
        let p = unsafe { ff::av_frame_alloc() };
        (!p.is_null()).then_some(Self(p))
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        // SAFETY: we own the frame.
        unsafe { ff::av_frame_free(&mut self.0) };
    }
}

/// Owned `AVPacket`.
pub(crate) struct Packet(pub(crate) *mut ff::AVPacket);

impl Packet {
    pub(crate) fn new() -> Option<Self> {
        // SAFETY: plain allocation.
        let p = unsafe { ff::av_packet_alloc() };
        (!p.is_null()).then_some(Self(p))
    }
}

impl Drop for Packet {
    fn drop(&mut self) {
        // SAFETY: we own the packet.
        unsafe { ff::av_packet_free(&mut self.0) };
    }
}

/// Owned `AVDictionary` used to pass encoder-private options.
pub(crate) struct Dict(pub(crate) *mut ff::AVDictionary);

impl Dict {
    pub(crate) fn new() -> Self {
        Self(ptr::null_mut())
    }

    pub(crate) fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
        let k = CString::new(key).map_err(|_| format!("option name {key:?} contains NUL"))?;
        let v = CString::new(value).map_err(|_| format!("option value {value:?} contains NUL"))?;
        // SAFETY: k and v are valid C strings; FFmpeg copies them (no DONT_STRDUP flags).
        let r = unsafe { ff::av_dict_set(&mut self.0, k.as_ptr(), v.as_ptr(), 0) };
        if r < 0 { Err(err_string(r)) } else { Ok(()) }
    }

    /// Keys still present (after `avcodec_open2` these are options the encoder did not recognise).
    pub(crate) fn keys(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut prev: *const ff::AVDictionaryEntry = ptr::null();
        let empty = c"";
        loop {
            // SAFETY: iterating a valid (possibly null) dictionary with the documented idiom.
            let e =
                unsafe { ff::av_dict_get(self.0, empty.as_ptr(), prev, ff::AV_DICT_IGNORE_SUFFIX) };
            if e.is_null() {
                break;
            }
            // SAFETY: e is a valid entry with a NUL-terminated key.
            out.push(unsafe { cstr((*e).key) });
            prev = e;
        }
        out
    }
}

impl Drop for Dict {
    fn drop(&mut self) {
        // SAFETY: we own the dictionary (null is fine).
        unsafe { ff::av_dict_free(&mut self.0) };
    }
}
