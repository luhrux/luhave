//! Audio capture for Luhave.
//!
//! Windows: WASAPI shared mode, loopback of the default output device ("system audio") and
//! the default microphone, converted by Windows to 48 kHz float stereo and timestamped with
//! the engine clock. Captured blocks go into a [`timeline::SampleTimeline`] per source.
//!
//! Game-only audio (per-process loopback) needs game detection and is not implemented yet.
//! Linux (PipeWire / PulseAudio) is planned.

pub mod timeline;
#[cfg(windows)]
mod wasapi;

#[cfg(windows)]
pub use wasapi::AudioSource;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourceKind {
    /// Everything played on the default output device.
    SystemLoopback,
    /// The default microphone.
    Microphone,
}

impl SourceKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::SystemLoopback => "system",
            Self::Microphone => "microphone",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceStatus {
    Starting,
    Running,
    Error(String),
    Stopped,
}
