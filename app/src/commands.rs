//! IPC commands invoked by the UI. All are `async` so Tauri runs them off the main
//! (event-loop) thread; none of them touch capture-critical threads.

use std::path::PathBuf;

use luhave_library::{ClipPage, ClipQuery};
use luhave_settings::{RecordingProfile, Settings, SizeEstimate, ValidationIssue};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State, WebviewWindow};
use tauri_plugin_opener::OpenerExt;

use crate::state::AppState;

/// Error shape returned to the UI: a message plus per-field validation issues.
#[derive(Debug, Serialize)]
pub struct CmdError {
    message: String,
    issues: Vec<ValidationIssue>,
}

impl CmdError {
    fn msg(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            issues: Vec::new(),
        }
    }
}

impl From<luhave_library::LibraryError> for CmdError {
    fn from(e: luhave_library::LibraryError) -> Self {
        tracing::error!(error = %e, "library error");
        Self::msg(e.to_string())
    }
}

impl From<luhave_settings::SettingsError> for CmdError {
    fn from(e: luhave_settings::SettingsError) -> Self {
        match e {
            luhave_settings::SettingsError::Invalid(issues) => Self {
                message: "Some settings are invalid; fix the highlighted fields.".into(),
                issues,
            },
            other => {
                tracing::error!(error = %other, "settings error");
                Self::msg(other.to_string())
            }
        }
    }
}

type CmdResult<T> = Result<T, CmdError>;

#[derive(Serialize)]
pub struct PathsInfo {
    config_dir: PathBuf,
    data_dir: PathBuf,
    log_dir: PathBuf,
    default_clips_dir: PathBuf,
    default_screenshots_dir: PathBuf,
    portable: bool,
}

#[derive(Serialize)]
pub struct Bootstrap {
    settings: Settings,
    warnings: Vec<String>,
    paths: PathsInfo,
    version: &'static str,
    os: String,
    /// Whether the "Help me buy a fursuit" button has a page to open.
    support_page: bool,
    /// Linux: runs from one file, which Luhave can put into the applications menu.
    appimage: bool,
}

/// Initial data for the UI. Also reveals the window: it is created hidden so the
/// user never sees an unstyled flash before the UI has rendered.
#[tauri::command]
pub async fn bootstrap(window: WebviewWindow, state: State<'_, AppState>) -> CmdResult<Bootstrap> {
    let p = &state.paths;
    let mut warnings = state.load_warnings.clone();
    if let Err(e) = state.library() {
        warnings.push(format!("The clip library could not be opened: {e}"));
    }
    let out = Bootstrap {
        settings: state.settings().clone(),
        warnings,
        paths: PathsInfo {
            config_dir: p.config_dir.clone(),
            data_dir: p.data_dir.clone(),
            log_dir: p.log_dir.clone(),
            default_clips_dir: p.default_clips_dir.clone(),
            default_screenshots_dir: p.default_screenshots_dir.clone(),
            portable: p.self_contained,
        },
        version: luhave_core::APP_VERSION,
        os: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        support_page: SUPPORT_URL.is_some_and(|u| u.starts_with("https://")),
        #[cfg(target_os = "linux")]
        appimage: crate::menu_entry::appimage(tauri::Manager::app_handle(&window)).is_some(),
        #[cfg(not(target_os = "linux"))]
        appimage: false,
    };
    if let Err(e) = window.show().and_then(|()| window.set_focus()) {
        tracing::warn!(error = %e, "could not show main window");
    }
    Ok(out)
}

/// Validate, persist and apply new settings. On validation failure nothing is saved and
/// the issues are returned for the UI to highlight.
#[tauri::command]
pub async fn save_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: Settings,
) -> CmdResult<Settings> {
    luhave_settings::save(&state.paths.settings_file(), &settings)?;
    crate::apply_window_theme(&app, &settings);
    *state.settings() = settings.clone();
    // Audio sources for consumers started from now on.
    crate::audio::apply(&app);
    // Start/stop/restart the replay buffer if its settings changed (no-op otherwise).
    crate::replay::apply_async(&app);
    crate::games::settings_changed(&app);
    crate::overlay::refresh(&app);
    #[cfg(target_os = "linux")]
    crate::menu_entry::apply(&app);
    // Re-register global shortcuts (fast; done on a worker so the UI never waits on it).
    let hk_app = app.clone();
    tauri::async_runtime::spawn_blocking(move || crate::hotkeys::apply(&hk_app));
    tracing::debug!("settings saved");
    Ok(settings)
}

#[derive(Serialize)]
pub struct StorageInfo {
    path: PathBuf,
    available_bytes: Option<u64>,
    total_bytes: Option<u64>,
}

#[tauri::command]
pub async fn storage_info(path: PathBuf) -> CmdResult<StorageInfo> {
    match luhave_core::storage::disk_space(&path) {
        Ok(s) => Ok(StorageInfo {
            path,
            available_bytes: Some(s.available),
            total_bytes: Some(s.total),
        }),
        Err(e) => {
            tracing::warn!(error = %e, path = %path.display(), "disk space query failed");
            Ok(StorageInfo {
                path,
                available_bytes: None,
                total_bytes: None,
            })
        }
    }
}

#[derive(Serialize)]
pub struct LibraryStats {
    clip_count: u64,
    total_bytes: u64,
}

#[tauri::command]
pub async fn library_stats(state: State<'_, AppState>) -> CmdResult<LibraryStats> {
    let (clip_count, total_bytes) = state.library().map_err(CmdError::msg)?.stats()?;
    Ok(LibraryStats {
        clip_count,
        total_bytes,
    })
}

#[tauri::command]
pub async fn list_clips(state: State<'_, AppState>, query: ClipQuery) -> CmdResult<ClipPage> {
    Ok(state.library().map_err(CmdError::msg)?.list_clips(&query)?)
}

#[derive(Serialize)]
pub struct DurationEstimate {
    seconds: u64,
    estimate: SizeEstimate,
}

#[tauri::command]
pub async fn size_estimates(
    profile: RecordingProfile,
    audio_tracks: u32,
) -> CmdResult<Vec<DurationEstimate>> {
    Ok(luhave_settings::ESTIMATE_DURATIONS_SECS
        .iter()
        .map(|&seconds| DurationEstimate {
            seconds,
            estimate: luhave_settings::estimate_size(&profile, audio_tracks, seconds),
        })
        .collect())
}

/// Background notices (e.g. recovered recordings) not yet dismissed.
#[tauri::command]
pub async fn notices(state: State<'_, AppState>) -> CmdResult<Vec<String>> {
    Ok(state.notices())
}

#[tauri::command]
pub async fn dismiss_notices(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    state.clear_notices();
    crate::emit_notices(&app);
    Ok(())
}

#[derive(Serialize)]
pub struct ProfileEncoder {
    profile_id: String,
    profile_name: String,
    codec: luhave_settings::VideoCodec,
    resolved: luhave_media::Resolved,
}

#[derive(Serialize)]
pub struct EncoderStatus {
    /// `None` while the probe is still running.
    report: Option<std::sync::Arc<luhave_media::ProbeReport>>,
    replay: Option<ProfileEncoder>,
    recording: Option<ProfileEncoder>,
    /// The same for the profiles in use right now (the current game may have its own).
    replay_now: Option<ProfileEncoder>,
    recording_now: Option<ProfileEncoder>,
}

/// Probe results plus what the replay/recording profiles resolve to. Never substitutes
/// an encoder: an unavailable explicit choice is reported as unavailable.
#[tauri::command]
pub async fn encoder_status(
    app: AppHandle,
    state: State<'_, AppState>,
) -> CmdResult<EncoderStatus> {
    let report = state.encoders();
    let settings = state.settings().clone();
    let resolve = |id: &str| -> Option<ProfileEncoder> {
        let r = report.as_ref()?;
        let p = settings.profile(id)?;
        Some(ProfileEncoder {
            profile_id: p.id.clone(),
            profile_name: p.name.clone(),
            codec: p.video.codec,
            resolved: r.resolve(p.video.codec, p.video.encoder),
        })
    };
    let game = crate::games::current(&app).map(|g| g.key);
    Ok(EncoderStatus {
        replay_now: resolve(settings.replay_profile_id(game.as_deref())),
        recording_now: resolve(settings.recording_profile_id(game.as_deref())),
        replay: resolve(&settings.replay.profile_id),
        recording: resolve(&settings.recording.profile_id),
        report,
    })
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderKind {
    Logs,
    Data,
    Clips,
    Screenshots,
}

/// Open one of the app's known folders in the system file manager. Only these fixed
/// locations can be opened, so the UI cannot be used to launch arbitrary paths.
#[tauri::command]
pub async fn open_folder(
    app: AppHandle,
    state: State<'_, AppState>,
    kind: FolderKind,
) -> CmdResult<()> {
    let path = {
        let s = state.settings();
        let p = &state.paths;
        match kind {
            FolderKind::Logs => p.log_dir.clone(),
            FolderKind::Data => p.data_dir.clone(),
            FolderKind::Clips => s
                .storage
                .clips_dir
                .clone()
                .unwrap_or_else(|| p.default_clips_dir.clone()),
            FolderKind::Screenshots => s
                .storage
                .screenshots_dir
                .clone()
                .unwrap_or_else(|| p.default_screenshots_dir.clone()),
        }
    };
    std::fs::create_dir_all(&path)
        .map_err(|e| CmdError::msg(format!("Could not create {}: {e}", path.display())))?;
    let path_str = path
        .to_str()
        .ok_or_else(|| CmdError::msg("Folder path is not valid Unicode"))?;
    app.opener()
        .open_path(path_str, None::<&str>)
        .map_err(|e| CmdError::msg(format!("Could not open {}: {e}", path.display())))?;
    Ok(())
}

/// Donation page behind "Buy me a fursuit". Set at build time through
/// `LUHAVE_SUPPORT_URL` (see `.cargo/config.toml`); without it the button
/// is missing from the sidebar and disabled in Settings > About.
const SUPPORT_URL: Option<&str> = option_env!("LUHAVE_SUPPORT_URL");

/// Open the donation page in the user's browser. The address is fixed at build time, so the
/// UI cannot be used to open arbitrary links.
#[tauri::command]
pub async fn open_support_page(app: AppHandle) -> CmdResult<()> {
    let url = SUPPORT_URL
        .filter(|u| u.starts_with("https://"))
        .ok_or_else(|| CmdError::msg("No support page is configured in this build."))?;
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| CmdError::msg(format!("Could not open the support page: {e}")))
}
