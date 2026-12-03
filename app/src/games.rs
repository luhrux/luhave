//! Watches which game is running (see `luhave-games`: names only, no access to the game itself),
//! tells the UI, and provides the game and profile that replays and recordings use.

use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use luhave_games::{App, Classifier, Game, Tracker, UserRule, executable_key};
use luhave_settings::Settings;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_dialog::DialogExt;

use crate::state::AppState;

pub const GAMES_STATE_EVENT: &str = "games-state";
const SCAN_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Inner {
    tracker: Tracker,
    error: Option<String>,
    wake: Option<Sender<()>>,
}

#[derive(Default)]
pub struct GameWatcher(Mutex<Inner>);

impl GameWatcher {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// The game a clip is filed under.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipGame {
    pub key: String,
    pub name: String,
}

impl From<&Game> for ClipGame {
    fn from(g: &Game) -> Self {
        Self {
            key: g.key.clone(),
            name: g.name.clone(),
        }
    }
}

impl ClipGame {
    /// Library id of this game, registering it on first use. A failure only costs the clip its
    /// game, never the clip.
    pub fn library_id(&self, app: &AppHandle) -> Option<i64> {
        let now = luhave_core::time::unix_millis();
        let state = app.state::<AppState>();
        let id = state.library().and_then(|l| {
            l.upsert_game(&self.name, &self.key, now)
                .map_err(|e| e.to_string())
        });
        id.inspect_err(|e| tracing::warn!(error = %e, game = %self.name, "could not file the clip under its game"))
            .ok()
    }
}

/// `Replay 2026-12-01 20-15-30`, with the game in front when there is one.
pub fn clip_stem(game: Option<&ClipGame>, kind: &str) -> String {
    let stamp = luhave_core::time::LocalTime::now().file_stamp();
    match game {
        Some(g) => {
            let name = crate::profiles::safe_name(&g.name, "Game");
            let name: String = name.chars().take(80).collect();
            format!("{} {kind} {stamp}", name.trim_end())
        }
        None => format!("{kind} {stamp}"),
    }
}

pub fn current(app: &AppHandle) -> Option<ClipGame> {
    app.state::<GameWatcher>()
        .lock()
        .tracker
        .current()
        .map(Into::into)
}

/// Program file name of the current game.
pub fn current_executable(app: &AppHandle) -> Option<String> {
    let watcher = app.state::<GameWatcher>();
    let i = watcher.lock();
    i.tracker.current().map(|g| g.executable.clone())
}

/// Process id of the current game.
#[cfg(windows)]
fn current_pid(app: &AppHandle) -> Option<u32> {
    let watcher = app.state::<GameWatcher>();
    let i = watcher.lock();
    i.tracker.current().map(|g| g.pid)
}

/// The game of a clip that began at `since`, even if it was closed in the meantime.
pub fn since(app: &AppHandle, since: Instant) -> Option<ClipGame> {
    app.state::<GameWatcher>()
        .lock()
        .tracker
        .game_since(since)
        .map(Into::into)
}

#[derive(Serialize, Clone)]
pub struct GamesUiState {
    supported: bool,
    current: Option<Game>,
    running: Vec<Game>,
    error: Option<String>,
    /// Profiles in use right now, with the current game's own choices applied.
    replay_profile_id: String,
    recording_profile_id: String,
}

fn ui_state(app: &AppHandle) -> GamesUiState {
    let settings = app.state::<AppState>().settings().clone();
    let watcher = app.state::<GameWatcher>();
    let i = watcher.lock();
    let current = i.tracker.current().cloned();
    let key = current.as_ref().map(|g| g.key.as_str());
    GamesUiState {
        supported: luhave_games::SUPPORTED,
        replay_profile_id: settings.replay_profile_id(key).to_owned(),
        recording_profile_id: settings.recording_profile_id(key).to_owned(),
        current,
        running: i.tracker.running().cloned().collect(),
        error: i.error.clone(),
    }
}

fn emit_state(app: &AppHandle) {
    if let Err(e) = app.emit(GAMES_STATE_EVENT, ui_state(app)) {
        tracing::warn!(error = %e, "could not emit games state");
    }
}

/// Look again now, with the latest settings.
pub fn settings_changed(app: &AppHandle) {
    if let Some(tx) = &app.state::<GameWatcher>().lock().wake {
        let _ = tx.send(());
    }
}

fn user_rule(settings: &Settings, key: &str) -> Option<UserRule> {
    let r = settings.games.rule(key)?;
    Some(if r.excluded {
        UserRule::Excluded
    } else {
        UserRule::Game {
            name: r.name.clone(),
        }
    })
}

/// One scan. Returns whether anything the rest of the app cares about changed.
fn scan(app: &AppHandle, classifier: &mut Classifier, reset: bool) -> bool {
    let settings = app.state::<AppState>().settings().clone();
    let watcher = app.state::<GameWatcher>();
    if !settings.games.enabled {
        let mut i = watcher.lock();
        i.error = None;
        return i.tracker.clear();
    }
    match luhave_games::scan() {
        Ok(apps) => {
            let games = classifier.games(&apps, &|k| user_rule(&settings, k));
            let mut i = watcher.lock();
            let before = i.tracker.current().map(|g| g.key.clone());
            if reset {
                // Rules changed: what was a game a moment ago may not be one any more.
                i.tracker.clear();
            }
            let recovered = i.error.take().is_some();
            let changed = i.tracker.update(games, Instant::now());
            let now = i.tracker.current();
            if before.as_ref() != now.map(|g| &g.key) {
                match now {
                    Some(g) => tracing::info!(game = %g.name, exe = %g.executable, "current game"),
                    None => tracing::info!("no game running"),
                }
            }
            changed || recovered
        }
        Err(e) => {
            let e = e.to_string();
            let mut i = watcher.lock();
            if i.error.as_ref() == Some(&e) {
                return false;
            }
            tracing::warn!(error = %e, "game detection");
            i.error = Some(e);
            true
        }
    }
}

pub fn spawn(app: AppHandle) {
    if !luhave_games::SUPPORTED {
        return;
    }
    let (tx, rx) = mpsc::channel();
    app.state::<GameWatcher>().lock().wake = Some(tx);
    let spawned = std::thread::Builder::new()
        .name("game-watcher".into())
        .spawn(move || {
            let mut classifier = Classifier::default();
            let mut woken = false;
            loop {
                let changed = scan(&app, &mut classifier, woken);
                #[cfg(windows)]
                app.state::<luhave_engine::Engine>()
                    .set_game(current_pid(&app));
                if changed || woken {
                    emit_state(&app);
                    crate::replay::apply_async(&app);
                }
                let enabled = app.state::<AppState>().settings().games.enabled;
                woken = if enabled {
                    match rx.recv_timeout(SCAN_INTERVAL) {
                        Ok(()) => true,
                        Err(RecvTimeoutError::Timeout) => false,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                } else {
                    // Turned off: nothing to do until the settings change.
                    if rx.recv().is_err() {
                        return;
                    }
                    true
                };
                while rx.try_recv().is_ok() {}
            }
        });
    if let Err(e) = spawned {
        tracing::error!(error = %e, "could not start game detection");
    }
}

#[tauri::command]
pub async fn games_state(app: AppHandle) -> Result<GamesUiState, String> {
    Ok(ui_state(&app))
}

/// A program the user can add as a game.
#[derive(Serialize)]
pub struct Candidate {
    key: String,
    executable: String,
    title: String,
}

/// Title for a program without a useful one: its file name without the extension.
fn stem(executable: &str) -> String {
    let s = executable.rsplit_once('.').map_or(executable, |(s, _)| s);
    s.to_owned()
}

fn title(a: &App) -> Option<String> {
    let mut titles = a.windows.iter().map(|w| w.title.clone());
    titles.find(|t| !t.trim().is_empty())
}

fn candidates(apps: Vec<App>, own_pid: u32) -> Vec<Candidate> {
    let mut out: Vec<Candidate> = Vec::new();
    for a in apps {
        let key = executable_key(&a.executable);
        let Some(title) = title(&a) else {
            continue;
        };
        // The desktop itself belongs to explorer.exe.
        if a.cloaked()
            || key == "explorer.exe"
            || a.pid == own_pid
            || out.iter().any(|c| c.key == key)
        {
            continue;
        }
        out.push(Candidate {
            key,
            executable: a.executable,
            title,
        });
    }
    out.sort_by_key(|c| c.key.clone());
    out
}

/// Programs with a window, for "Add a game".
#[tauri::command]
pub async fn running_programs() -> Result<Vec<Candidate>, String> {
    let apps = crate::profiles::blocking(luhave_games::scan).await?;
    Ok(candidates(
        apps.map_err(|e| e.to_string())?,
        std::process::id(),
    ))
}

/// Ask for a game's program file. `None` if the user cancelled.
#[tauri::command]
pub async fn pick_game(window: tauri::WebviewWindow) -> Result<Option<Candidate>, String> {
    crate::profiles::blocking(move || {
        let mut dialog = window
            .dialog()
            .file()
            .set_parent(&window)
            .set_title("Choose the game's program file");
        if cfg!(windows) {
            dialog = dialog.add_filter("Programs", &["exe"]);
        }
        let Some(picked) = dialog.blocking_pick_file() else {
            return Ok(None);
        };
        let path: PathBuf = picked.into_path().map_err(|e| e.to_string())?;
        let executable = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or("That is not a program file.")?;
        Ok(Some(Candidate {
            key: executable_key(&executable),
            title: stem(&executable),
            executable,
        }))
    })
    .await?
}

/// Games that have clips, for the filter on the Clips page.
#[tauri::command]
pub async fn library_games(app: AppHandle) -> Result<Vec<luhave_library::Game>, String> {
    let state = app.state::<AppState>();
    state
        .library()
        .and_then(|l| l.games_with_clips().map_err(|e| e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_names_contain_the_game_safely() {
        let g = ClipGame {
            key: "x".into(),
            name: "Tom Clancy's: R6/Siege".into(),
        };
        let s = clip_stem(Some(&g), "Replay");
        assert!(s.starts_with("Tom Clancy's- R6-Siege Replay 2"), "{s}");
        assert!(clip_stem(None, "Recording").starts_with("Recording 2"));
    }

    #[test]
    fn picker_skips_hidden_untitled_and_own_windows() {
        let app = |pid, exe: &str, title: &str, cloaked| App {
            pid,
            executable: exe.into(),
            path: None,
            windows: ["", title]
                .map(|t| luhave_games::Window {
                    handle: 0,
                    title: t.into(),
                    area: 1,
                    cloaked,
                })
                .into(),
            foreground: false,
        };
        let list = candidates(
            vec![
                app(1, "B.exe", "Bee", false),
                app(2, "b.exe", "Bee 2", false),
                app(3, "a.exe", "", false),
                app(4, "c.exe", "Cloaked", true),
                app(5, "luhave.exe", "Luhave", false),
            ],
            5,
        );
        assert_eq!(list.len(), 1);
        assert_eq!(
            (list[0].key.as_str(), list[0].title.as_str()),
            ("b.exe", "Bee")
        );
    }
}
