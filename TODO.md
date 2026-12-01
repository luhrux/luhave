# Luhave — TODO / Roadmap

Legend: `[ ]` not started · `[~]` in progress · `[x]` done and tested · `[?]` implemented but **unverified** (no hardware/platform to test)

## ⏭ Next steps (resume here)
1. Fresh checkout: `powershell -ExecutionPolicy Bypass -File scripts\fetch-ffmpeg.ps1` (pinned, SHA-256 verified).
2. WGC display capture → D3D11 texture (new crate `luhave-capture`, `windows` crate), with a
   frame-pacing/timestamp test.
3. D3D11 Video Processor (scale + BGRA→NV12) → `AV_PIX_FMT_D3D11` hw frames → NVENC, using
   `encoders::rate_control_params` (same mapping the probe verified) → fragmented MP4.
4. Ship FFmpeg DLLs next to `luhave.exe` for direct launches (today only `cargo run`/`tauri dev`
   get them via the runner).

## Phase 1 — Research & architecture ✅
- [x] Environment inspection, technology evaluation, architecture, roadmap
- [x] License decided: MIT OR Apache-2.0 (no x264/x265; software fallback = OpenH264 / SVT-AV1)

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
- [ ] THIRD_PARTY_NOTICES (generate with cargo-about / license-checker before first release)
- [ ] Linux dev setup script + build in WSL Ubuntu (deps: webkit2gtk-4.1, libayatana-appindicator)
- [ ] CI (fmt, clippy, tests, svelte-check) once a remote exists

## Phase 3 — Capture & encode (Windows first, then Linux)
- [x] Pinned LGPL shared FFmpeg 9.1 (BtbN `n9.1-7-gb19b76de55`), fetch script with SHA-256 check
- [x] `luhave-media`: ffmpeg-sys-next 9.1 bindings build + link; runtime LGPL/no-x264 check (3 tests)
- [x] Windows cargo runner puts FFmpeg DLLs on PATH for tests / `cargo run` / `tauri dev`
- [ ] Linux: `scripts/fetch-ffmpeg.sh` (linux64 lgpl-shared → same `sdk` folder) + runner setting LD_LIBRARY_PATH
- [ ] Mirror the pinned FFmpeg archive (BtbN deletes old autobuilds) before CI/release
- [ ] Software H.264: switch to Cisco's prebuilt OpenH264 binary (patent coverage) before public release
- [x] Encoder probe: real 1080p encode per codec × backend × rc mode; preset/tune/profile/multipass
      lists from AVOptions; unrecognised options = failure; FFmpeg's own error text in reasons;
      runs on a background thread at startup (~1.8 s), `encoders-ready` event, `encoder_status` command
- [x] Encoder resolution: Auto → first available (NVENC > AMF > QSV > VA-API > software);
      explicit choice that is unavailable is reported, **never replaced** (verified in the running app)
- [x] UI: Home shows replay/recording encoder; Settings → Encoders shows the full verified matrix
- [x] FFmpeg log output routed into tracing (`ffmpeg` target)
- [ ] VA-API probe (needs hw frame contexts; with Linux capture)
- [ ] SVT-AV1 prints its own banner/warnings to stdout (library-internal; invisible in release builds)
- [ ] Verify applied rc mode/bitrate in output metadata (Phase 5 read-back)
- [ ] WGC display + window capture → D3D11 texture
- [ ] DXGI Desktop Duplication fallback
- [ ] D3D11 Video Processor scale + NV12/P010 conversion
- [ ] D3D11 hw frames → NVENC (H.264/HEVC): **testable here**
- [?] AMF / QSV paths (no hardware available)
- [ ] Software fallback (OpenH264 / SVT-AV1)
- [ ] Manual recording: fragmented MP4 → faststart finalize; pause/resume
- [ ] Linux: portal + PipeWire capture; X11 capture; VAAPI/NVENC

## Phase 4 — Instant replay
- [ ] Packet ring (duration + byte cap, keyframe-aligned eviction)
- [ ] Snapshot + stream-copy save, concurrent saves
- [ ] Tests: rotation, concurrent saves, keyframe start, A/V offset

## Phase 5 — Recording configuration
- [x] Data model: bitrate (kbps exact), rc modes, presets, advanced options, size estimates, profiles import/export
- [ ] Profile editor UI (Mbps inputs + slider, rc-mode explanations, advanced section)
- [ ] Capability-aware options (only show what the active encoder supports; explain unavailable modes)
- [ ] Encoder parameter read-back + `ffprobe` verification tests

## Phase 6 — Audio & hotkeys
- [ ] WASAPI system loopback, process loopback (game track), mic; PipeWire / PulseAudio
- [ ] Per-track volume, separate tracks, mic mute
- [x] Hotkey parsing, canonical form, in-app conflict detection, capture UI, reset to defaults
- [ ] Global registration (RegisterHotKey / XGrabKey / GlobalShortcuts portal), OS-level conflict reporting

## Phase 7 — Game detection
- [ ] Foreground-event detection, exit wait, game DB, Steam/Epic paths
- [ ] Manual add / exclusions / per-game profiles; clip association (DB `games` table exists)

## Phase 8 — Library
- [x] Paginated browsing, FTS search, filters, sort, favorites (backend + UI list)
- [ ] Async thumbnails, playback (asset protocol + range requests), HEVC preview proxy
- [ ] Trim, export, rename, delete (with confirm), open location
- [ ] Screenshots (PNG/JPEG, quality, library, notifications)

## Phase 9 — UI & customization
- [x] Themes (dark/light/system), accent, density, sidebar, grid size, reduce motion
- [ ] First-launch wizard (GPU/encoder/audio detection, recommendations)
- [ ] Panel/layout arrangement

## Phase 10 — Optimization & testing
- [ ] `luhave-bench`, PresentMon A/B, NVML metrics
- [ ] Windows 11 + NVIDIA (here); Windows 10, AMD, Intel, Linux X11/Wayland → **need hardware**

## Phase 11 — Release
- [ ] NSIS installer (per-user, no admin) + MSI, portable zip (with `portable` marker), WebView2 bootstrapper
- [ ] AppImage, Flatpak, .deb, .rpm
- [ ] Clean-machine verification (Windows Sandbox / fresh VM)
