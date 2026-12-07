//! Persistent user settings for Luhave.
//!
//! Stored as TOML. Every section uses `#[serde(default)]` so files written by older
//! versions (missing fields) still load; unknown fields are ignored. Saves are atomic
//! (write to a temp file, then rename) so a crash never leaves a half-written file.

pub mod hotkey;
pub mod profile;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub use hotkey::{Hotkey, HotkeyParseError};
pub use profile::*;

/// Current settings schema version.
pub const SETTINGS_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub version: u32,
    pub general: General,
    pub appearance: Appearance,
    pub storage: Storage,
    pub capture: Capture,
    pub replay: Replay,
    pub recording: Recording,
    pub screenshots: Screenshots,
    pub audio: AudioSources,
    pub hotkeys: Hotkeys,
    pub overlay: Overlay,
    pub games: Games,
    pub profiles: Vec<RecordingProfile>,
}

impl Default for Settings {
    fn default() -> Self {
        let profiles = default_profiles();
        Self {
            version: SETTINGS_VERSION,
            general: General::default(),
            appearance: Appearance::default(),
            storage: Storage::default(),
            capture: Capture::default(),
            replay: Replay {
                profile_id: profiles[0].id.clone(),
                ..Replay::default()
            },
            recording: Recording {
                profile_id: profiles[1].id.clone(),
            },
            screenshots: Screenshots::default(),
            audio: AudioSources::default(),
            hotkeys: Hotkeys::default(),
            overlay: Overlay::default(),
            games: Games::default(),
            profiles,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct General {
    /// Whether the first-launch wizard has been completed.
    pub first_run_complete: bool,
    /// Start with only the tray icon (no window).
    pub start_minimized: bool,
    /// Keep running in the tray when the main window is closed.
    pub close_to_tray: bool,
    /// Play a short system sound when a hotkey action succeeds or fails.
    pub hotkey_sound: bool,
    /// Linux, when packed as one file: have an entry in the applications menu.
    pub menu_entry: bool,
    /// Ask GitHub once a day whether there is a newer version.
    pub check_updates: bool,
}

impl Default for General {
    fn default() -> Self {
        Self {
            first_run_complete: false,
            start_minimized: false,
            close_to_tray: true,
            hotkey_sound: true,
            menu_entry: true,
            check_updates: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    Dark,
    Light,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Density {
    Comfortable,
    Compact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarMode {
    /// Icons and labels.
    Expanded,
    /// Icons only.
    Collapsed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GridSize {
    Small,
    Medium,
    Large,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub theme: Theme,
    /// Accent colour as `#rrggbb`.
    pub accent: String,
    pub density: Density,
    pub sidebar: SidebarMode,
    pub clip_grid_size: GridSize,
    /// Disable non-essential animations.
    pub reduce_motion: bool,
    /// Show the support button in the sidebar.
    pub support_button: bool,
    /// Own colours on top of the dark and the light theme. Unset = the theme's own.
    pub colors_dark: ThemeColors,
    pub colors_light: ThemeColors,
    /// Font family name; `None` = the system's interface font.
    pub font: Option<String>,
    /// Text size in percent of the normal size.
    pub text_scale: u16,
    pub corners: Corners,
    /// Order of the boxes on Home, by id (see [`HOME_SECTIONS`]). Ids not listed follow in the default order.
    pub home_order: Vec<String>,
    pub home_hidden: Vec<String>,
    /// Order of the pages in the sidebar, by id (see [`SIDEBAR_PAGES`]).
    pub sidebar_order: Vec<String>,
    /// Hidden pages. Settings can never be hidden.
    pub sidebar_hidden: Vec<String>,
}

/// The boxes on Home, in their default order.
pub const HOME_SECTIONS: [&str; 4] = ["capture", "recent", "storage", "library"];
/// The pages in the sidebar, in their default order.
pub const SIDEBAR_PAGES: [&str; 6] = [
    "home",
    "clips",
    "screenshots",
    "recording",
    "games",
    "settings",
];
pub const TEXT_SCALE_RANGE: std::ops::RangeInclusive<u16> = 80..=130;
const MAX_FONT_NAME: usize = 64;

/// Own colours (`#rrggbb`) for one theme. The app derives the in-between shades from these.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeColors {
    pub background: Option<String>,
    pub sidebar: Option<String>,
    pub panel: Option<String>,
    pub border: Option<String>,
    pub text: Option<String>,
    pub text_secondary: Option<String>,
}

impl ThemeColors {
    fn entries(&self) -> [(&'static str, &Option<String>); 6] {
        [
            ("background", &self.background),
            ("sidebar", &self.sidebar),
            ("panel", &self.panel),
            ("border", &self.border),
            ("text", &self.text),
            ("text_secondary", &self.text_secondary),
        ]
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Corners {
    Square,
    #[default]
    Normal,
    Round,
}

/// The look of the app, as a file that can be shared (Settings → Appearance → Export theme).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeFile {
    pub luhave_theme_version: u32,
    pub accent: String,
    pub density: Density,
    pub colors_dark: ThemeColors,
    pub colors_light: ThemeColors,
    pub font: Option<String>,
    pub text_scale: u16,
    pub corners: Corners,
}

impl Default for ThemeFile {
    fn default() -> Self {
        Self::from(&Appearance::default())
    }
}

impl From<&Appearance> for ThemeFile {
    fn from(a: &Appearance) -> Self {
        Self {
            luhave_theme_version: 1,
            accent: a.accent.clone(),
            density: a.density,
            colors_dark: a.colors_dark.clone(),
            colors_light: a.colors_light.clone(),
            font: a.font.clone(),
            text_scale: a.text_scale,
            corners: a.corners,
        }
    }
}

impl ThemeFile {
    pub fn to_toml(&self) -> Result<String, SettingsError> {
        Ok(toml::to_string_pretty(self)?)
    }

    /// Parse a theme file and check its values the same way as the settings.
    pub fn parse(text: &str) -> Result<Self, SettingsError> {
        let theme: Self = toml::from_str(text)?;
        let mut a = Appearance::default();
        theme.apply_to(&mut a);
        let mut out = Vec::new();
        validate_appearance(&a, &mut out);
        if out.is_empty() {
            Ok(theme)
        } else {
            Err(SettingsError::Invalid(out))
        }
    }

    pub fn apply_to(&self, a: &mut Appearance) {
        a.accent = self.accent.clone();
        a.density = self.density;
        a.colors_dark = self.colors_dark.clone();
        a.colors_light = self.colors_light.clone();
        a.font = self.font.clone();
        a.text_scale = self.text_scale;
        a.corners = self.corners;
    }
}

fn validate_appearance(a: &Appearance, out: &mut Vec<ValidationIssue>) {
    if !is_hex_color(&a.accent) {
        out.push(issue("appearance.accent", "Accent colour must be #rrggbb"));
    }
    for (theme, colors) in [
        ("colors_dark", &a.colors_dark),
        ("colors_light", &a.colors_light),
    ] {
        for (name, value) in colors.entries() {
            if value.as_deref().is_some_and(|v| !is_hex_color(v)) {
                out.push(issue(
                    format!("appearance.{theme}.{name}"),
                    "Colour must be #rrggbb",
                ));
            }
        }
    }
    if let Some(font) = &a.font {
        let ok = !font.trim().is_empty()
            && font.len() <= MAX_FONT_NAME
            && font
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'));
        if !ok {
            out.push(issue(
                "appearance.font",
                format!("Font name: up to {MAX_FONT_NAME} letters, digits, spaces, - _ ."),
            ));
        }
    }
    if !TEXT_SCALE_RANGE.contains(&a.text_scale) {
        out.push(issue(
            "appearance.text_scale",
            format!(
                "Text size must be {}–{} %",
                TEXT_SCALE_RANGE.start(),
                TEXT_SCALE_RANGE.end()
            ),
        ));
    }
    let lists: [(&str, &Vec<String>, &[&str]); 4] = [
        ("home_order", &a.home_order, &HOME_SECTIONS),
        ("home_hidden", &a.home_hidden, &HOME_SECTIONS),
        ("sidebar_order", &a.sidebar_order, &SIDEBAR_PAGES),
        ("sidebar_hidden", &a.sidebar_hidden, &SIDEBAR_PAGES),
    ];
    for (name, list, known) in lists {
        let unique: std::collections::HashSet<_> = list.iter().collect();
        if list.len() > known.len() || unique.len() != list.len() {
            out.push(issue(
                format!("appearance.{name}"),
                "Each entry may appear only once",
            ));
        }
    }
    if a.sidebar_hidden.iter().any(|p| p == "settings") {
        out.push(issue(
            "appearance.sidebar_hidden",
            "Settings cannot be hidden",
        ));
    }
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: Theme::Dark,
            accent: "#4f8cff".to_owned(),
            density: Density::Comfortable,
            sidebar: SidebarMode::Expanded,
            clip_grid_size: GridSize::Medium,
            reduce_motion: false,
            support_button: true,
            colors_dark: ThemeColors::default(),
            colors_light: ThemeColors::default(),
            font: None,
            text_scale: 100,
            corners: Corners::Normal,
            home_order: Vec::new(),
            home_hidden: Vec::new(),
            sidebar_order: Vec::new(),
            sidebar_hidden: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Storage {
    /// Clips/recordings directory. `None` = OS default (`Videos/Luhave`).
    pub clips_dir: Option<PathBuf>,
    /// Screenshots directory. `None` = OS default (`Pictures/Luhave`).
    pub screenshots_dir: Option<PathBuf>,
}

/// What gets recorded.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CaptureSource {
    #[default]
    MainDisplay,
    /// `id` as given by the system; `name` is only shown.
    Display { id: String, name: String },
    /// The window of the game that is running.
    Game,
    /// A window of the program `executable`, if possible the one titled `title`.
    Window { executable: String, title: String },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capture {
    pub source: CaptureSource,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Replay {
    pub enabled: bool,
    /// Seconds kept, and saved when the replay hotkey is pressed.
    pub duration_secs: u32,
    /// Seconds saved by the hotkey for short clips.
    pub short_secs: u32,
    /// Hard memory cap for the in-RAM replay buffer.
    pub max_memory_mb: u32,
    pub profile_id: String,
}

impl Default for Replay {
    fn default() -> Self {
        Self {
            enabled: true,
            duration_secs: 30,
            short_secs: 15,
            max_memory_mb: 1024,
            profile_id: String::new(),
        }
    }
}

/// Allowed replay duration range (seconds).
pub const REPLAY_DURATION_RANGE: std::ops::RangeInclusive<u32> = 5..=1800;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recording {
    pub profile_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageFormat {
    Png,
    Jpeg,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Screenshots {
    pub format: ImageFormat,
    /// 1–100, used for JPEG only.
    pub jpeg_quality: u8,
}

impl Default for Screenshots {
    fn default() -> Self {
        Self {
            format: ImageFormat::Png,
            jpeg_quality: 90,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSource {
    pub enabled: bool,
    /// Linear gain, 0.0–2.0 (1.0 = unchanged).
    pub volume: f32,
    /// Device id (`None` = the system's default). Not used for game audio.
    pub device_id: Option<String>,
}

impl Default for AudioSource {
    fn default() -> Self {
        Self {
            enabled: true,
            volume: 1.0,
            device_id: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSources {
    /// Audio of the detected game process only.
    pub game: AudioSource,
    /// Everything the computer plays. Not together with `game`, which is part of it.
    pub system: AudioSource,
    pub microphone: AudioSource,
    /// Write game / mic as separate tracks in addition to the mixed track.
    pub separate_tracks: bool,
}

impl Default for AudioSources {
    fn default() -> Self {
        Self {
            game: AudioSource {
                enabled: false,
                ..AudioSource::default()
            },
            system: AudioSource::default(),
            microphone: AudioSource {
                enabled: false,
                ..AudioSource::default()
            },
            separate_tracks: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayCorner {
    TopLeft,
    #[default]
    TopRight,
    BottomLeft,
    BottomRight,
}

/// The status display above games.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overlay {
    pub enabled: bool,
    pub corner: OverlayCorner,
    /// Show how long a recording is.
    pub recording: bool,
    /// Show short messages after shortcuts.
    pub messages: bool,
}

impl Default for Overlay {
    fn default() -> Self {
        Self {
            enabled: true,
            corner: OverlayCorner::default(),
            recording: true,
            messages: true,
        }
    }
}

/// Game detection. Games are recognised without any rule; rules add, rename, customise or
/// exclude them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Games {
    pub enabled: bool,
    /// Run instant replay only while a game is running. Needs `enabled`.
    pub replay_only_in_games: bool,
    pub rules: Vec<GameRule>,
}

impl Default for Games {
    fn default() -> Self {
        Self {
            enabled: true,
            replay_only_in_games: false,
            rules: Vec::new(),
        }
    }
}

impl Games {
    pub fn rule(&self, key: &str) -> Option<&GameRule> {
        self.rules.iter().find(|r| r.key == key)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GameRule {
    /// What the rule applies to: a lower-case program file name, or the key detection gave a game.
    pub key: String,
    pub name: String,
    /// Never treat this program as a game.
    pub excluded: bool,
    /// `None` = the profile chosen on the Recording page.
    pub replay_profile_id: Option<String>,
    pub recording_profile_id: Option<String>,
}

/// Hotkey bindings. `None` = unbound.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    pub save_replay: Option<String>,
    pub save_short_replay: Option<String>,
    pub toggle_recording: Option<String>,
    pub pause_recording: Option<String>,
    pub take_screenshot: Option<String>,
    pub toggle_mic_mute: Option<String>,
    pub open_app: Option<String>,
    pub toggle_overlay: Option<String>,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self {
            save_replay: Some("Alt+F10".into()),
            save_short_replay: Some("Alt+Shift+F10".into()),
            toggle_recording: Some("Alt+F9".into()),
            pause_recording: Some("Alt+Shift+F9".into()),
            take_screenshot: Some("Alt+F11".into()),
            toggle_mic_mute: Some("Alt+F7".into()),
            open_app: Some("Alt+F6".into()),
            toggle_overlay: None,
        }
    }
}

impl Hotkeys {
    /// `(action name, binding)` pairs.
    pub fn entries(&self) -> [(&'static str, Option<&str>); 8] {
        [
            ("save_replay", self.save_replay.as_deref()),
            ("save_short_replay", self.save_short_replay.as_deref()),
            ("toggle_recording", self.toggle_recording.as_deref()),
            ("pause_recording", self.pause_recording.as_deref()),
            ("take_screenshot", self.take_screenshot.as_deref()),
            ("toggle_mic_mute", self.toggle_mic_mute.as_deref()),
            ("open_app", self.open_app.as_deref()),
            ("toggle_overlay", self.toggle_overlay.as_deref()),
        ]
    }

    /// Human-readable name of an action from [`Hotkeys::entries`].
    pub fn label(action: &str) -> &'static str {
        match action {
            "save_replay" => "Save instant replay",
            "save_short_replay" => "Save a short clip",
            "toggle_recording" => "Start / stop recording",
            "pause_recording" => "Pause / resume recording",
            "take_screenshot" => "Take screenshot",
            "toggle_mic_mute" => "Mute / unmute microphone",
            "open_app" => "Open Luhave",
            "toggle_overlay" => "Show / hide the overlay",
            _ => "another action",
        }
    }
}

/// One validation problem, addressed by a dotted field path for the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ValidationIssue {
    pub field: String,
    pub message: String,
}

fn issue(field: impl Into<String>, message: impl Into<String>) -> ValidationIssue {
    ValidationIssue {
        field: field.into(),
        message: message.into(),
    }
}

fn is_hex_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
}

fn validate_profile(p: &RecordingProfile, at: &str, out: &mut Vec<ValidationIssue>) {
    if p.id.trim().is_empty() {
        out.push(issue(format!("{at}.id"), "Profile id must not be empty"));
    }
    if p.name.trim().is_empty() {
        out.push(issue(
            format!("{at}.name"),
            "Profile name must not be empty",
        ));
    }
    let v = &p.video;
    if !(1..=1000).contains(&v.fps) {
        out.push(issue(
            format!("{at}.video.fps"),
            "Frame rate must be between 1 and 1000",
        ));
    }
    if let Resolution::Fixed { width, height } = v.resolution
        && (width < 16
            || height < 16
            || width > 16_384
            || height > 16_384
            || width % 2 != 0
            || height % 2 != 0)
    {
        out.push(issue(
            format!("{at}.video.resolution"),
            "Resolution must be even and between 16 and 16384 pixels per side",
        ));
    }
    if !(100..=60_000).contains(&v.keyframe_interval_ms) {
        out.push(issue(
            format!("{at}.video.keyframe_interval_ms"),
            "Keyframe interval must be 0.1–60 s",
        ));
    }
    let rc = format!("{at}.video.rate_control");
    match v.rate_control {
        RateControl::Cbr { bitrate_kbps: 0 } => {
            out.push(issue(rc, "Bitrate must be greater than 0"));
        }
        RateControl::Vbr {
            target_kbps,
            max_kbps,
            min_kbps,
        } => {
            if target_kbps == 0 {
                out.push(issue(rc.clone(), "Target bitrate must be greater than 0"));
            }
            if max_kbps < target_kbps {
                out.push(issue(
                    rc.clone(),
                    "Maximum bitrate must be at least the target bitrate",
                ));
            }
            if min_kbps.is_some_and(|m| m > target_kbps) {
                out.push(issue(
                    rc,
                    "Minimum bitrate must not exceed the target bitrate",
                ));
            }
        }
        // Range checks for quantizer/quality values are codec-dependent (H.264/HEVC 0–51,
        // AV1 0–255); the encoder probe validates them against the real encoder.
        RateControl::Cq {
            max_kbps: Some(0), ..
        } => out.push(issue(rc, "Bitrate cap must be greater than 0")),
        _ => {}
    }
    // 576 kbps is the most a 48 kHz stereo AAC stream can hold; FFmpeg would lower more by itself.
    if !(32..=576).contains(&p.audio.bitrate_kbps) {
        out.push(issue(
            format!("{at}.audio.bitrate_kbps"),
            "Audio bitrate must be 32–576 kbps",
        ));
    }
    if p.audio.sample_rate != 48_000 {
        out.push(issue(
            format!("{at}.audio.sample_rate"),
            "Only 48000 Hz audio is supported",
        ));
    }
}

impl RecordingProfile {
    /// Problems with this profile's values; fields are relative (`video.fps`).
    pub fn issues(&self) -> Vec<ValidationIssue> {
        let mut out = Vec::new();
        validate_profile(self, "profile", &mut out);
        for i in &mut out {
            i.field = i.field.trim_start_matches("profile.").to_owned();
        }
        out
    }
}

impl Settings {
    /// Check every value. Returns all problems at once so the UI can highlight each field.
    pub fn validate(&self) -> Result<(), Vec<ValidationIssue>> {
        let mut out = Vec::new();
        validate_appearance(&self.appearance, &mut out);
        if !REPLAY_DURATION_RANGE.contains(&self.replay.duration_secs) {
            out.push(issue(
                "replay.duration_secs",
                format!(
                    "Replay length must be {}–{} seconds",
                    REPLAY_DURATION_RANGE.start(),
                    REPLAY_DURATION_RANGE.end()
                ),
            ));
        }
        if self.replay.short_secs < *REPLAY_DURATION_RANGE.start()
            || self.replay.short_secs > *REPLAY_DURATION_RANGE.end()
        {
            out.push(issue(
                "replay.short_secs",
                format!(
                    "Short clips must be {}–{} seconds long",
                    REPLAY_DURATION_RANGE.start(),
                    REPLAY_DURATION_RANGE.end()
                ),
            ));
        }
        if self.replay.max_memory_mb < 64 {
            out.push(issue(
                "replay.max_memory_mb",
                "Replay memory cap must be at least 64 MB",
            ));
        }
        if !(1..=100).contains(&self.screenshots.jpeg_quality) {
            out.push(issue(
                "screenshots.jpeg_quality",
                "JPEG quality must be 1–100",
            ));
        }
        for (name, src) in [
            ("game", &self.audio.game),
            ("system", &self.audio.system),
            ("microphone", &self.audio.microphone),
        ] {
            if !(0.0..=2.0).contains(&src.volume) || src.volume.is_nan() {
                out.push(issue(
                    format!("audio.{name}.volume"),
                    "Volume must be 0–200 %",
                ));
            }
        }

        if self.audio.game.enabled && self.audio.system.enabled {
            out.push(issue(
                "audio.game.enabled",
                "Record either everything or only the game's sound, not both",
            ));
        }

        // Profiles: non-empty, unique ids, referenced ids exist.
        if self.profiles.is_empty() {
            out.push(issue(
                "profiles",
                "At least one recording profile is required",
            ));
        }
        let mut seen = HashMap::new();
        for (i, p) in self.profiles.iter().enumerate() {
            validate_profile(p, &format!("profiles.{i}"), &mut out);
            if seen.insert(p.id.as_str(), i).is_some() {
                out.push(issue(
                    format!("profiles.{i}.id"),
                    format!("Duplicate profile id `{}`", p.id),
                ));
            }
        }
        for (field, id) in [
            ("replay.profile_id", &self.replay.profile_id),
            ("recording.profile_id", &self.recording.profile_id),
        ] {
            if !seen.contains_key(id.as_str()) {
                out.push(issue(field, format!("Profile `{id}` does not exist")));
            }
        }

        let mut keys = HashMap::new();
        for (i, r) in self.games.rules.iter().enumerate() {
            let at = format!("games.rules.{i}");
            if r.key.trim().is_empty() || r.name.trim().is_empty() {
                out.push(issue(format!("{at}.name"), "Game name must not be empty"));
            }
            if keys.insert(r.key.as_str(), i).is_some() {
                out.push(issue(
                    format!("{at}.key"),
                    format!("\u{201c}{}\u{201d} is listed twice", r.name),
                ));
            }
            for (field, id) in [
                ("replay_profile_id", &r.replay_profile_id),
                ("recording_profile_id", &r.recording_profile_id),
            ] {
                if let Some(id) = id
                    && !seen.contains_key(id.as_str())
                {
                    out.push(issue(
                        format!("{at}.{field}"),
                        format!("The profile chosen for {} does not exist", r.name),
                    ));
                }
            }
        }

        // Hotkeys: parseable and conflict-free.
        let mut bound: HashMap<Hotkey, &str> = HashMap::new();
        for (action, binding) in self.hotkeys.entries() {
            let Some(binding) = binding else { continue };
            match binding.parse::<Hotkey>() {
                Ok(h) => {
                    if let Some(other) = bound.insert(h.clone(), action) {
                        out.push(issue(
                            format!("hotkeys.{action}"),
                            format!(
                                "This shortcut is already used by \u{201c}{}\u{201d}",
                                Hotkeys::label(other)
                            ),
                        ));
                    }
                }
                Err(e) => out.push(issue(format!("hotkeys.{action}"), e.to_string())),
            }
        }

        if out.is_empty() { Ok(()) } else { Err(out) }
    }

    /// Profile for replays while the game `game` (its key) is running.
    pub fn replay_profile_id(&self, game: Option<&str>) -> &str {
        game.and_then(|k| self.games.rule(k)?.replay_profile_id.as_deref())
            .unwrap_or(&self.replay.profile_id)
    }

    /// Profile for recordings started while the game `game` (its key) is running.
    pub fn recording_profile_id(&self, game: Option<&str>) -> &str {
        game.and_then(|k| self.games.rule(k)?.recording_profile_id.as_deref())
            .unwrap_or(&self.recording.profile_id)
    }

    pub fn profile(&self, id: &str) -> Option<&RecordingProfile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    /// Generate an id not used by any existing profile, derived from `name`.
    pub fn unique_profile_id(&self, name: &str) -> String {
        let mut base: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect::<String>()
            .split('-')
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("-");
        if base.is_empty() {
            base = "profile".into();
        }
        if self.profile(&base).is_none() {
            return base;
        }
        (2u32..)
            .map(|n| format!("{base}-{n}"))
            .find(|id| self.profile(id).is_none())
            .unwrap_or(base)
    }

    /// Serialize one profile for export.
    pub fn export_profile(profile: &RecordingProfile) -> Result<String, SettingsError> {
        #[derive(Serialize)]
        struct Export<'a> {
            luhave_profile_version: u32,
            profile: &'a RecordingProfile,
        }
        Ok(toml::to_string_pretty(&Export {
            luhave_profile_version: SETTINGS_VERSION,
            profile,
        })?)
    }

    /// Parse and validate an exported profile.
    pub fn parse_profile(text: &str) -> Result<RecordingProfile, SettingsError> {
        #[derive(Deserialize)]
        struct Import {
            profile: RecordingProfile,
        }
        let Import { profile } = toml::from_str(text)?;
        let issues = profile.issues();
        if issues.is_empty() {
            Ok(profile)
        } else {
            Err(SettingsError::Invalid(issues))
        }
    }

    /// Parse an exported profile and add it, assigning a fresh id if the id is taken.
    /// Returns the id under which it was stored.
    pub fn import_profile(&mut self, text: &str) -> Result<String, SettingsError> {
        let mut profile = Self::parse_profile(text)?;
        if self.profile(&profile.id).is_some() {
            profile.id = self.unique_profile_id(&profile.name);
        }
        let id = profile.id.clone();
        self.profiles.push(profile);
        Ok(id)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("I/O error on {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("settings file is not valid TOML: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("could not serialize settings: {0}")]
    Serialize(#[from] toml::ser::Error),
    #[error("invalid settings: {}", .0.iter().map(|i| format!("{}: {}", i.field, i.message)).collect::<Vec<_>>().join("; "))]
    Invalid(Vec<ValidationIssue>),
}

/// Result of loading settings from disk.
#[derive(Debug)]
pub struct LoadOutcome {
    pub settings: Settings,
    /// Problems found and how they were handled; shown to the user, never hidden.
    pub warnings: Vec<String>,
}

/// Load settings from `path`.
///
/// - Missing file → defaults (first launch).
/// - Unparseable file → the file is preserved as `settings.toml.corrupt-<unix time>`
///   and defaults are used; a warning explains what happened.
/// - Parsed but invalid values → loaded as-is, with a warning listing each issue; the
///   UI asks the user to fix them. Nothing is silently rewritten.
pub fn load(path: &Path) -> Result<LoadOutcome, SettingsError> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(LoadOutcome {
                settings: Settings::default(),
                warnings: Vec::new(),
            });
        }
        Err(source) => {
            return Err(SettingsError::Io {
                path: path.to_owned(),
                source,
            });
        }
    };
    match toml::from_str::<Settings>(&text) {
        Ok(mut settings) => {
            let mut warnings = Vec::new();
            if settings.version > SETTINGS_VERSION {
                warnings.push(format!(
                    "Settings were written by a newer version of Luhave (schema {}); unknown options are ignored.",
                    settings.version
                ));
            }
            settings.version = SETTINGS_VERSION;
            if let Err(issues) = settings.validate() {
                for i in issues {
                    warnings.push(format!("{}: {}", i.field, i.message));
                }
            }
            Ok(LoadOutcome { settings, warnings })
        }
        Err(parse_err) => {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let backup = path.with_extension(format!("toml.corrupt-{stamp}"));
            std::fs::rename(path, &backup).map_err(|source| SettingsError::Io {
                path: path.to_owned(),
                source,
            })?;
            tracing::warn!(error = %parse_err, backup = %backup.display(), "settings file unreadable; using defaults");
            Ok(LoadOutcome {
                settings: Settings::default(),
                warnings: vec![format!(
                    "Your settings file could not be read ({parse_err}). Defaults were loaded; the old file was kept as {}.",
                    backup.display()
                )],
            })
        }
    }
}

/// Validate and atomically write settings to `path`.
pub fn save(path: &Path, settings: &Settings) -> Result<(), SettingsError> {
    settings.validate().map_err(SettingsError::Invalid)?;
    let text = toml::to_string_pretty(settings)?;
    let io = |source| SettingsError::Io {
        path: path.to_owned(),
        source,
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(io)?;
    }
    let tmp = path.with_extension("toml.tmp");
    {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp).map_err(io)?;
        f.write_all(text.as_bytes()).map_err(io)?;
        f.sync_all().map_err(io)?;
    }
    // std::fs::rename replaces the destination atomically on both Windows and Unix.
    std::fs::rename(&tmp, path).map_err(io)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        Settings::default().validate().unwrap();
    }

    #[test]
    fn roundtrip_through_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cfg").join("settings.toml");
        let mut s = Settings::default();
        s.appearance.accent = "#ff0055".into();
        s.replay.duration_secs = 120;
        s.capture.source = CaptureSource::Display {
            id: r"\\?\DISPLAY#X".into(),
            name: "Left".into(),
        };
        save(&path, &s).unwrap();
        let loaded = load(&path).unwrap();
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
        assert_eq!(loaded.settings, s);
    }

    #[test]
    fn appearance_checks() {
        let mut s = Settings::default();
        s.appearance.colors_dark.panel = Some("#123456".into());
        s.appearance.font = Some("Trebuchet MS".into());
        s.appearance.home_order = vec!["recent".into(), "capture".into()];
        s.appearance.sidebar_hidden = vec!["games".into()];
        s.validate().unwrap();

        let bad = |f: &dyn Fn(&mut Appearance)| {
            let mut s = Settings::default();
            f(&mut s.appearance);
            s.validate().unwrap_err()[0].field.clone()
        };
        assert_eq!(
            bad(&|a| a.colors_light.text = Some("red".into())),
            "appearance.colors_light.text"
        );
        assert_eq!(
            bad(&|a| a.font = Some("x; color: red".into())),
            "appearance.font"
        );
        assert_eq!(bad(&|a| a.font = Some("  ".into())), "appearance.font");
        assert_eq!(bad(&|a| a.text_scale = 200), "appearance.text_scale");
        assert_eq!(
            bad(&|a| a.home_order = vec!["recent".into(), "recent".into()]),
            "appearance.home_order"
        );
        assert_eq!(
            bad(&|a| a.sidebar_hidden = vec!["settings".into()]),
            "appearance.sidebar_hidden"
        );
    }

    #[test]
    fn old_settings_files_get_the_default_look() {
        let s: Settings =
            toml::from_str("[appearance]\ntheme = \"light\"\naccent = \"#ff0000\"\n").unwrap();
        assert_eq!(s.appearance.text_scale, 100);
        assert_eq!(s.appearance.corners, Corners::Normal);
        assert!(s.appearance.home_order.is_empty());
        s.validate().unwrap();
    }

    #[test]
    fn theme_file_roundtrip() {
        let mut a = Appearance {
            accent: "#ff4d6d".into(),
            font: Some("Georgia".into()),
            text_scale: 115,
            corners: Corners::Round,
            ..Appearance::default()
        };
        a.colors_dark.background = Some("#000000".into());
        let text = ThemeFile::from(&a).to_toml().unwrap();
        let back = ThemeFile::parse(&text).unwrap();
        let mut b = Appearance::default();
        back.apply_to(&mut b);
        assert_eq!(a, b);
        assert!(ThemeFile::parse("accent = \"nope\"").is_err());
        assert!(ThemeFile::parse("text_scale = 5").is_err());
        assert!(ThemeFile::parse("not toml at all [").is_err());
    }

    #[test]
    fn missing_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let out = load(&dir.path().join("nope.toml")).unwrap();
        assert_eq!(out.settings, Settings::default());
    }

    #[test]
    fn partial_file_fills_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(&path, "[appearance]\ntheme = \"light\"\n").unwrap();
        let out = load(&path).unwrap();
        assert_eq!(out.settings.appearance.theme, Theme::Light);
        assert_eq!(out.settings.replay.duration_secs, 30);
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    }

    #[test]
    fn corrupt_file_is_preserved_and_reported() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(&path, "this is = = not toml").unwrap();
        let out = load(&path).unwrap();
        assert_eq!(out.settings, Settings::default());
        assert_eq!(out.warnings.len(), 1);
        assert!(!path.exists());
        let backups: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(backups.len(), 1);
    }

    #[test]
    fn invalid_values_are_reported_not_rewritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(&path, "[replay]\nduration_secs = 1\n").unwrap();
        let out = load(&path).unwrap();
        assert_eq!(out.settings.replay.duration_secs, 1);
        assert!(
            out.warnings
                .iter()
                .any(|w| w.starts_with("replay.duration_secs"))
        );
        // Saving invalid settings is refused.
        assert!(matches!(
            save(&path, &out.settings),
            Err(SettingsError::Invalid(_))
        ));
    }

    #[test]
    fn hotkey_conflicts_detected() {
        let mut s = Settings::default();
        s.hotkeys.take_screenshot = Some("alt+f10".into());
        let issues = s.validate().unwrap_err();
        assert!(
            issues.iter().any(|i| i.field == "hotkeys.take_screenshot"
                && i.message.contains("Save instant replay"))
        );
    }

    #[test]
    fn the_game_is_not_recorded_twice() {
        let mut s = Settings::default();
        s.audio.game.enabled = true;
        let issues = s.validate().unwrap_err();
        assert_eq!(issues[0].field, "audio.game.enabled");
        s.audio.system.enabled = false;
        assert_eq!(s.validate(), Ok(()));
    }

    #[test]
    fn vbr_bounds_checked() {
        let mut s = Settings::default();
        s.profiles[0].video.rate_control = RateControl::Vbr {
            target_kbps: 10_000,
            max_kbps: 5_000,
            min_kbps: None,
        };
        let issues = s.validate().unwrap_err();
        assert!(
            issues
                .iter()
                .any(|i| i.field == "profiles.0.video.rate_control")
        );
    }

    #[test]
    fn dangling_profile_reference() {
        let mut s = Settings::default();
        s.replay.profile_id = "gone".into();
        assert!(
            s.validate()
                .unwrap_err()
                .iter()
                .any(|i| i.field == "replay.profile_id")
        );
    }

    #[test]
    fn profile_export_import() {
        let mut s = Settings::default();
        let text = Settings::export_profile(&s.profiles[0]).unwrap();
        let id = s.import_profile(&text).unwrap();
        assert_ne!(id, s.profiles[0].id, "colliding id must be renamed");
        assert_eq!(s.profiles.len(), default_profiles().len() + 1);
        s.validate().unwrap();
        assert!(s.import_profile("garbage").is_err());
    }

    #[test]
    fn unique_ids() {
        let s = Settings::default();
        assert_eq!(s.unique_profile_id("My Profile!"), "my-profile");
        assert_eq!(s.unique_profile_id("4K High Quality"), "4k-high-quality");
        assert_eq!(s.unique_profile_id("??"), "profile");
    }

    #[test]
    fn games_can_have_their_own_profiles() {
        let mut s = Settings::default();
        let other = s.profiles[2].id.clone();
        s.games.rules.push(GameRule {
            key: "cs2.exe".into(),
            name: "CS2".into(),
            replay_profile_id: Some(other.clone()),
            ..Default::default()
        });
        assert_eq!(s.validate(), Ok(()));
        assert_eq!(s.replay_profile_id(Some("cs2.exe")), other);
        assert_eq!(s.replay_profile_id(Some("x.exe")), s.replay.profile_id);
        assert_eq!(s.replay_profile_id(None), s.replay.profile_id);
        assert_eq!(
            s.recording_profile_id(Some("cs2.exe")),
            s.recording.profile_id
        );

        // A profile a game uses cannot disappear, and a game is listed once.
        s.profiles.remove(2);
        s.games.rules.push(GameRule {
            excluded: true,
            ..s.games.rules[0].clone()
        });
        let issues = s.validate().unwrap_err();
        let has = |f: &str| issues.iter().any(|i| i.field == f);
        assert!(has("games.rules.0.replay_profile_id"), "{issues:?}");
        assert!(has("games.rules.1.key"), "{issues:?}");
    }
}
