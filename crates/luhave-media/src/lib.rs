//! Safe wrapper over the FFmpeg libraries.
//!
//! All `unsafe` FFI lives in this crate, behind small safe functions. This first slice
//! exposes build/version information and the list of encoders compiled into the bundled
//! FFmpeg. Whether an encoder actually *works* on this machine is a separate question,
//! answered by the encoder probe (Phase 3), which opens real encoder sessions.

pub mod audio;
pub mod cpu_convert;
pub mod encoders;
mod error;
mod ffi;
pub mod hw;
pub mod image;
mod log;
pub mod mux;
pub mod packet;
pub mod probe;
pub mod remux;
pub mod setup;
pub mod share;
pub mod thumb;
mod timing;
#[cfg(target_os = "linux")]
mod vaapi;

pub use error::{MediaError, Result};

use std::ffi::CStr;
use std::os::raw::c_char;

use ffmpeg_sys_next as ff;

pub use encoders::Backend;
pub use log::install_log_bridge;
pub use probe::{EncoderProbe, ProbeReport, ProbeStatus, Resolved, probe_all};

/// Set to behave like a computer without a graphics chip (for testing). The capture crate reads it
/// too.
pub const NO_GPU_ENV: &str = "LUHAVE_NO_GPU";

/// Version and license of the FFmpeg libraries loaded at runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FfmpegInfo {
    /// FFmpeg release string, e.g. `n9.1-7-gb19b76de55`.
    pub version: String,
    /// libavcodec version as (major, minor, micro).
    pub avcodec: (u32, u32, u32),
    /// License string reported by libavcodec, e.g. `LGPL version 3 or later`.
    pub license: String,
}

/// Convert a static C string returned by FFmpeg. FFmpeg never returns null for the
/// functions used here, but guard anyway.
///
/// # Safety
/// `p` must be null or point to a NUL-terminated string valid for `'static`.
unsafe fn static_str(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: caller guarantees a valid NUL-terminated string.
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

fn split_version(v: u32) -> (u32, u32, u32) {
    (v >> 16, (v >> 8) & 0xff, v & 0xff)
}

/// Information about the FFmpeg build in use.
pub fn ffmpeg_info() -> FfmpegInfo {
    // SAFETY: these functions take no arguments, have no preconditions and return
    // pointers to static strings / plain integers.
    unsafe {
        FfmpegInfo {
            version: static_str(ff::av_version_info()),
            avcodec: split_version(ff::avcodec_version()),
            license: static_str(ff::avcodec_license()),
        }
    }
}

/// Whether the loaded FFmpeg is licensed in a way Luhave may redistribute alongside its
/// MIT/Apache code (LGPL, dynamically linked). A GPL or nonfree build must never ship.
pub fn is_redistributable_license(license: &str) -> bool {
    let l = license.to_ascii_lowercase();
    l.contains("lgpl") && !l.contains("nonfree")
}

/// Names of all video and audio encoders compiled into the loaded FFmpeg, sorted.
pub fn compiled_encoders() -> Vec<String> {
    let mut out = Vec::new();
    let mut opaque: *mut std::ffi::c_void = std::ptr::null_mut();
    loop {
        // SAFETY: `opaque` is the iteration state FFmpeg expects (starts null, FFmpeg
        // updates it); the returned pointer is a static codec descriptor or null.
        let codec = unsafe { ff::av_codec_iterate(&mut opaque) };
        if codec.is_null() {
            break;
        }
        // SAFETY: `codec` is non-null and points to a static AVCodec.
        unsafe {
            if ff::av_codec_is_encoder(codec) != 0 {
                let kind = (*codec).type_;
                if kind == ff::AVMediaType::AVMEDIA_TYPE_VIDEO
                    || kind == ff::AVMediaType::AVMEDIA_TYPE_AUDIO
                {
                    out.push(static_str((*codec).name));
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_and_reports_lgpl_build() {
        let info = ffmpeg_info();
        assert!(!info.version.is_empty());
        assert!(
            info.avcodec.0 >= 60,
            "unexpectedly old libavcodec: {info:?}"
        );
        assert!(
            is_redistributable_license(&info.license),
            "bundled FFmpeg must be LGPL: {}",
            info.license
        );
    }

    #[test]
    fn license_check() {
        assert!(is_redistributable_license("LGPL version 3 or later"));
        assert!(!is_redistributable_license("GPL version 2 or later"));
        assert!(!is_redistributable_license("nonfree and unredistributable"));
    }

    #[test]
    fn expected_encoders_are_compiled_in() {
        let enc = compiled_encoders();
        // Encoders the architecture relies on. (Compiled in ≠ usable on this GPU; the
        // runtime probe decides that.)
        for name in [
            "h264_nvenc",
            "hevc_nvenc",
            "h264_amf",
            "h264_qsv",
            #[cfg(windows)]
            "h264_mf",
            "libsvtav1",
            "aac",
        ] {
            if cfg!(not(windows)) && name.ends_with("_amf") {
                continue; // AMD cards use VA-API there
            }
            assert!(enc.iter().any(|e| e == name), "missing encoder {name}");
        }
        // GPL encoders must never be present.
        // OpenH264 would need Cisco's own binary for its patent license.
        for name in ["libx264", "libx265", "libopenh264"] {
            assert!(!enc.iter().any(|e| e == name), "{name}");
        }
    }
}
