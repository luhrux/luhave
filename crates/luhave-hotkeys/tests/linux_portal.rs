//! The desktop's shortcut service, played by this test. It takes the real one's name, so it needs a
//! bus of its own:
//! `LUHAVE_PORTAL_TESTS=1 WAYLAND_DISPLAY=none XDG_CURRENT_DESKTOP= dbus-run-session -- cargo test …`
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use luhave_hotkeys::{Binding, HotkeyService, Manager, Registration};
use zbus::blocking::{Connection, connection};
use zbus::message::Header;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const PATH: &str = "/org/freedesktop/portal/desktop";
const SHORTCUTS: &str = "org.freedesktop.portal.GlobalShortcuts";

type Options = HashMap<String, OwnedValue>;
type Listed = Vec<(String, HashMap<String, Value<'static>>)>;

#[derive(Default)]
struct Desktop {
    /// What the user agreed to, with the keys.
    agreed: Vec<(String, String)>,
    decline: bool,
    /// Answer to the question without the list, as KDE does.
    silent: bool,
    log: Vec<String>,
    session: Option<OwnedObjectPath>,
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<Desktop>>);

struct Registry(Fake);

#[zbus::interface(name = "org.freedesktop.host.portal.Registry")]
impl Registry {
    fn register(&self, app_id: String, _options: Options) {
        self.0.0.lock().unwrap().log.push(format!("I am {app_id}"));
    }
}

fn text(o: &Options, key: &str) -> String {
    String::try_from(o[key].try_clone().unwrap()).unwrap()
}

fn listed(d: &Desktop) -> HashMap<&'static str, Value<'static>> {
    let list: Listed = d
        .agreed
        .iter()
        .map(|(id, keys)| {
            let about = HashMap::from([("trigger_description".into(), keys.clone().into())]);
            (id.clone(), about)
        })
        .collect();
    HashMap::from([("shortcuts", list.into())])
}

/// Answer a request, after it has returned its path as the real one does.
async fn answer(
    bus: &zbus::Connection,
    header: &Header<'_>,
    options: &Options,
    code: u32,
    results: HashMap<&'static str, Value<'static>>,
) -> OwnedObjectPath {
    let sender = header.sender().unwrap().to_string();
    let path = format!(
        "{PATH}/request/{}/{}",
        sender.trim_start_matches(':').replace('.', "_"),
        text(options, "handle_token")
    );
    let request = "org.freedesktop.portal.Request";
    bus.emit_signal(
        Some(sender.as_str()),
        path.as_str(),
        request,
        "Response",
        &(code, results),
    )
    .await
    .unwrap();
    path.try_into().unwrap()
}

#[zbus::interface(name = "org.freedesktop.portal.GlobalShortcuts")]
impl Fake {
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        2
    }

    async fn create_session(
        &self,
        options: Options,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> OwnedObjectPath {
        let session = format!(
            "{PATH}/session/x/{}",
            text(&options, "session_handle_token")
        );
        {
            let mut d = self.0.lock().unwrap();
            d.log.push("session".into());
            d.session = Some(session.clone().try_into().unwrap());
        }
        let results = HashMap::from([("session_handle", session.into())]);
        answer(bus, &header, &options, 0, results).await
    }

    async fn list_shortcuts(
        &self,
        _session: OwnedObjectPath,
        options: Options,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> OwnedObjectPath {
        let results = listed(&self.0.lock().unwrap());
        answer(bus, &header, &options, 0, results).await
    }

    async fn bind_shortcuts(
        &self,
        _session: OwnedObjectPath,
        wanted: Vec<(String, Options)>,
        _window: String,
        options: Options,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> OwnedObjectPath {
        let (code, results) = {
            let mut d = self.0.lock().unwrap();
            let ids: Vec<&str> = wanted.iter().map(|w| w.0.as_str()).collect();
            d.log.push(format!("question: {}", ids.join(" ")));
            if d.decline {
                (1, HashMap::new())
            } else {
                d.agreed = wanted
                    .iter()
                    .map(|(id, about)| (id.clone(), text(about, "preferred_trigger")))
                    .collect();
                let silent = d.silent;
                (0, if silent { HashMap::new() } else { listed(&d) })
            }
        };
        answer(bus, &header, &options, code, results).await
    }

    fn configure_shortcuts(&self, _session: OwnedObjectPath, _window: String, _options: Options) {
        self.0.lock().unwrap().log.push("settings".into());
    }
}

struct Test {
    fake: Fake,
    bus: Connection,
}

impl Test {
    fn log(&self) -> Vec<String> {
        std::mem::take(&mut self.fake.0.lock().unwrap().log)
    }

    fn session(&self) -> OwnedObjectPath {
        self.fake.0.lock().unwrap().session.clone().unwrap()
    }

    fn press(&self, session: &OwnedObjectPath, id: &str) {
        let none: HashMap<&str, Value<'_>> = HashMap::new();
        self.bus
            .emit_signal(
                None::<&str>,
                PATH,
                SHORTCUTS,
                "Activated",
                &(session, id, 5u64, none),
            )
            .unwrap();
    }
}

fn binding(action: &'static str, keys: &str) -> Binding {
    Binding {
        action,
        hotkey: keys.parse().unwrap(),
        description: action,
    }
}

fn desktop(keys: &str) -> Registration {
    Registration::Desktop(keys.into())
}

fn next<T>(rx: &Receiver<T>) -> Option<T> {
    rx.recv_timeout(Duration::from_secs(3)).ok()
}

#[test]
fn the_desktop_is_asked_once_and_decides() {
    if std::env::var_os("LUHAVE_PORTAL_TESTS").is_none() {
        return;
    }
    let fake = Fake::default();
    let bus = connection::Builder::session()
        .unwrap()
        .serve_at(PATH, fake.clone())
        .unwrap()
        .serve_at(PATH, Registry(fake.clone()))
        .unwrap()
        .name("org.freedesktop.portal.Desktop")
        .unwrap()
        .build()
        .unwrap();
    let t = Test { fake, bus };

    let start = || {
        let (pressed, presses) = channel();
        let (changed, changes) = channel();
        let s = HotkeyService::start(
            move |a: &str| pressed.send(a.to_owned()).unwrap(),
            move || changed.send(()).unwrap(),
        )
        .unwrap();
        assert_eq!(s.manager(), Manager::Desktop { settings: true });
        (s, presses, changes)
    };
    let save = || binding("save_replay", "Alt+F10");
    let mute = || binding("mute", "Ctrl+Shift+M");

    // The user declines: not asked again until they want to.
    let (s, presses, changes) = start();
    t.fake.0.lock().unwrap().decline = true;
    for _ in 0..2 {
        let r = s.set_bindings(vec![save()]).unwrap();
        assert!(matches!(&r[0].1, Registration::Failed(why) if why.contains("declined")));
    }
    assert_eq!(
        t.log(),
        [
            "I am app.luhave.desktop",
            "session",
            "question: save_replay"
        ]
    );
    t.fake.0.lock().unwrap().decline = false;
    s.configure().unwrap();
    let r = s.set_bindings(vec![save()]).unwrap();
    assert_eq!(r, [("save_replay", desktop("ALT+F10"))]);
    assert_eq!(t.log()[1..], ["session", "question: save_replay"]);

    // Other keys in Luhave's settings do not matter, and fewer shortcuts need no question.
    let r = s.set_bindings(vec![binding("save_replay", "F8")]).unwrap();
    assert_eq!(r, [("save_replay", desktop("ALT+F10"))]);
    assert!(s.set_bindings(Vec::new()).unwrap().is_empty());
    assert!(t.log().is_empty());

    // One more does.
    let r = s.set_bindings(vec![save(), mute()]).unwrap();
    assert_eq!(r[1], ("mute", desktop("CTRL+SHIFT+m")));
    assert_eq!(t.log()[1..], ["session", "question: save_replay mute"]);

    // Presses for other programs are not ours.
    let other = OwnedObjectPath::try_from(format!("{PATH}/session/y/other")).unwrap();
    t.press(&other, "mute");
    t.press(&t.session(), "unknown");
    t.press(&t.session(), "save_replay");
    assert_eq!(next(&presses).as_deref(), Some("save_replay"));
    assert!(presses.try_recv().is_err());

    // The user changes the keys in the desktop.
    s.configure().unwrap();
    assert_eq!(t.log(), ["settings"]);
    let about = HashMap::from([("trigger_description", Value::from("Press <Ctrl>F5"))]);
    let body = (t.session(), vec![("mute", about)]);
    t.bus
        .emit_signal(None::<&str>, PATH, SHORTCUTS, "ShortcutsChanged", &body)
        .unwrap();
    assert!(next(&changes).is_some());
    let r = s.set_bindings(vec![save(), mute()]).unwrap();
    assert_eq!(r[0].1, desktop("ALT+F10"));
    assert_eq!(r[1].1, desktop("Press Ctrl+F5"));
    drop(s);

    // The next start: the desktop remembers, so there is no question.
    let (s, presses, _changes) = start();
    let r = s.set_bindings(vec![save(), mute()]).unwrap();
    assert!(r.iter().all(|r| matches!(r.1, Registration::Desktop(_))));
    assert_eq!(t.log()[1..], ["session"]);
    t.press(&t.session(), "mute");
    assert_eq!(next(&presses).as_deref(), Some("mute"));
    drop(s);

    // A desktop that says yes without saying to what.
    {
        let mut d = t.fake.0.lock().unwrap();
        d.agreed.clear();
        d.silent = true;
    }
    let (s, ..) = start();
    let r = s.set_bindings(vec![mute()]).unwrap();
    assert_eq!(r[0].1, desktop("CTRL+SHIFT+m"));
}
