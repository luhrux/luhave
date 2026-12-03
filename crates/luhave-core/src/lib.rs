//! Shared, platform-neutral building blocks for Luhave.
//!
//! Anything platform-specific in here is limited to tiny, well-contained OS queries
//! (e.g. free disk space). Capture/audio/hotkey platform code lives in its own crates.

pub mod clock;
pub mod dialog;
pub mod paths;
#[cfg(target_os = "linux")]
pub mod portal;
pub mod storage;
pub mod time;
pub mod trash;

pub use paths::{AppPaths, PathsError};

/// Application name used for directories, window titles and logs.
pub const APP_NAME: &str = "Luhave";

/// Application version (workspace version).
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
