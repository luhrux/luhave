//! Recording profiles: check a profile against this computer's encoders, quality presets,
//! and export/import through native file dialogs. The dialogs are opened here rather than in
//! the UI, so the web view never gets general file access.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use luhave_media::setup::{CheckedSettings, VideoEncoderSettings, check_settings};
use luhave_media::{Backend, Resolved};
use luhave_settings::{
    AudioCodec, QualityPreset, RateControl, RecordingProfile, Resolution, Settings, SettingsError,
    ValidationIssue, VideoSettings,
};
use serde::Serialize;
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::DialogExt;

use crate::state::AppState;

const FILE_EXTENSION: &str = "toml";
/// Profiles are under 1 KB; anything large is not one.
const MAX_IMPORT_BYTES: u64 = 64 * 1024;

#[derive(Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ProfileCheck {
    /// A value is out of range; no encoder was tried.
    Invalid { issues: Vec<ValidationIssue> },
    /// Encoders are still being tested at startup, or a newer check replaced this one.
    Waiting,
    /// This computer cannot record with these settings.
    Failed {
        backend: Option<Backend>,
        reason: String,
    },
    /// A real encoder session accepted exactly these settings and encoded test frames.
    Works {
        backend: Backend,
        width: u32,
        height: u32,
        result: CheckedSettings,
    },
}

/// Size of the display that gets recorded.
#[cfg(windows)]
fn display_size() -> Result<(u32, u32), String> {
    luhave_engine::primary_display_size().map_err(|e| e.to_string())
}

#[cfg(not(windows))]
fn display_size() -> Result<(u32, u32), String> {
    Err("Capture is not implemented on this platform yet.".into())
}

fn output_size(v: &VideoSettings) -> Result<(u32, u32), String> {
    match v.resolution {
        Resolution::Fixed { width, height } => Ok((width, height)),
        Resolution::Native => display_size().map(|(w, h)| (w & !1, h & !1)),
    }
}

fn check(app: &AppHandle, p: &RecordingProfile) -> ProfileCheck {
    let issues = p.issues();
    if !issues.is_empty() {
        return ProfileCheck::Invalid { issues };
    }
    let Some(report) = app.state::<AppState>().encoders() else {
        return ProfileCheck::Waiting;
    };
    let v = &p.video;
    let backend = match report.resolve(v.codec, v.encoder) {
        Resolved::Ok { backend, .. } => backend,
        Resolved::Unavailable { reason } => {
            return ProfileCheck::Failed {
                backend: None,
                reason,
            };
        }
    };
    let failed = |reason: String| ProfileCheck::Failed {
        backend: Some(backend),
        reason,
    };
    if p.audio.codec != AudioCodec::Aac {
        return failed("Opus audio is not supported yet. Choose AAC.".into());
    }
    let (width, height) = match output_size(v) {
        Ok(s) => s,
        Err(e) => return failed(e),
    };
    let settings = VideoEncoderSettings {
        codec: v.codec,
        backend,
        fps: v.fps,
        rate_control: v.rate_control,
        keyframe_interval_ms: v.keyframe_interval_ms,
        advanced: v.advanced.clone(),
    };
    match check_settings(&settings, (width, height)) {
        Ok(result) => ProfileCheck::Works {
            backend,
            width,
            height,
            result,
        },
        Err(e) => failed(e.to_string()),
    }
}

pub async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| format!("internal error: {e}"))
}

/// Test a (possibly unsaved) profile by encoding with it. Takes about a second.
#[tauri::command]
pub async fn check_profile(
    app: AppHandle,
    profile: RecordingProfile,
) -> Result<ProfileCheck, String> {
    // One test at a time, so quick edits cannot pile up encoder sessions.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    static NEWEST: AtomicU64 = AtomicU64::new(0);
    let mine = NEWEST.fetch_add(1, Ordering::SeqCst) + 1;
    blocking(move || {
        let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        if NEWEST.load(Ordering::SeqCst) != mine {
            // Edited again while waiting; the UI ignores this answer.
            return ProfileCheck::Waiting;
        }
        check(&app, &profile)
    })
    .await
}

#[derive(Serialize)]
pub struct PresetChoice {
    preset: QualityPreset,
    rate_control: RateControl,
}

#[derive(Serialize)]
pub struct ProfileHints {
    /// Output size in effect (the display's for "native").
    width: u32,
    height: u32,
    presets: Vec<PresetChoice>,
    /// Valid values per quality mode: `(min, max)`.
    cqp: (u8, u8),
    cq: (u8, u8),
    crf: (u8, u8),
}

/// What the quality presets mean for this codec, size and frame rate.
#[tauri::command]
pub async fn profile_hints(video: VideoSettings) -> Result<ProfileHints, String> {
    let (width, height) = output_size(&video)?;
    let codec = video.codec;
    let range = |rc: RateControl| {
        let r = luhave_media::encoders::quality_range(codec, &rc);
        (*r.start(), *r.end())
    };
    let presets = QualityPreset::ALL
        .into_iter()
        .map(|preset| PresetChoice {
            preset,
            rate_control: luhave_settings::preset_rate_control(
                width, height, video.fps, codec, preset,
            ),
        })
        .collect();
    Ok(ProfileHints {
        width,
        height,
        presets,
        cqp: range(RateControl::Cqp { qp: 0 }),
        cq: range(RateControl::Cq {
            quality: 1,
            max_kbps: None,
        }),
        crf: range(RateControl::Crf { crf: 0 }),
    })
}

/// A file name from a profile name: characters Windows forbids become `-`.
fn file_name(name: &str) -> String {
    format!("{}.{FILE_EXTENSION}", safe_name(name, "Profile"))
}

/// `name` without characters that Windows does not allow in file names.
pub fn safe_name(name: &str, fallback: &str) -> String {
    const FORBIDDEN: &str = "<>:\"/\\|?*";
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_control() || FORBIDDEN.contains(c) {
                '-'
            } else {
                c
            }
        })
        .collect();
    let clean = clean.trim_matches([' ', '.']);
    if clean.is_empty() { fallback } else { clean }.to_owned()
}

fn write_profile(path: &Path, p: &RecordingProfile) -> Result<(), String> {
    let text = Settings::export_profile(p).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| format!("Could not write {}: {e}", path.display()))
}

fn read_profile(path: &Path) -> Result<RecordingProfile, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let cannot_read = |e: std::io::Error| format!("Could not read {name}: {e}");
    if std::fs::metadata(path).map_err(cannot_read)?.len() > MAX_IMPORT_BYTES {
        return Err(format!("{name} is not a Luhave profile."));
    }
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
            return Err(format!("{name} is not a Luhave profile."));
        }
        Err(e) => return Err(cannot_read(e)),
    };
    Settings::parse_profile(&text).map_err(|e| match e {
        SettingsError::Invalid(issues) => {
            let all: Vec<_> = issues.iter().map(|i| i.message.as_str()).collect();
            format!("{name} contains invalid values: {}", all.join("; "))
        }
        other => {
            tracing::warn!(error = %other, "profile import");
            format!("{name} is not a Luhave profile.")
        }
    })
}

/// Ask where to save and write the profile there. `None` if the user cancelled.
#[tauri::command]
pub async fn export_profile(
    window: tauri::WebviewWindow,
    profile: RecordingProfile,
) -> Result<Option<PathBuf>, String> {
    blocking(move || {
        let picked = window
            .dialog()
            .file()
            .set_parent(&window)
            .set_title("Export profile")
            .add_filter("Luhave profile", &[FILE_EXTENSION])
            .set_file_name(file_name(&profile.name))
            .blocking_save_file();
        let Some(path) = picked else { return Ok(None) };
        let path = path.into_path().map_err(|e| e.to_string())?;
        write_profile(&path, &profile)?;
        Ok(Some(path))
    })
    .await?
}

/// Ask for a profile file and parse it. The UI adds it to the settings under a new id.
#[tauri::command]
pub async fn import_profile(
    window: tauri::WebviewWindow,
) -> Result<Option<RecordingProfile>, String> {
    blocking(move || {
        let picked = window
            .dialog()
            .file()
            .set_parent(&window)
            .set_title("Import profile")
            .add_filter("Luhave profile", &[FILE_EXTENSION])
            .blocking_pick_file();
        let Some(path) = picked else { return Ok(None) };
        let path = path.into_path().map_err(|e| e.to_string())?;
        read_profile(&path).map(Some)
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_then_import_is_lossless() {
        let dir = std::env::temp_dir().join(format!("luhave-profiles-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = luhave_settings::default_profiles().remove(1);
        p.video.advanced.lookahead_frames = Some(16);
        p.video.advanced.spatial_aq = Some(false);
        p.video.advanced.preset = Some("p7".into());
        p.video.rate_control = RateControl::Cq {
            quality: 21,
            max_kbps: Some(40_000),
        };
        let path = dir.join(file_name(&p.name));
        write_profile(&path, &p).unwrap();
        let back = read_profile(&path);

        std::fs::write(&path, "hello = 1").unwrap();
        let garbage = read_profile(&path);
        std::fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        let binary = read_profile(&path);
        let mut bad = p.clone();
        bad.video.fps = 0;
        write_profile(&path, &bad).unwrap();
        let invalid = read_profile(&path);
        std::fs::remove_dir_all(&dir).unwrap();

        assert_eq!(back.unwrap(), p);
        assert!(garbage.unwrap_err().contains("not a Luhave profile"));
        assert!(binary.unwrap_err().contains("not a Luhave profile"));
        assert!(invalid.unwrap_err().contains("Frame rate"));
    }

    #[test]
    fn file_names_are_valid_on_windows() {
        assert_eq!(file_name("4K: High/Low?"), "4K- High-Low-.toml");
        assert_eq!(file_name(" .. "), "Profile.toml");
    }
}
