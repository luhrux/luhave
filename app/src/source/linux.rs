//! Linux: the user chooses the screen or window in a window of their desktop, and can end the
//! sharing at any time. Luhave cannot pick one itself, so the source in the settings is not used.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use luhave_capture::linux::Shared;
use luhave_capture::{CaptureError, Target};
use luhave_engine::Engine;
use luhave_settings::CaptureSource;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use super::SourceChoices;
use crate::state::AppState;

/// The desktop shows a sign while something is shared, so stop soon after nothing needs it.
const UNUSED_FOR: Duration = Duration::from_secs(5);

const NOT_CHOSEN: &str = "No screen or window was chosen. Press \u{201c}Choose\u{2026}\u{201d} on \
     the Recording page to let Luhave record one.";
const ENDED: &str = "The screen is not shared with Luhave any more. Press \u{201c}Choose\u{2026}\u{201d} on \
     the Recording page to share it again.";

/// Kept between starts.
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    /// Lets the desktop share the same again without asking, once.
    token: Option<String>,
    size: Option<(u32, u32)>,
}

#[derive(Default)]
struct Inner {
    target: Option<Target>,
    used: Option<Instant>,
    /// Why not to ask the user again until they want to record something themselves.
    refused: Option<String>,
}

#[derive(Default)]
pub struct Sharing {
    inner: Mutex<Inner>,
    /// Held while the user chooses, which can take minutes.
    asking: Mutex<()>,
}

impl Sharing {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// What is shared right now.
    fn current(&self) -> Option<Target> {
        let mut i = self.lock();
        let gone = match &i.target {
            Some(t) if t.exists() => {
                let t = t.clone();
                i.used = Some(Instant::now());
                return Some(t);
            }
            Some(_) => i.target.take(),
            None => return None,
        };
        i.refused.get_or_insert_with(|| ENDED.into());
        // Closing it waits for its thread.
        drop(i);
        drop(gone);
        None
    }

    fn set(&self, target: Target) {
        let mut i = self.lock();
        i.used = Some(Instant::now());
        i.refused = None;
        let old = i.target.replace(target);
        drop(i);
        drop(old);
    }
}

fn file(app: &AppHandle) -> PathBuf {
    let state = app.state::<AppState>();
    state.paths.data_dir.join("screen-sharing.json")
}

fn saved(app: &AppHandle) -> Saved {
    std::fs::read(file(app))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save(app: &AppHandle, s: &Saved) {
    let written = serde_json::to_vec(s)
        .map_err(std::io::Error::other)
        .and_then(|b| std::fs::write(file(app), b));
    if let Err(e) = written {
        tracing::warn!(error = %e, "the desktop will ask again next time what to share");
    }
}

/// Have the desktop share something; waits for the user. Only with `asking` locked.
fn ask(app: &AppHandle, token: Option<String>) -> Result<Target, String> {
    tracing::info!(
        again = token.is_some(),
        "asking the desktop to share a screen"
    );
    let shared = Shared::ask(token.as_deref());
    match shared {
        Ok(Shared { target, token }) => {
            let size = target.capture_size().ok();
            tracing::info!(?size, restorable = token.is_some(), "screen shared");
            save(app, &Saved { token, size });
            Ok(target)
        }
        Err(e) => {
            tracing::warn!(error = %e, "no screen shared");
            if token.is_some() {
                // It is used up.
                let size = saved(app).size;
                save(app, &Saved { token: None, size });
            }
            Err(match e {
                CaptureError::Cancelled => NOT_CHOSEN.into(),
                e => format!("The screen could not be shared: {e}"),
            })
        }
    }
}

/// The user is about to record something themselves, so they may be asked what.
pub fn wanted_by_user(app: &AppHandle) {
    let s = app.state::<Sharing>();
    s.current();
    s.lock().refused = None;
}

/// What is shared. If nothing is, this has the desktop ask the user and waits for that, but not
/// again after they declined.
pub fn resolve(app: &AppHandle, _source: &CaptureSource) -> Result<Target, String> {
    let s = app.state::<Sharing>();
    let known = || match s.current() {
        Some(t) => Some(Ok(t)),
        None => s.lock().refused.clone().map(Err),
    };
    if let Some(r) = known() {
        return r;
    }
    let _one = s.asking.lock().unwrap_or_else(|p| p.into_inner());
    // Somebody else may have asked in the meantime.
    if let Some(r) = known() {
        return r;
    }
    let result = ask(app, saved(app).token);
    match &result {
        Ok(t) => s.set(t.clone()),
        Err(e) => s.lock().refused = Some(e.clone()),
    }
    result
}

/// Let the user choose something else; what is being recorded goes on with that.
fn choose(app: &AppHandle) -> Result<(), String> {
    let s = app.state::<Sharing>();
    let _one = match s.asking.try_lock() {
        Ok(g) => g,
        Err(TryLockError::Poisoned(p)) => p.into_inner(),
        Err(TryLockError::WouldBlock) => {
            return Err("Your desktop is already asking what to share.".into());
        }
    };
    let new = match ask(app, None) {
        Ok(t) => t,
        // Changed their mind: what is shared already stays.
        Err(e) if e == NOT_CHOSEN && s.current().is_some() => return Ok(()),
        Err(e) => return Err(e),
    };
    let engine = app.state::<Engine>();
    for old in [engine.recording_target(), engine.replay_target()]
        .into_iter()
        .flatten()
        .filter(|t| *t != new)
    {
        engine
            .retarget(old, new.clone())
            .map_err(|e| format!("Could not go on with the new choice: {e}"))?;
    }
    s.set(new);
    crate::replay::retry_missing_source(app);
    Ok(())
}

#[tauri::command]
pub async fn choose_source(app: AppHandle) -> Result<(), String> {
    crate::clips::blocking(move || choose(&app)).await
}

/// Resolution of the largest connected screen.
pub fn screen_size(app: &AppHandle) -> Result<(u32, u32), String> {
    let area = |s: &(u32, u32)| u64::from(s.0) * u64::from(s.1);
    let monitors = || {
        let all = app.available_monitors().unwrap_or_default();
        all.into_iter()
            .map(|m| (m.size().width, m.size().height))
            .filter(|s| area(s) > 0)
            .max_by_key(area)
    };
    connected()
        .into_iter()
        .max_by_key(area)
        .or_else(monitors)
        .ok_or_else(|| "The size of the screen could not be found out.".into())
}

/// The connected screens' own resolutions, as the kernel lists them.
fn connected() -> Vec<(u32, u32)> {
    let Ok(dir) = std::fs::read_dir("/sys/class/drm") else {
        return Vec::new();
    };
    dir.flatten()
        .filter_map(|d| {
            let read = |f: &str| std::fs::read_to_string(d.path().join(f)).ok();
            (read("status")?.trim() == "connected").then(|| first_mode(&read("modes")?))?
        })
        .collect()
}

/// The first of the modes is the screen's own resolution; "i" at the end means interlaced.
fn first_mode(modes: &str) -> Option<(u32, u32)> {
    let (w, h) = modes.lines().next()?.trim().split_once('x')?;
    let h = h.trim_end_matches(|c: char| !c.is_ascii_digit());
    Some((w.parse().ok()?, h.parse().ok()?))
}

/// Size of what gets recorded; what was shared last while nothing is.
pub fn size(app: &AppHandle) -> Result<(u32, u32), String> {
    let target = app.state::<Sharing>().lock().target.clone();
    target
        .and_then(|t| t.capture_size().ok())
        .or_else(|| saved(app).size)
        .map_or_else(|| screen_size(app), Ok)
}

pub fn choices() -> Result<SourceChoices, String> {
    Ok(SourceChoices::default())
}

pub fn spawn_watcher(app: AppHandle) {
    let spawned = std::thread::Builder::new()
        .name("source-watcher".into())
        .spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(1));
                watch(&app);
            }
        });
    if let Err(e) = spawned {
        tracing::error!(error = %e, "could not start the source watcher");
    }
}

fn watch(app: &AppHandle) {
    let engine = app.state::<Engine>();
    let s = app.state::<Sharing>();
    let (recording, replay) = (engine.recording_target(), engine.replay_target());
    if recording.is_some() || replay.is_some() {
        s.current(); // in use, or noticed that it ended
    }
    if recording.is_some_and(|t| !t.exists()) {
        crate::recording::stop_because(
            app,
            "The recording was finished and saved because what it recorded is not shared any more \
             (the sharing was ended, or the window was closed).",
        );
    }
    if replay.is_some_and(|t| !t.exists()) {
        crate::replay::source_gone(app);
    }

    let mut i = s.lock();
    let unused = i.used.is_none_or(|t| t.elapsed() > UNUSED_FOR);
    let old = i.target.take_if(|_| unused);
    let shared = i.target.is_some();
    drop(i);
    if old.is_some() {
        tracing::info!("nothing is recorded; no longer sharing the screen");
    }
    drop(old);
    if shared {
        crate::replay::retry_missing_source(app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_kernels_screen_modes() {
        assert_eq!(first_mode("2560x1440\n1920x1080\n"), Some((2560, 1440)));
        assert_eq!(first_mode("1920x1080i\n"), Some((1920, 1080)));
        assert_eq!(first_mode(""), None);
    }
}
