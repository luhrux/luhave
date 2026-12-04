//! Looks for newer versions on GitHub and installs one when the user clicks. Every package must be
//! signed with the key whose public half is built in (`LUHAVE_UPDATE_KEY`), and for its own version.

use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::state::AppState;

pub const UPDATES_EVENT: &str = "updates";

const KEY: Option<&str> = option_env!("LUHAVE_UPDATE_KEY");
const LIST: Option<&str> = option_env!("LUHAVE_UPDATE_URL");
const RELEASES: &str = "https://github.com/luhrux/luhave/releases";

const EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// Soon after the start, but not while everything else is starting.
const FIRST_AFTER: Duration = Duration::from_secs(20);
const LOOK_AT_SETTINGS: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    #[default]
    Unknown,
    Checking,
    UpToDate,
    Available,
    Downloading,
    Installing,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct UpdatesUiState {
    phase: Phase,
    /// Whether this build knows where to look and whom to trust.
    supported: bool,
    /// Whether this copy can replace itself; otherwise there is only the download page.
    can_install: bool,
    version: Option<String>,
    notes: Option<String>,
    /// Percent of the download, if the size is known.
    progress: Option<u8>,
    error: Option<String>,
}

#[derive(Default)]
struct Inner {
    ui: UpdatesUiState,
    update: Option<Update>,
}

#[derive(Default)]
pub struct Updates(Mutex<Inner>);

fn lock(u: &Updates) -> MutexGuard<'_, Inner> {
    u.0.lock().unwrap_or_else(|p| p.into_inner())
}

fn change(app: &AppHandle, f: impl FnOnce(&mut Inner)) {
    let updates = app.state::<Updates>();
    let ui = {
        let mut inner = lock(&updates);
        f(&mut inner);
        inner.ui.clone()
    };
    if let Err(e) = app.emit(UPDATES_EVENT, ui) {
        tracing::warn!(error = %e, "could not emit the update state");
    }
}

fn configured() -> Option<(&'static str, &'static str)> {
    Some((
        KEY.filter(|k| !k.is_empty())?,
        LIST.filter(|l| !l.is_empty())?,
    ))
}

/// Installed with the setup program; a portable copy is not.
#[cfg(windows)]
fn can_install(app: &AppHandle) -> bool {
    !app.state::<AppState>().paths.self_contained
        && std::env::current_exe().is_ok_and(|e| e.with_file_name("uninstall.exe").is_file())
}

/// One file that can be replaced.
#[cfg(target_os = "linux")]
fn can_install(app: &AppHandle) -> bool {
    crate::menu_entry::appimage(app).is_some()
}

/// Look now and then, as long as the settings allow it.
pub fn spawn(app: &AppHandle) {
    let (supported, can_install) = (configured().is_some(), can_install(app));
    change(app, |i| {
        i.ui.supported = supported;
        i.ui.can_install = can_install;
    });
    if !supported {
        return;
    }
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("updates".into())
        .spawn(move || {
            std::thread::sleep(FIRST_AFTER);
            let mut last: Option<Instant> = None;
            loop {
                let general = app.state::<AppState>().settings().general.clone();
                let due = last.is_none_or(|t| t.elapsed() >= EVERY);
                if due && general.check_updates && general.first_run_complete {
                    last = Some(Instant::now());
                    if let Err(e) = tauri::async_runtime::block_on(check(&app)) {
                        // Without internet this is normal; only a click shows it.
                        tracing::info!(error = %e, "looking for updates");
                    }
                }
                std::thread::sleep(LOOK_AT_SETTINGS);
            }
        });
    if let Err(e) = spawned {
        tracing::error!(error = %e, "could not start looking for updates");
    }
}

async fn check(app: &AppHandle) -> Result<(), String> {
    let Some((key, list)) = configured() else {
        return Err("This version cannot look for updates.".into());
    };
    let before = lock(&app.state::<Updates>()).ui.phase;
    if matches!(
        before,
        Phase::Checking | Phase::Downloading | Phase::Installing
    ) {
        return Ok(());
    }
    change(app, |i| {
        i.ui.phase = Phase::Checking;
        i.ui.error = None;
    });
    let found = async {
        let list = list.parse().map_err(|e| format!("{list}: {e}"))?;
        app.updater_builder()
            .pubkey(key)
            .endpoints(vec![list])
            .and_then(|b| b.build())
            .map_err(|e| e.to_string())?
            .check()
            .await
            .map_err(|e| e.to_string())
    }
    .await;
    match found {
        Ok(update) => {
            tracing::info!(version = ?update.as_ref().map(|u| &u.version), "looked for updates");
            change(app, |i| {
                i.ui.phase = match update {
                    Some(_) => Phase::Available,
                    None => Phase::UpToDate,
                };
                i.ui.version = update.as_ref().map(|u| u.version.clone());
                i.ui.notes = update.as_ref().and_then(|u| u.body.clone());
                i.update = update;
            });
            Ok(())
        }
        Err(e) => {
            change(app, |i| i.ui.phase = before);
            Err(e)
        }
    }
}

fn recording(app: &AppHandle) -> bool {
    app.state::<crate::recording::RecordingSlot>()
        .state()
        .active
}

const WHILE_RECORDING: &str = "A recording is running. Stop it first, then update.";

async fn install(app: &AppHandle) -> Result<(), String> {
    if recording(app) {
        return Err(WHILE_RECORDING.into());
    }
    let update = {
        let updates = app.state::<Updates>();
        let mut inner = lock(&updates);
        if inner.ui.phase != Phase::Available || !inner.ui.can_install {
            return Ok(());
        }
        // Here, so that a second click finds it changed.
        inner.ui.phase = Phase::Downloading;
        inner.ui.progress = None;
        inner.ui.error = None;
        inner.update.clone()
    };
    let Some(update) = update else {
        return Err("Look for updates again.".into());
    };
    change(app, |_| {});
    let mut got = 0u64;
    let bytes = update
        .download(
            |n, total| {
                got += n as u64;
                let percent = total
                    .filter(|t| *t > 0)
                    .and_then(|t| u8::try_from(got * 100 / t).ok());
                if lock(&app.state::<Updates>()).ui.progress != percent {
                    change(app, |i| i.ui.progress = percent);
                }
            },
            || {},
        )
        .await
        .map_err(|e| format!("The update could not be downloaded: {e}"))?;
    if recording(app) {
        return Err(WHILE_RECORDING.into());
    }
    change(app, |i| i.ui.phase = Phase::Installing);
    tracing::info!(version = %update.version, "installing the update");
    let app = app.clone();
    crate::clips::blocking(move || {
        // On Windows this ends the program without the usual way out.
        #[cfg(windows)]
        {
            crate::recording::stop_on_exit(&app);
            let _ = app.state::<luhave_engine::Engine>().shutdown();
        }
        update
            .install(bytes)
            .map_err(|e| format!("The update could not be installed: {e}"))?;
        app.request_restart();
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn updates_state(app: AppHandle) -> UpdatesUiState {
    lock(&app.state::<Updates>()).ui.clone()
}

#[tauri::command]
pub async fn check_updates(app: AppHandle) {
    if let Err(e) = check(&app).await {
        tracing::warn!(error = %e, "looking for updates");
        let text = format!("Could not look for updates: {e}");
        change(&app, |i| i.ui.error = Some(text));
    }
}

#[tauri::command]
pub async fn install_update(app: AppHandle) {
    if let Err(e) = install(&app).await {
        tracing::warn!(error = %e, "update");
        change(&app, |i| {
            i.ui.phase = Phase::Available;
            i.ui.error = Some(e);
        });
    }
}

#[tauri::command]
pub async fn open_update_page(app: AppHandle) -> Result<(), String> {
    app.opener()
        .open_url(RELEASES, None::<&str>)
        .map_err(|e| e.to_string())
}
