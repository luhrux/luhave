//! Audio capture for Luhave.
//!
//! Windows: WASAPI shared mode, loopback of an output device ("system audio") or of one program
//! (the game), and a microphone, converted by Windows to 48 kHz float stereo and timestamped with
//! the engine clock. Captured blocks go into a [`timeline::SampleTimeline`] per source.
//!
//! Linux: the same through PipeWire, without the game's own sound so far.

#[cfg(target_os = "linux")]
mod pipewire;
#[cfg(windows)]
mod process;
pub mod timeline;
#[cfg(windows)]
mod wasapi;

#[cfg(target_os = "linux")]
pub use self::pipewire::{AudioSource, Input, devices, feedback_sound};
#[cfg(windows)]
pub use wasapi::{AudioSource, Input, devices};

/// A sound device the user can choose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub default: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourceKind {
    /// Everything played on an output device.
    SystemLoopback,
    Microphone,
    /// The program being played.
    Game,
}

impl SourceKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::SystemLoopback => "system",
            Self::Microphone => "microphone",
            Self::Game => "game",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceStatus {
    Starting,
    Running,
    /// No game is running.
    Waiting,
    Error(String),
    Stopped,
}
