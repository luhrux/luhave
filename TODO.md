# Luhave — TODO / Roadmap

Legend: `[ ]` not started · `[~]` in progress · `[x]` done and tested · `[?]` implemented but **unverified** (no hardware/platform to test)

## ⏭ Next steps (resume here)
1. Fresh checkout: `powershell -ExecutionPolicy Bypass -File scripts\fetch-ffmpeg.ps1` (pinned, SHA-256 verified).
2. Build packages: `powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1` → `dist`.
   Before publishing: see the release blockers in Phase 11.
3. Verify hotkeys and capture inside real fullscreen games (incl. ones running as administrator).
4. Precise A/V sync test with a known visual + audio event in the captured content.
5. Linux: game detection, game sound, overlay, and tests on real PCs with AMD, Intel and NVIDIA, on Fedora and Arch.

Real-hardware tests are opt-in: `LUHAVE_CAPTURE_TESTS=1 cargo test -p luhave-capture -p luhave-engine`
(optional `LUHAVE_TEST_OUT=<dir>` for the test recording). Without the variable they pass trivially.

## Phase 1 — Research & architecture ✅
- [x] Environment inspection, technology evaluation, architecture, roadmap
- [x] License decided: MIT OR Apache-2.0 (no x264/x265; software = Windows' H.264 encoder / SVT-AV1)

## Phase 2 — Foundation ✅
- [x] Cargo workspace (`app`, `crates/luhave-core`, `crates/luhave-settings`, `crates/luhave-library`), MSRV 1.94
- [x] `luhave-core`: app paths (OS / portable marker / `LUHAVE_DATA_DIR`), disk-space query (Win + Unix)
- [x] `luhave-settings`: TOML schema v1, defaults, atomic save, corrupt-file backup, validation with per-field issues,
      recording profiles, rate-control modes, quality presets → bitrate recommendations, file-size estimates,
      hotkey parsing + conflict detection, profile import/export (17 tests)
- [x] `luhave-library`: SQLite schema v1 + migrations, FTS5 search, filters, sorting, pagination (7 tests; 5 000 clips searched < 500 ms)
- [x] Logging: `tracing`, daily rotation (7 files), panic logging
- [x] Tauri 2 shell: single instance, tray (Open/Quit), window created hidden and shown after first render,
      close-to-tray **destroys the WebView** (measured: 261 MB → 13 MB private, debug build), native title bar follows theme
- [x] Svelte 5 UI: Home, Clips (live DB query, search/filter/sort/paginate), Screenshots, Recording (replay length 30/60/120/custom,
      memory cap check, profile selection, size estimates), Game Profiles, Settings (theme, accent, density, sidebar,
      grid size, reduce motion, storage folders, hotkeys, screenshots, tray behaviour, about/logs)
- [x] Auto-save with backend validation; invalid input is highlighted and never written
- [x] LICENSE-MIT, LICENSE-APACHE
- [x] Linux dev setup script + build in WSL Ubuntu 24.04 (`scripts/setup-linux-dev.sh`)
- [ ] CI (fmt, clippy, tests, svelte-check) once a remote exists

## Phase 3 — Capture & encode (Windows first, then Linux)
- [x] Own LGPL 2.1 FFmpeg 9.1 build (`n9.1-luhave1`, `scripts/build-ffmpeg.sh`), fetch script with SHA-256 check
- [x] `luhave-media`: ffmpeg-sys-next 9.1 bindings build + link; runtime LGPL/no-x264 check (3 tests)
- [x] Windows cargo runner puts FFmpeg DLLs on PATH for tests / `cargo run` / `tauri dev`
- [x] Linux: own FFmpeg build (`scripts/build-ffmpeg-linux.sh` → same `sdk` folder) + cargo runner; not published yet
- [x] Software H.264 is Windows' own encoder (`h264_mf`: CBR, VBR and CQ; it ignores QP values, so no CQP); OpenH264 removed
- [x] Encoder probe: real 1080p encode per codec × backend × rc mode; preset/tune/profile/multipass
      lists from AVOptions; unrecognised options = failure; FFmpeg's own error text in reasons;
      runs on a background thread at startup (~1.8 s), `encoders-ready` event, `encoder_status` command
- [x] Encoder resolution: Auto → first available (NVENC > AMF > QSV > VA-API > software);
      explicit choice that is unavailable is reported, **never replaced** (verified in the running app)
- [x] UI: Home shows replay/recording encoder; Settings → Encoders shows the full verified matrix
- [x] FFmpeg log output routed into tracing (`ffmpeg` target)
- [x] VA-API probe and encoder; H.264 tested on the WSL driver only
- [?] VA-API on real AMD/Intel graphics; HEVC over VA-API (the WSL driver hangs, also with the ffmpeg program)
- [ ] SVT-AV1 prints its own banner/warnings to stdout (library-internal; invisible in release builds)
- [x] Applied settings verified in the output (see Phase 5)
- [x] WGC display capture → D3D11 texture (`luhave-capture`): cursor option, borderless on Win11,
      MinUpdateInterval when supported, pool recreate on resolution change. Test: 46 frames/1.5 s, sizes + timestamps OK
- [x] Choice of screen, window or the running game's window (`Target`, `app/src/source.rs`); follows replaced windows,
      waits for missing ones (`window_target.rs`, and in the app with two screens). Not yet tried with a real game
- [ ] DXGI Desktop Duplication fallback
- [x] D3D11 Video Processor: scale + letterbox + BGRA→NV12 (BT.709 limited) straight into encoder surfaces
- [ ] P010 / HDR path
- [x] D3D11 hw frames → NVENC H.264: verified end to end (4 s, 240/240 frames, 60/1, 20.0 Mbps CBR, bt709/tv,
      decoded frame visually checked). Frame pool: on-demand textures with an in-flight cap
      (NV12 render-target texture *arrays* are rejected by the driver with E_INVALIDARG)
- [x] HEVC NVENC recording: verified end to end (`profile_settings_reach_the_file`, and in the app)
- [?] QSV: a tester's Intel computer starts and encodes; saving failed on duplicate decode times from the driver.
      Decode times are now rebuilt (`timing.rs`). Verified with NVENC in Quick Sync mode, not on Intel
- [?] AMF: surfaces tried out when the encoder opens, copied frames as fallback. Never run on AMD
- [?] Laptops with two graphics chips: frames copied between them. Never run on one
- [x] Sound and picture keep their offset in recordings with B-frames (`sound_keeps_its_place`); a recording cut off
      by killing the app is still repaired
- [x] Recording and replay on the processor (`h264_mf`), with the graphics card only converting
      (`LUHAVE_TEST_SOFTWARE=1`) or not used at all (`LUHAVE_NO_GPU=1`: WARP capture, conversion with swscale)
- [?] The same on a real computer without a graphics chip, and next to a real game
- [x] AV1 on the processor: refused with a reason (1.1 to 1.4 times real time at 1080p60 on 12 threads)
- [x] Constant-frame-rate pacer (repeat unchanged frames by reference, skip ticks if behind; all counted)
- [x] Fragmented MP4 writer on its own thread, bounded queue
- [x] Manual recording in the app: start/stop commands + `recording-state` event, Recording page
      control with timer and last-recording statistics, Home status, finished file added to the
      library (Clips refreshes via `library-changed`), recording finalised on app exit.
      Verified in the running app (10.5 s, 628/628 frames, no drops; appears in Clips)
- [x] Choice of screen, window or the running game's window
- [x] Shorter clips when saving (buttons, own shortcut)
- [x] Crash recovery: `recording-journal.json` lists started-but-not-registered recordings;
      at startup each is repaired by stream copy (stops at the first truncated packet, output
      has faststart), registered as "… (recovered)", and a notice is shown. Verified: hard kill
      after 5 s → 229 frames recovered, 0 decode errors, journal cleared; clean stop leaves no entry
- [x] Pause/resume: cut at requested keyframes, sound moved by whole frames (`pause.rs`; `pauses_are_left_out`)
- [x] Linux: portal + PipeWire capture with NVENC and VA-API (H.264). Tested on headless GNOME 46 in WSL, in the app
      too: choose, cancel, choose again while recording, sharing ended by the user, restart without asking again
- [?] Linux on a real desktop and graphics card; KDE, wlroots desktops (Sway, Hyprland), X11 sessions; sharing one window
- [ ] Linux: DMA-BUF instead of copies in memory; without it, 1440p and 4K cost processor time

## Phase 4 — Instant replay
- [x] Packet ring (duration + byte cap, GOP-aligned eviction, always starts on a keyframe); 6 unit tests
- [x] Snapshot (Arc copies) + stream-copy save on its own thread (faststart MP4); concurrent saves
- [x] Engine refactor: one shared capture → encoder lanes → sinks (ring / recording file);
      identical replay+recording profiles share one encoder (recording starts at the last buffered keyframe)
- [x] App: replay starts when encoders are known and settings enable it; restarts only when its
      settings change; Save replay button (Home + Recording), saved clips registered as Replay
- [x] Verified on hardware: concurrent 2 s / full saves start on keyframes and decode cleanly;
      capture continues during saves; shared and separate-lane recordings while replay runs
- [x] Verified in the app: auto-start, 12 s save (724 frames, 0 decode errors), recording alongside, toggle off/on
- [ ] Save-replay hotkey (Phase 6 global hotkeys) and save notification/sound
- [ ] Save length choices at save time (30/60/120) beyond the configured length
- [ ] A/V sync tests (needs audio, Phase 6)
- [ ] Measure memory in a release build. Debug build with replay running: luhave.exe 431 MB private
      (93 MB ring for 30 s; the rest D3D11/NVENC driver allocations); investigate in Phase 10

## Phase 5 — Recording configuration
- [x] Data model: bitrate (kbps exact), rc modes, presets, advanced options, size estimates, profiles import/export
- [x] Profile editor on the Recording page: create, duplicate, rename, delete (not while in use), import, export;
      exact Mbps inputs + sliders, rate-control explanations, quality presets that follow size/FPS/codec,
      size estimates, Advanced section. Edits are a draft until saved (saving restarts the replay buffer)
- [x] Capability-aware options: only what the resolved encoder offers; unavailable codecs, modes and options explained
- [x] Live check: opens a real encoder session with exactly the draft's settings, encodes up to 120 frames and
      shows the encoder's own error or warnings, or the measured speed (warns when slower than the frame rate)
- [x] Advanced options applied by one shared function (`setup::configure`) used by the check and by recording:
      preset, tune, multipass, profile, level, B-frames, lookahead, spatial/temporal AQ
- [x] Verified on NVENC: every option accepted for H.264 and HEVC; recorded files checked with ffprobe for codec,
      size, FPS, profile, level, B-frames, keyframe spacing, QP effect; bitrates measured with noise frames
- [?] Quick Sync input: FFmpeg's encoder refuses D3D11 surfaces, so frames are copied to system memory first
      (0.1.0 could never record on Intel). Copy path verified with NVENC (`LUHAVE_COPY_FRAMES=1`), not on Intel
- [?] AMF and Quick Sync options: names checked against the bundled FFmpeg, never run on real hardware
- [ ] Minimum bitrate and psycho-visual tuning: refused with an explanation, because no supported hardware
      encoder honours them through FFmpeg
- [ ] Check runs with frames from system memory; D3D11 input is only exercised by real recordings
- [ ] Opus audio (libopus is no longer in our FFmpeg build; it would have to be added there)

## Phase 6 — Audio & hotkeys
- [x] WASAPI shared-mode capture (`luhave-audio`): system loopback + default microphone, converted by
      Windows to 48 kHz float stereo, QPC-timestamped; reconnects after device errors; status per source
- [x] Engine clock (`luhave-core::clock`): Instant (video) and QPC (audio) on one µs timeline
- [x] Sample timeline per source (place by timestamp, silence for gaps, late data dropped; 5 tests)
- [x] Mixer 150 ms behind real time → track 0 = mix, plus one track per source when "separate tracks"
      is on and >1 source; per-source volume; mic mute (zeroes mic samples, tracks stay continuous)
- [x] AAC encoding (FFmpeg native, LGPL), one encoder set per requested bitrate (replay and recording
      profiles keep their own audio bitrate)
- [x] Timed multi-stream packets through ring, recordings, saves; multi-stream muxer with per-stream offsets
- [x] UI: Audio section (system/mic toggles, volume, status badges, mute button, separate tracks);
      mic-mute hotkey (Alt+F7)
- [x] Verified: loopback captures played sound; A/V placement test (+61…+76 ms incl. playback start
      latency); in the app: replay with 3 tracks (mix/system/mic), muted mic → silent tracks
- [x] Game-only sound (process loopback, `process.rs`): tested alone against another program, sync, and in the app
      with a pretend game. Not yet tried with a real game
- [x] Choice of output device and microphone; follows the default device when it changes [?] (switching not tested)
- [ ] Opus (currently reported as unsupported)
- [ ] Track names in the MP4 (Mix / System / Microphone)
- [ ] Audio settings changed during a recording apply only after it ends (file track layout is fixed)
- [x] PipeWire (Linux): computer sound, microphone, device choice. In sync within 30 ms in the tests
- [ ] Linux: only the game's sound; PulseAudio without PipeWire
- [x] Hotkey parsing, canonical form, in-app conflict detection, capture UI, reset to defaults
- [x] Shortcuts by place on the keyboard, shown as printed there (`key_labels`). Tested with key presses on X11 (French,
      German, three layouts), KDE (French) and Windows (French). Not tested: changing the layout while Luhave runs on Windows
- [x] Windows global hotkeys (`luhave-hotkeys`): RegisterHotKey on a message-loop thread, MOD_NOREPEAT,
      per-action status (Active / Used by another app / Not available yet) shown in Settings,
      re-registered on every settings save; optional confirmation sound
- [x] Actions wired: save replay, start/stop recording, open Luhave (from tray). Verified with injected
      key presses in the running app (Alt+F10 → 19.6 s replay, Alt+F9 ×2 → recording, Alt+F6 reopens window)
- [x] Tests: key mapping for every accepted key; conflict detection; injected keypress fires (opt-in)
- [ ] Not yet verified inside a real fullscreen game, or with a game running elevated: a non-elevated
      Luhave may not receive hotkeys while an elevated (admin) game has focus (Windows UIPI)
- [x] Overlay (`luhave-overlay`, GDI, no web view): recording time and messages; shortcut hides it (none set by default).
      Verified with pressed shortcuts: above a topmost window, keeps the focus, in no frame of a recording, works from the tray
- [?] Overlay above a real game (borderless), on a second screen, with other scaling; Windows 10
- [ ] Overlay in exclusive fullscreen: not possible without putting code into the game, so not planned
- [x] Linux: shortcuts and their sounds. Tested with real key presses on X11 (Xvfb) and, in the app, on KDE (KWin 5.27)
- [x] Linux: `luhave save-replay` and the like, for the desktop's own keyboard settings. Tested in the app on GNOME 46
- [?] Linux: GlobalShortcuts portal (GNOME 48+, Hyprland), tested with real key presses on GNOME 50, in the app; not on Hyprland;
      X11 shortcuts through Xwayland; KDE 6; recording by shortcut on KDE (its sharing window does not open in the test)

## Phase 7 — Game detection
- [x] `luhave-games`: scan of window and program names every 2 s (0.4 ms per scan measured), no other access
- [x] Built-in list, Minecraft (Java) by window title, any game in a Steam library (name from Steam's manifest)
- [x] Launchers, browsers, crash handlers and non-game Steam programs are not games (unit tests)
- [x] Current game with several running; a window missing for under 6 s is not an exit
- [x] Games page: add from running programs or by file, rename, ignore, own replay/recording profile
- [x] Option to run instant replay only in games
- [x] Clips and recovered recordings are filed under their game; game in the file name; game filter on Clips
- [x] Tested in the app with Deadlock running, and with a program added by hand being started and closed
- [?] Valorant, CS2, Fortnite, Minecraft, Roblox, Overwatch, Apex: rules written, not tested with the real game
- [?] Xbox app games (`XboxGames` folder): rule written, none installed here
- [?] Games running as administrator: the access used is documented to work for them, not tested
- [ ] Epic, GOG, EA and Ubisoft libraries (their games need the built-in list or adding by hand)
- [ ] Linux process and window names

## Phase 8 — Library
- [x] Paginated browsing, FTS search, filters, sort, favorites (backend + UI list)
- [x] Async thumbnails (one background worker; at startup and on library changes)
- [x] Player: asset protocol with per-file access, custom controls (seek, volume, speed, frame step,
      window fullscreen, keyboard shortcuts)
- [x] Lossless trim to a new clip (starts at the previous keyframe; bit-exact with B-frames, tested)
- [x] Favorite, rename (title only), show in folder, delete to the Recycle Bin after confirmation
- [x] Recordings use FFmpeg's hybrid MP4: crash-safe while recording, normal index on stop
      (one-hour file opens in 0.25 s instead of 19.6 s). Recordings made before this open slowly when long
- [ ] HEVC/AV1 preview proxy (needs OS codec extensions today; the player says so)
- [ ] Frame-exact trim start (re-encode only the first GOP); choose audio track in the player
- [x] Multi-select on the Clips page: favorite / delete together (tested on Windows with test clips; Linux unverified)
- [x] Recent clips on Home (one row, newest first; tested on Windows with test clips)
- [x] Trash on Linux
- [x] Screenshots of the main display: shortcut (Alt+F11) and button, PNG/JPEG with quality, page with large view,
      show in folder, delete. Verified in the app while instant replay ran (about 40 ms to capture; matches a GDI copy)
- [x] Screenshots: copy to clipboard (Windows tested: PNG and JPEG, other programs see PNG and a bitmap; Linux unverified)
- [ ] Screenshots: inside a real fullscreen game, HDR displays, search/filter

## Phase 9 — UI & customization
- [x] Themes (dark/light/system), accent, density, sidebar, grid size, reduce motion
- [x] First-start setup: measures the encoder at several sizes, suggests one, asks for source, sound, microphone,
      replay length and folder. Verified in the app: finish, skip, cancel, run again, restart, processor only
- [?] The suggestion on slow computers (rule: 3 times real time with a graphics chip, 5 times on the processor)
- [x] Own colours, font, text size, corners, theme files; Home and sidebar order (Windows tested in a test copy)
- [?] Theme Export…/Import… buttons: file reading and writing tested, the file dialogs themselves not clicked through
- [ ] Linux: the editors are not tried yet

## Phase 10 — Optimization & testing
- [ ] `luhave-bench`, PresentMon A/B, NVML metrics
- [ ] Windows 11 + NVIDIA (here); Windows 10, AMD, Intel, Linux X11/Wayland → **need hardware**

## Phase 11 — Release
- [x] NSIS installer (per-user, no admin; FFmpeg DLLs, licenses, shortcuts, uninstaller, WebView2 bootstrapper)
- [x] Portable zip (`portable` marker; settings, clips and web cache stay in its folder)
- [x] THIRD_PARTY_NOTICES generated at packaging time; packaging refuses GPL/nonfree FFmpeg or GPL crates
- [x] Verified on the dev PC with only Windows' own folders on PATH: install, encoder probe, replay, recording,
      playback, hotkey registration, update over a running copy, uninstall keeping data, uninstall deleting data
- [x] License texts of everything inside the FFmpeg DLLs are in the notices; no OpenH264
- [ ] **Release blocker:** real clean machine (fresh Windows 10 and 11 VM), incl. a PC without WebView2
- [ ] Code signing (unsigned: SmartScreen warns on first run)
- [x] Updates from inside the app (`updates.rs`), tested with packages signed by a test key: Windows setup and AppImage from
      one version to the next; damaged file, old file announced as new and running recording refused
- [x] Updates: the publisher's real key, and the first `updates.json` on GitHub (0.1.8)
- [ ] Silent updates close a running Luhave; an active recording is then repaired on the next start
- [x] Visible error message when startup fails (verified)
- [?] Visible error message when the window cannot be opened (written; only WebView2's own message was seen in the test)
- [x] AppImage (`scripts/package-linux.sh`, built on Ubuntu 22.04), without GPL parts. Verified in virtual systems:
      Ubuntu 24.04 with GNOME 46 and 26.04 with GNOME 50 (setup, replay, recording, shortcuts, screenshot, player),
      start on a bare Ubuntu 22.04 (its own libraries stand in), tray against a stand-in, opening links
- [?] AppImage on Fedora, Arch, openSUSE, Debian; with NVIDIA's own driver (the web view's faster drawing is off there)
- [ ] Flatpak, .deb, .rpm
- [x] Share links: 720p copy, upload, link list, delete; share server (`share/`) tested on a local copy of Cloudflare,
      Luhave tested against it on Windows (copy, upload, copy link, delete, stop, too long, server hanging or off)
- [x] Share links on the real server (luhave-share.luhrux.workers.dev, 2026-12-07): link made from a test copy, video
      plays in Discord and on the publisher's phone, deleting works
- [?] Share links on other phones (only one was tried) and in other chat apps
- [?] Share links on Linux: the copy is tested (NVIDIA in WSL); the Share window, copying the link and the upload
      are not tested on a Linux desktop. VA-API (AMD, Intel) not tested for the copy
- [ ] Clean-machine verification (Windows Sandbox / fresh VM)
