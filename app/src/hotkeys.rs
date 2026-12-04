//! Global hotkeys: registers the bindings from settings and dispatches presses.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use luhave_hotkeys::{Binding, HotkeyService, Registration};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::state::AppState;

pub const HOTKEYS_STATE_EVENT: &str = "hotkeys-state";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyState {
    /// Registered.
    Active,
    /// Another program already uses this combination.
    InUse,
    Failed,
    /// No shortcut set.
    Unbound,
    /// The desktop asks the user first.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Asking,
}

#[derive(Debug, Clone, Serialize)]
pub struct HotkeyStatus {
    action: &'static str,
    /// The keys, as the settings or the desktop have them.
    binding: Option<String>,
    state: HotkeyState,
    message: Option<String>,
}

/// Who decides about the keys.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyManager {
    /// Luhave, for the whole system.
    #[default]
    Luhave,
    /// Luhave, but on Wayland only while an X11 program (most games) has the keyboard.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Xwayland,
    /// The desktop; the settings are only what Luhave asks it for.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Desktop,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct HotkeysUiState {
    manager: KeyManager,
    /// Whether the desktop has settings for them that can be opened.
    desktop_settings: bool,
    /// How to start Luhave, for shortcuts that run a command.
    command: String,
    /// What is printed on keys, by their names in the settings.
    labels: HashMap<String, String>,
    list: Vec<HotkeyStatus>,
}

#[derive(Default)]
pub struct Hotkeys {
    service: Mutex<Option<Arc<HotkeyService>>>,
    state: Mutex<HotkeysUiState>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Start the hotkey service and register the current bindings.
pub fn init(app: &AppHandle) {
    // The desktop's service can take a while to answer.
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        match start(&app) {
            Ok(svc) => *lock(&app.state::<Hotkeys>().service) = Some(Arc::new(svc)),
            Err(e) => tracing::error!(error = %e, "global hotkeys unavailable"),
        }
        apply(&app);
    });
}

fn start(app: &AppHandle) -> Result<HotkeyService, luhave_hotkeys::HotkeyError> {
    let (pressed, changed) = (app.clone(), app.clone());
    HotkeyService::start(
        move |action| {
            dispatch(&pressed, action);
        },
        move || {
            let app = changed.clone();
            tauri::async_runtime::spawn_blocking(move || apply(&app));
        },
    )
}

#[cfg(windows)]
fn manager(_svc: &HotkeyService) -> (KeyManager, bool) {
    (KeyManager::Luhave, false)
}

#[cfg(target_os = "linux")]
fn manager(svc: &HotkeyService) -> (KeyManager, bool) {
    match svc.manager() {
        luhave_hotkeys::Manager::Luhave => (KeyManager::Luhave, false),
        luhave_hotkeys::Manager::XwaylandOnly => (KeyManager::Xwayland, false),
        luhave_hotkeys::Manager::Desktop { settings } => (KeyManager::Desktop, settings),
    }
}

/// What an action does, for the desktop's settings.
fn description(action: &str) -> &'static str {
    match action {
        "save_replay" => "Save instant replay",
        "save_short_replay" => "Save a short clip",
        "toggle_recording" => "Start or stop recording",
        "pause_recording" => "Pause or resume recording",
        "take_screenshot" => "Take a screenshot",
        "toggle_mic_mute" => "Mute or unmute the microphone",
        "toggle_overlay" => "Show or hide the overlay",
        "open_app" => "Open Luhave",
        _ => "",
    }
}

/// (Re)register all bindings from the current settings and publish their status. Where the desktop
/// decides, this can wait for the user.
pub fn apply(app: &AppHandle) {
    let settings = app.state::<AppState>().settings().clone();
    let service = lock(&app.state::<Hotkeys>().service).clone();
    let (manager, desktop_settings) = service.as_deref().map(manager).unwrap_or_default();
    let mut list = Vec::new();
    let mut bindings = Vec::new();
    for (action, binding) in settings.hotkeys.entries() {
        let mut st = HotkeyStatus {
            action,
            binding: binding.map(str::to_owned),
            state: HotkeyState::Unbound,
            message: None,
        };
        // There is no overlay on Linux yet.
        let exists = cfg!(windows) || action != "toggle_overlay";
        if let Some(b) = binding.filter(|_| exists) {
            match b.parse::<luhave_settings::Hotkey>() {
                Ok(hotkey) => bindings.push(Binding {
                    action,
                    hotkey,
                    description: description(action),
                }),
                Err(e) => {
                    st.state = HotkeyState::Failed;
                    st.message = Some(e.to_string());
                }
            }
        }
        list.push(st);
    }

    let set = |list: &mut Vec<HotkeyStatus>, action, state, message| {
        if let Some(st) = list.iter_mut().find(|s| s.action == action) {
            (st.state, st.message) = (state, message);
        }
    };
    let results = match &service {
        // The desktop's question would come out of nowhere before the first-start setup is done.
        Some(_) if manager == KeyManager::Desktop && !settings.general.first_run_complete => {
            Ok(Vec::new())
        }
        Some(svc) => {
            if manager == KeyManager::Desktop {
                let mut asking = list.clone();
                for b in &bindings {
                    set(&mut asking, b.action, HotkeyState::Asking, None);
                }
                publish(app, manager, desktop_settings, asking);
            }
            svc.set_bindings(bindings.clone())
                .map_err(|e| e.to_string())
        }
        None => Err("The hotkey service could not start.".to_string()),
    };
    match results {
        Ok(results) => {
            for (action, reg) in results {
                let (state, message) = match reg {
                    Registration::Active => (HotkeyState::Active, None),
                    Registration::Desktop(keys) => {
                        if let Some(st) = list.iter_mut().find(|s| s.action == action) {
                            st.binding = Some(keys).filter(|k| !k.is_empty());
                        }
                        let unset = list
                            .iter()
                            .any(|s| s.action == action && s.binding.is_none());
                        if unset {
                            let why = "It has no keys in your desktop's settings.";
                            (HotkeyState::Unbound, Some(why.into()))
                        } else {
                            (HotkeyState::Active, None)
                        }
                    }
                    Registration::InUse => (
                        HotkeyState::InUse,
                        Some(
                            "Another program already uses this shortcut. Choose a different one."
                                .into(),
                        ),
                    ),
                    Registration::Failed(m) => (HotkeyState::Failed, Some(m)),
                };
                set(&mut list, action, state, message);
            }
        }
        Err(e) => {
            for b in &bindings {
                set(&mut list, b.action, HotkeyState::Failed, Some(e.clone()));
            }
        }
    }
    publish(app, manager, desktop_settings, list);
}

/// An AppImage runs from a folder that changes with every start, so its own file counts.
fn command() -> String {
    std::env::var("APPIMAGE")
        .ok()
        .or_else(|| Some(std::env::current_exe().ok()?.display().to_string()))
        .unwrap_or_else(|| "luhave".into())
}

fn publish(app: &AppHandle, manager: KeyManager, desktop_settings: bool, list: Vec<HotkeyStatus>) {
    let state = HotkeysUiState {
        // The desktop has its own words for keys.
        labels: match manager {
            KeyManager::Desktop => HashMap::new(),
            _ => luhave_hotkeys::key_labels(),
        },
        manager,
        desktop_settings,
        command: command(),
        list,
    };
    *lock(&app.state::<Hotkeys>().state) = state.clone();
    if let Err(e) = app.emit(HOTKEYS_STATE_EVENT, state) {
        tracing::warn!(error = %e, "could not emit hotkey state");
    }
}

#[tauri::command]
pub async fn hotkeys_state(app: AppHandle) -> Result<HotkeysUiState, String> {
    Ok(lock(&app.state::<Hotkeys>().state).clone())
}

/// Let the user change the keys where the desktop decides about them.
#[cfg(target_os = "linux")]
#[tauri::command]
pub async fn configure_hotkeys(app: AppHandle) -> Result<(), String> {
    crate::clips::blocking(move || {
        let service = lock(&app.state::<Hotkeys>().service).clone();
        if let Some(svc) = service {
            svc.configure()?;
            apply(&app);
        }
        Ok(())
    })
    .await
}

/// Tell the user how a hotkey-triggered action went: sound and overlay, as far as enabled.
pub fn feedback(app: &AppHandle, result: Result<&str, &str>) {
    let ok = result.is_ok();
    crate::overlay::message(app, result.unwrap_or_else(|e| e), ok);
    if app.state::<AppState>().settings().general.hotkey_sound {
        #[cfg(windows)]
        luhave_hotkeys::feedback_sound(ok);
        #[cfg(target_os = "linux")]
        luhave_audio::feedback_sound(ok);
    }
}

/// Do what a shortcut is for; false if there is no such action. Runs on the hotkey thread: everything
/// is handed off immediately.
pub fn dispatch(app: &AppHandle, action: &str) -> bool {
    match action {
        "save_replay" => crate::replay::save_from_hotkey(app, false),
        "save_short_replay" => crate::replay::save_from_hotkey(app, true),
        "toggle_recording" => crate::recording::toggle_from_hotkey(app),
        "pause_recording" => crate::recording::toggle_pause_from_hotkey(app),
        "take_screenshot" => crate::screenshots::take_from_hotkey(app),
        "toggle_mic_mute" => crate::audio::toggle_mute_from_hotkey(app),
        "toggle_overlay" => crate::overlay::toggle_from_hotkey(app),
        "open_app" => {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || crate::show_main_window(&handle));
        }
        _ => return false,
    }
    true
}
