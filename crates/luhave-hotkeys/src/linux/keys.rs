//! Names of keys on Linux.

use luhave_settings::Hotkey;

/// X11 key code of a key, by its place on the keyboard: the settings page records places too, so the
/// key that was pressed there is the one that works, whatever is printed on it.
pub fn keycode(key: &str) -> Option<u8> {
    const ROWS: [(&str, u8); 4] = [
        ("1234567890", 2),
        ("QWERTYUIOP", 16),
        ("ASDFGHJKL", 30),
        ("ZXCVBNM", 44),
    ];
    let evdev = if key.len() == 1 {
        ROWS.iter().find_map(|(row, first)| {
            let i = row.find(key)?;
            Some(first + u8::try_from(i).ok()?)
        })?
    } else if let Some(n) = key.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()) {
        match n {
            1..=10 => 58 + n,
            11..=12 => 76 + n,
            13..=24 => 170 + n,
            _ => return None,
        }
    } else {
        match key {
            "Minus" => 12,
            "Equal" => 13,
            "Backspace" => 14,
            "Tab" => 15,
            "BracketLeft" => 26,
            "BracketRight" => 27,
            "Enter" => 28,
            "Semicolon" => 39,
            "Quote" => 40,
            "Backquote" => 41,
            "Backslash" => 43,
            "Comma" => 51,
            "Period" => 52,
            "Slash" => 53,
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
            same => same, // F keys, arrows, Tab, Delete, Insert, Home, End, Pause
        });
    }
    out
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
    fn triggers_for_the_portal() {
        let t = |s: &str| trigger(&s.parse().expect(s));
        assert_eq!(t("Alt+Shift+F10"), "ALT+SHIFT+F10");
        assert_eq!(t("Ctrl+Super+A"), "CTRL+LOGO+a");
        assert_eq!(t("Ctrl+Numpad5"), "CTRL+KP_5");
        assert_eq!(t("Ctrl+NumpadAdd"), "CTRL+KP_Add");
        assert_eq!(t("PrintScreen"), "Print");
    }
}
