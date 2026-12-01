//! Luhave's recording engine: wires capture, GPU conversion, encoding and muxing together
//! on dedicated threads. UI-agnostic; the app drives it through [`Recorder`].

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error(transparent)]
    Capture(#[from] luhave_capture::CaptureError),
    #[error(transparent)]
    Media(#[from] luhave_media::MediaError),
    #[error("{0}")]
    Invalid(String),
    #[error("internal error: {0}")]
    Internal(String),
}

pub type Result<T> = std::result::Result<T, EngineError>;

#[cfg(windows)]
mod recorder;
#[cfg(windows)]
pub use recorder::{Recorder, RecordingSpec, RecordingSummary};
