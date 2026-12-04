//! Linux: on Wayland the desktop owns all shortcuts, so it is asked for them: KDE through its own
//! service, others through the GlobalShortcuts portal (GNOME 48 and newer, Hyprland). On X11 Luhave
//! takes them itself. Wayland desktops with neither only get the X11 ones, which work while a
//! program that runs through Xwayland has the keyboard. Most games do.

mod kde;
mod keys;
mod portal;
mod x11;

use std::sync::Arc;

use crate::{Binding, HotkeyError, Registration, Results};

/// What is printed on the keys whose names in the settings are those of a US keyboard.
pub fn key_labels() -> std::collections::HashMap<String, String> {
    keys::Layout::current().labels()
}

/// Who decides about the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Manager {
    /// Luhave, for the whole system.
    Luhave,
    /// Luhave, but only while an X11 program has the keyboard.
    XwaylandOnly,
    /// The desktop. The keys Luhave asks for are only a suggestion.
    Desktop {
        /// Whether it can show its own settings for them.
        settings: bool,
    },
}

enum Backend {
    X11(x11::Grabs),
    Kde(kde::Accel),
    Portal(portal::Shortcuts),
    /// Wayland without any way to get shortcuts, and why.
    Nothing(String),
}

pub struct HotkeyService {
    backend: Backend,
    manager: Manager,
}

impl HotkeyService {
    /// `on_hotkey(action)` runs for every press and must return quickly. `on_change` runs when the
    /// desktop has changed the keys; ask for them with [`Self::set_bindings`] again.
    pub fn start(
        on_hotkey: impl Fn(&str) + Send + Sync + 'static,
        on_change: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, HotkeyError> {
        let on_hotkey = Arc::new(on_hotkey);
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        if desktop.split(':').any(|d| d.eq_ignore_ascii_case("KDE")) {
            let f = on_hotkey.clone();
            match kde::Accel::start(move |a| f(a)) {
                Ok(a) => {
                    let (backend, manager) = (Backend::Kde(a), Manager::Luhave);
                    return Ok(Self { backend, manager });
                }
                Err(e) => tracing::warn!(error = %e, "KDE's shortcut service"),
            }
        }
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
        let x11 = |manager| {
            let f = on_hotkey.clone();
            let grabs = x11::Grabs::start(move |a| f(a)).map_err(HotkeyError::Start)?;
            let backend = Backend::X11(grabs);
            Ok(Self { backend, manager })
        };
        if !wayland {
            return x11(Manager::Luhave);
        }
        match portal::version() {
            Ok(v) => {
                let manager = Manager::Desktop { settings: v >= 2 };
                let backend =
                    Backend::Portal(portal::Shortcuts::new(move |a| on_hotkey(a), on_change));
                Ok(Self { backend, manager })
            }
            Err(e) => {
                tracing::info!(error = %e, "no GlobalShortcuts portal");
                x11(Manager::XwaylandOnly).or_else(|e| {
                    tracing::warn!(error = %e, "no shortcuts on this desktop");
                    let why = "This desktop does not let programs have shortcuts.";
                    let (backend, manager) = (Backend::Nothing(why.into()), Manager::XwaylandOnly);
                    Ok(Self { backend, manager })
                })
            }
        }
    }

    pub fn manager(&self) -> Manager {
        self.manager
    }

    /// Replace all bindings. Returns the outcome per action, in order. The desktop may ask the user
    /// first; this waits for that.
    pub fn set_bindings(&self, bindings: Vec<Binding>) -> Result<Results, HotkeyError> {
        Ok(match &self.backend {
            Backend::X11(g) => {
                // Through Xwayland GNOME seems to agree to its own keys, too.
                let taken: Vec<&str> = bindings
                    .iter()
                    .filter(|b| {
                        self.manager == Manager::XwaylandOnly
                            && keys::on_gnome()
                            && keys::gnome_uses(&b.hotkey)
                    })
                    .map(|b| b.action)
                    .collect();
                let mut results = g.set(bindings);
                for (action, r) in &mut results {
                    if *r == Registration::Active && taken.contains(action) {
                        *r = Registration::InUse;
                    }
                }
                results
            }
            Backend::Kde(k) => k.set(bindings),
            Backend::Portal(p) => p.set(&bindings),
            Backend::Nothing(why) => bindings
                .iter()
                .map(|b| (b.action, Registration::Failed(why.clone())))
                .collect(),
        })
    }

    /// The user wants to change the keys in the desktop: show its settings, or ask again after they
    /// declined (the next [`Self::set_bindings`] does that).
    pub fn configure(&self) -> Result<(), String> {
        match &self.backend {
            Backend::X11(_) | Backend::Kde(_) | Backend::Nothing(_) => Ok(()),
            Backend::Portal(p) => p.configure(),
        }
    }
}
