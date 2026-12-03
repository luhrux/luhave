//! The status display above games: what it shows and when. The window is in `luhave-overlay`.

use std::sync::{Mutex, MutexGuard};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::state::AppState;

pub const OVERLAY_STATE_EVENT: &str = "overlay-state";

#[derive(Default)]
struct Inner {
    #[cfg(windows)]
    window: Option<luhave_overlay::Overlay>,
    error: Option<String>,
    /// Hidden with the shortcut, until Luhave is started again.
    hidden: bool,
}

#[derive(Default)]
pub struct OverlayControl(Mutex<Inner>);

impl OverlayControl {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }
}

#[derive(Clone, Serialize)]
pub struct OverlayState {
    /// Why it cannot be shown on this computer.
    error: Option<String>,
    hidden: bool,
}

fn state(app: &AppHandle) -> OverlayState {
    let ctl = app.state::<OverlayControl>();
    let i = ctl.lock();
    OverlayState {
        error: i.error.clone(),
        hidden: i.hidden,
    }
}

pub fn init(app: &AppHandle) {
    let ctl = app.state::<OverlayControl>();
    #[cfg(windows)]
    match luhave_overlay::Overlay::start() {
        Ok(w) => ctl.lock().window = Some(w),
        Err(e) => {
            tracing::warn!(error = %e, "overlay unavailable");
            ctl.lock().error = Some(e);
        }
    }
    #[cfg(not(windows))]
    {
        ctl.lock().error = Some("The overlay is not implemented on this platform yet.".into());
    }
}

/// Show the current recording, or no longer. Call after it or the settings changed.
pub fn refresh(app: &AppHandle) {
    #[cfg(windows)]
    {
        use luhave_settings::OverlayCorner;

        let s = app.state::<AppState>().settings().overlay.clone();
        let recording = app.state::<crate::recording::RecordingSlot>().for_overlay();
        let ctl = app.state::<OverlayControl>();
        let i = ctl.lock();
        let on = s.enabled && !i.hidden;
        if let Some(w) = &i.window {
            w.update(|c| {
                c.corner = match s.corner {
                    OverlayCorner::TopLeft => luhave_overlay::Corner::TopLeft,
                    OverlayCorner::TopRight => luhave_overlay::Corner::TopRight,
                    OverlayCorner::BottomLeft => luhave_overlay::Corner::BottomLeft,
                    OverlayCorner::BottomRight => luhave_overlay::Corner::BottomRight,
                };
                c.recording = recording.filter(|_| on && s.recording);
                if !on {
                    c.message = None;
                }
            });
        }
    }
    #[cfg(not(windows))]
    let _ = app;
}

/// Show a short message, if the user wants them.
pub fn message(app: &AppHandle, text: &str, good: bool) {
    let s = app.state::<AppState>().settings().overlay.clone();
    if s.enabled && s.messages {
        show_message(app, text, good);
    }
}

fn show_message(app: &AppHandle, text: &str, good: bool) {
    #[cfg(windows)]
    {
        use std::time::{Duration, Instant};

        let ctl = app.state::<OverlayControl>();
        let i = ctl.lock();
        if let Some(w) = i.window.as_ref().filter(|_| !i.hidden) {
            // Errors take longer to read.
            let time = Duration::from_secs(if good { 3 } else { 7 });
            w.update(|c| {
                c.message = Some(luhave_overlay::Message {
                    text: text.to_owned(),
                    good,
                    until: Instant::now() + time,
                });
            });
        }
    }
    #[cfg(not(windows))]
    let _ = (app, text, good);
}

fn set_hidden(app: &AppHandle, hidden: bool) {
    app.state::<OverlayControl>().lock().hidden = hidden;
    refresh(app);
    if let Err(e) = app.emit(OVERLAY_STATE_EVENT, state(app)) {
        tracing::warn!(error = %e, "could not emit overlay state");
    }
}

/// Shortcut: hide the overlay, or show it again.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn toggle_from_hotkey(app: &AppHandle) {
    let usable = app.state::<AppState>().settings().overlay.enabled && state(app).error.is_none();
    if !usable {
        crate::hotkeys::feedback(app, Err("The overlay is turned off."));
        return;
    }
    let hidden = !state(app).hidden;
    set_hidden(app, hidden);
    crate::hotkeys::feedback(app, Ok("Overlay on"));
}

#[tauri::command]
pub async fn overlay_state(app: AppHandle) -> Result<OverlayState, String> {
    Ok(state(&app))
}

/// Show an example, also if it was hidden with the shortcut.
#[tauri::command]
pub async fn try_overlay(app: AppHandle) -> Result<(), String> {
    if let Some(e) = state(&app).error {
        return Err(e);
    }
    set_hidden(&app, false);
    show_message(&app, "This is how messages look", true);
    Ok(())
}
