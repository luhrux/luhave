//! Process-wide application state shared by commands, the tray and window lifecycle.

use std::sync::{Mutex, MutexGuard};

use luhave_core::AppPaths;
use luhave_library::Library;
use luhave_settings::Settings;

pub struct AppState {
    pub paths: AppPaths,
    settings: Mutex<Settings>,
    /// Problems found while loading settings; shown once in the UI.
    pub load_warnings: Vec<String>,
    /// `Err` holds a user-facing message if the library database could not be opened.
    library: Result<Mutex<Library>, String>,
}

/// Lock a mutex, recovering the data if another thread panicked while holding it.
/// (The data here is plain configuration/handles; a poisoned lock must not take the
/// whole app down.)
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl AppState {
    pub fn new(
        paths: AppPaths,
        settings: Settings,
        load_warnings: Vec<String>,
        library: Result<Library, String>,
    ) -> Self {
        Self {
            paths,
            settings: Mutex::new(settings),
            load_warnings,
            library: library.map(Mutex::new),
        }
    }

    pub fn settings(&self) -> MutexGuard<'_, Settings> {
        lock(&self.settings)
    }

    pub fn library(&self) -> Result<MutexGuard<'_, Library>, String> {
        self.library.as_ref().map(lock).map_err(Clone::clone)
    }
}
