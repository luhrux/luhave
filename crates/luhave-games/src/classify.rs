use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::{App, Game, Source};

/// What the user decided about a program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserRule {
    Game { name: String },
    Excluded,
}

/// Games recognised by executable name wherever they are installed (lower case).
/// Games in a Steam or Xbox library folder are recognised without being listed here.
const KNOWN: &[(&str, &str)] = &[
    ("cod.exe", "Call of Duty"),
    ("cs2.exe", "Counter-Strike 2"),
    ("csgo.exe", "Counter-Strike: Global Offensive"),
    ("deadlock.exe", "Deadlock"),
    ("destiny2.exe", "Destiny 2"),
    ("diablo iv.exe", "Diablo IV"),
    ("dota2.exe", "Dota 2"),
    ("eldenring.exe", "Elden Ring"),
    ("escapefromtarkov.exe", "Escape from Tarkov"),
    ("fortniteclient-win64-shipping.exe", "Fortnite"),
    ("genshinimpact.exe", "Genshin Impact"),
    ("gta5.exe", "Grand Theft Auto V"),
    ("gta5_enhanced.exe", "Grand Theft Auto V"),
    ("hearthstone.exe", "Hearthstone"),
    ("league of legends.exe", "League of Legends"),
    ("marvel-win64-shipping.exe", "Marvel Rivals"),
    ("minecraft.windows.exe", "Minecraft"),
    ("osu!.exe", "osu!"),
    ("overwatch.exe", "Overwatch"),
    ("r5apex.exe", "Apex Legends"),
    ("r5apex_dx12.exe", "Apex Legends"),
    ("rainbowsix.exe", "Rainbow Six Siege"),
    ("rainbowsix_dx11.exe", "Rainbow Six Siege"),
    ("rdr2.exe", "Red Dead Redemption 2"),
    ("robloxplayerbeta.exe", "Roblox"),
    ("rocketleague.exe", "Rocket League"),
    ("rustclient.exe", "Rust"),
    ("starrail.exe", "Honkai: Star Rail"),
    ("terraria.exe", "Terraria"),
    ("tslgame.exe", "PUBG: Battlegrounds"),
    ("valorant-win64-shipping.exe", "VALORANT"),
    ("wow.exe", "World of Warcraft"),
    ("wowclassic.exe", "World of Warcraft Classic"),
];

/// Helper programs that live in game folders but are not the game.
const HELPERS: &[&str] = &[
    "launcher",
    "crash",
    "anticheat",
    "beservice",
    "redist",
    "setup",
    "install",
    "unins",
    "updater",
    "webhelper",
    "reporter",
];

/// Steam also installs programs that are not games (folder names, lower case).
const NOT_GAME_FOLDERS: &[&str] = &[
    "aseprite",
    "blender",
    "fpsvr",
    "lossless scaling",
    "obs studio",
    "soundpad",
    "steamvr",
    "steamworks shared",
    "vtube studio",
    "wallpaper_engine",
];

/// Minecraft (Java) runs as `javaw.exe`, so it is recognised by its window title instead.
const MINECRAFT: &str = "minecraft";

/// Key of a program by its file name, used for games the user adds.
pub fn executable_key(executable: &str) -> String {
    executable.trim().to_lowercase()
}

struct LibraryFolder {
    key: String,
    /// `…/steamapps` for Steam, where the display name can be looked up.
    steamapps: Option<PathBuf>,
    folder: String,
}

/// `…/steamapps/common/<folder>/…` or `…/XboxGames/<folder>/…`.
fn library_folder(path: &Path) -> Option<LibraryFolder> {
    let parts: Vec<&str> = path.iter().filter_map(|p| p.to_str()).collect();
    let is = |i: usize, s: &str| parts.get(i).is_some_and(|p| p.eq_ignore_ascii_case(s));
    for i in 0..parts.len() {
        // The last part is the executable itself, so the folder must come before it.
        if is(i, "steamapps") && is(i + 1, "common") && i + 3 < parts.len() {
            return Some(LibraryFolder {
                key: format!("steam:{}", parts[i + 2].to_lowercase()),
                steamapps: Some(parts[..=i].iter().collect()),
                folder: parts[i + 2].to_owned(),
            });
        }
        if is(i, "XboxGames") && i + 2 < parts.len() {
            return Some(LibraryFolder {
                key: format!("xbox:{}", parts[i + 1].to_lowercase()),
                steamapps: None,
                folder: parts[i + 1].to_owned(),
            });
        }
    }
    None
}

/// Value of `"key"  "value"` in a Steam manifest.
fn acf_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|l| {
        let mut quoted = l.split('"').skip(1).step_by(2);
        if quoted.next()?.eq_ignore_ascii_case(key) {
            quoted.next()
        } else {
            None
        }
    })
}

/// The game's display name from Steam's own manifest.
fn steam_name(steamapps: &Path, folder: &str) -> Option<String> {
    for entry in std::fs::read_dir(steamapps).ok()?.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !(name.starts_with("appmanifest_") && name.ends_with(".acf")) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(entry.path()) else {
            continue;
        };
        if acf_value(&text, "installdir").is_some_and(|d| d.eq_ignore_ascii_case(folder)) {
            return acf_value(&text, "name").map(str::to_owned);
        }
    }
    None
}

fn is_helper(exe: &str) -> bool {
    HELPERS.iter().any(|n| exe.contains(n))
}

/// Decides which programs are games. Keeps the names read from Steam's manifests.
#[derive(Debug, Default)]
pub struct Classifier {
    names: HashMap<String, String>,
}

impl Classifier {
    /// `user` looks up the user's rule for a key. It always wins over automatic detection.
    pub fn classify(&mut self, app: &App, user: &dyn Fn(&str) -> Option<UserRule>) -> Option<Game> {
        let exe = executable_key(&app.executable);
        let library = app.path.as_deref().and_then(library_folder);
        let minecraft = matches!(exe.as_str(), "javaw.exe" | "java.exe")
            && app.windows.iter().any(|w| {
                let t = &w.title;
                (t.starts_with("Minecraft") || t.starts_with("Lunar Client"))
                    && !t.contains("Launcher")
            });
        let game = |key: &str, name: &str, source| Game {
            key: key.to_owned(),
            name: name.to_owned(),
            source,
            executable: app.executable.clone(),
            pid: app.pid,
            foreground: app.foreground,
        };

        let keys = [
            Some(exe.as_str()),
            minecraft.then_some(MINECRAFT),
            library.as_ref().map(|l| l.key.as_str()),
        ];
        let mut named = None;
        for key in keys.into_iter().flatten() {
            match user(key) {
                Some(UserRule::Excluded) => return None,
                Some(UserRule::Game { name }) => {
                    named.get_or_insert((key, name));
                }
                None => {}
            }
        }
        if let Some((key, name)) = named {
            // A rule for a store folder covers the game, not the crash reporter next to it.
            let helper = key != exe && is_helper(&exe);
            return (!helper).then(|| game(key, &name, Source::Manual));
        }
        if minecraft {
            return Some(game(MINECRAFT, "Minecraft", Source::Known));
        }
        if let Some((_, name)) = KNOWN.iter().find(|(e, _)| *e == exe) {
            return Some(game(&exe, name, Source::Known));
        }
        let lib = library?;
        if is_helper(&exe) || NOT_GAME_FOLDERS.contains(&lib.folder.to_lowercase().as_str()) {
            return None;
        }
        let name = self.names.entry(lib.key.clone()).or_insert_with(|| {
            lib.steamapps
                .as_deref()
                .and_then(|s| steam_name(s, &lib.folder))
                .unwrap_or_else(|| lib.folder.clone())
        });
        Some(game(&lib.key, name, Source::Library))
    }

    /// Games among the running programs, at most one entry per game.
    pub fn games(&mut self, apps: &[App], user: &dyn Fn(&str) -> Option<UserRule>) -> Vec<Game> {
        let mut out: Vec<Game> = Vec::new();
        for g in apps.iter().filter_map(|a| self.classify(a, user)) {
            match out.iter_mut().find(|o| o.key == g.key) {
                Some(o) if g.foreground => *o = g,
                Some(_) => {}
                None => out.push(g),
            }
        }
        out
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// Paths use `/` so they split into parts on every platform.
    fn app(path: &str, title: &str) -> App {
        App {
            pid: 1,
            executable: path.rsplit('/').next().unwrap().to_owned(),
            path: Some(path.into()),
            windows: vec![crate::Window {
                handle: 0,
                title: title.into(),
                area: 1,
                cloaked: false,
            }],
            foreground: false,
        }
    }

    fn name(path: &str, title: &str) -> Option<String> {
        Classifier::default()
            .classify(&app(path, title), &|_| None)
            .map(|g| g.name)
    }

    #[test]
    fn known_games_by_executable() {
        for (path, expected) in [
            ("E:/Riot/live/VALORANT-Win64-Shipping.exe", "VALORANT"),
            ("E:/F/FortniteClient-Win64-Shipping.exe", "Fortnite"),
            ("C:/Games/r5apex_dx12.exe", "Apex Legends"),
            ("D:/S/steamapps/common/CS GO/cs2.exe", "Counter-Strike 2"),
        ] {
            assert_eq!(name(path, "x").as_deref(), Some(expected), "{path}");
        }
    }

    #[test]
    fn known_list_is_lower_case_and_unique() {
        for (i, (exe, _)) in KNOWN.iter().enumerate() {
            assert_eq!(*exe, exe.to_lowercase());
            assert!(KNOWN[i + 1..].iter().all(|(e, _)| e != exe), "{exe} twice");
        }
    }

    #[test]
    fn minecraft_by_title_only() {
        let java = "C:/j/javaw.exe";
        assert_eq!(name(java, "Minecraft 1.21.4").as_deref(), Some("Minecraft"));
        assert_eq!(
            name(java, "Lunar Client 1.8.9").as_deref(),
            Some("Minecraft")
        );
        assert_eq!(name(java, "IntelliJ IDEA"), None);
        assert_eq!(name(java, "Minecraft Launcher"), None);
        assert_eq!(name("C:/f/firefox.exe", "Minecraft Wiki"), None);
    }

    #[test]
    fn ordinary_programs_are_not_games() {
        for p in [
            "C:/Program Files/Mozilla Firefox/firefox.exe",
            "C:/Users/x/AppData/Local/Discord/Discord.exe",
            "C:/Program Files (x86)/Steam/steam.exe",
            "C:/Program Files (x86)/Steam/bin/cef/steamwebhelper.exe",
            "C:/Riot Games/Riot Client/RiotClientServices.exe",
            "C:/Epic/EpicGamesLauncher.exe",
            "E:/S/steamapps/common/wallpaper_engine/wallpaper64.exe",
            "E:/S/steamapps/common/Some Game/UnityCrashHandler64.exe",
            "E:/S/steamapps/common/Some Game/EasyAntiCheat_EOS.exe",
            "E:/S/steamapps/common/stray.exe",
        ] {
            assert_eq!(name(p, "x"), None, "{p}");
        }
    }

    #[test]
    fn steam_folder_uses_the_manifest_name() {
        let dir = std::env::temp_dir().join(format!("luhave-games-{}", std::process::id()));
        let steamapps = dir.join("steamapps");
        std::fs::create_dir_all(&steamapps).unwrap();
        let manifest =
            "\"AppState\"\n{\n\t\"name\"\t\t\"My: Game\"\n\t\"installdir\"\t\t\"mygame\"\n}\n";
        std::fs::write(steamapps.join("appmanifest_7.acf"), manifest).unwrap();
        let mut a = app("g.exe", "x");
        a.path = Some(steamapps.join("common").join("MyGame").join("g.exe"));
        let g = Classifier::default().classify(&a, &|_| None).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(g.name, "My: Game");
        assert_eq!(g.key, "steam:mygame");
        assert_eq!(g.source, Source::Library);
        // Without a manifest the folder name is used.
        let other = name("E:/S/steamapps/common/Other Game/x.exe", "x");
        assert_eq!(other.as_deref(), Some("Other Game"));
    }

    #[test]
    fn user_rules_win() {
        let mut c = Classifier::default();
        let cs2 = app("E:/S/steamapps/common/CS/cs2.exe", "x");
        for excluded in ["cs2.exe", "steam:cs"] {
            let rule = |k: &str| (k == excluded).then_some(UserRule::Excluded);
            assert_eq!(c.classify(&cs2, &rule), None);
        }
        let named = |key: &'static str| {
            move |k: &str| {
                (k == key).then(|| UserRule::Game {
                    name: "Mine".into(),
                })
            }
        };
        let tool = app("C:/x/Tool.exe", "x");
        let g = c.classify(&tool, &named("tool.exe")).unwrap();
        assert_eq!((g.name.as_str(), g.source), ("Mine", Source::Manual));
        let crash = app("E:/S/steamapps/common/CS/crashpad_handler.exe", "x");
        assert_eq!(c.classify(&crash, &named("steam:cs")), None);
    }

    #[test]
    fn one_entry_per_game_prefers_foreground() {
        let a = app("C:/a/cs2.exe", "x");
        let b = App {
            pid: 2,
            foreground: true,
            ..a.clone()
        };
        let games = Classifier::default().games(&[a, b], &|_| None);
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].pid, 2);
    }
}
