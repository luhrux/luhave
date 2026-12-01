//! Resolution of the application's directories.
//!
//! Order of precedence:
//! 1. `LUHAVE_DATA_DIR` environment variable (tests, power users).
//! 2. Portable mode: a file named `portable` next to the executable → everything lives
//!    in `<exe dir>/data`.
//! 3. OS conventions (`%APPDATA%` / `%LOCALAPPDATA%` on Windows, XDG on Linux).

use std::path::{Path, PathBuf};

use directories::{ProjectDirs, UserDirs};

/// Environment variable that forces all app data into one directory.
pub const DATA_DIR_ENV: &str = "LUHAVE_DATA_DIR";
/// Marker file that enables portable mode when placed next to the executable.
pub const PORTABLE_MARKER: &str = "portable";

#[derive(Debug, thiserror::Error)]
pub enum PathsError {
    #[error("could not determine the user's home directory")]
    NoHomeDir,
    #[error("failed to create directory {path}: {source}")]
    CreateDir {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// All directories the application uses. Media directories are *defaults*; the user
/// can override them in settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    /// Settings file location (roaming on Windows).
    pub config_dir: PathBuf,
    /// Database, caches, thumbnails (local, non-roaming).
    pub data_dir: PathBuf,
    /// Rolling log files.
    pub log_dir: PathBuf,
    /// Thumbnail cache.
    pub thumbnail_dir: PathBuf,
    /// Default location for clips and recordings.
    pub default_clips_dir: PathBuf,
    /// Default location for screenshots.
    pub default_screenshots_dir: PathBuf,
    /// Whether portable mode or an explicit data dir override is active.
    pub self_contained: bool,
}

impl AppPaths {
    /// Resolve paths from the environment, portable marker, or OS conventions.
    pub fn resolve() -> Result<Self, PathsError> {
        if let Some(dir) = std::env::var_os(DATA_DIR_ENV).filter(|v| !v.is_empty()) {
            return Ok(Self::self_contained(PathBuf::from(dir)));
        }
        if let Some(exe_dir) = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            && exe_dir.join(PORTABLE_MARKER).is_file()
        {
            return Ok(Self::self_contained(exe_dir.join("data")));
        }
        Self::from_os()
    }

    /// Everything under a single root (portable mode / tests).
    pub fn self_contained(root: PathBuf) -> Self {
        Self {
            config_dir: root.join("config"),
            log_dir: root.join("logs"),
            thumbnail_dir: root.join("cache").join("thumbnails"),
            default_clips_dir: root.join("Clips"),
            default_screenshots_dir: root.join("Screenshots"),
            data_dir: root,
            self_contained: true,
        }
    }

    fn from_os() -> Result<Self, PathsError> {
        let project = ProjectDirs::from("", "", crate::APP_NAME).ok_or(PathsError::NoHomeDir)?;
        let user = UserDirs::new().ok_or(PathsError::NoHomeDir)?;
        let home = user.home_dir().to_path_buf();
        let videos = user
            .video_dir()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| home.join("Videos"));
        let pictures = user
            .picture_dir()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| home.join("Pictures"));
        let data_dir = project.data_local_dir().to_path_buf();
        Ok(Self {
            config_dir: project.config_dir().to_path_buf(),
            log_dir: data_dir.join("logs"),
            thumbnail_dir: data_dir.join("cache").join("thumbnails"),
            default_clips_dir: videos.join(crate::APP_NAME),
            default_screenshots_dir: pictures.join(crate::APP_NAME),
            data_dir,
            self_contained: false,
        })
    }

    /// Path of the settings file.
    pub fn settings_file(&self) -> PathBuf {
        self.config_dir.join("settings.toml")
    }

    /// Path of the library database.
    pub fn database_file(&self) -> PathBuf {
        self.data_dir.join("library.sqlite3")
    }

    /// Create the internal directories (not the media directories; those are created
    /// lazily when first written to, at whatever location the user configured).
    pub fn ensure_internal_dirs(&self) -> Result<(), PathsError> {
        for dir in [
            &self.config_dir,
            &self.data_dir,
            &self.log_dir,
            &self.thumbnail_dir,
        ] {
            std::fs::create_dir_all(dir).map_err(|source| PathsError::CreateDir {
                path: dir.clone(),
                source,
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_contained_layout() {
        let root = PathBuf::from("root");
        let p = AppPaths::self_contained(root.clone());
        assert_eq!(p.data_dir, root);
        assert_eq!(p.settings_file(), root.join("config").join("settings.toml"));
        assert_eq!(p.database_file(), root.join("library.sqlite3"));
        assert!(p.self_contained);
    }

    #[test]
    fn ensure_dirs_creates_everything() {
        let tmp = tempfile::tempdir().unwrap();
        let p = AppPaths::self_contained(tmp.path().join("x"));
        p.ensure_internal_dirs().unwrap();
        assert!(p.config_dir.is_dir());
        assert!(p.log_dir.is_dir());
        assert!(p.thumbnail_dir.is_dir());
    }

    #[test]
    fn os_paths_resolve() {
        // Must not fail on a normal developer/user machine.
        let p = AppPaths::from_os().unwrap();
        assert!(!p.self_contained);
        assert!(p.default_clips_dir.ends_with(crate::APP_NAME));
    }
}
