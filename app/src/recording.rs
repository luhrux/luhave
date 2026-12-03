//! Manual recording: owns the active `Recorder`, exposes start/stop/state commands and
//! registers finished files in the clip library.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::state::AppState;

pub const RECORDING_STATE_EVENT: &str = "recording-state";
pub const LIBRARY_CHANGED_EVENT: &str = "library-changed";

#[cfg(windows)]
type Summary = luhave_engine::RecordingSummary;
#[cfg(not(windows))]
type Summary = ();

#[derive(Clone, Serialize)]
pub struct LastRecording {
    summary: Summary,
    /// Library id of the saved clip (None if registering it failed; see `error`).
    clip_id: Option<i64>,
}

#[derive(Clone, Serialize, Default)]
pub struct RecordingState {
    active: bool,
    paused: bool,
    /// Recorded so far, without pauses.
    recorded_ms: u64,
    output: Option<PathBuf>,
    encoder: Option<String>,
    profile_name: Option<String>,
    last: Option<LastRecording>,
    /// Last start/stop error, shown in the UI until the next attempt.
    error: Option<String>,
}

#[cfg(windows)]
struct Active {
    started_at_ms: i64,
    output: PathBuf,
    encoder: String,
    profile_name: String,
    codec: luhave_settings::VideoCodec,
    started: std::time::Instant,
    game: Option<crate::games::ClipGame>,
    source: luhave_settings::CaptureSource,
    /// Recorded before the last pause.
    recorded: std::time::Duration,
    /// Since when it has been recording again. `None` while paused.
    running_since: Option<std::time::Instant>,
}

#[cfg(windows)]
impl Active {
    fn recorded(&self) -> std::time::Duration {
        self.recorded
            + self
                .running_since
                .map_or_else(Default::default, |t| t.elapsed())
    }
}

#[derive(Default)]
struct Inner {
    #[cfg(windows)]
    active: Option<Active>,
    last: Option<LastRecording>,
    error: Option<String>,
}

#[derive(Default)]
pub struct RecordingSlot(Mutex<Inner>);

impl RecordingSlot {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    #[cfg(windows)]
    pub fn for_overlay(&self) -> Option<luhave_overlay::Recording> {
        self.lock()
            .active
            .as_ref()
            .map(|a| luhave_overlay::Recording {
                recorded: a.recorded,
                since: a.running_since,
            })
    }

    pub fn state(&self) -> RecordingState {
        let inner = self.lock();
        let mut s = RecordingState {
            last: inner.last.clone(),
            error: inner.error.clone(),
            ..Default::default()
        };
        #[cfg(windows)]
        if let Some(a) = &inner.active {
            s.active = true;
            s.paused = a.running_since.is_none();
            s.recorded_ms = a.recorded().as_millis() as u64;
            s.output = Some(a.output.clone());
            s.encoder = Some(a.encoder.clone());
            s.profile_name = Some(a.profile_name.clone());
        }
        s
    }
}

fn emit_state(app: &AppHandle) {
    crate::overlay::refresh(app);
    let state = app.state::<RecordingSlot>().state();
    if let Err(e) = app.emit(RECORDING_STATE_EVENT, state) {
        tracing::warn!(error = %e, "could not emit recording state");
    }
}

/// `dir/Recording 2026-12-01 20-15-30.mp4`, with a numeric suffix if that exists.
pub(crate) fn unique_output(dir: &Path, stem: &str) -> PathBuf {
    unique_file(dir, stem, "mp4")
}

pub(crate) fn unique_file(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.{ext}"));
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| dir.join(format!("{stem} ({n}).{ext}")))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

#[tauri::command]
pub async fn recording_state(slot: State<'_, RecordingSlot>) -> Result<RecordingState, String> {
    Ok(slot.state())
}

#[tauri::command]
pub async fn start_recording(app: AppHandle) -> Result<RecordingState, String> {
    let worker = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || start_blocking(&worker))
        .await
        .map_err(|e| format!("internal error: {e}"))?;
    {
        let slot = app.state::<RecordingSlot>();
        slot.lock().error = result.as_ref().err().cloned();
    }
    emit_state(&app);
    result.map(|()| app.state::<RecordingSlot>().state())
}

#[tauri::command]
pub async fn stop_recording(app: AppHandle) -> Result<RecordingState, String> {
    let worker = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || stop_blocking(&worker))
        .await
        .map_err(|e| format!("internal error: {e}"))?;
    {
        let slot = app.state::<RecordingSlot>();
        slot.lock().error = result.as_ref().err().cloned();
    }
    emit_state(&app);
    if result.is_ok() {
        let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
    }
    result.map(|()| app.state::<RecordingSlot>().state())
}

/// Hotkey path: start if idle, stop if recording; audible feedback and UI update.
pub fn toggle_from_hotkey(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let was_active = app.state::<RecordingSlot>().state().active;
        let result = if was_active {
            stop_blocking(&app)
        } else {
            start_blocking(&app)
        };
        let done = if was_active {
            "Recording saved"
        } else {
            "Recording started"
        };
        crate::hotkeys::feedback(&app, result.as_ref().map(|()| done).map_err(String::as_str));
        app.state::<RecordingSlot>().lock().error = result.as_ref().err().cloned();
        if was_active && result.is_ok() {
            let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
        }
        emit_state(&app);
    });
}

/// What the running recording follows.
#[cfg(windows)]
pub fn source(app: &AppHandle) -> Option<luhave_settings::CaptureSource> {
    let slot = app.state::<RecordingSlot>();
    let inner = slot.lock();
    inner.active.as_ref().map(|a| a.source.clone())
}

/// Finish the recording on Luhave's own account and tell the user why.
#[cfg(windows)]
pub fn stop_because(app: &AppHandle, reason: &str) {
    let result = stop_blocking(app);
    tracing::info!(reason, "recording stopped");
    let result = result.as_ref().map(|()| reason).map_err(String::as_str);
    crate::hotkeys::feedback(app, result);
    app.state::<AppState>()
        .push_notice(result.unwrap_or_else(|e| e).to_owned());
    crate::emit_notices(app);
    let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
    emit_state(app);
}

/// Pause the recording, or go on with it.
#[tauri::command]
pub async fn pause_recording(app: AppHandle, paused: bool) -> Result<RecordingState, String> {
    let worker = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || set_paused(&worker, Some(paused)))
        .await
        .map_err(|e| format!("internal error: {e}"))?;
    emit_state(&app);
    result.map(|()| app.state::<RecordingSlot>().state())
}

pub fn toggle_pause_from_hotkey(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let result = set_paused(&app, None);
        let done = if app.state::<RecordingSlot>().state().paused {
            "Recording paused"
        } else {
            "Recording again"
        };
        crate::hotkeys::feedback(&app, result.as_ref().map(|()| done).map_err(String::as_str));
        emit_state(&app);
    });
}

#[cfg(not(windows))]
fn set_paused(_app: &AppHandle, _paused: Option<bool>) -> Result<(), String> {
    Err("Nothing is recording.".into())
}

/// `None` = the other way round.
#[cfg(windows)]
fn set_paused(app: &AppHandle, paused: Option<bool>) -> Result<(), String> {
    let slot = app.state::<RecordingSlot>();
    let mut inner = slot.lock();
    let a = inner.active.as_mut().ok_or("Nothing is recording.")?;
    let paused = paused.unwrap_or(a.running_since.is_some());
    if paused == a.running_since.is_none() {
        return Ok(());
    }
    app.state::<luhave_engine::Engine>()
        .set_recording_paused(paused)
        .map_err(|e| format!("Could not pause the recording: {e}"))?;
    a.recorded = a.recorded();
    a.running_since = (!paused).then(std::time::Instant::now);
    Ok(())
}

/// Stop and finalise any active recording (used on application exit).
pub fn stop_on_exit(app: &AppHandle) {
    #[cfg(windows)]
    if app.state::<RecordingSlot>().lock().active.is_some() {
        tracing::info!("finishing active recording before exit");
        if let Err(e) = stop_blocking(app) {
            tracing::error!(error = %e, "could not finish recording on exit");
        }
    }
    #[cfg(not(windows))]
    let _ = app;
}

#[cfg(not(windows))]
fn start_blocking(_app: &AppHandle) -> Result<(), String> {
    Err("Recording is not implemented on this platform yet (Linux capture is planned).".into())
}

#[cfg(not(windows))]
fn stop_blocking(_app: &AppHandle) -> Result<(), String> {
    Err("Nothing is recording.".into())
}

#[cfg(windows)]
fn start_blocking(app: &AppHandle) -> Result<(), String> {
    use luhave_engine::RecordingSpec;
    use luhave_media::Resolved;

    let slot = app.state::<RecordingSlot>();
    // Hold the slot for the whole start so two clicks cannot start two recordings.
    let mut inner = slot.lock();
    if inner.active.is_some() {
        return Err("A recording is already running.".into());
    }
    let state = app.state::<AppState>();
    let settings = state.settings().clone();
    let game = crate::games::current(app);
    let profile = settings
        .profile(settings.recording_profile_id(game.as_ref().map(|g| g.key.as_str())))
        .cloned()
        .ok_or(
            "The selected recording profile no longer exists. Choose one on the Recording page.",
        )?;
    let report = state
        .encoders()
        .ok_or("Luhave is still testing the encoders on this computer. Try again in a moment.")?;
    let backend = match report.resolve(profile.video.codec, profile.video.encoder) {
        Resolved::Ok { backend, .. } => backend,
        Resolved::Unavailable { reason } => {
            return Err(format!(
                "The encoder for \"{}\" is unavailable: {reason}",
                profile.name
            ));
        }
    };
    let source = crate::source::fixed(app, &settings.capture.source)?;
    let target = crate::source::resolve(app, &source)?;
    let dir = settings
        .storage
        .clips_dir
        .clone()
        .unwrap_or_else(|| state.paths.default_clips_dir.clone());
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Cannot create the clips folder {}: {e}", dir.display()))?;
    let stem = crate::games::clip_stem(game.as_ref(), "Recording");
    let output = unique_output(&dir, &stem);

    // Shares the instant-replay encoder automatically when the profiles encode identically.
    app.state::<luhave_engine::Engine>()
        .start_recording(RecordingSpec {
            target,
            output: output.clone(),
            profile: profile.clone(),
            backend,
        })
        .map_err(|e| format!("Could not start recording: {e}"))?;
    let encoder = luhave_media::Backend::display_name(backend).to_owned();
    let started_at_ms = luhave_core::time::unix_millis();
    // Journal the file so it can be recovered if Luhave dies before the recording is stopped.
    app.state::<crate::recovery::Journal>()
        .add(crate::recovery::JournalEntry {
            output: output.clone(),
            started_at_ms,
            encoder: encoder.clone(),
            game: game.clone(),
        });
    inner.active = Some(Active {
        started_at_ms,
        output,
        encoder,
        profile_name: profile.name,
        codec: profile.video.codec,
        started: std::time::Instant::now(),
        game,
        source,
        recorded: Default::default(),
        running_since: Some(std::time::Instant::now()),
    });
    Ok(())
}

#[cfg(windows)]
fn stop_blocking(app: &AppHandle) -> Result<(), String> {
    use luhave_library::{ClipKind, NewClip};

    let slot = app.state::<RecordingSlot>();
    let active = slot.lock().active.take().ok_or("Nothing is recording.")?;
    let codec = match active.codec {
        luhave_settings::VideoCodec::H264 => "h264",
        luhave_settings::VideoCodec::Hevc => "hevc",
        luhave_settings::VideoCodec::Av1 => "av1",
    };
    let summary = app
        .state::<luhave_engine::Engine>()
        .stop_recording()
        .map_err(|e| format!("The recording did not finish cleanly: {e}"))?;

    // Started before the game: file it under the game that came during the recording.
    let game = active
        .game
        .or_else(|| crate::games::since(app, active.started));
    let size_bytes = std::fs::metadata(&summary.output)
        .map(|m| m.len())
        .unwrap_or(summary.bytes);
    let title = summary
        .output
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Recording".into());
    let clip = NewClip {
        path: summary.output.clone(),
        title,
        kind: ClipKind::Recording,
        game_id: game.and_then(|g| g.library_id(app)),
        created_at_ms: active.started_at_ms,
        // Exact media duration: frames / fps (constant frame rate).
        duration_ms: (summary.encoded_frames as f64 * 1000.0 / f64::from(summary.fps.max(1)))
            .round() as i64,
        width: Some(summary.width),
        height: Some(summary.height),
        fps: Some(f64::from(summary.fps)),
        video_codec: Some(codec.into()),
        encoder: Some(summary.encoder.into()),
        audio_tracks: summary.audio_tracks,
        size_bytes,
    };
    let state = app.state::<AppState>();
    let registered = state
        .library()
        .and_then(|lib| lib.add_clip(&clip).map_err(|e| e.to_string()));
    let mut inner = slot.lock();
    match registered {
        Ok(id) => {
            // Stopped and registered: nothing left to recover.
            app.state::<crate::recovery::Journal>()
                .remove(&summary.output);
            inner.last = Some(LastRecording {
                summary,
                clip_id: Some(id),
            });
            Ok(())
        }
        Err(e) => {
            tracing::error!(error = %e, "recording saved but not added to the library");
            let path = summary.output.display().to_string();
            inner.last = Some(LastRecording {
                summary,
                clip_id: None,
            });
            Err(format!(
                "The recording was saved to {path}, but adding it to the library failed: {e}"
            ))
        }
    }
}
