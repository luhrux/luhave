//! Instant replay: keeps the engine's replay buffer in line with the settings and saves
//! clips from it.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::recording::LIBRARY_CHANGED_EVENT;

pub const REPLAY_STATE_EVENT: &str = "replay-state";

#[derive(Clone, Serialize)]
pub struct SavedReplay {
    output: PathBuf,
    duration_secs: f64,
    bytes: u64,
    clip_id: Option<i64>,
}

#[cfg(windows)]
type Status = luhave_engine::ReplayStatus;
#[cfg(not(windows))]
type Status = ();

#[derive(Clone, Serialize)]
pub struct ReplayUiState {
    /// What the settings ask for.
    enabled: bool,
    /// Live buffer status (inactive while disabled, starting, or failed).
    status: Option<Status>,
    /// Why the buffer is not running although enabled (e.g. encoder unavailable).
    error: Option<String>,
    last_saved: Option<SavedReplay>,
    /// Encoder tests have not finished yet.
    waiting_for_encoders: bool,
    /// The buffer is set to run only in games, and none is running.
    waiting_for_game: bool,
}

/// The replay configuration currently running, to avoid needless restarts.
#[cfg(windows)]
#[derive(Clone, PartialEq)]
struct Applied {
    source: luhave_settings::CaptureSource,
    video: luhave_settings::VideoSettings,
    audio_encoding: luhave_settings::AudioEncoding,
    audio_sources: luhave_engine::AudioSettings,
    backend: luhave_media::Backend,
    secs: u32,
    max_bytes: usize,
}

#[derive(Default)]
struct Inner {
    #[cfg(windows)]
    applied: Option<Applied>,
    error: Option<String>,
    /// Not running because what it should record is not there; tried again until it is.
    source_missing: bool,
    last_saved: Option<SavedReplay>,
}

#[derive(Default)]
pub struct ReplayControl {
    inner: Mutex<Inner>,
    /// Serialises apply() calls (settings saves can come in quick succession).
    apply_lock: Mutex<()>,
}

impl ReplayControl {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }
}

pub fn ui_state(app: &AppHandle) -> ReplayUiState {
    let state = app.state::<crate::state::AppState>();
    let (enabled, only_in_games) = {
        let s = state.settings();
        (s.replay.enabled, crate::source::waits_for_game(&s))
    };
    let waiting_for_game = only_in_games && crate::games::current(app).is_none();
    let waiting_for_encoders = state.encoders().is_none();
    let ctl = app.state::<ReplayControl>();
    let inner = ctl.lock();
    #[cfg(windows)]
    let status = Some(app.state::<luhave_engine::Engine>().replay_status());
    #[cfg(not(windows))]
    let status = None;
    ReplayUiState {
        enabled,
        status,
        error: inner.error.clone(),
        last_saved: inner.last_saved.clone(),
        waiting_for_encoders,
        waiting_for_game,
    }
}

pub fn emit_state(app: &AppHandle) {
    if let Err(e) = app.emit(REPLAY_STATE_EVENT, ui_state(app)) {
        tracing::warn!(error = %e, "could not emit replay state");
    }
}

/// Apply the replay settings on a worker thread (start, restart or stop the buffer).
pub fn apply_async(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        apply(&app);
        emit_state(&app);
    });
}

#[cfg(not(windows))]
fn apply(app: &AppHandle) {
    let ctl = app.state::<ReplayControl>();
    ctl.lock().error = Some(
        "Instant replay is not implemented on this platform yet (Linux capture is planned).".into(),
    );
}

#[cfg(windows)]
fn apply(app: &AppHandle) {
    use luhave_media::Resolved;

    let ctl = app.state::<ReplayControl>();
    let _serial = ctl.apply_lock.lock().unwrap_or_else(|p| p.into_inner());
    let engine = app.state::<luhave_engine::Engine>();
    let state = app.state::<crate::state::AppState>();
    let settings = state.settings().clone();

    let stop = |ctl: &ReplayControl, error: Option<String>| {
        if let Err(e) = engine.stop_replay() {
            tracing::error!(error = %e, "stopping instant replay");
        }
        let mut i = ctl.lock();
        i.applied = None;
        i.error = error;
        i.source_missing = false;
    };

    // Nothing is recorded before the first-start setup is finished or skipped.
    if !settings.replay.enabled || !settings.general.first_run_complete {
        stop(&ctl, None);
        return;
    }
    let game = crate::games::current(app);
    if crate::source::waits_for_game(&settings) && game.is_none() {
        stop(&ctl, None);
        return;
    }
    let Some(report) = state.encoders() else {
        return; // called again when the encoder probe finishes
    };
    let Some(profile) = settings
        .profile(settings.replay_profile_id(game.as_ref().map(|g| g.key.as_str())))
        .cloned()
    else {
        stop(
            &ctl,
            Some(
                "The selected replay profile no longer exists. Choose one on the Recording page."
                    .into(),
            ),
        );
        return;
    };
    let backend = match report.resolve(profile.video.codec, profile.video.encoder) {
        Resolved::Ok { backend, .. } => backend,
        Resolved::Unavailable { reason } => {
            stop(
                &ctl,
                Some(format!(
                    "The encoder for \"{}\" is unavailable: {reason}",
                    profile.name
                )),
            );
            return;
        }
    };
    let audio_sources = crate::audio::engine_settings(&settings);
    engine.set_audio_settings(audio_sources.clone());
    let missing = |error: String| {
        stop(&ctl, Some(error));
        ctl.lock().source_missing = true;
    };
    let source = match crate::source::fixed(app, &settings.capture.source) {
        Ok(s) => s,
        Err(e) => return stop(&ctl, Some(e)),
    };
    let desired = Applied {
        source,
        video: profile.video.clone(),
        audio_encoding: profile.audio,
        audio_sources,
        backend,
        secs: settings.replay.duration_secs,
        max_bytes: settings.replay.max_memory_mb as usize * 1024 * 1024,
    };
    if ctl.lock().applied.as_ref() == Some(&desired) {
        return; // already running exactly like this
    }
    let target = match crate::source::resolve(app, &desired.source) {
        Ok(t) => t,
        Err(e) => return missing(format!("Instant replay is waiting. {e}")),
    };
    if let Err(e) = engine.stop_replay() {
        tracing::error!(error = %e, "stopping instant replay before restart");
    }
    let result = engine.start_replay(luhave_engine::ReplaySpec {
        target,
        profile,
        backend,
        duration_secs: desired.secs,
        max_memory_bytes: desired.max_bytes,
    });
    let mut i = ctl.lock();
    match result {
        Ok(()) => {
            i.applied = Some(desired);
            i.error = None;
            i.source_missing = false;
        }
        Err(e) => {
            tracing::error!(error = %e, "could not start instant replay");
            i.applied = None;
            i.error = Some(format!("Instant replay could not start: {e}"));
        }
    }
    drop(i);
    crate::audio::emit_state(app); // audio sources may have started or changed
}

/// What the replay buffer follows.
#[cfg(windows)]
pub fn source(app: &AppHandle) -> Option<luhave_settings::CaptureSource> {
    let ctl = app.state::<ReplayControl>();
    let inner = ctl.lock();
    inner.applied.as_ref().map(|a| a.source.clone())
}

/// The recorded window was closed or the display unplugged: start over as soon as it is back.
#[cfg(windows)]
pub fn source_gone(app: &AppHandle) {
    app.state::<ReplayControl>().lock().applied = None;
    apply(app);
    emit_state(app);
}

/// Start the buffer if it only waits for a display or window that is there now.
#[cfg(windows)]
pub fn retry_missing_source(app: &AppHandle) {
    if !app.state::<ReplayControl>().lock().source_missing {
        return;
    }
    let source = app
        .state::<crate::state::AppState>()
        .settings()
        .capture
        .source
        .clone();
    if crate::source::resolve(app, &source).is_ok() {
        apply(app);
        emit_state(app);
    }
}

#[tauri::command]
pub async fn replay_state(app: AppHandle) -> Result<ReplayUiState, String> {
    Ok(ui_state(&app))
}

/// Save the last `seconds` (default: the configured replay length) as a clip.
#[tauri::command]
pub async fn save_replay(app: AppHandle, seconds: Option<f64>) -> Result<ReplayUiState, String> {
    let worker = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || save_blocking(&worker, seconds))
        .await
        .map_err(|e| format!("internal error: {e}"))?;
    if result.is_ok() {
        let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
    }
    emit_state(&app);
    result.map(|()| ui_state(&app))
}

/// Hotkey path: save with the configured (full or short) length, give audible feedback, update the UI.
pub fn save_from_hotkey(app: &AppHandle, short: bool) {
    let app = app.clone();
    let secs = short.then(|| {
        let state = app.state::<crate::state::AppState>();
        f64::from(state.settings().replay.short_secs)
    });
    tauri::async_runtime::spawn_blocking(move || {
        let result = save_blocking(&app, secs);
        crate::hotkeys::feedback(
            &app,
            result
                .as_ref()
                .map(|()| "Clip saved")
                .map_err(String::as_str),
        );
        match &result {
            Ok(()) => {
                let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
            }
            Err(e) => {
                tracing::warn!(error = %e, "replay hotkey: save failed");
                app.state::<ReplayControl>().lock().error = Some(e.clone());
            }
        }
        emit_state(&app);
    });
}

#[cfg(not(windows))]
fn save_blocking(_app: &AppHandle, _seconds: Option<f64>) -> Result<(), String> {
    Err("Instant replay is not implemented on this platform yet.".into())
}

#[cfg(windows)]
fn save_blocking(app: &AppHandle, seconds: Option<f64>) -> Result<(), String> {
    use luhave_library::{ClipKind, NewClip};

    let state = app.state::<crate::state::AppState>();
    let settings = state.settings().clone();
    let secs = seconds.unwrap_or(f64::from(settings.replay.duration_secs));
    let dir = settings
        .storage
        .clips_dir
        .clone()
        .unwrap_or_else(|| state.paths.default_clips_dir.clone());
    let now = std::time::Instant::now();
    let began = std::time::Duration::try_from_secs_f64(secs)
        .ok()
        .and_then(|d| now.checked_sub(d))
        .unwrap_or(now);
    let game = crate::games::since(app, began);
    let stem = crate::games::clip_stem(game.as_ref(), "Replay");
    let output = crate::recording::unique_output(&dir, &stem);
    // The profile that filled the buffer; the current game may have its own.
    let codec = app
        .state::<ReplayControl>()
        .lock()
        .applied
        .as_ref()
        .map(|a| a.video.codec);
    let created_at_ms = luhave_core::time::unix_millis();

    let handle = app
        .state::<luhave_engine::Engine>()
        .save_replay(secs, output)
        .map_err(|e| format!("Could not save the replay: {e}"))?;
    let saved = handle
        .join()
        .map_err(|_| "The replay saver crashed.".to_string())?
        .map_err(|e| format!("Could not save the replay: {e}"))?;

    let codec = codec.map(|c| match c {
        luhave_settings::VideoCodec::H264 => "h264",
        luhave_settings::VideoCodec::Hevc => "hevc",
        luhave_settings::VideoCodec::Av1 => "av1",
    });
    let clip = NewClip {
        path: saved.output.clone(),
        title: saved
            .output
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Replay".into()),
        kind: ClipKind::Replay,
        game_id: game.and_then(|g| g.library_id(app)),
        created_at_ms,
        duration_ms: (saved.duration_secs * 1000.0).round() as i64,
        width: Some(saved.width),
        height: Some(saved.height),
        fps: Some(f64::from(saved.fps)),
        video_codec: codec.map(Into::into),
        encoder: Some(saved.encoder.into()),
        audio_tracks: saved.audio_tracks,
        size_bytes: std::fs::metadata(&saved.output)
            .map(|m| m.len())
            .unwrap_or(saved.bytes),
    };
    let registered = state
        .library()
        .and_then(|lib| lib.add_clip(&clip).map_err(|e| e.to_string()));
    let ctl = app.state::<ReplayControl>();
    let mut inner = ctl.lock();
    let record = |clip_id| SavedReplay {
        output: saved.output.clone(),
        duration_secs: saved.duration_secs,
        bytes: saved.bytes,
        clip_id,
    };
    match registered {
        Ok(id) => {
            inner.last_saved = Some(record(Some(id)));
            Ok(())
        }
        Err(e) => {
            inner.last_saved = Some(record(None));
            Err(format!(
                "The replay was saved to {}, but adding it to the library failed: {e}",
                saved.output.display()
            ))
        }
    }
}
