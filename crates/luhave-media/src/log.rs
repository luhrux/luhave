//! Route FFmpeg's own log output into `tracing` (target `ffmpeg`), so it ends up in
//! Luhave's log files instead of a console that release builds don't have.

use std::cell::RefCell;
use std::ffi::CStr;
use std::os::raw::{c_char, c_int, c_void};
use std::sync::Once;

use ffmpeg_sys_next as ff;

thread_local! {
    /// First FFmpeg error logged on this thread since the last [`take_first_error`].
    /// FFmpeg's error *codes* are often generic ("Unknown error occurred"); the log line
    /// usually names the real cause (e.g. a missing driver DLL).
    static FIRST_ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
}

thread_local! {
    /// While `Some`, warnings logged on this thread are collected (see `setup::check_settings`).
    static WARNINGS: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

pub(crate) fn start_collecting_warnings() {
    WARNINGS.with(|w| *w.borrow_mut() = Some(Vec::new()));
}

/// Stop collecting and return the distinct warnings logged on this thread.
pub(crate) fn take_warnings() -> Vec<String> {
    let mut v = WARNINGS.with(|w| w.borrow_mut().take()).unwrap_or_default();
    v.dedup();
    v
}

/// Clear the captured error for the current thread.
pub(crate) fn clear_first_error() {
    FIRST_ERROR.with(|e| e.borrow_mut().take());
}

/// Take the first FFmpeg error message logged on this thread since the last clear.
pub(crate) fn take_first_error() -> Option<String> {
    FIRST_ERROR.with(|e| e.borrow_mut().take())
}

/// How a `va_list` is passed: on 64-bit x86 outside Windows it is an array, which C passes as a pointer.
#[cfg(all(unix, target_arch = "x86_64"))]
type VaList = *mut ff::__va_list_tag;
#[cfg(not(all(unix, target_arch = "x86_64")))]
type VaList = ff::va_list;

unsafe extern "C" fn log_callback(avcl: *mut c_void, level: c_int, fmt: *const c_char, vl: VaList) {
    // Cheap filter first: FFmpeg is very chatty at info/verbose levels.
    if level > ff::AV_LOG_WARNING || fmt.is_null() {
        return;
    }
    let mut buf = [0 as c_char; 1024];
    let mut print_prefix: c_int = 1;
    // SAFETY: arguments are forwarded unchanged from FFmpeg; buf is writable for its length
    // and av_log_format_line2 always NUL-terminates.
    unsafe {
        ff::av_log_format_line2(
            avcl,
            level,
            fmt,
            vl,
            buf.as_mut_ptr(),
            buf.len() as c_int,
            &mut print_prefix,
        );
    }
    // SAFETY: NUL-terminated above.
    let line = unsafe { CStr::from_ptr(buf.as_ptr()) }.to_string_lossy();
    let line = line.trim_end();
    if line.is_empty() {
        return;
    }
    if level <= ff::AV_LOG_ERROR {
        // Strip the "[codec @ 0x...] " prefix for user-facing use.
        let msg = line
            .split_once("] ")
            .map_or(line, |(_, m)| m)
            .trim()
            .to_owned();
        FIRST_ERROR.with(|e| {
            let mut e = e.borrow_mut();
            if e.is_none() {
                *e = Some(msg);
            }
        });
        tracing::error!(target: "ffmpeg", "{line}");
    } else {
        WARNINGS.with(|w| {
            if let Some(list) = w.borrow_mut().as_mut() {
                let msg = line.split_once("] ").map_or(line, |(_, m)| m);
                list.push(msg.trim().to_owned());
            }
        });
        tracing::warn!(target: "ffmpeg", "{line}");
    }
}

/// Install the FFmpeg → tracing log bridge (idempotent).
pub fn install_log_bridge() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: the callback is a valid `extern "C"` fn that is thread-safe (it only
        // formats into a stack buffer and calls tracing).
        unsafe {
            ff::av_log_set_level(ff::AV_LOG_WARNING);
            ff::av_log_set_callback(Some(log_callback));
        }
    });
}
