//! Asking the desktop to share a screen or window (xdg-desktop-portal, ScreenCast).

use std::os::fd::OwnedFd;

use luhave_core::portal::{
    Options, PORTAL, PORTAL_PATH, PortalError, Results, SESSION, connect, request, take, unique,
};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{self, ObjectPath, OwnedObjectPath};

use super::stream::{Source, Target};
use crate::{CaptureError, Result};

const SCREEN_CAST: &str = "org.freedesktop.portal.ScreenCast";

const MONITOR: u32 = 1;
const WINDOW: u32 = 2;
const CURSOR_EMBEDDED: u32 = 2;
const PERSIST_UNTIL_REVOKED: u32 = 2;

/// What the user chose to share.
pub struct Shared {
    pub target: Target,
    /// Shares the same again next time without asking, once. Not every desktop has this.
    pub token: Option<String>,
}

/// Keeps the sharing alive. Dropping it ends it, and the sign for it on the user's screen.
pub(super) struct Session {
    bus: Connection,
    path: OwnedObjectPath,
}

impl Drop for Session {
    fn drop(&mut self) {
        let closed = self
            .bus
            .call_method(Some(PORTAL), &self.path, Some(SESSION), "Close", &());
        if let Err(e) = closed {
            tracing::debug!(error = %e, "closing the screen sharing");
        }
        // Ends the thread that waits for the desktop to close it.
        let _ = self.bus.clone().close();
    }
}

impl Shared {
    /// Let the user choose a screen or window, in a window of the desktop. With the `token` of last
    /// time the same is shared again, and the user is only asked if it is not there any more. This
    /// waits for the user.
    pub fn ask(token: Option<&str>) -> Result<Self> {
        let bus = connect()?;
        let shared = Self::ask_on(&bus, token);
        if shared.is_err() {
            // Also takes the desktop's window away, if it is still open.
            let _ = bus.close();
        }
        shared
    }

    fn ask_on(bus: &Connection, token: Option<&str>) -> Result<Self> {
        let portal = Proxy::new(bus, PORTAL, PORTAL_PATH, SCREEN_CAST)
            .map_err(dbus("connecting to the desktop"))?;
        let version: u32 = portal.get_property("version").map_err(|e| {
            tracing::warn!(error = %e, "no ScreenCast portal");
            CaptureError::Unsupported(
                "this Linux desktop has no screen sharing service. It is called \
                 xdg-desktop-portal, and needs the part for your desktop too (such as \
                 xdg-desktop-portal-gnome, -kde or -wlr)"
                    .into(),
            )
        })?;

        let mut options = Options::new();
        options.insert("session_handle_token", unique().into());
        let mut r = request(bus, "CreateSession", options, |m, o| {
            portal.call::<_, _, OwnedObjectPath>(m, &(o,))
        })?;
        let path = take::<String>(&mut r, "session_handle")
            .and_then(|p| OwnedObjectPath::try_from(p).ok())
            .ok_or_else(|| missing("the session"))?;
        let session = Session {
            bus: bus.clone(),
            path: path.clone(),
        };
        let handle: &ObjectPath<'_> = &path;

        let property = |name: &str| portal.get_property::<u32>(name).ok();
        let types = property("AvailableSourceTypes").unwrap_or(MONITOR) & (MONITOR | WINDOW);
        let mut options = Options::new();
        options.insert("types", types.into());
        options.insert("multiple", false.into());
        if property("AvailableCursorModes").is_some_and(|m| m & CURSOR_EMBEDDED != 0) {
            options.insert("cursor_mode", CURSOR_EMBEDDED.into());
        }
        if version >= 4 {
            options.insert("persist_mode", PERSIST_UNTIL_REVOKED.into());
            if let Some(t) = token {
                options.insert("restore_token", t.into());
            }
        }
        request(bus, "SelectSources", options, |m, o| {
            portal.call::<_, _, OwnedObjectPath>(m, &(handle, o))
        })?;
        let mut r = request(bus, "Start", Options::new(), |m, o| {
            portal.call::<_, _, OwnedObjectPath>(m, &(handle, "", o))
        })?;
        let token = take::<String>(&mut r, "restore_token");
        let streams: Vec<(u32, Results)> =
            take(&mut r, "streams").ok_or_else(|| missing("the picture"))?;
        let node = streams.first().ok_or_else(|| missing("the picture"))?.0;
        let fd: zvariant::OwnedFd = portal
            .call("OpenPipeWireRemote", &(handle, Options::new()))
            .map_err(dbus("connecting to the shared screen"))?;

        let target = Target::open(Source::Shared(OwnedFd::from(fd), node), Some(session))?;
        watch(bus.clone(), path, target.ended_by_desktop());
        Ok(Self { target, token })
    }
}

/// Call `ended` when the desktop closes the session, e.g. because the user pressed "stop sharing".
fn watch(bus: Connection, path: OwnedObjectPath, ended: impl FnOnce() + Send + 'static) {
    let wait = move || -> zbus::Result<()> {
        let session = Proxy::new(&bus, PORTAL, path, SESSION)?;
        if session.receive_signal("Closed")?.next().is_some() {
            ended();
        }
        Ok(())
    };
    let spawned = std::thread::Builder::new()
        .name("luhave-sharing".into())
        .spawn(move || {
            if let Err(e) = wait() {
                tracing::debug!(error = %e, "waiting for the end of the screen sharing");
            }
        });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "cannot notice when the user ends the sharing");
    }
}

fn missing(what: &str) -> CaptureError {
    PortalError::missing(what).into()
}

impl From<PortalError> for CaptureError {
    fn from(e: PortalError) -> Self {
        match e {
            PortalError::Cancelled => Self::Cancelled,
            PortalError::Failed(why) => Self::Unsupported(why),
            PortalError::Bus { context, source } => Self::Os { context, source },
        }
    }
}

fn dbus(context: &'static str) -> impl FnOnce(zbus::Error) -> CaptureError {
    move |e| CaptureError::Os {
        context,
        source: Box::new(e),
    }
}
