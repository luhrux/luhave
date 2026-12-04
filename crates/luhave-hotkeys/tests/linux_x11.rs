//! Presses real keys on the X server: `LUHAVE_CAPTURE_TESTS=1`, best on an invisible one (Xvfb).
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::mpsc::channel;
use std::time::Duration;

use luhave_hotkeys::{Binding, HotkeyService, Manager, Registration};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{KEY_PRESS_EVENT, KEY_RELEASE_EVENT};
use x11rb::protocol::xtest::ConnectionExt;

fn binding(action: &'static str, keys: &str) -> Binding {
    Binding {
        action,
        hotkey: keys.parse().unwrap(),
        description: action,
    }
}

#[test]
fn keys_fire_once_whatever_the_locks_are() {
    let on_x11 = std::env::var_os("DISPLAY").is_some_and(|d| !d.is_empty())
        && std::env::var_os("WAYLAND_DISPLAY").is_none();
    if std::env::var_os("LUHAVE_CAPTURE_TESTS").is_none() || !on_x11 {
        return;
    }
    let (tx, rx) = channel();
    let a = HotkeyService::start(
        move |action: &str| tx.send(action.to_owned()).unwrap(),
        || {},
    )
    .unwrap();
    assert_eq!(a.manager(), Manager::Luhave);
    let both = vec![
        binding("save", "Alt+F10"),
        binding("short", "Alt+Shift+F10"),
    ];
    let active = |r: &[(&str, Registration)]| r.iter().all(|r| r.1 == Registration::Active);
    assert!(active(&a.set_bindings(both.clone()).unwrap()));

    // Somebody else cannot have them, and gets the rest.
    let b = HotkeyService::start(|_| {}, || {}).unwrap();
    let r = b
        .set_bindings(vec![binding("x", "Alt+F10"), binding("y", "Ctrl+F23")])
        .unwrap();
    assert_eq!(r, [("x", Registration::InUse), ("y", Registration::Active)]);

    let (conn, _) = x11rb::connect(None).unwrap();
    let keys = |down: &[u8], hold: Duration| {
        let send = |kind, code| {
            conn.xtest_fake_input(kind, code, 0, 0, 0, 0, 0).unwrap();
        };
        down.iter().for_each(|c| send(KEY_PRESS_EVENT, *c));
        conn.flush().unwrap();
        std::thread::sleep(hold);
        down.iter().rev().for_each(|c| send(KEY_RELEASE_EVENT, *c));
        conn.flush().unwrap();
        std::thread::sleep(Duration::from_millis(100));
    };
    const ALT: u8 = 64;
    const SHIFT: u8 = 50;
    const CAPS: u8 = 66;
    const NUM: u8 = 77;
    const F10: u8 = 76;
    let got = || rx.try_iter().collect::<Vec<_>>();
    let short = Duration::from_millis(30);
    keys(&[ALT, F10], short);
    assert_eq!(got(), ["save"]);
    keys(&[ALT, SHIFT, F10], short);
    assert_eq!(got(), ["short"]);
    keys(&[F10], short);
    assert!(got().is_empty());
    // Held long enough for the keyboard to repeat the key.
    keys(&[ALT, F10], Duration::from_millis(1500));
    assert_eq!(got(), ["save"]);
    keys(&[CAPS], short);
    keys(&[NUM], short);
    keys(&[ALT, F10], short);
    keys(&[CAPS], short);
    keys(&[NUM], short);
    assert_eq!(got(), ["save"]);

    // Given back.
    assert!(a.set_bindings(vec![]).unwrap().is_empty());
    assert!(active(&b.set_bindings(both).unwrap()));
    keys(&[ALT, F10], short);
    assert!(got().is_empty());
}

/// Presses Alt with the keys labelled < and A on a French keyboard. On KDE, `LUHAVE_PRESS_ON` is the X
/// server that KWin runs in: `LUHAVE_FRENCH_TESTS=1`.
#[test]
fn french_keys() {
    if std::env::var_os("LUHAVE_FRENCH_TESTS").is_none() {
        return;
    }
    let (tx, rx) = channel();
    let s = HotkeyService::start(
        move |action: &str| tx.send(action.to_owned()).unwrap(),
        || {},
    )
    .unwrap();
    let r = s
        .set_bindings(vec![
            binding("save_replay", "Alt+IntlBackslash"),
            binding("open_app", "Alt+Q"),
        ])
        .unwrap();
    assert!(r.iter().all(|r| r.1 == Registration::Active), "{r:?}");
    let on = std::env::var("LUHAVE_PRESS_ON").ok();
    let (conn, _) = x11rb::connect(on.as_deref()).unwrap();
    for (code, action) in [(94, "save_replay"), (24, "open_app"), (38, "")] {
        for (kind, code) in [
            (KEY_PRESS_EVENT, 64),
            (KEY_PRESS_EVENT, code),
            (KEY_RELEASE_EVENT, code),
            (KEY_RELEASE_EVENT, 64),
        ] {
            conn.xtest_fake_input(kind, code, 0, 0, 0, 0, 0).unwrap();
            conn.flush().unwrap();
            std::thread::sleep(Duration::from_millis(50));
        }
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(rx.try_iter().collect::<String>(), action, "key {code}");
    }
}
