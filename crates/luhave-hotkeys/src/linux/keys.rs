//! Names of keys on Linux.

use std::collections::HashMap;
use std::error::Error;

use luhave_settings::Hotkey;
use x11rb::protocol::xkb::{self, ConnectionExt};

fn from_scan_code(code: u8) -> u8 {
    8 + match code {
        0x73 => 89,
        0x7d => 124,
        0x7e => 121,
        same => same,
    }
}

/// X11 key code of a key, by its place on the keyboard: the settings page records places too, so the
/// key that was pressed there is the one that works, whatever is printed on it.
pub fn keycode(key: &str) -> Option<u8> {
    let evdev = if let Some(code) = crate::scan_code(key) {
        return Some(from_scan_code(code));
    } else if let Some(n) = key.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()) {
        match n {
            1..=10 => 58 + n,
            11..=12 => 76 + n,
            13..=24 => 170 + n,
            _ => return None,
        }
    } else {
        match key {
            "Backspace" => 14,
            "Tab" => 15,
            "Enter" => 28,
            "NumpadMultiply" => 55,
            "Space" => 57,
            "ScrollLock" => 70,
            "Numpad7" => 71,
            "Numpad8" => 72,
            "Numpad9" => 73,
            "NumpadSubtract" => 74,
            "Numpad4" => 75,
            "Numpad5" => 76,
            "Numpad6" => 77,
            "NumpadAdd" => 78,
            "Numpad1" => 79,
            "Numpad2" => 80,
            "Numpad3" => 81,
            "Numpad0" => 82,
            "NumpadDecimal" => 83,
            "NumpadDivide" => 98,
            "PrintScreen" => 99,
            "Home" => 102,
            "Up" => 103,
            "PageUp" => 104,
            "Left" => 105,
            "Right" => 106,
            "End" => 107,
            "Down" => 108,
            "PageDown" => 109,
            "Insert" => 110,
            "Delete" => 111,
            "Pause" => 119,
            _ => return None,
        }
    };
    Some(evdev + 8)
}

/// How the portal writes a shortcut (freedesktop.org's shortcuts specification).
pub fn trigger(h: &Hotkey) -> String {
    let m = h.modifiers;
    let mut out = String::new();
    for (on, name) in [
        (m.ctrl, "CTRL+"),
        (m.alt, "ALT+"),
        (m.shift, "SHIFT+"),
        (m.super_key, "LOGO+"),
    ] {
        if on {
            out.push_str(name);
        }
    }
    let k = h.key.as_str();
    if k.len() == 1 {
        out.push_str(&k.to_ascii_lowercase());
    } else if k == "NumpadComma" {
        out.push_str("KP_Separator");
    } else if let Some(n) = k.strip_prefix("Numpad") {
        out.push_str("KP_");
        out.push_str(n);
    } else {
        out.push_str(match k {
            "Space" => "space",
            "Enter" => "Return",
            "Backspace" => "BackSpace",
            "PageUp" => "Prior",
            "PageDown" => "Next",
            "PrintScreen" => "Print",
            "ScrollLock" => "Scroll_Lock",
            "Quote" => "apostrophe",
            "Backquote" => "grave",
            "BracketLeft" => "bracketleft",
            "BracketRight" => "bracketright",
            "Minus" => "minus",
            "Equal" => "equal",
            "Backslash" => "backslash",
            "Semicolon" => "semicolon",
            "Comma" => "comma",
            "Period" => "period",
            "Slash" => "slash",
            "IntlBackslash" => "less",
            "IntlRo" => "backslash",
            "IntlYen" => "yen",
            same => same, // F keys, arrows, Tab, Delete, Insert, Home, End, Pause
        });
    }
    out
}

/// What the keys mean in the keyboard layout that is in use: X11 keysyms by key code, without Shift.
#[derive(Default)]
pub struct Layout(HashMap<u8, u32>);

impl Layout {
    /// Asks the X server, or Xwayland, which has the layout of the desktop. Empty if there is none.
    pub fn current() -> Self {
        Self::load().unwrap_or_else(|e| {
            tracing::info!(error = %e, "keyboard layout unknown");
            Self::default()
        })
    }

    fn load() -> Result<Self, Box<dyn Error>> {
        let (conn, _) = x11rb::connect(None)?;
        conn.xkb_use_extension(1, 0)?.reply()?;
        let keyboard = u16::from(xkb::ID::USE_CORE_KBD);
        let group = usize::from(u8::from(conn.xkb_get_state(keyboard)?.reply()?.group));
        let (none, no_keys) = (xkb::MapPart::default(), xkb::VMod::default());
        let map = conn
            .xkb_get_map(
                keyboard,
                xkb::MapPart::KEY_SYMS,
                none,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                no_keys,
                0,
                0,
                0,
                0,
                0,
                0,
            )?
            .reply()?;
        let keys = map.map.syms_rtrn.unwrap_or_default();
        let symbols = keys
            .iter()
            .zip(map.first_key_sym..=u8::MAX)
            .filter_map(|(key, code)| {
                // Keys can have fewer layouts than the keyboard, for example only one.
                let groups = usize::from(key.group_info & 0x0f);
                let i = group.checked_rem(groups)? * usize::from(key.width);
                Some((code, *key.syms.get(i)?)).filter(|(_, sym)| *sym != 0)
            });
        Ok(Self(symbols.collect()))
    }

    /// Keysym of a key that is not the same on every keyboard.
    pub fn symbol(&self, key: &str) -> Option<u32> {
        crate::scan_code(key)?;
        self.0.get(&keycode(key)?).copied()
    }

    pub fn labels(&self) -> HashMap<String, String> {
        crate::labels(|code| {
            let symbol = self.0.get(&from_scan_code(code))?;
            character(*symbol)
        })
    }
}

/// The character of a keysym. Those of other alphabets have too many old numbers to list here.
pub fn character(symbol: u32) -> Option<char> {
    const OLD: [(u32, char); 24] = [
        // Eastern Europe, Turkey
        (0x1b1, 'ą'),
        (0x1b3, 'ł'),
        (0x1b5, 'ľ'),
        (0x1b9, 'š'),
        (0x1ba, 'ş'),
        (0x1bb, 'ť'),
        (0x1be, 'ž'),
        (0x1e3, 'ă'),
        (0x1e8, 'č'),
        (0x1ec, 'ě'),
        (0x1f0, 'đ'),
        (0x1f5, 'ő'),
        (0x1f8, 'ř'),
        (0x1f9, 'ů'),
        (0x1fb, 'ű'),
        (0x1fe, 'ţ'),
        (0x2b9, 'ı'),
        (0x2bb, 'ğ'),
        // Accents that wait for a letter
        (0xfe50, '`'),
        (0xfe51, '´'),
        (0xfe52, '^'),
        (0xfe53, '~'),
        (0xfe57, '¨'),
        (0xfe5b, '¸'),
    ];
    match symbol {
        0x20..=0xff => char::from_u32(symbol),
        0x0100_0000..=0x0110_ffff => char::from_u32(symbol - 0x0100_0000),
        _ => OLD.iter().find(|(s, _)| *s == symbol).map(|(_, c)| *c),
    }
}

/// Whether this is GNOME, or a desktop made from it.
pub fn on_gnome() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP")
        .is_ok_and(|d| d.split(':').any(|d| d.eq_ignore_ascii_case("GNOME")))
}

/// Keys GNOME itself uses for windows, such as Alt+F10 to maximize them. It lets other programs ask
/// for them, but they never arrive.
pub fn gnome_uses(h: &Hotkey) -> bool {
    let m = h.modifiers;
    m.alt
        && !m.ctrl
        && !m.super_key
        && match h.key.as_str() {
            "F2" | "F4" | "F5" | "F7" | "F8" | "F10" => !m.shift,
            "F6" | "Tab" => true,
            _ => false,
        }
}

/// The same with the Super key instead of Alt if GNOME needs that.
pub fn for_gnome(h: &Hotkey) -> Hotkey {
    let mut h = h.clone();
    if gnome_uses(&h) {
        h.modifiers.alt = false;
        h.modifiers.super_key = true;
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use luhave_settings::hotkey::NAMED_KEYS;

    #[test]
    fn every_key_the_settings_accept_has_its_own_code() {
        let mut all: Vec<String> = ('A'..='Z')
            .chain('0'..='9')
            .map(|c| c.to_string())
            .collect();
        all.extend((1..=24).map(|n| format!("F{n}")));
        all.extend(NAMED_KEYS.iter().map(|k| k.to_string()));
        let mut codes: Vec<u8> = all.iter().map(|k| keycode(k).expect(k)).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), all.len());
        // As `xmodmap -pke` shows them on any evdev keyboard.
        for (k, code) in [
            ("A", 38),
            ("0", 19),
            ("M", 58),
            ("F10", 76),
            ("F11", 95),
            ("F24", 202),
        ] {
            assert_eq!(keycode(k), Some(code), "{k}");
        }
        assert_eq!(keycode("Bogus"), None);
    }

    #[test]
    fn characters_of_keysyms() {
        assert_eq!(character(0x3c), Some('<'));
        assert_eq!(character(0xf9), Some('ù'));
        assert_eq!(character(0x1ec), Some('ě'));
        assert_eq!(character(0x0100_0451), Some('ё'));
        assert_eq!(character(0xfe52), Some('^'));
        assert_eq!(character(0xff0d), None);
    }

    #[test]
    fn suggests_keys_gnome_does_not_use() {
        let t = |s: &str| for_gnome(&s.parse().expect(s)).to_string();
        assert_eq!(t("Alt+F10"), "Super+F10");
        assert_eq!(t("Alt+F7"), "Super+F7");
        for free in ["Alt+Shift+F10", "Alt+F9", "Alt+F11", "Ctrl+Alt+F6", "F10"] {
            assert_eq!(t(free), free.parse::<Hotkey>().expect(free).to_string());
        }
    }

    #[test]
    fn triggers_for_the_portal() {
        let t = |s: &str| trigger(&s.parse().expect(s));
        assert_eq!(t("Alt+Shift+F10"), "ALT+SHIFT+F10");
        assert_eq!(t("Ctrl+Super+A"), "CTRL+LOGO+a");
        assert_eq!(t("Ctrl+Numpad5"), "CTRL+KP_5");
        assert_eq!(t("Ctrl+NumpadAdd"), "CTRL+KP_Add");
        assert_eq!(t("PrintScreen"), "Print");
    }
}
