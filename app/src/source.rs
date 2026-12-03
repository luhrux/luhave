//! What gets recorded: finds the display or window the settings name, and keeps following it
//! when it goes away and comes back.

use luhave_settings::{CaptureSource, Settings};
use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::state::AppState;

#[derive(Serialize)]
pub struct DisplayChoice {
    id: String,
    name: String,
    width: u32,
    height: u32,
    primary: bool,
}

#[derive(Serialize)]
pub struct WindowChoice {
    executable: String,
    title: String,
}

#[derive(Serialize, Default)]
pub struct SourceChoices {
    displays: Vec<DisplayChoice>,
    windows: Vec<WindowChoice>,
}

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "linux")]
pub use linux::{Sharing, choices, resolve, screen_size, size, spawn_watcher, wanted_by_user};

/// A source without "whatever game is running": recordings and the replay buffer keep to the game
/// they began with.
pub fn fixed(app: &AppHandle, source: &CaptureSource) -> Result<CaptureSource, String> {
    // Without game detection there is no window of a game to keep to.
    if *source != CaptureSource::Game || !luhave_games::SUPPORTED {
        return Ok(source.clone());
    }
    let state = app.state::<AppState>();
    if !state.settings().games.enabled {
        return Err(
            "Luhave is set to record the game's window, but game detection is off. Turn it on \
             on the Games page, or choose something else to record."
                .into(),
        );
    }
    crate::games::current_executable(app)
        .map(|executable| CaptureSource::Window {
            executable,
            title: String::new(),
        })
        .ok_or_else(|| {
            "No game is running. Luhave is set to record the game's window; start a game, or \
             choose something else to record."
                .into()
        })
}

pub fn waits_for_game(settings: &Settings) -> bool {
    luhave_games::SUPPORTED
        && settings.games.enabled
        && (settings.games.replay_only_in_games || settings.capture.source == CaptureSource::Game)
}

#[cfg(windows)]
pub use win::{choices, resolve, screen_size, size, spawn_watcher, wanted_by_user};

#[cfg(windows)]
mod win {
    use std::time::{Duration, Instant};

    use luhave_capture::windows_wgc::{Window, displays};
    use luhave_capture::{Monitor, Target};
    use luhave_engine::Engine;

    use super::*;

    /// A window may be missing this long (games open a new one when the display mode changes)
    /// before its recording ends.
    const GONE_AFTER: Duration = Duration::from_secs(10);

    /// Windows worth offering or recording, with the program they belong to.
    fn windows() -> Result<Vec<(luhave_games::App, luhave_games::Window)>, String> {
        let own = std::process::id();
        let apps = luhave_games::scan().map_err(|e| e.to_string())?;
        Ok(apps
            .into_iter()
            .filter(|a| a.pid != own)
            .flat_map(|mut a| {
                let list = std::mem::take(&mut a.windows);
                list.into_iter().map(move |w| (a.clone(), w))
            })
            // Untitled windows are helpers, and the desktop is one of Explorer's windows.
            .filter(|(a, w)| {
                let desktop = w.title == "Program Manager"
                    && a.executable.eq_ignore_ascii_case("explorer.exe");
                !w.cloaked && !w.title.trim().is_empty() && !desktop
            })
            .collect())
    }

    pub fn choices() -> Result<SourceChoices, String> {
        let mut list: Vec<WindowChoice> = Vec::new();
        for (a, w) in windows()? {
            if !list
                .iter()
                .any(|c| c.executable == a.executable && c.title == w.title)
            {
                list.push(WindowChoice {
                    executable: a.executable,
                    title: w.title,
                });
            }
        }
        list.sort_by_key(|w| w.title.to_lowercase());
        Ok(SourceChoices {
            displays: displays()
                .into_iter()
                .map(|d| DisplayChoice {
                    id: d.id,
                    name: d.name,
                    width: d.width,
                    height: d.height,
                    primary: d.primary,
                })
                .collect(),
            windows: list,
        })
    }

    /// The display or window `source` stands for right now. Never another one: if it is not
    /// there, this says so.
    pub fn resolve(app: &AppHandle, source: &CaptureSource) -> Result<Target, String> {
        match fixed(app, source)? {
            CaptureSource::MainDisplay | CaptureSource::Game => {
                Ok(Target::Monitor(Monitor::primary()))
            }
            CaptureSource::Display { id, name } => displays()
                .into_iter()
                .find(|d| d.id == id)
                .map(|d| Target::Monitor(d.monitor))
                .ok_or_else(|| format!("The screen \u{201c}{name}\u{201d} is not connected.")),
            CaptureSource::Window { executable, title } => {
                let mut mine = windows()?;
                mine.retain(|(a, _)| a.executable.eq_ignore_ascii_case(&executable));
                let name = if title.is_empty() {
                    &executable
                } else {
                    &title
                };
                // Titles change while a program runs; its largest window is the next best guess.
                let best = mine
                    .iter()
                    .max_by_key(|(_, w)| (w.title == title, w.area))
                    .ok_or_else(|| format!("The window \u{201c}{name}\u{201d} is not open."))?;
                if best.1.area == 0 {
                    return Err(format!("The window \u{201c}{name}\u{201d} is minimised."));
                }
                Ok(Target::Window(Window::new(best.1.handle, best.0.pid)))
            }
        }
    }

    /// Windows does not ask the user what to share.
    pub fn wanted_by_user(_app: &AppHandle) {}

    /// Size of what gets recorded; the main display's while that is not there.
    pub fn size(app: &AppHandle) -> Result<(u32, u32), String> {
        let source = app.state::<AppState>().settings().capture.source.clone();
        resolve(app, &source)
            .ok()
            .and_then(|t| t.capture_size().ok())
            .map_or_else(
                || Monitor::primary().capture_size().map_err(|e| e.to_string()),
                Ok,
            )
    }

    /// Size of the chosen screen, or of the main one if a window or game is recorded.
    pub fn screen_size(app: &AppHandle) -> Result<(u32, u32), String> {
        let source = app.state::<AppState>().settings().capture.source.clone();
        match source {
            CaptureSource::MainDisplay | CaptureSource::Display { .. } => size(app),
            CaptureSource::Game | CaptureSource::Window { .. } => {
                Monitor::primary().capture_size().map_err(|e| e.to_string())
            }
        }
    }

    /// Whether `target` is still the right one. An open window stays, even if another one of the
    /// same program would be a better match now.
    fn still_right(app: &AppHandle, source: &CaptureSource, target: Target) -> bool {
        target.exists()
            && match target {
                Target::Window(_) => true,
                Target::Monitor(_) => resolve(app, source) == Ok(target),
            }
    }

    /// Follow `source` after its window was replaced or the displays changed. Returns false
    /// while it is gone.
    fn follow(app: &AppHandle, source: &CaptureSource, target: Target) -> bool {
        if still_right(app, source, target) {
            return true;
        }
        let Ok(new) = resolve(app, source) else {
            return target.exists();
        };
        if new == target {
            return true;
        }
        match app.state::<Engine>().retarget(target, new) {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!(error = %e, "could not go on with another window");
                false
            }
        }
    }

    pub fn spawn_watcher(app: AppHandle) {
        let spawned = std::thread::Builder::new()
            .name("source-watcher".into())
            .spawn(move || {
                let mut recording_gone: Option<Instant> = None;
                let mut replay_gone: Option<Instant> = None;
                loop {
                    std::thread::sleep(Duration::from_secs(1));
                    let engine = app.state::<Engine>();

                    let recording = engine
                        .recording_target()
                        .zip(crate::recording::source(&app));
                    let here = recording.is_none_or(|(t, s)| follow(&app, &s, t));
                    recording_gone = (!here).then(|| recording_gone.unwrap_or_else(Instant::now));
                    if recording_gone.is_some_and(|t| t.elapsed() > GONE_AFTER) {
                        recording_gone = None;
                        crate::recording::stop_because(
                            &app,
                            "The recording was finished and saved because what it recorded is gone \
                             (the window was closed or the screen was unplugged).",
                        );
                    }

                    let replay = engine.replay_target().zip(crate::replay::source(&app));
                    let here = replay.is_none_or(|(t, s)| follow(&app, &s, t));
                    replay_gone = (!here).then(|| replay_gone.unwrap_or_else(Instant::now));
                    if replay_gone.is_some_and(|t| t.elapsed() > GONE_AFTER) {
                        replay_gone = None;
                        crate::replay::source_gone(&app);
                    }
                    crate::replay::retry_missing_source(&app);
                }
            });
        if let Err(e) = spawned {
            tracing::error!(error = %e, "could not start the source watcher");
        }
    }
}

/// Displays and windows the user can choose from.
#[tauri::command]
pub async fn capture_sources() -> Result<SourceChoices, String> {
    crate::clips::blocking(choices).await
}
