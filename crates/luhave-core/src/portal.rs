//! Requests to the Linux desktop's portal (xdg-desktop-portal), whose answers come later, usually
//! after the user has decided something.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use zbus::Message;
use zbus::blocking::proxy::SignalIterator;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

pub const PORTAL: &str = "org.freedesktop.portal.Desktop";
pub const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
/// The same as the identifier in `tauri.conf.json`.
const APP_ID: &str = "app.luhave.desktop";
pub const SESSION: &str = "org.freedesktop.portal.Session";

/// Long enough to find the window and choose.
const ANSWER_WITHIN: Duration = Duration::from_secs(5 * 60);

pub type Options<'a> = HashMap<&'a str, Value<'a>>;
pub type Results = HashMap<String, OwnedValue>;

#[derive(Debug, thiserror::Error)]
pub enum PortalError {
    #[error("cancelled")]
    Cancelled,
    #[error("{0}")]
    Failed(String),
    #[error("{context}: {source}")]
    Bus {
        context: &'static str,
        #[source]
        source: Box<zbus::Error>,
    },
}

type Result<T> = std::result::Result<T, PortalError>;

impl PortalError {
    pub fn bus(context: &'static str) -> impl FnOnce(zbus::Error) -> Self {
        move |e| Self::Bus {
            context,
            source: Box::new(e),
        }
    }

    pub fn missing(what: &str) -> Self {
        Self::Failed(format!("the desktop did not send {what}"))
    }
}

/// Connect to the desktop's services, and say who we are: without that, GNOME has no shortcuts for
/// programs it did not start from its menu. The desktop looks for the menu entry of this name.
pub fn connect() -> Result<Connection> {
    let bus = Connection::session().map_err(PortalError::bus("connecting to the desktop"))?;
    let registered = bus.call_method(
        Some(PORTAL),
        PORTAL_PATH,
        Some("org.freedesktop.host.portal.Registry"),
        "Register",
        &(APP_ID, Options::new()),
    );
    if let Err(e) = registered {
        // Older desktops do not have it, nor need it.
        tracing::debug!(error = %e, "the desktop does not know this program by its name");
    }
    Ok(bus)
}

/// Call a portal method whose answer comes later, and wait for that.
pub fn request<'a>(
    bus: &Connection,
    method: &'static str,
    mut options: Options<'a>,
    call: impl FnOnce(&'static str, Options<'a>) -> zbus::Result<OwnedObjectPath>,
) -> Result<Results> {
    let token = unique();
    options.insert("handle_token", token.clone().into());
    // Known beforehand, so that the answer cannot come before we listen for it.
    let sender = bus
        .unique_name()
        .map(|n| n.trim_start_matches(':').replace('.', "_"))
        .unwrap_or_default();
    let path = format!("{PORTAL_PATH}/request/{sender}/{token}");
    let reply = Proxy::new(bus, PORTAL, path, "org.freedesktop.portal.Request")
        .map_err(PortalError::bus("asking the desktop"))?;
    let answers = reply
        .receive_signal("Response")
        .map_err(PortalError::bus("asking the desktop"))?;
    call(method, options).map_err(PortalError::bus("asking the desktop"))?;
    let answer = wait(bus, answers)?;
    let (code, results): (u32, Results) = answer
        .body()
        .deserialize()
        .map_err(PortalError::bus("reading the desktop's answer"))?;
    match code {
        0 => Ok(results),
        1 => Err(PortalError::Cancelled),
        _ => Err(PortalError::Failed(format!(
            "the desktop refused ({method})"
        ))),
    }
}

/// The next of `answers`, unless the desktop's service crashes or nobody answers.
fn wait(bus: &Connection, mut answers: SignalIterator<'static>) -> Result<Message> {
    let owner = || -> Option<String> {
        bus.call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetNameOwner",
            &PORTAL,
        )
        .and_then(|m| m.body().deserialize())
        .ok()
    };
    let (asked, service) = (Instant::now(), owner());
    let (send, receive) = mpsc::channel();
    // Without an answer this ends when the connection is closed.
    std::thread::Builder::new()
        .name("luhave-portal".into())
        .spawn(move || send.send(answers.next()))
        .map_err(|e| PortalError::Failed(format!("starting a thread: {e}")))?;
    loop {
        match receive.recv_timeout(Duration::from_secs(1)) {
            Ok(Some(answer)) => return Ok(answer),
            Ok(None) | Err(RecvTimeoutError::Disconnected) => {
                return Err(PortalError::missing("an answer"));
            }
            Err(RecvTimeoutError::Timeout) => {
                if owner() != service {
                    return Err(PortalError::Failed("the desktop's service stopped".into()));
                }
                if asked.elapsed() > ANSWER_WITHIN {
                    return Err(PortalError::missing("an answer"));
                }
            }
        }
    }
}

/// A name for a request or session.
pub fn unique() -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    format!(
        "luhave{}_{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    )
}

pub fn take<T: TryFrom<OwnedValue>>(r: &mut Results, key: &str) -> Option<T> {
    r.remove(key).and_then(|v| T::try_from(v).ok())
}
