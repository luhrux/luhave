//! Crash recovery for manual recordings.
//!
//! A small journal (`recording-journal.json` in the data folder) lists recordings that
//! have started but not yet been stopped and registered. A clean stop removes the entry.
//! Anything still listed at startup was interrupted (crash, power loss, kill). Those files
//! are repaired by stream copy (no re-encoding), added to the library and reported to the
//! user. Only files Luhave itself started are touched; nothing is guessed from the folder.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::recording::LIBRARY_CHANGED_EVENT;
use crate::state::AppState;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JournalEntry {
    pub output: PathBuf,
    pub started_at_ms: i64,
    pub encoder: String,
    #[serde(default)]
    pub game: Option<crate::games::ClipGame>,
}

/// The journal file, guarded so the recorder and the recovery thread never race.
pub struct Journal {
    path: PathBuf,
    lock: Mutex<()>,
}

impl Journal {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join("recording-journal.json"),
            lock: Mutex::new(()),
        }
    }

    fn guard(&self) -> MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn read(&self) -> Vec<JournalEntry> {
        match std::fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                tracing::error!(error = %e, "recording journal is unreadable; ignoring it");
                Vec::new()
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => {
                tracing::error!(error = %e, "cannot read recording journal");
                Vec::new()
            }
        }
    }

    fn write(&self, entries: &[JournalEntry]) -> std::io::Result<()> {
        if entries.is_empty() {
            return match std::fs::remove_file(&self.path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        let tmp = self.path.with_extension("json.tmp");
        let bytes = serde_json::to_vec_pretty(entries).map_err(std::io::Error::other)?;
        {
            use std::io::Write;
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(&bytes)?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, &self.path)
    }

    pub fn add(&self, entry: JournalEntry) {
        let _g = self.guard();
        let mut all = self.read();
        all.retain(|e| e.output != entry.output);
        all.push(entry);
        if let Err(e) = self.write(&all) {
            // Recording still works; only crash recovery for this file is lost. Logged loudly.
            tracing::error!(error = %e, "cannot write recording journal; crash recovery unavailable for this recording");
        }
    }

    pub fn remove(&self, output: &Path) {
        let _g = self.guard();
        let mut all = self.read();
        all.retain(|e| e.output != output);
        if let Err(e) = self.write(&all) {
            tracing::error!(error = %e, "cannot update recording journal");
        }
    }

    fn pending(&self) -> Vec<JournalEntry> {
        let _g = self.guard();
        self.read()
    }
}

/// Outcome for one interrupted recording (for logs/tests).
#[derive(Debug, PartialEq)]
enum Outcome {
    Recovered { title: String, already_listed: bool },
    Missing,
    Failed(String),
}

/// Repair and register every interrupted recording. Runs on a background thread.
pub fn spawn_recovery(app: AppHandle) {
    let spawned = std::thread::Builder::new().name("luhave-recovery".into()).spawn(move || {
        let journal = app.state::<Journal>();
        let pending = journal.pending();
        if pending.is_empty() {
            return;
        }
        tracing::info!(count = pending.len(), "recovering interrupted recordings");
        let mut changed = false;
        for entry in pending {
            let outcome = recover_one(&app, &entry);
            tracing::info!(file = %entry.output.display(), ?outcome, "recovery");
            let state = app.state::<AppState>();
            match &outcome {
                Outcome::Recovered { title, already_listed } => {
                    changed = true;
                    state.push_notice(if *already_listed {
                        format!("“{title}” is complete and already in Clips.")
                    } else {
                        format!("“{title}” was interrupted. It was repaired and added to Clips. If Luhave closed while recording, the last seconds before that are missing.")
                    });
                }
                Outcome::Missing => {
                    // Started but no file: the crash happened before anything was written,
                    // or the user deleted it. Nothing to recover; no notice needed.
                }
                Outcome::Failed(e) => state.push_notice(format!(
                    "An interrupted recording could not be repaired: {} ({e}). The original file was left untouched.",
                    entry.output.display()
                )),
            }
            // Never retry the same entry forever; the original file stays on disk either way.
            journal.remove(&entry.output);
        }
        if changed {
            let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
        }
        crate::emit_notices(&app);
    });
    if let Err(e) = spawned {
        tracing::error!(error = %e, "could not start recording recovery");
    }
}

fn recover_one(app: &AppHandle, entry: &JournalEntry) -> Outcome {
    let original = &entry.output;
    match std::fs::metadata(original) {
        Ok(m) if m.len() > 0 => {}
        _ => return Outcome::Missing,
    }
    let state = app.state::<AppState>();
    if let Ok(lib) = state.library()
        && let Ok(Some(_)) = lib.clip_by_path(original)
    {
        // Registered after all (crash between registering and clearing the journal).
        let title = original
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        return Outcome::Recovered {
            title,
            already_listed: true,
        };
    }

    // Repair into a temporary file, then replace the original only if that worked.
    let tmp = original.with_extension("recovering.mp4");
    match luhave_media::remux::remux_to_mp4(original, &tmp) {
        Ok(stats) if stats.packets > 0 => {
            if let Err(e) = std::fs::rename(&tmp, original) {
                let _ = std::fs::remove_file(&tmp);
                return Outcome::Failed(format!("could not replace the damaged file: {e}"));
            }
            tracing::info!(
                packets = stats.packets,
                damaged_tail = stats.truncated,
                "recording repaired"
            );
        }
        Ok(_) => {
            let _ = std::fs::remove_file(&tmp);
            return Outcome::Failed("no complete video data in the file".into());
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            return Outcome::Failed(e.to_string());
        }
    };

    let info = match luhave_media::remux::inspect(original) {
        Ok(i) => i,
        Err(e) => return Outcome::Failed(format!("repaired file cannot be read: {e}")),
    };
    let stem = original
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Recording".into());
    let title = format!("{stem} (recovered)");
    let size_bytes = std::fs::metadata(original).map(|m| m.len()).unwrap_or(0);
    let clip = luhave_library::NewClip {
        path: original.clone(),
        title: title.clone(),
        kind: luhave_library::ClipKind::Recording,
        game_id: entry.game.as_ref().and_then(|g| g.library_id(app)),
        created_at_ms: entry.started_at_ms,
        duration_ms: info.duration_ms,
        width: info.width,
        height: info.height,
        fps: info.fps,
        video_codec: info.video_codec,
        encoder: Some(entry.encoder.clone()),
        audio_tracks: info.audio_tracks,
        size_bytes,
    };
    match state
        .library()
        .and_then(|lib| lib.add_clip(&clip).map_err(|e| e.to_string()))
    {
        Ok(_) => Outcome::Recovered {
            title,
            already_listed: false,
        },
        Err(e) => Outcome::Failed(format!(
            "repaired, but adding it to the library failed: {e}"
        )),
    }
}
