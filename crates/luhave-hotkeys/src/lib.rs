//! System-wide hotkeys.
//!
//! Windows: `RegisterHotKey` on a dedicated message-loop thread. Hotkeys fire while other
//! applications (including games) have focus, without hooks or injection. If another
//! program already owns a combination, registration fails and that is reported per action
//! rather than silently ignored.
//!
//! Linux: the desktop's GlobalShortcuts portal, or X11 `XGrabKey`; see `linux/mod.rs`.

use luhave_settings::Hotkey;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{HotkeyService, Manager, key_labels};

#[cfg(windows)]
mod windows_impl;
#[cfg(windows)]
pub use windows_impl::{HotkeyService, feedback_sound, key_labels};

/// Outcome of registering one binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Registration {
    Active,
    /// The desktop decided on these keys (in its own words; empty if there are none).
    Desktop(String),
    /// Another application already uses this combination.
    InUse,
    /// The key cannot be mapped or the OS rejected it for another reason.
    Failed(String),
}

#[derive(Debug, thiserror::Error)]
pub enum HotkeyError {
    #[error("the hotkey service is not running")]
    NotRunning,
    #[error("could not start the hotkey service: {0}")]
    Start(String),
}

/// A request to bind `hotkey` to the action identified by `action`.
#[derive(Debug, Clone)]
pub struct Binding {
    pub action: &'static str,
    pub hotkey: Hotkey,
    /// What it does, for the desktop's settings.
    pub description: &'static str,
}

/// Outcome per action.
pub type Results = Vec<(&'static str, Registration)>;

/// Keys whose meaning depends on the keyboard layout: letters and signs, and their scan codes.
const TYPING: [(&str, u8); 4] = [
    ("QWERTYUIOP", 0x10),
    ("ASDFGHJKL", 0x1e),
    ("ZXCVBNM", 0x2c),
    ("1234567890", 0x02),
];
const SIGNS: [(&str, u8); 15] = [
    ("Minus", 0x0c),
    ("Equal", 0x0d),
    ("BracketLeft", 0x1a),
    ("BracketRight", 0x1b),
    ("Semicolon", 0x27),
    ("Quote", 0x28),
    ("Backquote", 0x29),
    ("Backslash", 0x2b),
    ("Comma", 0x33),
    ("Period", 0x34),
    ("Slash", 0x35),
    ("IntlBackslash", 0x56),
    ("IntlRo", 0x73),
    ("IntlYen", 0x7d),
    ("NumpadComma", 0x7e),
];

/// Scan code of a key from [`TYPING`] or [`SIGNS`].
fn scan_code(key: &str) -> Option<u8> {
    if key.len() == 1 {
        return TYPING.iter().find_map(|(row, first)| {
            let i = row.find(key)?;
            Some(first + u8::try_from(i).ok()?)
        });
    }
    SIGNS.iter().find(|(k, _)| *k == key).map(|(_, code)| *code)
}

/// What is printed on the keys that are not the same on every keyboard. Digits stay digits: where
/// they need Shift, they are printed there, too.
fn labels(printed: impl Fn(u8) -> Option<char>) -> std::collections::HashMap<String, String> {
    let letters = TYPING[..3].iter().flat_map(|(row, _)| row.chars());
    letters
        .map(String::from)
        .chain(SIGNS.iter().map(|(k, _)| (*k).to_owned()))
        .filter_map(|key| {
            let c = printed(scan_code(&key)?).filter(|c| !c.is_control() && !c.is_whitespace())?;
            // `ß` would become two letters.
            let mut upper = c.to_uppercase();
            let c = upper.next().filter(|_| upper.next().is_none()).unwrap_or(c);
            Some((key, c.to_string()))
        })
        .collect()
}

/// Windows virtual-key code for a canonical key name (see `luhave_settings::hotkey`).
/// `from_scan_code` knows the keyboard layout.
#[cfg(windows)]
fn virtual_key(key: &str, from_scan_code: impl Fn(u8) -> Option<u32>) -> Option<u32> {
    if let Some(code) = scan_code(key) {
        return from_scan_code(code);
    }
    if let Some(n) = key.strip_prefix('F').and_then(|n| n.parse::<u32>().ok())
        && (1..=24).contains(&n)
    {
        return Some(0x70 + n - 1); // VK_F1 = 0x70
    }
    if let Some(n) = key
        .strip_prefix("Numpad")
        .and_then(|n| n.parse::<u32>().ok())
        && n <= 9
    {
        return Some(0x60 + n); // VK_NUMPAD0 = 0x60
    }
    Some(match key {
        "Space" => 0x20,
        "Tab" => 0x09,
        "Enter" => 0x0D,
        "Backspace" => 0x08,
        "Delete" => 0x2E,
        "Insert" => 0x2D,
        "Home" => 0x24,
        "End" => 0x23,
        "PageUp" => 0x21,
        "PageDown" => 0x22,
        "Left" => 0x25,
        "Up" => 0x26,
        "Right" => 0x27,
        "Down" => 0x28,
        "PrintScreen" => 0x2C,
        "ScrollLock" => 0x91,
        "Pause" => 0x13,
        "NumpadMultiply" => 0x6A,
        "NumpadAdd" => 0x6B,
        "NumpadSubtract" => 0x6D,
        "NumpadDecimal" => 0x6E,
        "NumpadDivide" => 0x6F,
        _ => return None,
    })
}

#[cfg(test)]
mod label_tests {
    use super::*;

    #[test]
    fn labels_are_what_is_printed() {
        // Some keys of a French keyboard, and what cannot be shown.
        let l = labels(|code| match code {
            0x10 => Some('a'),
            0x56 => Some('<'),
            0x28 => Some('ù'),
            0x0c => Some('ß'),
            0x73 => Some('\0'),
            _ => None,
        });
        let mut l: Vec<_> = l.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        l.sort_unstable();
        assert_eq!(
            l,
            [
                ("IntlBackslash", "<"),
                ("Minus", "ß"),
                ("Q", "A"),
                ("Quote", "Ù")
            ]
        );
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use luhave_settings::hotkey::NAMED_KEYS;

    #[test]
    fn every_key_the_settings_accept_maps_to_a_virtual_key() {
        // Scan codes instead of the keys of some layout.
        let virtual_key = |k: &str| virtual_key(k, |code| Some(0x1000 + u32::from(code)));
        for c in ('A'..='Z').chain('0'..='9') {
            assert!(virtual_key(&c.to_string()).is_some(), "{c}");
        }
        for n in 1..=24 {
            assert!(virtual_key(&format!("F{n}")).is_some(), "F{n}");
        }
        for k in NAMED_KEYS {
            assert!(virtual_key(k).is_some(), "{k}");
        }
        assert_eq!(virtual_key("F10"), Some(0x79));
        assert_eq!(virtual_key("A"), Some(0x101e));
        assert_eq!(virtual_key("Numpad5"), Some(0x65));
        assert_eq!(virtual_key("Bogus"), None);
    }
}
