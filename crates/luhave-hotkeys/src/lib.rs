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
pub use linux::{HotkeyService, Manager};

#[cfg(windows)]
mod windows_impl;
#[cfg(windows)]
pub use windows_impl::{HotkeyService, feedback_sound};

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

/// Windows virtual-key code for a canonical key name (see `luhave_settings::hotkey`).
#[cfg(windows)]
pub fn virtual_key(key: &str) -> Option<u32> {
    if key.len() == 1 {
        let c = key.as_bytes()[0];
        if c.is_ascii_uppercase() || c.is_ascii_digit() {
            return Some(u32::from(c)); // VK_A..VK_Z == 'A'..'Z', VK_0..VK_9 == '0'..'9'
        }
        return None;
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
        "Semicolon" => 0xBA,
        "Equal" => 0xBB,
        "Comma" => 0xBC,
        "Minus" => 0xBD,
        "Period" => 0xBE,
        "Slash" => 0xBF,
        "Backquote" => 0xC0,
        "BracketLeft" => 0xDB,
        "Backslash" => 0xDC,
        "BracketRight" => 0xDD,
        "Quote" => 0xDE,
        _ => return None,
    })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use luhave_settings::hotkey::NAMED_KEYS;

    #[test]
    fn every_key_the_settings_accept_maps_to_a_virtual_key() {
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
        assert_eq!(virtual_key("A"), Some(0x41));
        assert_eq!(virtual_key("Numpad5"), Some(0x65));
        assert_eq!(virtual_key("Bogus"), None);
    }
}
