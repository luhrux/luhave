#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    /// An FFmpeg call failed. `message` includes FFmpeg's own explanation when available.
    #[error("{context}: {message}")]
    Ffmpeg {
        context: &'static str,
        message: String,
    },
    /// The requested configuration cannot be honoured (never silently changed).
    #[error("{0}")]
    Unsupported(String),
}

pub type Result<T> = std::result::Result<T, MediaError>;

/// Build an FFmpeg error from a return code, preferring the first error FFmpeg logged on
/// this thread (it usually names the real cause).
pub(crate) fn ff_err(context: &'static str, code: i32) -> MediaError {
    let mut message = crate::ffi::err_string(code);
    if let Some(detail) = crate::log::take_first_error()
        && detail != message
    {
        message = format!("{detail} ({message})");
    }
    MediaError::Ffmpeg { context, message }
}

pub(crate) fn check(context: &'static str, code: i32) -> Result<i32> {
    if code < 0 {
        Err(ff_err(context, code))
    } else {
        crate::log::clear_first_error();
        Ok(code)
    }
}
