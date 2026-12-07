# Changelog

All notable changes to this project are documented here. Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [0.2.2] - 2026-12-07 (early test version)
### Added
- **Customize the look** (Settings → Customize look): your own colours for the dark and the light theme, any
  installed font, text size from 80 to 130 %, square or round corners. Save your look as a theme file to share it, or
  load one. A warning shows when text would be hard to read. Changes show at once and do not slow Luhave down.
- **Arrange Home and the sidebar** (Settings → Layout): drag or use the arrows to reorder, untick what you do not
  need. Settings always stays in the sidebar.

## [0.2.1] - 2026-12-07 (early test version)
### Added
- **Select several clips** on the Clips page: click "Select" (or Ctrl+click a clip, Shift+click for a range,
  Ctrl+A for all) and then mark them as favorites or move them to the Recycle Bin together. Only clips on screen are
  selected, so a filter never hides a selected clip. If one clip fails, the others are still done and the page says
  which one failed.
- **Recent clips on Home**: your newest clips in one row under Capture. Click one to play it, or "See all" for the
  Clips page.
- **Copy a screenshot**: "Copy" (or Ctrl+C) in the large view puts the picture on the clipboard, to paste it into
  Discord or another chat. JPEG screenshots are copied as PNG; the file stays as it is.

## [0.2.0] - 2026-12-07 (early test version)
### Added
- **Share links**: "Share link" on a clip makes a link that anyone can open in the browser and watch, without
  downloading anything. Luhave uploads a lighter copy (720p, 60 fps, about 10 MB for 30 seconds); the clip itself
  stays as it is. Links stay online for 14 days and can be deleted earlier. Clips up to about 2:20 minutes (50 MB);
  longer ones have to be trimmed first. Settings → Shared links lists every link that is online.
- The share server for these links (`share/`), for Cloudflare, with a size limit, an upload limit per person, a
  Report button and automatic deletion.

## [0.1.9] - 2026-12-04 (early test version)
### Changed
- Nothing new in the app. This version is a test of the updates from inside Luhave: if you got it with one click, they
  work.

## [0.1.8] - 2026-12-04 (early test version)
### Added
- Luhave tells you when there is a newer version and what is new in it. One click downloads it, installs it and starts
  Luhave again; nothing is installed before that, and never during a recording. Settings → Updates turns it off.
  Portable copies on Windows only get a link to the download page.

## [0.1.7] - 2026-12-04 (early test version)
### Fixed
- Shortcuts follow the keyboard layout. Keys that US keyboards do not have, such as `<` next to the left Shift key, can
  be used. On French, German and other layouts, Luhave listened to another key than the one that was pressed in
  Settings (A was taken for Q on a French keyboard). Settings now shows what is printed on the keys, and notices when
  the layout is changed. If you had set a letter or sign, check it in Settings → Hotkeys.
- Settings says so if a key cannot be used, instead of doing nothing.

## [0.1.6] - 2026-12-04 (early test version, the first for Linux)
### Added
- **Linux**, as one file (AppImage): recording, instant replay, computer sound and microphone, screenshots, the clip
  library and the player. Recognizing games, the game's sound alone and the overlay are still missing.
- Linux shortcuts: on KDE, X11 desktops, and through the desktop itself on GNOME 48 and newer. Others can run commands
  like `luhave save-replay`. On GNOME, Super takes the place of Alt for keys that GNOME uses itself.
- Linux: an entry in the applications menu that follows the file (can be turned off), and a Quit button in Settings on
  desktops without a tray.
### Fixed
- After pausing a recording, up to two seconds of the pause could stay in the video, or be missing after going on.
- Settings: words of some explanations were broken in the middle at the end of a line.

## [0.1.5] - 2026-12-03 (early test version)
### Added
- Choose what to record: the main screen, another screen, one window, or the window of the game that is running.
  If it is not there, Luhave says so and waits instead of recording something else. If a recorded window is closed
  for good, the recording is finished and saved.
- Pause and resume a recording, with the button or Alt+Shift+F9. The paused part is left out of the video.
- Choose how long a clip is when you save it, with buttons for shorter lengths, or with Alt+Shift+F10 for a short
  clip (15 seconds unless you change it).
- A setup when Luhave is started for the first time: it tests how fast the computer can record, suggests a picture
  size, and asks what to record. Nothing is recorded before it is finished or skipped. Settings → General opens it
  again; if you already use Luhave, nothing changes by itself.
- An overlay in a corner of the screen shows how long a recording is, and short messages after a shortcut: clip
  saved, microphone muted, or what went wrong. It is not in the recordings, takes no clicks and puts nothing into the
  game. It cannot appear above games in exclusive fullscreen. Settings → Overlay turns it off or moves it.
- Record only the game's sound, without music or voice chat. Needs Windows 10 version 2004 or newer.
- Choose which speakers or headphones and which microphone to record.
### Fixed
- When the default sound device changes, the recording follows it.
- With NVIDIA graphics, the last half second before saving a replay or stopping a recording was missing.
  Profiles with lookahead (also the presets p6 and p7) still need up to 0.7 seconds of it at 60 FPS.
- With the NVIDIA presets p6 and p7, pictures could be dropped because too few were reserved.
- After a window or screen changed its size, the old picture could stay until something moved.

## [0.1.4] - 2026-12-03 (early test version)
### Fixed
- Intel graphics (Quick Sync): saving a replay or recording failed with "non monotonically increasing dts".
  Tested here with simulated Intel output, not yet confirmed on an Intel computer.
- Laptops with two graphics chips: the encoder of one chip can now record a screen that belongs to the other.
  Not yet confirmed on such a laptop.
- AMD graphics: if the driver refuses frames straight from the graphics card, Luhave copies them instead of
  failing. The B-frames setting, which was ignored, is now applied. Not yet confirmed on an AMD computer.
- In recordings, the sound could be a few hundredths of a second early when B-frames were used.
### Added
- Recording and instant replay without a graphics card encoder: "Automatic" then uses the processor (H.264). It
  also works on computers with no graphics chip at all. Tested here by switching the graphics card off in Luhave,
  not yet confirmed on such a computer.
- Screenshots: press Alt+F11, or use the button on the Screenshots page. They are saved as PNG or JPEG, named
  after the running game, and can be viewed and deleted in Luhave.
- If Luhave cannot start or open its window, it shows what went wrong and where the log files are.
### Removed
- The "Show a notification after each screenshot" switch, which never did anything. The shortcut plays a sound.

## [0.1.3] - 2026-12-02 (early test version)
### Fixed
- A recording or replay started while nothing moved on the screen stayed empty until something changed.
### Changed
- Luhave now ships its own, smaller FFmpeg build (LGPL 2.1), with its source published next to it. The
  downloads are less than half the size.
- The notices contain the license text of everything inside the FFmpeg files.
- Software H.264 is now Windows' own encoder instead of OpenH264. Recording still needs a graphics card encoder.

## [0.1.2] - 2026-12-02 (early test version)
### Added
- "Help me buy a fursuit" button at the bottom of the sidebar. It opens the Ko-fi page in your browser and can
  be turned off under Settings > Appearance.

## [0.1.1] - 2026-12-02 (early test version)
### Fixed
- Recording and instant replay could not start with Intel graphics (Quick Sync), although the encoder was
  shown as available. Not yet confirmed on an Intel computer.
### Added — Phase 7 (game detection)
- Luhave recognizes the running game and shows it on Home. Clips are filed under their game, carry its name,
  and can be filtered by it.
- Games page: add a game by hand, rename or ignore one, and give a game its own replay and recording profiles.
- Option to run instant replay only while a game is running.
### Changed
- The support button is now "Help me buy a fursuit" in Settings > About instead of the sidebar. Without a
  configured link it is disabled and says so.
- README starts with installing and using Luhave; building moved to DEVELOPMENT.md.

### Added — Phase 5 (recording profiles)
- Profile editor: codec, encoder, resolution, frame rate, rate control, exact bitrates, quality presets,
  audio bitrate, file-size estimates and advanced encoder options. Only options the encoder has are shown.
- Every edit is tested with a real encode, and the editor says whether the settings work on this computer,
  how fast, or why not.
- Create, duplicate, rename, delete, import and export profiles.
- Lookahead, spatial and temporal adaptive quantization and codec level now take effect (refused before).
### Fixed
- Constant quality (CQ) without a bitrate limit was silently limited by NVENC, to about 18 Mbps for HEVC 1080p60.
### Changed
- Profiles with a minimum bitrate, 44.1 kHz audio or an AAC bitrate above 576 kbps are rejected with an
  explanation. These values were silently ignored before.

### Added — Phase 11 (Windows packages)
- Windows installer (no admin rights, nothing else to install) and portable zip, built by
  `scripts/package-windows.ps1`, with third-party license notices.
- The uninstaller's "delete application data" option also removes Luhave's settings and library
  (never recordings or screenshots).
### Fixed
- Release builds failed while generating the FFmpeg bindings (stack overflow in the build tool).
- Portable copies no longer write a web cache to the user profile.

### Added — Phase 8 (clip library)
- Clip player with thumbnails, seeking, volume, speed, frame stepping, fullscreen and keyboard shortcuts.
- Lossless trimming to a new clip; favorite, rename, show in folder, delete to the Recycle Bin.
- "Buy me a fursuit" support button (shown when a donation link is configured).
### Changed
- Finished recordings have a normal MP4 index, so long ones open instantly. Still crash-safe while recording.
### Fixed
- Trimming could drop a frame that the last B-frames depend on.
- The crash-recovery notice no longer claims an interrupted recording is complete.

### Added — Phase 3 (started)
- `scripts/fetch-ffmpeg.ps1`: pinned LGPL-3.0 shared FFmpeg 9.1 build with SHA-256 verification.
- `luhave-media` crate: FFmpeg bindings (ffmpeg-sys-next 9.1), build info, compiled-encoder list, and a
  license guard test (bundled FFmpeg must be LGPL, without x264/x265).
- Windows cargo runner that provides the FFmpeg DLLs to tests and dev runs.
- Encoder capability probe: every codec × encoder pair is tested with a real 1080p encode for each
  rate-control mode (CBR/VBR/CQP/CQ/CRF); one shared mapping from settings to FFmpeg parameters.
- Encoder resolution without silent fallback; Home shows the encoder each profile will use, and
  Settings → Encoders lists the verified matrix with reasons for anything unavailable.
- FFmpeg log messages go to Luhave's log files.
- `luhave-capture`: Windows Graphics Capture of a display into D3D11 textures; GPU video-processor
  conversion (scale, letterbox, BGRA→NV12 BT.709) directly into encoder surfaces.
- `luhave-media`: D3D11 hardware frame pool, hardware video encoder (strict option handling),
  fragmented MP4 muxer.
- `luhave-engine`: `Recorder` — capture → GPU convert → constant-frame-rate pacer → encoder → muxer on
  dedicated threads with bounded queues and drop/repeat statistics. First end-to-end recording verified
  (NVENC H.264 1080p60).
- App: Start/Stop recording (Recording page and Home), live timer, per-recording statistics,
  finished recordings added to the clip library, active recording finalised on exit.
  Video only for now; no audio yet.
- Crash recovery: recordings interrupted by a crash, kill or power loss are repaired on the next
  start (lossless stream copy, damaged tail removed), added to Clips as "(recovered)", and reported
  in a dismissible notice.
- `luhave-media::remux`: file inspection and stream-copy remux to MP4 (faststart).
- `luhave-library`: look up a clip by path.
- **Instant replay**: a rolling in-memory buffer of encoded video (duration and memory limits,
  always keyframe-aligned) that starts automatically; "Save last N s" writes a clip without
  re-encoding while capture continues; several saves can run at once. Saved replays appear in Clips.
- **Audio**: system sound (WASAPI loopback) and microphone in recordings and replays, AAC 48 kHz
  stereo, on the same clock as video. Track 1 is the mix; optional separate tracks per source;
  per-source volume; microphone mute button and hotkey (Alt+F7). Game-only audio is listed as not
  available yet (needs game detection).
- **Global hotkeys** (Windows): save replay (Alt+F10), start/stop recording (Alt+F9) and open Luhave
  (Alt+F6) work system-wide; Settings shows whether each shortcut is active or taken by another
  program; optional confirmation sound. Shortcuts for not-yet-built actions are marked as such.
- Engine restructured around one shared display capture feeding encoder lanes and sinks; a recording
  whose profile matches the replay profile reuses the replay encoder.

### Added — Phase 2 (foundation)
- Cargo workspace: `luhave` (Tauri 2 app), `luhave-core`, `luhave-settings`, `luhave-library`.
- Settings: TOML schema v1 with defaults, atomic saves, corrupt-file backup, per-field validation,
  recording profiles (codec, encoder, resolution, FPS, CBR/VBR/CQP/CQ/CRF, keyframe interval, advanced options),
  quality presets with bitrate recommendations, file-size estimates, hotkey parsing and conflict detection,
  profile import/export.
- Clip library: SQLite with versioned migrations, FTS5 search, filters, sorting, pagination.
- App shell: single instance, tray icon, close-to-tray that destroys the WebView, hidden-until-rendered window,
  daily-rotated logs with panic logging, portable mode (`portable` file next to the exe).
- UI (Svelte 5): Home, Clips, Screenshots, Recording, Game Profiles, Settings; dark/light/system theme,
  accent colour, density, sidebar mode, grid size, reduce motion; hotkey capture input; auto-save.
- LICENSE-MIT and LICENSE-APACHE.

### Added — Phase 1
- Environment inspection, technology evaluation, architecture (`ARCHITECTURE.md`), roadmap (`TODO.md`).
- Developer setup script `scripts/setup-dev.ps1`.

### Decided
- Project license: MIT OR Apache-2.0.
- Minimum supported Rust version for development: 1.94 (required by current Tauri 2.13 / plugins).
