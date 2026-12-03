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

mod audio;
#[cfg_attr(target_os = "linux", path = "convert_linux.rs")]
mod convert;
mod engine;
mod lane;
mod packet;
mod pause;
mod sinks;

pub use audio::{AudioSettings, AudioSourceStatus, DeviceSettings};
pub use engine::{Engine, RecordingSpec, RecordingSummary, ReplaySaved, ReplaySpec, ReplayStatus};
pub use luhave_capture::Target;
