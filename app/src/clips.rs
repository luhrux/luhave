//! Clip actions (open, favourite, rename, delete, reveal, trim) and the thumbnail worker.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

use luhave_library::{Clip, ClipKind, NewClip};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Listener, Manager};
use tauri_plugin_opener::OpenerExt;

use crate::recording::{LIBRARY_CHANGED_EVENT, unique_output};
use crate::state::AppState;

/// Emitted with [`ThumbnailReady`] whenever a thumbnail was created.
pub const THUMBNAIL_READY_EVENT: &str = "thumbnail-ready";
const THUMBNAIL_WIDTH: u32 = 640;

fn find(app: &AppHandle, id: i64) -> Result<Clip, String> {
    app.state::<AppState>()
        .library()?
        .clip(id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "This clip is no longer in the library.".to_string())
}

/// Run blocking work (disk, database) off the async runtime's worker threads.
pub(crate) async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| format!("internal error: {e}"))?
}

#[derive(Serialize)]
pub struct OpenedClip {
    clip: Clip,
    /// False if the file was moved or deleted outside Luhave.
    file_exists: bool,
    /// Where the player loads the file from, if not through Tauri's `asset:` address.
    url: Option<String>,
}

/// Load a clip for the player and let the UI read exactly this one media file.
#[tauri::command]
pub async fn open_clip(app: AppHandle, id: i64) -> Result<OpenedClip, String> {
    blocking(move || {
        let clip = find(&app, id)?;
        let file_exists = clip.path.is_file();
        if file_exists {
            app.asset_protocol_scope()
                .allow_file(&clip.path)
                .map_err(|e| format!("Could not open the clip: {e}"))?;
        }
        #[cfg(target_os = "linux")]
        let url = file_exists
            .then(|| crate::media_server::url(clip.id, &clip.path))
            .transpose()?;
        #[cfg(not(target_os = "linux"))]
        let url = None;
        Ok(OpenedClip {
            clip,
            file_exists,
            url,
        })
    })
    .await
}

#[tauri::command]
pub async fn set_clip_favorite(app: AppHandle, id: i64, favorite: bool) -> Result<Clip, String> {
    blocking(move || {
        app.state::<AppState>()
            .library()?
            .set_favorite(id, favorite)
            .map_err(|e| e.to_string())?;
        let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
        find(&app, id)
    })
    .await
}

/// Change the title shown in the library (the file on disk keeps its name).
#[tauri::command]
pub async fn rename_clip(app: AppHandle, id: i64, title: String) -> Result<Clip, String> {
    blocking(move || {
        app.state::<AppState>()
            .library()?
            .rename_clip(id, &title)
            .map_err(|e| e.to_string())?;
        let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
        find(&app, id)
    })
    .await
}

/// Move the clip's file to the Recycle Bin and remove it from the library. The UI asks for
/// confirmation first. If the file cannot be recycled, the library entry is kept.
#[tauri::command]
pub async fn delete_clip(app: AppHandle, id: i64) -> Result<(), String> {
    blocking(move || {
        delete_one(&app, id)?;
        let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
        Ok(())
    })
    .await
}

/// Move a clip's file to the Recycle Bin and take it out of the library.
fn delete_one(app: &AppHandle, id: i64) -> Result<(), String> {
    let clip = find(app, id)?;
    if clip.path.is_file() {
        luhave_core::trash::move_to_trash(&clip.path)
            .map_err(|e| format!("“{}” was not deleted: {e}", clip.title))?;
    }
    app.state::<AppState>()
        .library()?
        .remove_clip(id)
        .map_err(|e| e.to_string())?;
    if let Some(t) = clip.thumbnail_path {
        let _ = std::fs::remove_file(t); // cache file, regenerated on demand
    }
    tracing::info!(file = %clip.path.display(), "clip moved to the Recycle Bin");
    Ok(())
}

/// How a change to several clips went.
#[derive(Serialize)]
pub struct BatchResult {
    done: usize,
    /// One message per clip that could not be changed.
    errors: Vec<String>,
}

/// The most clips one selection may change at once (the UI loads at most this many).
const MAX_BATCH: usize = 5000;

fn batch(
    app: AppHandle,
    ids: Vec<i64>,
    each: impl Fn(&AppHandle, i64) -> Result<(), String> + Send + 'static,
) -> impl FnOnce() -> Result<BatchResult, String> + Send + 'static {
    move || {
        if ids.len() > MAX_BATCH {
            return Err(format!("Select at most {MAX_BATCH} clips at once."));
        }
        let mut result = BatchResult {
            done: 0,
            errors: Vec::new(),
        };
        for id in ids {
            match each(&app, id) {
                Ok(()) => result.done += 1,
                Err(e) => result.errors.push(e),
            }
        }
        // One refresh for all of them.
        let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
        Ok(result)
    }
}

/// Move several clips to the Recycle Bin. Goes on after a clip that fails.
#[tauri::command]
pub async fn delete_clips(app: AppHandle, ids: Vec<i64>) -> Result<BatchResult, String> {
    blocking(batch(app, ids, delete_one)).await
}

/// Mark or unmark several clips as favorites.
#[tauri::command]
pub async fn set_clips_favorite(
    app: AppHandle,
    ids: Vec<i64>,
    favorite: bool,
) -> Result<BatchResult, String> {
    blocking(batch(app, ids, move |app, id| {
        app.state::<AppState>()
            .library()?
            .set_favorite(id, favorite)
            .map_err(|e| e.to_string())
    }))
    .await
}

/// Show the clip's file selected in the system file manager.
#[tauri::command]
pub async fn reveal_clip(app: AppHandle, id: i64) -> Result<(), String> {
    blocking(move || {
        let clip = find(&app, id)?;
        if !clip.path.is_file() {
            return Err(format!(
                "The file no longer exists: {}",
                clip.path.display()
            ));
        }
        app.opener()
            .reveal_item_in_dir(&clip.path)
            .map_err(|e| format!("Could not open the folder: {e}"))
    })
    .await
}

/// Save `[start_ms, end_ms]` as a new clip by stream copy. The original is not modified.
#[tauri::command]
pub async fn trim_clip(
    app: AppHandle,
    id: i64,
    start_ms: i64,
    end_ms: i64,
) -> Result<Clip, String> {
    blocking(move || {
        let src = find(&app, id)?;
        let dir = src.path.parent().ok_or("The clip has no folder.")?;
        let stem = src
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Clip".into());
        let output = unique_output(dir, &format!("{stem} (trim)"));
        let made = luhave_media::remux::trim_to_mp4(
            &src.path,
            &output,
            start_ms.max(0) * 1000,
            end_ms * 1000,
        )
        .and_then(|_| luhave_media::remux::inspect(&output));
        let info = match made {
            Ok(i) => i,
            Err(e) => {
                let _ = std::fs::remove_file(&output); // our own incomplete output
                return Err(format!("Could not trim the clip: {e}"));
            }
        };
        let clip = NewClip {
            title: format!("{} (trim)", src.title),
            kind: ClipKind::Export,
            game_id: src.game_id,
            created_at_ms: luhave_core::time::unix_millis(),
            duration_ms: info.duration_ms,
            width: info.width,
            height: info.height,
            fps: info.fps,
            video_codec: info.video_codec,
            encoder: src.encoder,
            audio_tracks: info.audio_tracks,
            size_bytes: std::fs::metadata(&output).map(|m| m.len()).unwrap_or(0),
            path: output.clone(),
        };
        let new_id = app
            .state::<AppState>()
            .library()?
            .add_clip(&clip)
            .map_err(|e| {
                format!(
                    "The trimmed clip was saved to {}, but adding it to the library failed: {e}",
                    output.display()
                )
            })?;
        tracing::info!(file = %output.display(), ms = info.duration_ms, "clip trimmed");
        let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
        find(&app, new_id)
    })
    .await
}

#[derive(Clone, Serialize)]
pub struct ThumbnailReady {
    id: i64,
    path: PathBuf,
}

/// Create missing thumbnails on one background thread: at startup and whenever the library
/// changes. Clips whose thumbnail fails are skipped until the next start.
pub fn spawn_thumbnailer(app: AppHandle) {
    let dir = app.state::<AppState>().paths.thumbnail_dir.clone();
    if let Err(e) = app.asset_protocol_scope().allow_directory(&dir, false) {
        tracing::error!(error = %e, "thumbnails cannot be shown");
    }
    let (tx, rx) = channel::<()>();
    let _ = tx.send(()); // first pass at startup
    app.listen_any(LIBRARY_CHANGED_EVENT, move |_| {
        let _ = tx.send(());
    });
    let spawned = std::thread::Builder::new()
        .name("luhave-thumbnails".into())
        .spawn(move || {
            let mut failed: HashSet<i64> = HashSet::new();
            while rx.recv().is_ok() {
                // Several changes in a row need only one pass.
                while !matches!(
                    rx.recv_timeout(Duration::from_millis(100)),
                    Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected)
                ) {}
                let clips = match app
                    .state::<AppState>()
                    .library()
                    .and_then(|l| l.clips_without_thumbnail().map_err(|e| e.to_string()))
                {
                    Ok(c) => c,
                    Err(e) => {
                        tracing::warn!(error = %e, "cannot list clips without thumbnails");
                        continue;
                    }
                };
                for (id, created_at_ms, path) in clips {
                    if failed.contains(&id) {
                        continue;
                    }
                    // The creation time keeps names unique if SQLite reuses a deleted id.
                    let out = dir.join(format!("{id}-{created_at_ms}.jpg"));
                    let result = luhave_media::thumb::thumbnail(&path, &out, 1.0, THUMBNAIL_WIDTH)
                        .map_err(|e| e.to_string())
                        .and_then(|()| {
                            app.state::<AppState>()
                                .library()?
                                .set_thumbnail(id, Some(&out))
                                .map_err(|e| e.to_string())
                        });
                    match result {
                        Ok(()) => {
                            let _ =
                                app.emit(THUMBNAIL_READY_EVENT, ThumbnailReady { id, path: out });
                        }
                        Err(e) => {
                            tracing::warn!(clip = %path.display(), error = %e, "thumbnail failed");
                            failed.insert(id);
                        }
                    }
                }
            }
        });
    if let Err(e) = spawned {
        tracing::error!(error = %e, "could not start the thumbnail worker");
    }
}
