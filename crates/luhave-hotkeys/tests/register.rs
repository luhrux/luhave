#![cfg(windows)]
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::mpsc::channel;
use std::time::Duration;

use luhave_hotkeys::{Binding, HotkeyService, Registration};
use luhave_settings::Hotkey;

fn hk(s: &str) -> Hotkey {
    s.parse().unwrap()
}

#[test]
fn second_owner_of_a_combination_is_reported_in_use() {
    let a = HotkeyService::start(|_| {}, || {}).unwrap();
    let b = HotkeyService::start(|_| {}, || {}).unwrap();
    let combo = "Ctrl+Alt+Shift+F23";
    let ra = a
        .set_bindings(vec![Binding {
            action: "x",
            hotkey: hk(combo),
            description: "",
        }])
        .unwrap();
    assert_eq!(ra, vec![("x", Registration::Active)]);
    let rb = b
        .set_bindings(vec![Binding {
            action: "y",
            hotkey: hk(combo),
            description: "",
        }])
        .unwrap();
    assert_eq!(rb, vec![("y", Registration::InUse)]);
    // Releasing it in `a` frees it for `b`.
    a.set_bindings(vec![]).unwrap();
    let rb = b
        .set_bindings(vec![Binding {
            action: "y",
            hotkey: hk(combo),
            description: "",
        }])
        .unwrap();
    assert_eq!(rb, vec![("y", Registration::Active)]);
}

/// Presses a real (injected) key combination. Needs an interactive desktop:
/// `LUHAVE_CAPTURE_TESTS=1`.
#[test]
fn injected_keypress_fires_the_hotkey() {
    if std::env::var_os("LUHAVE_CAPTURE_TESTS").is_none() {
        return;
    }
    use windows::Win32::UI::Input::KeyboardAndMouse::*;

    let (tx, rx) = channel();
    let svc = HotkeyService::start(
        move |action| {
            let _ = tx.send(action);
        },
        || {},
    )
    .unwrap();
    let r = svc
        .set_bindings(vec![Binding {
            action: "save_replay",
            hotkey: hk("Ctrl+Alt+Shift+F24"),
            description: "",
        }])
        .unwrap();
    assert_eq!(r[0].1, Registration::Active);

    let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let seq = [
        key(VK_CONTROL, false),
        key(VK_MENU, false),
        key(VK_SHIFT, false),
        key(VK_F24, false),
        key(VK_F24, true),
        key(VK_SHIFT, true),
        key(VK_MENU, true),
        key(VK_CONTROL, true),
    ];
    // SAFETY: valid INPUT array and size.
    let sent = unsafe { SendInput(&seq, std::mem::size_of::<INPUT>() as i32) };
    assert_eq!(
        sent as usize,
        seq.len(),
        "SendInput blocked (e.g. secure desktop)"
    );
    let got = rx
        .recv_timeout(Duration::from_secs(2))
        .expect("hotkey did not fire");
    assert_eq!(got, "save_replay");
}
