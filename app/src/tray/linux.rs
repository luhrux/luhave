//! StatusNotifierItem, the tray of KDE and most other desktops; GNOME has one with an extension. Tauri's
//! own goes through a GPL library.

use std::sync::atomic::{AtomicBool, Ordering};

use ksni::blocking::TrayMethods;
use ksni::menu::StandardItem;
use ksni::{Icon, MenuItem, OfflineReason, ToolTip};
use tauri::AppHandle;

use crate::show_main_window;

static VISIBLE: AtomicBool = AtomicBool::new(true);

pub fn visible() -> bool {
    VISIBLE.load(Ordering::Relaxed)
}

struct Tray(AppHandle);

impl Tray {
    fn open(&mut self) {
        let app = self.0.clone();
        let _ = self.0.run_on_main_thread(move || show_main_window(&app));
    }
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "luhave".into()
    }

    fn title(&self) -> String {
        "Luhave".into()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: "Luhave".into(),
            ..Default::default()
        }
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        let Some(icon) = self.0.default_window_icon() else {
            return Vec::new();
        };
        let mut data = icon.rgba().to_vec();
        for px in data.as_chunks_mut::<4>().0 {
            px.rotate_right(1); // RGBA to ARGB
        }
        vec![Icon {
            width: icon.width() as i32,
            height: icon.height() as i32,
            data,
        }]
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.open();
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let item = |label: &str, activate: Box<dyn Fn(&mut Self) + Send>| {
            StandardItem {
                label: label.into(),
                activate,
                ..Default::default()
            }
            .into()
        };
        vec![
            item("Open Luhave", Box::new(Self::open)),
            item("Quit Luhave", Box::new(|t| t.0.exit(0))),
        ]
    }

    fn watcher_online(&self) {
        VISIBLE.store(true, Ordering::Relaxed);
    }

    fn watcher_offline(&self, reason: OfflineReason) -> bool {
        tracing::info!(?reason, "this desktop shows no tray icons");
        VISIBLE.store(false, Ordering::Relaxed);
        true // It appears when the desktop gets a tray.
    }
}

/// Luhave also works without a tray, so a failure is only logged.
pub fn build(app: &AppHandle) -> tauri::Result<()> {
    let tray = Tray(app.clone());
    // Does not wait for the desktop's tray, but for the bus.
    let spawned = std::thread::Builder::new()
        .name("tray".into())
        .spawn(move || {
            if let Err(e) = tray.assume_sni_available(true).spawn() {
                tracing::warn!(error = %e, "no tray icon");
                VISIBLE.store(false, Ordering::Relaxed);
            }
        });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "no tray icon");
        VISIBLE.store(false, Ordering::Relaxed);
    }
    Ok(())
}
