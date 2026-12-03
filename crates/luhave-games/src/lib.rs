//! Game detection.
//!
//! Only public window and process *names* are read: the same information Task Manager shows.
//! No process memory is read or written, nothing is injected and no game file is changed.
//!
//! [`scan`] lists programs with a window (platform code), [`Classifier`] decides which of them
//! are games, and [`Tracker`] decides which one is the current game. The last two are pure
//! logic and tested without any game.

mod classify;
mod tracker;
#[cfg(windows)]
mod win;

use std::path::PathBuf;

use serde::Serialize;

pub use classify::{Classifier, UserRule, executable_key};
pub use tracker::Tracker;

/// A running program that has at least one window the user could see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    pub pid: u32,
    /// File name, e.g. `cs2.exe`.
    pub executable: String,
    /// Full path. `None` when the system refused to tell.
    pub path: Option<PathBuf>,
    pub windows: Vec<Window>,
    pub foreground: bool,
}

impl App {
    /// Whether all its windows are hidden by the system.
    pub fn cloaked(&self) -> bool {
        self.windows.iter().all(|w| w.cloaked)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    /// Numeric value of the window handle.
    pub handle: isize,
    pub title: String,
    /// In pixels; 0 while minimised.
    pub area: i64,
    /// Hidden by the system (suspended store apps, other virtual desktops).
    pub cloaked: bool,
}

/// How a program was recognised.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// A rule of the user.
    Manual,
    /// In the built-in list.
    Known,
    /// Installed in a game store's library folder.
    Library,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Game {
    /// Stable identity used by rules and the clip library.
    pub key: String,
    pub name: String,
    pub source: Source,
    pub executable: String,
    pub pid: u32,
    pub foreground: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    #[error("Game detection is not implemented on this platform yet.")]
    Unsupported,
    #[error("Could not list the open windows: {0}")]
    System(String),
}

/// Whether [`scan`] works on this platform.
pub const SUPPORTED: bool = cfg!(windows);

/// List the programs that have a window right now.
pub fn scan() -> Result<Vec<App>, ScanError> {
    #[cfg(windows)]
    return win::scan();
    #[cfg(not(windows))]
    Err(ScanError::Unsupported)
}
