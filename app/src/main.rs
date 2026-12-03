// Release builds are GUI apps on Windows: no console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod clips;
mod commands;
mod games;
mod hotkeys;
mod logging;
#[cfg(target_os = "linux")]
mod media_server;
mod overlay;
mod profiles;
mod recording;
mod recovery;
mod replay;
mod screenshots;
mod setup;
mod source;
mod state;

use luhave_core::AppPaths;
use luhave_settings::{Settings, Theme};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, RunEvent, WebviewWindowBuilder};

use crate::state::AppState;

const MAIN_WINDOW: &str = "main";

fn main() {
    if let Err(e) = run() {
        // Logging may not be up yet, and release builds have no console: show a message too.
        tracing::error!(error = %e, "fatal startup error");
        eprintln!("Luhave failed to start: {e}");
        luhave_core::dialog::show_error("Luhave could not start", &with_log_hint(&e));
        std::process::exit(1);
    }
}

/// Add where the log files are, for error messages outside the normal window.
fn with_log_hint(error: &str) -> String {
    match AppPaths::resolve() {
        Ok(p) => format!(
            "{error}

Log files: {}",
            p.log_dir.display()
        ),
        Err(_) => error.to_owned(),
    }
}

fn run() -> Result<(), String> {
    let paths = AppPaths::resolve().map_err(|e| e.to_string())?;
    paths.ensure_internal_dirs().map_err(|e| e.to_string())?;
    let _log_guard = logging::init(&paths.log_dir)?;
    luhave_media::install_log_bridge();
    tracing::info!(version = luhave_core::APP_VERSION, data_dir = %paths.data_dir.display(), "starting Luhave");

    // Only a new installation goes through the first-start setup. Its settings are first written
    // when that is finished, so whoever has a file was using Luhave before.
    let new_installation = !paths.settings_file().exists();
    let mut loaded = luhave_settings::load(&paths.settings_file()).map_err(|e| e.to_string())?;
    if !new_installation {
        loaded.settings.general.first_run_complete = true;
    }
    for w in &loaded.warnings {
        tracing::warn!(warning = %w, "settings load");
    }
    let library = luhave_library::Library::open(&paths.database_file()).map_err(|e| {
        tracing::error!(error = %e, "cannot open library database");
        e.to_string()
    });
    let start_minimized = loaded.settings.general.start_minimized;
    let journal = recovery::Journal::new(&paths.data_dir);
    let state = AppState::new(paths, loaded.settings, loaded.warnings, library);

    let app = tauri::Builder::default()
        // Must be registered first: a second launch focuses the existing instance.
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            // `luhave save-replay` does the same as that shortcut, for desktops that run a command
            // when keys are pressed.
            let action = argv.get(1).map(|a| a.replace('-', "_"));
            if !action.is_some_and(|a| hotkeys::dispatch(app, &a)) {
                show_main_window(app);
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(state)
        .manage(recording::RecordingSlot::default())
        .manage(replay::ReplayControl::default())
        .manage(hotkeys::Hotkeys::default())
        .manage(games::GameWatcher::default())
        .manage(overlay::OverlayControl::default())
        .manage(journal)
        .invoke_handler(tauri::generate_handler![
            commands::notices,
            commands::dismiss_notices,
            replay::replay_state,
            hotkeys::hotkeys_state,
            #[cfg(target_os = "linux")]
            hotkeys::configure_hotkeys,
            overlay::overlay_state,
            overlay::try_overlay,
            audio::audio_state,
            audio::set_mic_muted,
            audio::audio_devices,
            replay::save_replay,
            recording::recording_state,
            recording::start_recording,
            recording::stop_recording,
            recording::pause_recording,
            commands::bootstrap,
            commands::save_settings,
            commands::storage_info,
            commands::library_stats,
            commands::list_clips,
            commands::size_estimates,
            commands::open_folder,
            commands::encoder_status,
            commands::open_support_page,
            games::games_state,
            games::running_programs,
            games::pick_game,
            games::library_games,
            setup::setup_check,
            profiles::check_profile,
            profiles::profile_hints,
            profiles::export_profile,
            profiles::import_profile,
            clips::open_clip,
            clips::set_clip_favorite,
            clips::rename_clip,
            clips::delete_clip,
            clips::reveal_clip,
            clips::trim_clip,
            source::capture_sources,
            #[cfg(target_os = "linux")]
            source::linux::choose_source,
            screenshots::take_screenshot,
            screenshots::list_screenshots,
            screenshots::open_screenshot,
            screenshots::reveal_screenshot,
            screenshots::delete_screenshot,
        ])
        .setup(move |app| {
            app.manage(luhave_engine::Engine::new());
            #[cfg(target_os = "linux")]
            app.manage(source::Sharing::default());
            audio::apply(app.handle());
            if let Err(e) = build_tray(app.handle()) {
                // Returning the error would make Tauri panic without a visible message.
                tracing::error!(error = %e, "could not create the tray icon");
                luhave_core::dialog::show_error(
                    "Luhave could not start",
                    &with_log_hint(&format!("The tray icon could not be created: {e}")),
                );
                std::process::exit(1);
            }
            games::spawn(app.handle().clone());
            source::spawn_watcher(app.handle().clone());
            spawn_encoder_probe(app.handle().clone());
            overlay::init(app.handle());
            hotkeys::init(app.handle());
            clips::spawn_thumbnailer(app.handle().clone());
            recovery::spawn_recovery(app.handle().clone());
            if !start_minimized {
                show_main_window(app.handle());
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .map_err(|e| format!("failed to initialise the UI runtime: {e}"))?;

    app.run(|app, event| match event {
        RunEvent::ExitRequested {
            code: None, api, ..
        } => {
            // The last window was closed (not an explicit Quit). The window and its
            // WebView are already destroyed, freeing their memory; keep the process
            // alive in the tray if the user wants that.
            let keep = app.state::<AppState>().settings().general.close_to_tray;
            if keep {
                api.prevent_exit();
                tracing::info!("main window closed; running in tray");
            }
        }
        RunEvent::Exit => {
            // Finalise an in-progress recording so the file is complete, then stop capture.
            recording::stop_on_exit(app);
            let _ = app.state::<luhave_engine::Engine>().shutdown();
            tracing::info!("exiting");
        }
        _ => {}
    });
    Ok(())
}

/// Event carrying the current notices list (see `AppState::push_notice`).
pub const NOTICES_EVENT: &str = "notices";

pub fn emit_notices(app: &AppHandle) {
    let notices = app.state::<AppState>().notices();
    if let Err(e) = tauri::Emitter::emit(app, NOTICES_EVENT, notices) {
        tracing::warn!(error = %e, "could not emit notices");
    }
}

/// Event emitted when the encoder probe has finished.
pub const ENCODERS_READY_EVENT: &str = "encoders-ready";

/// Probe encoders off the main thread (opens real encoder sessions; takes ~2 s).
fn spawn_encoder_probe(app: AppHandle) {
    let spawned = std::thread::Builder::new()
        .name("encoder-probe".into())
        .spawn(move || {
            let report = luhave_media::probe_all();
            tracing::info!(ms = report.duration_ms, "encoder probe finished");
            app.state::<AppState>().set_encoders(report);
            if let Err(e) = tauri::Emitter::emit(&app, ENCODERS_READY_EVENT, ()) {
                tracing::warn!(error = %e, "could not emit encoders-ready");
            }
            // Encoders known: start the instant-replay buffer if enabled.
            replay::apply_async(&app);
        });
    if let Err(e) = spawned {
        tracing::error!(error = %e, "could not start encoder probe thread");
    }
}

/// Show the main window, creating it (and its WebView) if it does not exist.
pub fn show_main_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(MAIN_WINDOW) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    let Some(config) = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == MAIN_WINDOW)
        .cloned()
    else {
        tracing::error!("main window config missing");
        return;
    };
    // Created hidden; the UI's `bootstrap` command shows it once rendered.
    let state = app.state::<AppState>();
    let built = WebviewWindowBuilder::from_config(app, &config).and_then(|b| {
        if state.paths.self_contained {
            // Portable copies keep the web view's cache in their own folder too.
            b.data_directory(state.paths.data_dir.join("cache").join("webview"))
                .build()
        } else {
            b.build()
        }
    });
    match built {
        Ok(w) => {
            let settings = app.state::<AppState>().settings().clone();
            set_theme(&w, &settings);
        }
        Err(e) => {
            tracing::error!(error = %e, "could not create main window");
            let text = with_log_hint(&format!(
                "The window could not be opened: {e}

Luhave is still running in the tray. Quit it                  there and start it again. If that does not help, restart the computer."
            ));
            // On its own thread: recording and shortcuts keep working while the message is open.
            let _ = std::thread::Builder::new()
                .name("error-message".into())
                .spawn(move || {
                    luhave_core::dialog::show_error("Luhave could not open its window", &text)
                });
        }
    }
}

/// Native title bar / window chrome follows the app theme.
pub fn apply_window_theme(app: &AppHandle, settings: &Settings) {
    if let Some(w) = app.get_webview_window(MAIN_WINDOW) {
        set_theme(&w, settings);
    }
}

fn set_theme(w: &tauri::WebviewWindow, settings: &Settings) {
    let theme = match settings.appearance.theme {
        Theme::Dark => Some(tauri::Theme::Dark),
        Theme::Light => Some(tauri::Theme::Light),
        Theme::System => None,
    };
    if let Err(e) = w.set_theme(theme) {
        tracing::debug!(error = %e, "set_theme failed");
    }
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open Luhave", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Luhave", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &quit])?;

    let mut tray = TrayIconBuilder::with_id("luhave-tray")
        .tooltip("Luhave")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show_main_window(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}
