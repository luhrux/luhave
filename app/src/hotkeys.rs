//! Global hotkeys: registers the bindings from settings and dispatches presses.

use std::sync::{Mutex, MutexGuard};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::state::AppState;

pub const HOTKEYS_STATE_EVENT: &str = "hotkeys-state";

/// Actions that do something today. Others are saved but not registered, so a key press
/// never silently does nothing while the UI claims it is bound.
const IMPLEMENTED: [&str; 7] = [
    "save_replay",
    "save_short_replay",
    "toggle_recording",
    "pause_recording",
    "take_screenshot",
    "toggle_mic_mute",
    "open_app",
];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyState {
    /// Registered system-wide.
    Active,
    /// Another program already uses this combination.
    InUse,
    Failed,
    /// No shortcut set.
    Unbound,
    /// The action itself is not implemented yet.
    NotAvailable,
}

#[derive(Debug, Clone, Serialize)]
pub struct HotkeyStatus {
    action: &'static str,
    binding: Option<String>,
    state: HotkeyState,
    message: Option<String>,
}

#[derive(Default)]
pub struct Hotkeys {
    #[cfg(windows)]
    service: Mutex<Option<luhave_hotkeys::HotkeyService>>,
    status: Mutex<Vec<HotkeyStatus>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Start the hotkey thread (Windows) and register the current bindings.
pub fn init(app: &AppHandle) {
    #[cfg(windows)]
    {
        let handle = app.clone();
        match luhave_hotkeys::HotkeyService::start(move |action| dispatch(&handle, action)) {
            Ok(svc) => *lock(&app.state::<Hotkeys>().service) = Some(svc),
            Err(e) => tracing::error!(error = %e, "global hotkeys unavailable"),
        }
    }
    apply(app);
}

/// (Re)register all bindings from the current settings and publish their status.
pub fn apply(app: &AppHandle) {
    let settings = app.state::<AppState>().settings().clone();
    let mut status = Vec::new();
    #[cfg(windows)]
    let mut bindings = Vec::new();
    for (action, binding) in settings.hotkeys.entries() {
        let mut st = HotkeyStatus {
            action,
            binding: binding.map(str::to_owned),
            state: HotkeyState::Unbound,
            message: None,
        };
        if !IMPLEMENTED.contains(&action) {
            st.state = HotkeyState::NotAvailable;
        } else if let Some(b) = binding {
            match b.parse::<luhave_settings::Hotkey>() {
                Ok(_h) => {
                    #[cfg(windows)]
                    bindings.push(luhave_hotkeys::Binding { action, hotkey: _h });
                    #[cfg(not(windows))]
                    {
                        st.state = HotkeyState::Failed;
                        st.message =
                            Some("Global hotkeys are not implemented on this platform yet.".into());
                    }
                }
                Err(e) => {
                    st.state = HotkeyState::Failed;
                    st.message = Some(e.to_string());
                }
            }
        }
        status.push(st);
    }

    #[cfg(windows)]
    {
        let hk = app.state::<Hotkeys>();
        let service = lock(&hk.service);
        let results = match service.as_ref() {
            Some(svc) => svc.set_bindings(bindings).map_err(|e| e.to_string()),
            None => Err("The hotkey service could not start.".to_string()),
        };
        match results {
            Ok(results) => {
                for (action, reg) in results {
                    if let Some(st) = status.iter_mut().find(|s| s.action == action) {
                        (st.state, st.message) = match reg {
                            luhave_hotkeys::Registration::Active => (HotkeyState::Active, None),
                            luhave_hotkeys::Registration::InUse => (
                                HotkeyState::InUse,
                                Some("Another program already uses this shortcut. Choose a different one.".into()),
                            ),
                            luhave_hotkeys::Registration::Failed(m) => (HotkeyState::Failed, Some(m)),
                        };
                    }
                }
            }
            Err(e) => {
                for st in status
                    .iter_mut()
                    .filter(|s| s.binding.is_some() && IMPLEMENTED.contains(&s.action))
                {
                    st.state = HotkeyState::Failed;
                    st.message = Some(e.clone());
                }
            }
        }
    }

    *lock(&app.state::<Hotkeys>().status) = status.clone();
    if let Err(e) = app.emit(HOTKEYS_STATE_EVENT, status) {
        tracing::warn!(error = %e, "could not emit hotkey state");
    }
}

#[tauri::command]
pub async fn hotkeys_state(app: AppHandle) -> Result<Vec<HotkeyStatus>, String> {
    Ok(lock(&app.state::<Hotkeys>().status).clone())
}

/// Confirmation sound for hotkey-triggered actions (if enabled).
pub fn feedback(app: &AppHandle, ok: bool) {
    #[cfg(windows)]
    if app.state::<AppState>().settings().general.hotkey_sound {
        luhave_hotkeys::feedback_sound(ok);
    }
    #[cfg(not(windows))]
    let _ = (app, ok);
}

/// Runs on the hotkey thread: hand everything off immediately.
#[cfg(windows)]
fn dispatch(app: &AppHandle, action: &'static str) {
    match action {
        "save_replay" => crate::replay::save_from_hotkey(app, false),
        "save_short_replay" => crate::replay::save_from_hotkey(app, true),
        "toggle_recording" => crate::recording::toggle_from_hotkey(app),
        "pause_recording" => crate::recording::toggle_pause_from_hotkey(app),
        "take_screenshot" => crate::screenshots::take_from_hotkey(app),
        "toggle_mic_mute" => crate::audio::toggle_mute_from_hotkey(app),
        "open_app" => {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || crate::show_main_window(&handle));
        }
        other => tracing::warn!(action = other, "hotkey for unimplemented action"),
    }
}
