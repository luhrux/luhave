//! The GlobalShortcuts portal: the desktop asks the user about the shortcuts, remembers the answer
//! and says when one is pressed.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use luhave_core::portal::{
    Options, PORTAL, PORTAL_PATH, PortalError, Results as Answer, SESSION, connect, request, take,
};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

use super::keys::{for_gnome, on_gnome, trigger};
use crate::{Binding, Registration, Results};

const INTERFACE: &str = "org.freedesktop.portal.GlobalShortcuts";

const DECLINED: &str =
    "Your desktop does not let Luhave use shortcuts, because the question was declined.";

type Callbacks = (Box<dyn Fn(&str) + Send + Sync>, Box<dyn Fn() + Send + Sync>);
type Listed = Vec<(String, HashMap<String, OwnedValue>)>;

#[derive(Default)]
struct State {
    session: Option<Session>,
    /// The keys per action, in the desktop's words.
    triggers: HashMap<String, String>,
    /// Actions of the session.
    asked: Vec<&'static str>,
    /// Why not to ask again by ourselves.
    refused: Option<String>,
}

struct Session {
    bus: Connection,
    path: OwnedObjectPath,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self
            .bus
            .call_method(Some(PORTAL), &self.path, Some(SESSION), "Close", &());
        let _ = self.bus.clone().close();
    }
}

struct Inner {
    state: Mutex<State>,
    callbacks: Callbacks,
}

pub struct Shortcuts {
    inner: Arc<Inner>,
    /// Held while the desktop asks the user.
    asking: Mutex<()>,
}

/// Version of the portal, or why there is none.
pub fn version() -> zbus::Result<u32> {
    let bus = Connection::session()?;
    let portal = Proxy::new(&bus, PORTAL, PORTAL_PATH, INTERFACE)?;
    portal.get_property("version")
}

fn lock(i: &Inner) -> MutexGuard<'_, State> {
    i.state.lock().unwrap_or_else(|p| p.into_inner())
}

fn triggers(listed: Listed) -> HashMap<String, String> {
    listed
        .into_iter()
        .map(|(id, mut about)| {
            let t = take::<String>(&mut about, "trigger_description").unwrap_or_default();
            // GNOME says "Press <Shift><Alt>F10".
            (id, t.replace('<', "").replace('>', "+"))
        })
        .collect()
}

impl Shortcuts {
    pub fn new(
        on_hotkey: impl Fn(&str) + Send + Sync + 'static,
        on_change: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let inner = Inner {
            state: Mutex::default(),
            callbacks: (Box::new(on_hotkey), Box::new(on_change)),
        };
        Self {
            inner: Arc::new(inner),
            asking: Mutex::default(),
        }
    }

    pub fn set(&self, bindings: &[Binding]) -> Results {
        let _one = self.asking.lock().unwrap_or_else(|p| p.into_inner());
        let missing = {
            let s = lock(&self.inner);
            s.refused.is_none()
                && !bindings.is_empty()
                && (s.session.is_none() || bindings.iter().any(|b| !s.asked.contains(&b.action)))
        };
        if missing {
            // Shortcuts can only be added to a new session.
            let old = lock(&self.inner).session.take();
            drop(old);
            if let Err(e) = self.ask(bindings) {
                tracing::warn!(error = %e, "no shortcuts from the desktop");
                lock(&self.inner).refused = Some(match e {
                    PortalError::Cancelled => DECLINED.into(),
                    e => format!("Your desktop did not set up the shortcuts: {e}."),
                });
            }
        }
        let s = lock(&self.inner);
        bindings
            .iter()
            .map(|b| {
                let result = match (s.triggers.get(b.action), &s.refused) {
                    (_, Some(why)) => Registration::Failed(why.clone()),
                    (Some(t), None) => Registration::Desktop(t.clone()),
                    (None, None) => {
                        Registration::Failed("Your desktop left this shortcut out.".into())
                    }
                };
                (b.action, result)
            })
            .collect()
    }

    fn ask(&self, bindings: &[Binding]) -> Result<(), PortalError> {
        let bus = connect()?;
        let r = self.ask_on(&bus, bindings);
        if r.is_err() {
            let _ = bus.close();
        }
        r
    }

    fn ask_on(&self, bus: &Connection, bindings: &[Binding]) -> Result<(), PortalError> {
        let failed = PortalError::bus;
        let portal = Proxy::new(bus, PORTAL, PORTAL_PATH, INTERFACE)
            .map_err(failed("connecting to the desktop"))?;
        let mut options = Options::new();
        // Always the same: KDE remembers the shortcuts of programs it does not know by this name.
        options.insert("session_handle_token", "luhave".into());
        let mut r = request(bus, "CreateSession", options, |m, o| {
            portal.call::<_, _, OwnedObjectPath>(m, &(o,))
        })?;
        let path = take::<String>(&mut r, "session_handle")
            .and_then(|p| OwnedObjectPath::try_from(p).ok())
            .ok_or_else(|| PortalError::missing("the session"))?;
        let session = Session {
            bus: bus.clone(),
            path: path.clone(),
        };
        let signals = portal
            .receive_all_signals()
            .map_err(failed("listening for shortcuts"))?;

        let listed = |mut r: Answer| take_list(&mut r).map(triggers);
        // Already agreed to? Then do not bother the user.
        let known = || {
            let answer = request(bus, "ListShortcuts", Options::new(), |m, o| {
                portal.call::<_, _, OwnedObjectPath>(m, &(&path, o))
            });
            answer.ok().and_then(listed)
        };
        let agreed = match known() {
            Some(k) if bindings.iter().all(|b| k.contains_key(b.action)) => k,
            _ => {
                let gnome = on_gnome();
                let wanted: Vec<(&str, Options<'_>)> = bindings
                    .iter()
                    .map(|b| {
                        let mut about = Options::new();
                        about.insert("description", b.description.into());
                        let keys = if gnome {
                            for_gnome(&b.hotkey)
                        } else {
                            b.hotkey.clone()
                        };
                        about.insert("preferred_trigger", trigger(&keys).into());
                        (b.action, about)
                    })
                    .collect();
                let r = request(bus, "BindShortcuts", Options::new(), |m, o| {
                    portal.call::<_, _, OwnedObjectPath>(m, &(&path, wanted, "", o))
                })?;
                // KDE leaves them out here.
                listed(r)
                    .filter(|l| !l.is_empty())
                    .or_else(known)
                    .ok_or_else(|| PortalError::missing("the shortcuts"))?
            }
        };
        tracing::info!(?agreed, "shortcuts from the desktop");

        let actions: Vec<&'static str> = bindings.iter().map(|b| b.action).collect();
        let inner = Arc::downgrade(&self.inner);
        std::thread::Builder::new()
            .name("luhave-hotkeys".into())
            .spawn(move || {
                // Ends when the connection is closed.
                for signal in signals {
                    let Some(inner) = inner.upgrade() else {
                        return;
                    };
                    let header = signal.header();
                    let name = header.member().map(|m| m.as_str()).unwrap_or_default();
                    match name {
                        "Activated" => {
                            let body = signal.body();
                            let pressed: zbus::Result<(
                                OwnedObjectPath,
                                String,
                                u64,
                                HashMap<String, OwnedValue>,
                            )> = body.deserialize();
                            let action = pressed
                                .ok()
                                .filter(|p| p.0 == path)
                                .and_then(|p| actions.iter().find(|a| **a == p.1));
                            if let Some(action) = action {
                                tracing::debug!(action, "hotkey pressed");
                                (inner.callbacks.0)(action);
                            }
                        }
                        "ShortcutsChanged" => {
                            let changed: zbus::Result<(OwnedObjectPath, Listed)> =
                                signal.body().deserialize();
                            if let Ok((p, list)) = changed
                                && p == path
                            {
                                lock(&inner).triggers.extend(triggers(list));
                                (inner.callbacks.1)();
                            }
                        }
                        _ => {}
                    }
                }
            })
            .map_err(|e| PortalError::Failed(format!("starting a thread: {e}")))?;

        let mut s = lock(&self.inner);
        s.session = Some(session);
        s.triggers = agreed;
        s.asked = bindings.iter().map(|b| b.action).collect();
        Ok(())
    }

    pub fn configure(&self) -> Result<(), String> {
        let call = {
            let mut s = lock(&self.inner);
            s.refused = None;
            s.session.as_ref().map(|s| (s.bus.clone(), s.path.clone()))
        };
        let Some((bus, path)) = call else {
            return Ok(());
        };
        Proxy::new(&bus, PORTAL, PORTAL_PATH, INTERFACE)
            .and_then(|p| p.call::<_, _, ()>("ConfigureShortcuts", &(path, "", Options::new())))
            .map_err(|e| format!("Your desktop could not open its settings for shortcuts: {e}"))
    }
}

fn take_list(r: &mut Answer) -> Option<Listed> {
    r.remove("shortcuts").and_then(|v| Listed::try_from(v).ok())
}
