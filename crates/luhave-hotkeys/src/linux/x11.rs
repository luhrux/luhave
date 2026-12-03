//! `XGrabKey`: the X server sends these keys to Luhave, whichever window has the keyboard.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;

use luhave_settings::Hotkey;
use x11rb::connection::Connection;
use x11rb::errors::ReplyError;
use x11rb::protocol::xproto::{
    ClientMessageEvent, ConnectionExt, CreateWindowAux, EventMask, GrabMode, ModMask, Window,
    WindowClass,
};
use x11rb::protocol::{ErrorKind, Event};
use x11rb::rust_connection::RustConnection;

use super::keys::keycode;
use crate::{Binding, Registration, Results};

/// Caps Lock and Num Lock count as modifiers in X11, but must not change what a shortcut does.
const LOCKS: [u16; 4] = [0, 1 << 1, 1 << 4, 1 << 1 | 1 << 4];

/// Holding a key down sends a release and a press at the same time (in ms) again and again.
const REPEAT_WITHIN: u32 = 3;

type Keys = Arc<Mutex<HashMap<(u8, u16), &'static str>>>;

pub struct Grabs {
    conn: Arc<RustConnection>,
    root: Window,
    /// Only to wake the thread.
    window: Window,
    keys: Keys,
    thread: Option<JoinHandle<()>>,
}

fn lock(k: &Keys) -> MutexGuard<'_, HashMap<(u8, u16), &'static str>> {
    k.lock().unwrap_or_else(|p| p.into_inner())
}

fn modifiers(h: &Hotkey) -> u16 {
    let m = h.modifiers;
    u16::from(m.shift)
        | u16::from(m.ctrl) << 2
        | u16::from(m.alt) << 3
        | u16::from(m.super_key) << 6
}

impl Grabs {
    pub fn start(on_hotkey: impl Fn(&str) + Send + 'static) -> Result<Self, String> {
        let error = |e: &dyn std::fmt::Display| format!("no connection to the X server ({e})");
        let (conn, screen) = x11rb::connect(None).map_err(|e| error(&e))?;
        let root = conn.setup().roots[screen].root;
        let window = conn.generate_id().map_err(|e| error(&e))?;
        conn.create_window(
            0,
            window,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new(),
        )
        .map_err(|e| error(&e))?;
        conn.flush().map_err(|e| error(&e))?;
        let (conn, keys) = (Arc::new(conn), Keys::default());
        let (c, k) = (conn.clone(), keys.clone());
        let thread = std::thread::Builder::new()
            .name("luhave-hotkeys".into())
            .spawn(move || run(&c, &k, &on_hotkey))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            conn,
            root,
            window,
            keys,
            thread: Some(thread),
        })
    }

    pub fn set(&self, bindings: Vec<Binding>) -> Results {
        let mut keys = lock(&self.keys);
        for (code, mods) in std::mem::take(&mut *keys).into_keys() {
            self.release(code, mods);
        }
        let results = bindings
            .into_iter()
            .map(|b| {
                let result = match keycode(&b.hotkey.key) {
                    None => {
                        Registration::Failed(format!("the key {} is not supported", b.hotkey.key))
                    }
                    Some(code) => {
                        let mods = modifiers(&b.hotkey);
                        let r = self.grab(code, mods);
                        if r == Registration::Active {
                            keys.insert((code, mods), b.action);
                        } else {
                            self.release(code, mods); // the variants that did work
                        }
                        r
                    }
                };
                tracing::info!(action = b.action, hotkey = %b.hotkey, ?result, "hotkey registration");
                (b.action, result)
            })
            .collect();
        let _ = self.conn.flush();
        results
    }

    fn grab(&self, code: u8, mods: u16) -> Registration {
        for lock in LOCKS {
            let mask = ModMask::from(mods | lock);
            let (pointer, keyboard) = (GrabMode::ASYNC, GrabMode::ASYNC);
            let sent = self
                .conn
                .grab_key(false, self.root, mask, code, pointer, keyboard);
            match sent.map_err(ReplyError::from).and_then(|c| c.check()) {
                Ok(()) => {}
                Err(ReplyError::X11Error(e)) if e.error_kind == ErrorKind::Access => {
                    return Registration::InUse;
                }
                Err(e) => return Registration::Failed(e.to_string()),
            }
        }
        Registration::Active
    }

    fn release(&self, code: u8, mods: u16) {
        for lock in LOCKS {
            let mask = ModMask::from(mods | lock);
            if let Ok(c) = self.conn.ungrab_key(code, self.root, mask) {
                c.ignore_error();
            }
        }
    }
}

impl Drop for Grabs {
    fn drop(&mut self) {
        let wake = ClientMessageEvent::new(32, self.window, 1u32, [0u32; 5]);
        let sent = self
            .conn
            .send_event(false, self.window, EventMask::NO_EVENT, wake)
            .map(|c| c.ignore_error())
            .and_then(|()| self.conn.flush());
        // Without a connection the thread has ended already.
        if let Some(t) = self.thread.take()
            && sent.is_ok()
        {
            let _ = t.join();
        }
    }
}

fn run(conn: &RustConnection, keys: &Keys, on_hotkey: &dyn Fn(&str)) {
    let mut released: HashMap<u8, u32> = HashMap::new();
    loop {
        match conn.wait_for_event() {
            Ok(Event::KeyPress(e)) => {
                let repeat = released
                    .get(&e.detail)
                    .is_some_and(|t| e.time.wrapping_sub(*t) <= REPEAT_WITHIN);
                // Without the locks and the mouse buttons.
                let mods = u16::from(e.state) & (1 | 1 << 2 | 1 << 3 | 1 << 6);
                let action = lock(keys).get(&(e.detail, mods)).copied();
                if let Some(action) = action.filter(|_| !repeat) {
                    tracing::debug!(action, "hotkey pressed");
                    on_hotkey(action);
                }
            }
            Ok(Event::KeyRelease(e)) => {
                released.insert(e.detail, e.time);
            }
            Ok(Event::ClientMessage(_)) => return,
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(error = %e, "hotkeys stopped: no connection to the X server");
                return;
            }
        }
    }
}
