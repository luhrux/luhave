//! Audio settings → engine, mic mute, and audio status for the UI.

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::state::AppState;

pub const AUDIO_STATE_EVENT: &str = "audio-state";

#[derive(Clone, Serialize)]
pub struct AudioUiState {
    mic_muted: bool,
    #[cfg(windows)]
    sources: Vec<luhave_engine::AudioSourceStatus>,
    #[cfg(not(windows))]
    sources: Vec<()>,
}

/// The engine's audio configuration derived from settings.
#[cfg(windows)]
pub fn engine_settings(s: &luhave_settings::Settings) -> luhave_engine::AudioSettings {
    let a = &s.audio;
    let device = |s: &luhave_settings::AudioSource| {
        s.enabled.then(|| luhave_engine::DeviceSettings {
            volume: s.volume,
            device: s.device_id.clone(),
        })
    };
    luhave_engine::AudioSettings {
        system: device(&a.system),
        game: a.game.enabled.then_some(a.game.volume),
        microphone: device(&a.microphone),
        separate_tracks: a.separate_tracks,
    }
}

/// Push the current audio settings to the engine (used by consumers started afterwards).
pub fn apply(app: &AppHandle) {
    #[cfg(windows)]
    {
        let settings = app.state::<AppState>().settings().clone();
        app.state::<luhave_engine::Engine>()
            .set_audio_settings(engine_settings(&settings));
    }
    #[cfg(not(windows))]
    let _ = app;
}

pub fn ui_state(app: &AppHandle) -> AudioUiState {
    #[cfg(windows)]
    {
        let engine = app.state::<luhave_engine::Engine>();
        AudioUiState {
            mic_muted: engine.mic_muted(),
            sources: engine.audio_status(),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        AudioUiState {
            mic_muted: false,
            sources: Vec::new(),
        }
    }
}

pub fn emit_state(app: &AppHandle) {
    if let Err(e) = app.emit(AUDIO_STATE_EVENT, ui_state(app)) {
        tracing::warn!(error = %e, "could not emit audio state");
    }
}

#[derive(Serialize)]
pub struct Device {
    id: String,
    name: String,
    default: bool,
}

#[derive(Serialize, Default)]
pub struct Devices {
    outputs: Vec<Device>,
    inputs: Vec<Device>,
}

/// Connected speakers, headphones and microphones.
#[tauri::command]
pub async fn audio_devices() -> Result<Devices, String> {
    #[cfg(windows)]
    return crate::clips::blocking(|| {
        let (outputs, inputs) = luhave_audio::devices()?;
        let list = |d: Vec<luhave_audio::Device>| {
            d.into_iter()
                .map(|d| Device {
                    id: d.id,
                    name: d.name,
                    default: d.default,
                })
                .collect()
        };
        Ok(Devices {
            outputs: list(outputs),
            inputs: list(inputs),
        })
    })
    .await;
    #[cfg(not(windows))]
    Ok(Devices::default())
}

#[tauri::command]
pub async fn audio_state(app: AppHandle) -> Result<AudioUiState, String> {
    Ok(ui_state(&app))
}

#[tauri::command]
pub async fn set_mic_muted(app: AppHandle, muted: bool) -> Result<AudioUiState, String> {
    set_muted(&app, muted);
    Ok(ui_state(&app))
}

fn set_muted(app: &AppHandle, muted: bool) {
    #[cfg(windows)]
    app.state::<luhave_engine::Engine>().set_mic_muted(muted);
    tracing::info!(muted, "microphone mute");
    emit_state(app);
}

/// Hotkey: toggle mic mute, with audible feedback.
pub fn toggle_mute_from_hotkey(app: &AppHandle) {
    let muted = ui_state(app).mic_muted;
    set_muted(app, !muted);
    let recorded = app.state::<AppState>().settings().audio.microphone.enabled;
    let text = if !recorded {
        "The microphone is not recorded"
    } else if muted {
        "Microphone on"
    } else {
        "Microphone muted"
    };
    crate::hotkeys::feedback(app, Ok(text));
}
