//! Luhave's capture engine: one shared display capture feeds encoder *lanes*; each lane's
//! packets go to sinks (the instant-replay ring, a recording file, or both). UI-agnostic;
//! the app drives it through [`Engine`].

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

pub mod ring;

#[cfg(windows)]
mod audio;
#[cfg(windows)]
mod convert;
#[cfg(windows)]
mod engine;
#[cfg(windows)]
mod lane;
#[cfg(windows)]
mod packet;
#[cfg(windows)]
mod pause;
#[cfg(windows)]
mod sinks;

#[cfg(windows)]
pub use audio::{AudioSettings, AudioSourceStatus, DeviceSettings};
#[cfg(windows)]
pub use engine::{Engine, RecordingSpec, RecordingSummary, ReplaySaved, ReplaySpec, ReplayStatus};
#[cfg(windows)]
pub use luhave_capture::Target;
