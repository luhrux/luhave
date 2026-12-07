//! Taking screenshots of what is set to be recorded, and the actions of the Screenshots page.

use std::path::PathBuf;

use luhave_library::Screenshot;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_opener::OpenerExt;

use crate::clips::blocking;
use crate::recording::LIBRARY_CHANGED_EVENT;
use crate::state::AppState;

const THUMBNAIL_WIDTH: u32 = 640;

/// Hotkey path: sound as confirmation, a notice in the app if it failed.
pub fn take_from_hotkey(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let result = take(&app);
        crate::hotkeys::feedback(
            &app,
            result
                .as_ref()
                .map(|_| "Screenshot saved")
                .map_err(String::as_str),
        );
        if let Err(e) = result {
            tracing::warn!(error = %e, "screenshot failed");
            app.state::<AppState>().push_notice(e);
            crate::emit_notices(&app);
        }
    });
}

#[tauri::command]
pub async fn take_screenshot(app: AppHandle) -> Result<i64, String> {
    blocking(move || take(&app)).await
}

fn take(app: &AppHandle) -> Result<i64, String> {
    use luhave_capture::capture_still;
    use luhave_media::image::{ImageFormat, save_image};

    // Two at once would choose the same file name.
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());

    let started = std::time::Instant::now();
    let source = app.state::<AppState>().settings().capture.source.clone();
    crate::source::wanted_by_user(app);
    let target = crate::source::resolve(app, &source)?;
    let image = capture_still(target).map_err(|e| format!("Could not take a screenshot: {e}"))?;
    let captured_ms = started.elapsed().as_millis() as u64;
    let created_at_ms = luhave_core::time::unix_millis();

    let state = app.state::<AppState>();
    let (dir, options) = {
        let s = state.settings();
        (
            s.storage
                .screenshots_dir
                .clone()
                .unwrap_or_else(|| state.paths.default_screenshots_dir.clone()),
            s.screenshots.clone(),
        )
    };
    let (format, ext) = match options.format {
        luhave_settings::ImageFormat::Png => (ImageFormat::Png, "png"),
        luhave_settings::ImageFormat::Jpeg => (
            ImageFormat::Jpeg {
                quality: options.jpeg_quality,
            },
            "jpg",
        ),
    };
    let game = crate::games::current(app);
    let stem = crate::games::clip_stem(game.as_ref(), "Screenshot");
    let path = crate::recording::unique_file(&dir, &stem, ext);
    save_image(&image.bgrx, image.width, image.height, format, &path)
        .map_err(|e| format!("Could not save the screenshot: {e}"))?;

    let shot = luhave_library::NewScreenshot {
        game_id: game.and_then(|g| g.library_id(app)),
        created_at_ms,
        width: image.width,
        height: image.height,
        size_bytes: std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
        path: path.clone(),
    };
    let id = state
        .library()
        .and_then(|l| l.add_screenshot(&shot).map_err(|e| e.to_string()))
        .map_err(|e| {
            format!(
                "The screenshot was saved to {}, but adding it to the library failed: {e}",
                path.display()
            )
        })?;
    tracing::info!(
        file = %path.display(),
        captured_ms,
        total_ms = started.elapsed().as_millis() as u64,
        "screenshot saved"
    );
    let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
    Ok(id)
}

#[derive(Serialize)]
pub struct ListedScreenshot {
    #[serde(flatten)]
    screenshot: Screenshot,
    thumbnail_path: Option<PathBuf>,
}

#[derive(Serialize)]
pub struct ScreenshotPage {
    items: Vec<ListedScreenshot>,
    total: u64,
}

fn thumbnail_path(app: &AppHandle, s: &Screenshot) -> PathBuf {
    // The creation time keeps names unique if SQLite reuses a deleted id.
    app.state::<AppState>()
        .paths
        .thumbnail_dir
        .join(format!("screenshot-{}-{}.jpg", s.id, s.created_at_ms))
}

/// The thumbnail, made now if it does not exist yet. `None` if the file is gone or unreadable.
fn thumbnail(app: &AppHandle, s: &Screenshot) -> Option<PathBuf> {
    let thumb = thumbnail_path(app, s);
    if thumb.is_file() {
        return Some(thumb);
    }
    if !s.path.is_file() {
        return None;
    }
    match luhave_media::thumb::thumbnail(&s.path, &thumb, 0.0, THUMBNAIL_WIDTH) {
        Ok(()) => Some(thumb),
        Err(e) => {
            tracing::warn!(file = %s.path.display(), error = %e, "thumbnail failed");
            None
        }
    }
}

/// One page, newest first.
#[tauri::command]
pub async fn list_screenshots(
    app: AppHandle,
    limit: u32,
    offset: u32,
) -> Result<ScreenshotPage, String> {
    blocking(move || {
        let (items, total) = app
            .state::<AppState>()
            .library()?
            .list_screenshots(limit.min(500), offset)
            .map_err(|e| e.to_string())?;
        let items = items
            .into_iter()
            .map(|screenshot| ListedScreenshot {
                thumbnail_path: thumbnail(&app, &screenshot),
                screenshot,
            })
            .collect();
        Ok(ScreenshotPage { items, total })
    })
    .await
}

fn find(app: &AppHandle, id: i64) -> Result<Screenshot, String> {
    app.state::<AppState>()
        .library()?
        .screenshot(id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "This screenshot is no longer in the library.".to_string())
}

/// Let the UI read exactly this one image. False if the file was moved or deleted.
#[tauri::command]
pub async fn open_screenshot(app: AppHandle, id: i64) -> Result<bool, String> {
    blocking(move || {
        let s = find(&app, id)?;
        if !s.path.is_file() {
            return Ok(false);
        }
        app.asset_protocol_scope()
            .allow_file(&s.path)
            .map_err(|e| format!("Could not open the screenshot: {e}"))?;
        Ok(true)
    })
    .await
}

/// The image file itself, for copying it to the clipboard (the page may not read files directly).
#[tauri::command]
pub async fn screenshot_bytes(app: AppHandle, id: i64) -> Result<tauri::ipc::Response, String> {
    /// Larger than any screenshot Luhave saves (an 8K PNG is about 100 MB at most).
    const MAX_BYTES: u64 = 200_000_000;
    blocking(move || {
        let s = find(&app, id)?;
        let size = std::fs::metadata(&s.path)
            .map_err(|e| format!("The screenshot could not be read: {e}"))?
            .len();
        if size > MAX_BYTES {
            return Err("This screenshot is too large to copy.".into());
        }
        let bytes = std::fs::read(&s.path)
            .map_err(|e| format!("The screenshot could not be read: {e}"))?;
        Ok(tauri::ipc::Response::new(bytes))
    })
    .await
}

/// Show the file selected in the system file manager.
#[tauri::command]
pub async fn reveal_screenshot(app: AppHandle, id: i64) -> Result<(), String> {
    blocking(move || {
        let s = find(&app, id)?;
        if !s.path.is_file() {
            return Err(format!("The file no longer exists: {}", s.path.display()));
        }
        app.opener()
            .reveal_item_in_dir(&s.path)
            .map_err(|e| format!("Could not open the folder: {e}"))
    })
    .await
}

/// Move the file to the Recycle Bin and remove it from the library (after the UI asked).
#[tauri::command]
pub async fn delete_screenshot(app: AppHandle, id: i64) -> Result<(), String> {
    blocking(move || {
        let s = find(&app, id)?;
        if s.path.is_file() {
            luhave_core::trash::move_to_trash(&s.path)
                .map_err(|e| format!("The screenshot was not deleted: {e}"))?;
        }
        app.state::<AppState>()
            .library()?
            .remove_screenshot(id)
            .map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(thumbnail_path(&app, &s)); // cache file
        tracing::info!(file = %s.path.display(), "screenshot moved to the Recycle Bin");
        let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
        Ok(())
    })
    .await
}
