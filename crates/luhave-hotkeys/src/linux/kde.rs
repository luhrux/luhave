//! KDE's own service for shortcuts (kglobalaccel), as KDE programs use it, on Wayland and X11. KDE
//! has the portal too, but the one of Plasma 5 cannot register anything (tried with 5.27).

use std::sync::{Mutex, MutexGuard};

use luhave_settings::Hotkey;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::OwnedObjectPath;

use super::keys::{Layout, character};
use crate::{Binding, Registration, Results};

const SERVICE: &str = "org.kde.kglobalaccel";
/// Our name there; the settings show it as "Luhave".
const COMPONENT: &str = "luhave";

// Flags of `setShortcutKeys`: in use now, and our keys instead of remembered ones.
const SET_PRESENT: u32 = 2;
const NO_AUTOLOADING: u32 = 4;

pub struct Accel {
    bus: Connection,
    service: Proxy<'static>,
    registered: Mutex<Vec<(&'static str, &'static str)>>,
}

/// Component, action, and both as the user sees them.
type ActionId<'a> = [&'a str; 4];

/// Up to four keys one after another; always one here.
type Keys = (Vec<i32>,);

fn id(action: &'static str, description: &'static str) -> ActionId<'static> {
    [COMPONENT, action, "Luhave", description]
}

impl Accel {
    pub fn start(on_hotkey: impl Fn(&str) + Send + 'static) -> zbus::Result<Self> {
        let bus = Connection::session()?;
        let service = Proxy::new(&bus, SERVICE, "/kglobalaccel", "org.kde.KGlobalAccel")?;
        // Also starts the service. A component only exists once it has an action.
        let first = id("save_replay", "Save instant replay");
        service.call::<_, _, ()>("doRegister", &(first.as_slice(),))?;
        let component: OwnedObjectPath = service.call("getComponent", &(COMPONENT,))?;
        let signals = Proxy::new(&bus, SERVICE, component, "org.kde.kglobalaccel.Component")?
            .receive_signal("globalShortcutPressed")?;
        std::thread::Builder::new()
            .name("luhave-hotkeys".into())
            .spawn(move || {
                // Ends when the connection is closed.
                for signal in signals {
                    let pressed: zbus::Result<(String, String, i64)> = signal.body().deserialize();
                    if let Ok((component, action, _)) = pressed
                        && component == COMPONENT
                    {
                        tracing::debug!(action, "hotkey pressed");
                        on_hotkey(&action);
                    }
                }
            })
            .map_err(|e| zbus::Error::InputOutput(e.into()))?;
        Ok(Self {
            bus,
            service,
            registered: Mutex::default(),
        })
    }

    fn registered(&self) -> MutexGuard<'_, Vec<(&'static str, &'static str)>> {
        self.registered.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Nobody has the keys of these any more.
    fn release(&self, old: Vec<(&'static str, &'static str)>) {
        for (action, description) in old {
            let id = id(action, description);
            if let Err(e) = self.set_keys(&id, Vec::new()) {
                tracing::debug!(error = %e, action, "giving a shortcut back");
            }
        }
    }

    fn set_keys(&self, id: &ActionId<'_>, keys: Vec<Keys>) -> zbus::Result<Vec<Keys>> {
        let flags = SET_PRESENT | NO_AUTOLOADING;
        self.service
            .call("setShortcutKeys", &(id.as_slice(), keys, flags))
    }

    pub fn set(&self, bindings: Vec<Binding>) -> Results {
        let layout = Layout::current();
        let mut registered = self.registered();
        // All first, so that two can swap their keys.
        self.release(std::mem::take(&mut registered));
        bindings
            .into_iter()
            .map(|b| {
                let result = self.add(&b, &layout);
                tracing::info!(action = b.action, hotkey = %b.hotkey, ?result, "hotkey registration");
                registered.push((b.action, b.description));
                (b.action, result)
            })
            .collect()
    }

    fn add(&self, b: &Binding, layout: &Layout) -> Registration {
        let Some(key) = qt_key(&b.hotkey, layout.symbol(&b.hotkey.key)) else {
            return Registration::Failed(format!("the key {} is not supported", b.hotkey.key));
        };
        let id = id(b.action, b.description);
        let set = self
            .service
            .call::<_, _, ()>("doRegister", &(id.as_slice(),))
            .and_then(|()| self.set_keys(&id, vec![(vec![key, 0, 0, 0],)]));
        match set {
            Ok(got) if got.iter().any(|k| k.0.first() == Some(&key)) => Registration::Active,
            Ok(_) => Registration::InUse,
            Err(e) => Registration::Failed(format!("KDE did not accept it: {e}")),
        }
    }
}

impl Drop for Accel {
    fn drop(&mut self) {
        let old = std::mem::take(&mut *self.registered());
        self.release(old);
        let _ = self.bus.clone().close();
    }
}

/// Qt's number for what is printed on a key. KDE knows keys by that, not by their place. Not for
/// other alphabets: there KDE uses the Latin letters of the key.
fn qt_symbol(symbol: u32) -> Option<i32> {
    if let 0xfe50..=0xfe5b = symbol {
        // Accents that wait for a letter, in the same order
        return i32::try_from(0x0100_1250 + symbol - 0xfe50).ok();
    }
    let c = character(symbol).filter(|c| *c <= '\u{24f}')?;
    let mut upper = c.to_uppercase();
    let c = upper.next().filter(|_| upper.next().is_none()).unwrap_or(c);
    i32::try_from(u32::from(c)).ok()
}

/// Qt's number for a key with its modifiers. `symbol` is what the keyboard layout has on the key.
fn qt_key(h: &Hotkey, symbol: Option<u32>) -> Option<i32> {
    const SPECIAL: i32 = 0x0100_0000;
    let k = h.key.as_str();
    let key = if let Some(key) = symbol.and_then(qt_symbol).filter(|_| k != "NumpadComma") {
        key
    } else if k.len() == 1 {
        i32::from(k.as_bytes()[0]) // like the letter or digit itself
    } else if let Some(n) = k.strip_prefix('F').and_then(|n| n.parse::<i32>().ok()) {
        SPECIAL + 0x2f + n
    } else if let Some(n) = k.strip_prefix("Numpad") {
        const KEYPAD: i32 = 0x2000_0000;
        let c = match n {
            "Add" => '+',
            "Subtract" => '-',
            "Multiply" => '*',
            "Divide" => '/',
            "Decimal" => '.',
            "Comma" => ',',
            digit => digit.chars().next()?,
        };
        KEYPAD | i32::from(u8::try_from(c).ok()?)
    } else {
        match k {
            "Space" => 0x20,
            "Quote" => 0x27,
            "Comma" => 0x2c,
            "Minus" => 0x2d,
            "Period" => 0x2e,
            "Slash" => 0x2f,
            "Semicolon" => 0x3b,
            "Equal" => 0x3d,
            "BracketLeft" => 0x5b,
            "Backslash" => 0x5c,
            "BracketRight" => 0x5d,
            "Backquote" => 0x60,
            "IntlBackslash" => 0x3c,
            "IntlRo" => 0x5c,
            "IntlYen" => 0xa5,
            _ => {
                SPECIAL
                    + match k {
                        "Tab" => 0x01,
                        "Backspace" => 0x03,
                        "Enter" => 0x04,
                        "Insert" => 0x06,
                        "Delete" => 0x07,
                        "Pause" => 0x08,
                        "PrintScreen" => 0x09,
                        "Home" => 0x10,
                        "End" => 0x11,
                        "Left" => 0x12,
                        "Up" => 0x13,
                        "Right" => 0x14,
                        "Down" => 0x15,
                        "PageUp" => 0x16,
                        "PageDown" => 0x17,
                        "ScrollLock" => 0x26,
                        _ => return None,
                    }
            }
        }
    };
    let m = h.modifiers;
    Some(
        [
            (m.shift, 0x0200_0000),
            (m.ctrl, 0x0400_0000),
            (m.alt, 0x0800_0000),
            (m.super_key, 0x1000_0000),
        ]
        .iter()
        .filter(|(on, _)| *on)
        .fold(key, |k, (_, bit)| k | bit),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use luhave_settings::hotkey::NAMED_KEYS;

    #[test]
    fn qt_numbers() {
        let q = |s: &str| qt_key(&s.parse().expect(s), None).expect(s);
        assert_eq!(q("Alt+F10"), 0x0900_0039);
        assert_eq!(q("Ctrl+Shift+A"), 0x0600_0041);
        assert_eq!(q("F24"), 0x0100_0047);
        assert_eq!(q("PrintScreen"), 0x0100_0009);
        assert_eq!(q("Ctrl+Numpad5"), 0x2400_0035);
        // On a French keyboard
        let f = |s: &str, symbol| qt_key(&s.parse().expect(s), Some(symbol)).expect(s);
        assert_eq!(f("Alt+IntlBackslash", 0x3c), 0x0800_003c);
        assert_eq!(f("Alt+Q", 0x61), 0x0800_0041);
        assert_eq!(f("Alt+Quote", 0xf9), 0x0800_00d9);
        assert_eq!(f("Alt+BracketLeft", 0xfe52), 0x0900_1252);
        // On a Russian one
        assert_eq!(f("Alt+Q", 0x6ca), 0x0800_0051);
        for k in NAMED_KEYS {
            q(&format!("Ctrl+{k}"));
        }
    }
}
