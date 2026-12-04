//! Platform-neutral hotkey ("accelerator") parsing, e.g. `Ctrl+Shift+F10`.
//!
//! The canonical string form is `Ctrl+Alt+Shift+Super+Key`, modifiers in that order.

use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub super_key: bool,
}

/// A parsed hotkey: modifiers plus a single non-modifier key.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Hotkey {
    pub modifiers: Modifiers,
    /// Canonical key name: `A`-`Z`, `0`-`9`, `F1`-`F24`, or a named key (see [`NAMED_KEYS`]). Names of
    /// letters, digits and signs stand for the place they have on a US keyboard, whatever is printed
    /// on the key there: `Q` is the key labelled A on a French one.
    pub key: String,
}

/// Named keys accepted besides letters, digits and F-keys.
pub const NAMED_KEYS: &[&str] = &[
    "Space",
    "Tab",
    "Enter",
    "Backspace",
    "Delete",
    "Insert",
    "Home",
    "End",
    "PageUp",
    "PageDown",
    "Up",
    "Down",
    "Left",
    "Right",
    "PrintScreen",
    "ScrollLock",
    "Pause",
    "Numpad0",
    "Numpad1",
    "Numpad2",
    "Numpad3",
    "Numpad4",
    "Numpad5",
    "Numpad6",
    "Numpad7",
    "Numpad8",
    "Numpad9",
    "NumpadAdd",
    "NumpadSubtract",
    "NumpadMultiply",
    "NumpadDivide",
    "NumpadDecimal",
    "Minus",
    "Equal",
    "BracketLeft",
    "BracketRight",
    "Backslash",
    "Semicolon",
    "Quote",
    "Comma",
    "Period",
    "Slash",
    "Backquote",
    // Between left Shift and Z; not on US keyboards.
    "IntlBackslash",
    // Brazil and Japan.
    "IntlRo",
    "IntlYen",
    "NumpadComma",
];

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HotkeyParseError {
    #[error("hotkey is empty")]
    Empty,
    #[error("unknown key or modifier `{0}`")]
    UnknownKey(String),
    #[error("hotkey has no main key (only modifiers)")]
    NoKey,
    #[error("hotkey has more than one main key (`{0}` and `{1}`)")]
    MultipleKeys(String, String),
    #[error(
        "a hotkey without Ctrl/Alt/Super must be F1-F24, PrintScreen, Pause or ScrollLock, so it does not interfere with typing and games"
    )]
    NeedsModifier,
}

fn canonical_key(token: &str) -> Option<String> {
    let t = token.trim();
    if t.len() == 1 {
        let c = t.chars().next()?;
        if c.is_ascii_alphanumeric() {
            return Some(c.to_ascii_uppercase().to_string());
        }
        return None;
    }
    if let Some(n) = t
        .strip_prefix(['F', 'f'])
        .and_then(|n| n.parse::<u8>().ok())
        && (1..=24).contains(&n)
    {
        return Some(format!("F{n}"));
    }
    NAMED_KEYS
        .iter()
        .find(|k| k.eq_ignore_ascii_case(t))
        .map(|k| (*k).to_owned())
}

impl FromStr for Hotkey {
    type Err = HotkeyParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.trim().is_empty() {
            return Err(HotkeyParseError::Empty);
        }
        let mut modifiers = Modifiers::default();
        let mut key: Option<String> = None;
        for raw in s.split('+') {
            let tok = raw.trim();
            match tok.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => modifiers.ctrl = true,
                "alt" | "option" => modifiers.alt = true,
                "shift" => modifiers.shift = true,
                "super" | "win" | "meta" | "cmd" => modifiers.super_key = true,
                _ => {
                    let k = canonical_key(tok)
                        .ok_or_else(|| HotkeyParseError::UnknownKey(tok.to_owned()))?;
                    if let Some(prev) = key.replace(k.clone()) {
                        return Err(HotkeyParseError::MultipleKeys(prev, k));
                    }
                }
            }
        }
        let key = key.ok_or(HotkeyParseError::NoKey)?;
        let standalone_ok =
            key.starts_with('F') && key.len() > 1 && key[1..].chars().all(|c| c.is_ascii_digit())
                || matches!(key.as_str(), "PrintScreen" | "Pause" | "ScrollLock");
        if !(modifiers.ctrl || modifiers.alt || modifiers.super_key) && !standalone_ok {
            return Err(HotkeyParseError::NeedsModifier);
        }
        Ok(Self { modifiers, key })
    }
}

impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let m = self.modifiers;
        for (on, name) in [
            (m.ctrl, "Ctrl"),
            (m.alt, "Alt"),
            (m.shift, "Shift"),
            (m.super_key, "Super"),
        ] {
            if on {
                write!(f, "{name}+")?;
            }
        }
        f.write_str(&self.key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_canonicalizes() {
        let h: Hotkey = "shift+ctrl+f10".parse().unwrap();
        assert_eq!(h.to_string(), "Ctrl+Shift+F10");
        assert_eq!("Alt + m".parse::<Hotkey>().unwrap().to_string(), "Alt+M");
        assert_eq!("F9".parse::<Hotkey>().unwrap().to_string(), "F9");
        assert_eq!(
            "win+printscreen".parse::<Hotkey>().unwrap().to_string(),
            "Super+PrintScreen"
        );
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!("".parse::<Hotkey>(), Err(HotkeyParseError::Empty));
        assert_eq!("Ctrl+Shift".parse::<Hotkey>(), Err(HotkeyParseError::NoKey));
        assert!(matches!(
            "Ctrl+A+B".parse::<Hotkey>(),
            Err(HotkeyParseError::MultipleKeys(..))
        ));
        assert!(matches!(
            "Ctrl+Foo".parse::<Hotkey>(),
            Err(HotkeyParseError::UnknownKey(_))
        ));
        assert_eq!(
            "Shift+A".parse::<Hotkey>(),
            Err(HotkeyParseError::NeedsModifier)
        );
        assert_eq!(
            "F25".parse::<Hotkey>().unwrap_err(),
            HotkeyParseError::UnknownKey("F25".into())
        );
    }
}
