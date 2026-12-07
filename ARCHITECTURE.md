# Luhave — Architecture

Status: **Phase 2 (foundation) complete.** Settings, library, app shell and UI exist and are tested.
No capture/encoding code yet (Phase 3). Last updated: 2026-12-01.

Crates that exist today: `app` (binary `luhave`), `crates/luhave-core`, `crates/luhave-settings`,
`crates/luhave-library`, `crates/luhave-media` (FFmpeg bindings, first slice).

FFmpeg in development: `scripts/fetch-ffmpeg.ps1` puts the SDK in `third_party/ffmpeg/sdk`.
`.cargo/config.toml` points `FFMPEG_DIR` there, using a relative path with the same folder name
on every OS. On Windows, a cargo runner (`scripts/run-with-ffmpeg.cmd`) puts the DLLs on PATH
for tests, `cargo run` and `tauri dev`. Packaged builds will ship the DLLs next to the exe. The others in §3 are created when their phase starts. Empty
placeholder crates are deliberately avoided.

Measured (debug build, Windows 11): with the main window open, the Luhave process tree is 8 processes
and 261 MB private memory, almost all WebView2. After closing to tray it is 2 processes and 13 MB.
That confirms the "destroy the WebView on close" design.

This document records the technical decisions, the reasoning behind them, and the
component layout. It is the source of truth; update it whenever a decision changes.

---

## 1. Development environment findings (2026-12-01)

| Item | Found | Notes |
|---|---|---|
| OS | Windows 11 Home, build 26300 | Primary dev + test platform |
| CPU | AMD Ryzen 9 5900X, 12C | |
| RAM | 32 GB | |
| GPU | NVIDIA GeForce RTX 3060 12 GB, driver 621.40 | Only GPU available for testing |
| Rust / rustup / cargo | 1.100.1 stable MSVC (installed after Phase 1) | Dev only. Project MSRV 1.94 |
| MSVC Build Tools + Windows SDK | VS 2022 Build Tools, SDK 10.0.26100 | Linker, bundled SQLite |
| LLVM / libclang | installed at `C:\Program Files\LLVM` (not on PATH) | `bindgen` for FFmpeg (Phase 3) |
| Node.js | 26.14 | Builds the UI bundle (dev only) |
| Git | 2.56 | |
| FFmpeg | 9.1 static CLI (Gyan, GPL build) | Useful for **testing only**: it is a GPL static exe, has no headers/import libs and must not be redistributed with the app |
| WebView2 runtime | 158.x | Present (Windows 11 ships it) |
| WSL | Ubuntu 24.04 (WSL2) | Linux build, tests, and an invisible GNOME desktop for capture tests (no DMA-BUF, no real display) |

### Encoder probe on this machine (opened real encoder sessions, 1080p60)

| Encoder | Result |
|---|---|
| `h264_nvenc` | ✅ works |
| `hevc_nvenc` | ✅ works |
| `av1_nvenc` | ❌ fails — RTX 30-series (Ampere) has no AV1 encode block (needs RTX 40+) |
| `h264_amf` / `h264_qsv` | ❌ no AMD/Intel hardware present |

**Consequence:** encoder detection must *open a real session* for every candidate.
Whether FFmpeg was compiled with an encoder does not tell you whether the hardware
supports it. AMD AMF and Intel QSV paths can be built but **cannot be verified on this
machine**; they will be marked *unverified* until tested on such hardware.

---

## 2. Major technical decisions

### 2.1 UI framework: **Tauri 2** (Svelte 5 + TypeScript, Vite build)

Options evaluated:

| | Tauri 2 | Slint | Iced |
|---|---|---|---|
| Rendering cost | System webview (WebView2 / WebKitGTK), ~80–150 MB RAM while a window is open | Very light, native GPU renderer | Light, wgpu renderer |
| Video playback in clip library | `<video>` element with hardware decode for free (H.264, plus HEVC where the OS codec exists) | Must write an FFmpeg-decode → texture player: seeking, A/V sync, audio output | Same as Slint (iced_video_player depends on GStreamer) |
| Customization (themes, accent, density, layouts) | Trivial with CSS variables | Good, but layouts are compiled | Possible, verbose |
| Packaging | Built-in NSIS/MSI/AppImage/deb/rpm bundler | Manual | Manual |
| Global hotkeys, tray, single-instance, autostart | Official plugins | Third-party crates | Third-party crates |

**Decision: Tauri 2.** The clip library's video player, trimming timeline and deep
visual customization are where a native-Rust UI would cost months. Tauri's packaging
pipeline also covers most of the distribution requirements directly.

How the costs of Tauri are kept under control:
- **The UI is never on the capture path.** Capture, encode, the replay buffer and
  muxing run on dedicated Rust threads inside the same process. The webview gets
  read-only status snapshots over IPC events (≤ 4 Hz) and sends commands. A frozen or
  crashed webview cannot stall recording.
- **Window destroyed on close-to-tray.** When the user closes the main window, the
  WebView is destroyed (not hidden), returning its memory and GPU compositor cost
  while the engine keeps recording from the tray. It is recreated on demand.
- **Svelte 5** compiles to small vanilla JS, with no virtual DOM. It has no heavy component
  library, uses system fonts plus one bundled variable font, and avoids blur and backdrop filters.
- The **overlay** (`luhave-overlay`) is a small native always-on-top window on its own thread, drawn with GDI, not a
  second webview. It takes no clicks and no focus, and `WDA_EXCLUDEFROMCAPTURE` keeps it out of recordings; if
  Windows refuses that (before 10 2004), it is not shown at all. There is never an injected overlay.

Known Tauri limitations, which are documented and handled:
- Linux WebKitGTK plays `<video>` through GStreamer. H.264 playback needs `gst-libav`.
  The AppImage ships it with a small LGPL build of FFmpeg 4.4 (`scripts/build-player-ffmpeg.sh`), because Ubuntu's is GPL.
- Its tray goes through `libayatana-indicator`, which is GPL-3. Luhave uses the `ksni` crate on Linux instead.
- HEVC/AV1 `<video>` playback on Windows depends on OS codec extensions. Fallback:
  generate an H.264 **preview proxy** on demand with the user's own GPU encoder.

### 2.2 Multimedia: **FFmpeg libraries (libav\*) in-process**, native capture APIs

- **Capture** uses native OS APIs, called directly from Rust:
  - Windows: **Windows Graphics Capture (WGC)** for window, game and display capture,
    with **DXGI Desktop Duplication** as the fallback for display capture (older
    builds, or when WGC is unavailable). Frames stay on the GPU as `ID3D11Texture2D`.
  - Linux: **xdg-desktop-portal ScreenCast + PipeWire**, on Wayland and on X11 desktops that have the
    portal. Pictures come in ordinary memory; DMA-BUF is planned. See 2.2.3.
- **Encoding / muxing / trimming / thumbnails** use FFmpeg's libavcodec/libavformat,
  through `ffmpeg-sys-next` raw bindings wrapped in a small safe layer of our own.
  One API reaches NVENC, AMF, QSV (oneVPL), VAAPI and software encoders. Exact
  encoder parameters (rc mode, bitrate, maxrate, GOP, B-frames, lookahead, AQ,
  profile, level) are set in one place (2.2.1b).
- **Zero-copy GPU path (Windows):** WGC texture → D3D11 Video Processor (scale +
  BGRA→NV12/P010 on the GPU) → `AV_PIX_FMT_D3D11` hw frame → NVENC/AMF/QSV.
  No CPU readback in the hot path, except in the cases listed in 2.2.2a.
- **Zero-copy GPU path (Linux):** DMA-BUF → VAAPI surface (AMD/Intel) or CUDA import
  (NVIDIA) where the driver allows it. Otherwise one SHM copy plus `hwupload`.

#### 2.2.3 Sharing the screen on Linux

- The desktop asks the user which screen or window to share; Luhave cannot pick one. So
  `capture.source` is not used there, and the Recording page has a "Choose…" button instead.
- One `Target` (a portal session, a PipeWire stream and its thread) serves the replay, recordings and
  screenshots. `app/src/source/linux.rs` keeps it while something uses it and closes it 5 s later, so the
  desktop's "screen is shared" sign goes away.
- The portal's restore token shares the same again without asking. It works once, so each answer's
  new token is stored in `screen-sharing.json` in the data folder, not in the settings people export.
- After the user declines or ends the sharing, Luhave does not ask again by itself, only when they start a
  recording, take a screenshot or press "Choose…".
- The stream keeps its newest buffer: a still screen sends nothing, and an encoder that starts then
  needs a picture.
- Colours are converted on the processor (`CpuConverter`), at no more than the frame rate that is
  recorded. NVENC and Quick Sync take the result from memory; for VA-API it is uploaded.

Why not the alternatives:
- **GStreamer:** capable, but heavier to bundle on Windows (hundreds of plugin DLLs),
  and its encoder property surfaces differ per element. That makes "verify the exact
  parameters the encoder received" harder. FFmpeg exposes one consistent options
  system.
- **FFmpeg CLI as a sidecar** (`ddagrab`/`gfxcapture` → `h264_nvenc`): fastest to a
  first video file. But the CLI has no WASAPI loopback or per-process audio, no
  in-memory encoded-packet replay buffer, and only coarse-grained error handling.
  Rejected for the engine. The CLI remains a test oracle (`ffprobe` in integration tests).
- **Media Foundation:** one Windows API for all vendors' hardware MFTs, but it exposes
  little rate-control detail and is Windows-only.
- **Talking to NVENC/AMF/oneVPL SDKs directly:** three to four separate encoder
  backends to maintain. libavcodec already wraps them correctly.

### 2.2.1 Encoder capability probe (implemented)

- `luhave_media::encoders::rate_control_params(backend, codec, rc)` is the **only** place
  where user settings become FFmpeg parameters (context fields + private AVOptions). The
  probe and the recorder both call it, so a verified mode means exactly those parameters.
- `probe_all()` opens each codec × backend at 1080p60, encodes one frame per rate-control
  mode and requires output. Leftover (unrecognised) options count as failure. Unsupported
  modes carry a reason: either an encoder-family limitation (for example that Windows' encoder
  has no constant quantizer) or FFmpeg's own first logged error (for example "DLL amfrt64.dll failed to
  open"). It runs on an `encoder-probe` thread at startup and takes about 1.8 s on the dev machine.
- `ProbeReport::resolve(codec, choice)`: `Auto` takes the first available backend in
  NVENC > AMF > QSV > VA-API > software. An explicit choice is used only if available,
  otherwise it is reported as unavailable and **never substituted**.

### 2.2.1b Applying and checking profiles (implemented)
- `setup::configure` is the only code that writes a profile's video settings into an encoder. Both
  recording (`HwVideoEncoder`) and the profile check (`setup::check_settings`) call it, so "works on
  this computer" in the editor means the parameters used for recording. The check feeds frames from
  system memory instead of GPU textures; that is the only difference.
- A setting the encoder cannot honour is an error with an explanation, never dropped. This includes
  settings FFmpeg accepts and then ignores: a minimum bitrate, NVENC CQ 0 (means "automatic") and the
  lossless tune (overrides the rate control).
- Lookahead and B-frames make the encoder hold on to frames, so a lane's surface limit grows by both.
- The editor works on a draft. Autosaving would restart the replay buffer on every keystroke.
- Import/export dialogs are opened by Rust commands, so the web view has no file access of its own.

### 2.2.2 Recording pipeline (implemented, Windows)

```
WGC FrameArrived (OS thread pool)
  └─ D3D11 video processor: WGC BGRA texture → NV12 surface from FFmpeg's D3D11 pool
     (scale + letterbox + BT.709 limited range; no CPU copy) → "latest" slot (newest wins)
luhave-pacer thread (every 1/fps)
  └─ take latest, or re-reference the previous surface if the screen did not change
     → hardware encoder (pts = tick index → exact CFR) → bounded channel (256 packets)
luhave-muxer thread
  └─ hybrid MP4 (fragmented while recording = crash-safe; normal index added on stop) → disk
```

- One D3D11 device (multithread-protected) is shared by capture, conversion and FFmpeg.
- Encoder surfaces are individual NV12 render-target textures. Drivers reject NV12
  render-target *arrays*. A counter caps outstanding references (16), and
  `av_hwframe_get_buffer` beyond that is refused and counted as a drop, so capture never blocks.
- Every abnormal event is counted and reported in `RecordingSummary`: superseded,
  repeated, dropped (pool exhausted), skipped ticks, conversion errors.
- If the pacer falls behind real time, it skips ticks instead of drifting.

### 2.2.2a Differences between encoders (implemented; Intel and AMD parts not verified on real hardware)

- **Copied frames:** frames go through system memory for Quick Sync (FFmpeg's encoder takes no D3D11 surfaces) and
  when the encoder's graphics chip is from another maker than the one that captures (laptops with two chips).
- **AMF try-out:** AMD drivers differ in which surfaces they take, and may fail only at the first frames. So 8 empty
  surfaces are encoded first. If that fails, the same encoder with the same settings gets copied frames.
- **Decode times:** Intel's driver can give two frames the same decode time, which MP4 refuses. For Quick Sync and
  AMF they are rebuilt in coding order from the display times that went in, minus the deepest possible reordering
  (`timing.rs`). NVENC's own are correct and kept.
- **Recording header:** `delay_moov` writes the header with the first fragment, when the start times of all streams
  are known. Without it FFmpeg moves all streams to the same start, which shifts the sound if there are B-frames.
  A crash before the first fragment (one keyframe interval) leaves nothing to repair, as before.
- `LUHAVE_COPY_FRAMES=1` makes any encoder take the Quick Sync path (copied frames, rebuilt decode times).

### 2.2.2a-2 Recording on the processor (implemented, Windows)

- **Encoder:** Windows' own H.264 encoder through FFmpeg (`h264_mf`), High profile. It is last in the automatic
  order, so it is used only if no graphics card encoder works. CQ is mapped onto its 0 to 100 quality scale. It
  ignores quantizer values, so CQP is refused. With extreme detail in motion it exceeds its bitrate limits.
- **With a graphics card:** the card converts, and each finished NV12 picture is copied to system memory.
- **Without one:** D3D11 is tried with video functions, then without, then as WARP (emulated by Windows). On the
  last two, `Readback` fetches the captured picture and `CpuConverter` (swscale, BT.709) writes it into a frame pool
  in system memory, with the same size, placement and limit on frames in use as the GPU path.
- A processor that cannot keep up skips ticks, as every encoder does. The profile check measures its speed.
- `LUHAVE_NO_GPU=1` uses WARP and hides the hardware encoders, to test this on any computer.

### 2.2.2b Engine structure (implemented, replaces the single-recorder design)

```
            Engine (one per app)
              │ one D3D11 device; one WGC capture per target, started on first use, stopped when idle
              ▼ capture callback → every lane
   Lane A (replay profile)            Lane B (recording profile, only if it differs)
   converter → surface pool           converter → surface pool
   pacer (CFR) → HW encoder           pacer (CFR) → HW encoder
     ├─ RingSink → ReplayRing (RAM)     └─ FileSink → muxer thread → fragmented MP4
     └─ FileSink (when the recording uses the same profile: shared encoder,
                  pre-filled from the ring since the last keyframe)
   save_replay: snapshot (Arc copies) → saver thread → faststart MP4
```

- Lock order everywhere: engine → lane sinks → ring. The capture callback only takes the
  lanes read-lock and per-lane locks.
- Sinks that fail are detached and their error is reported when they are stopped.

- Windows sends the current picture once when a capture starts, then only when the screen changes. So the capture
  is started (or replaced without a gap) *after* a new lane is connected. Otherwise that lane would record nothing
  on a still screen.

### 2.2.2c Audio (implemented, Windows)

```
WASAPI loopback (default output) ─┐  QPC-stamped 48 kHz f32 stereo blocks
WASAPI capture (default mic) ─────┤  → SampleTimeline per source (placed by timestamp)
                                  ▼
            mixer thread (150 ms behind real time, 1024-sample frames)
              track 0 = mix · track 1..n = single sources (if separate)
              volume per source · mic mute
                                  ▼
            AAC encoder set per bitrate → sinks (same SharedSinks as the video lane)
```

- All packets are `TimedPacket { key: Video | Audio(n), origin_us, t_us }` on the engine
  clock (`Clock`). The muxer offsets each stream by a constant, in its own time base, so the
  file starts at the first video keyframe and stays monotonic.
- A file's track layout is fixed when it starts. Audio-setting changes apply to consumers
  started later; the replay buffer restarts to pick them up.

### 2.2.3 Crash recovery (implemented)

- On start, the recording's path is added to `recording-journal.json` in the data folder
  (atomic write). It is removed only after the file is finalised **and** registered in the
  library. If stop or registration fails, the entry stays, so the next launch retries.
- At startup, a `luhave-recovery` thread handles each remaining entry:
  1. Stream-copy the file into `<name>.recovering.mp4`. Reading stops at the first packet
     FFmpeg flags `AV_PKT_FLAG_CORRUPT` (short read) or cannot read, and the output is
     written with `+faststart`.
  2. Replace the original only on success. Otherwise the original stays untouched.
  3. Register the clip as "… (recovered)", or skip it if that path is already in the library.
  4. Push a user-visible notice and remove the journal entry.
- Only files Luhave itself journaled are touched. Nothing is guessed from the folder contents.

### 2.2.4 Screenshots (implemented, Windows)
- `capture_still` starts its own short capture on its own GPU device and reads back the first picture, without the
  mouse pointer. It shares nothing with a running replay or recording, so it cannot disturb them.
- PNG and JPEG are written by FFmpeg's own encoders. JPEG keeps full color resolution so small text stays sharp.
- Thumbnails are cache files, made when a screenshot is listed and no thumbnail exists yet.

### 2.3 Instant replay: **in-memory encoded-packet ring buffer**

Options evaluated: rolling segment files on disk, a raw-frame circular buffer, and an
encoded-packet buffer.

**Decision: encoded-packet ring in RAM**, the same proven approach OBS uses.

- Encoder output packets (video and every audio track) are stored as
  `Arc<EncodedPacket>` in a time-indexed `VecDeque`, bounded by **both** duration and a
  hard byte cap. Old packets are evicted from the front **only at video keyframe
  boundaries**, so the oldest retained data always starts on a keyframe.
- **Saving a replay:** take a snapshot under a short lock. That copies `Arc` pointers,
  not data, and takes microseconds. Choose the last video keyframe at or before
  `now − duration`. Then hand the snapshot to a saver thread, which muxes it to
  MP4 by **stream copy, with no re-encoding**. Capture continues untouched, and
  several saves can run at once, each with its own snapshot.
- **Clip start alignment:** the clip starts at the nearest keyframe *before* the
  requested time, so it is always decodable from frame 0. With a 1 s keyframe interval
  (the replay default), a 30 s request yields a 30–31 s clip. The edit list in the MP4
  trims the leading audio to match video.
- **Memory cost:** 120 s at 50 Mbps ≈ 750 MB. The UI shows this live. If the cap is
  exceeded, the buffer shortens. It never fails silently, and the UI reports the
  effective duration. An optional disk-backed mode (2 s fragmented-MP4 segments in
  a temp directory) is planned for very long buffers. It is deliberately not the default.
- **Crash safety:** the replay buffer is volatile by design. Manual recordings are
  written as **fragmented MP4** while recording, so a crash leaves a playable file.
  They are finalized to regular MP4 with `faststart` on stop.

### 2.4 Shared pipeline: no duplicate capture

```
            ┌──────────── Capture source (WGC / DXGI / PipeWire / X11) ────────────┐
            │  GPU texture + QPC/monotonic timestamp                               │
            └───────────────────────────────┬──────────────────────────────────────┘
                                            │ bounded(3) — drop-oldest, counted
                                   GPU scale + color convert
                                            │
                     ┌──────────────────────┴──────────────────────┐
                     │ Encoder A (replay profile)                  │ Encoder B (record profile)
                     │                                             │ ONLY if settings differ
                     ▼                                             ▼
         packet fan-out ──► Replay ring (RAM)          packet fan-out ──► Recorder mux thread ──► disk
                        └─► Recorder (if same profile)

Audio sources (game/process loopback, system loopback, mic) — one thread each
   → float32 48 kHz → per-track volume → AAC/Opus encoder per track → same fan-out
```

- **Feeds:** each thing being captured (`Target`: a screen or window) has one capture session. Replay and recording
  share it if they follow the same target, and have their own otherwise.
- **Pause:** the file is cut at keyframes requested from the encoder, so nothing is re-encoded. Sound moves by whole AAC
  frames, and the remaining error is carried over instead of adding up (`pause.rs`).
- **First start:** `setup_check` measures the real encoder at several sizes. It suggests the best one that is 3 times as
  fast as needed (5 times on the processor, which also runs the game). Instant replay waits until the setup is done.
- One capture session feeds everything that follows the same target. If the replay and manual-recording profiles
  are encoder-identical, **one encoder** feeds both sinks. Otherwise the pipeline
  splits after GPU conversion into two hardware encoder sessions. That costs
  encoder ASIC time, not game GPU time.
- Every inter-thread queue is **bounded**. Video frames drop rather than block
  capture. Drops are counted and shown in the UI. Packets to the recorder and ring
  never drop; if disk stalls, the recorder reports an error instead.
- Disk I/O happens only on mux/saver threads, never on capture or encode threads.

### 2.5 Timestamps and A/V sync

- **Single clock:** QPC on Windows, `CLOCK_MONOTONIC` on Linux.
  - WGC frames carry `SystemRelativeTime`, which is QPC-based.
  - WASAPI `GetBuffer` returns a QPC position for each packet.
  - PipeWire buffers carry monotonic timestamps (`spa_meta_header`).
- All streams are rebased to the pipeline start time and expressed in a 1/1e7 time base.
  Audio is timestamped by sample count anchored to the first QPC, with drift
  correction (±0.1 % resampling) when device clock and QPC diverge. Silence is
  inserted on device gaps, for example when a loopback device produces no packets
  during silence, which is a known WASAPI behavior.
- Variable frame rate input (the game renders < target fps) is preserved with real
  timestamps. Output is CFR by default (duplicate/drop to the target fps) for
  editor compatibility, with VFR as an advanced option.
- Tests: synthetic sources (flash frame + beep at known times) → encode → mux →
  `ffprobe`/decode to assert A/V offset < 1 frame.

### 2.6 Audio

- **Windows (WASAPI):**
  - *System audio:* loopback on the default render endpoint.
  - *Game audio as its own track:* **process loopback**
    (`AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK`, Windows 10 2004+), targeting
    the detected game's process tree. No injection is involved.
  - *Microphone:* shared-mode capture, with device selection.
- **Linux:** PipeWire (`pipewire` crate) for sink monitor, per-application stream
  node (game track, planned) and mic. Without PipeWire there is no screen sharing
  either, so a PulseAudio fallback has no priority.
- Tracks: default MP4 layout is track 1 = mix (for players), track 2 = game,
  track 3 = mic, track 4+ = extra devices. Users can turn off separate tracks.
- Mic mute is applied in the engine (zeroed samples, so the track stays continuous),
  not by muting the OS device.

### 2.7 Game detection (implemented, Windows; anti-cheat safe)
- `luhave-games` has three parts: `scan` (platform code), `Classifier` and `Tracker` (pure logic, unit tested).
- `scan` lists visible top-level windows and the foreground window, and asks for each owner's path with
  `PROCESS_QUERY_LIMITED_INFORMATION`. That right cannot read memory, and Windows grants it for elevated
  processes too. If it is refused, the file name from a process snapshot is used. Nothing is hooked or injected.
- Polling every 2 s was chosen over window events: one scan costs about 0.4 ms, and there is no event
  stream to keep in sync with reality.
- Order of decisions: the user's rule, Minecraft by window title, the built-in executable list, then the
  Steam/Xbox library folder minus helper programs and known non-games.
- A game's key is its lower-case file name, `minecraft`, or `steam:<folder>` / `xbox:<folder>`. Rules and the
  library's `games.executable` column use the same key.
- The current game is the one in front; after switching to another program it stays until it closes. A game
  counts as closed 6 s after its window disappeared, because games recreate their window when changing mode.
- `app/src/games.rs` owns the watcher thread. On a change it emits `games-state` and calls `replay::apply`,
  which picks the game's own profile. The buffer restarts only if the encoding really differs.
- A replay belongs to the current game, or to one that closed within the saved time span.

### 2.7.1 Updates

`app/src/updates.rs` uses Tauri's updater plugin from the backend only; the web view has no permission for it. The list is
`updates.json` on the main branch, not GitHub's "latest release", which skips test versions. Signatures contain the version
(`requireSignedVersion`), so an old package cannot be passed off as a new one. On Windows the setup program replaces the
files and starts Luhave again; because the plugin ends the process at once, the engine is shut down before. The AppImage
replaces its own file. Copies without `uninstall.exe` next to them, or with their own data folder, cannot install.

### 2.8 Global hotkeys

- The settings name letters and signs by their place on a US keyboard (`Q` is the key labelled A on a French one), as
  the web view reports them (`KeyboardEvent.code`). `luhave-hotkeys` turns places into what each system wants: virtual
  keys of the layout in front on Windows (checked every second, because Windows tells only windows about changes), key
  codes on X11, and characters of the layout on KDE, asked from X11/Xwayland when the shortcuts are set. `key_labels`
  gives the window what is printed on the keys.
- Windows: `RegisterHotKey` on a dedicated message-loop thread. It works while games
  have focus, including raw-input games. Conflict detection: registration failure
  means another app owns the hotkey, which is reported to the user.
- Linux, the first of these that the desktop has (`crates/luhave-hotkeys/src/linux`):

  | Desktop | How | Who decides about the keys |
  |---|---|---|
  | KDE | Its own service `org.kde.kglobalaccel`. The portal of Plasma 5.27 never registers the keys | Luhave's settings |
  | X11 | `XGrabKey`, for every state of the lock keys | Luhave's settings |
  | Wayland with the GlobalShortcuts portal (GNOME 48+, Hyprland) | Portal. The desktop asks once and remembers it | The desktop; Luhave only suggests |
  | Other Wayland | X11 through Xwayland: works while an X11 program, as most games are, has the keyboard | Luhave's settings |

- After the user declined the portal's question, Luhave asks again only when they press "Ask again".
- Portal connections first register the name `app.luhave.desktop`. GNOME keeps shortcuts per program, and knows one
  only by its menu entry `app.luhave.desktop.desktop`.
- `luhave save-replay` (and the other actions, with dashes) is passed to the running Luhave by the single-instance
  plugin. Settings shows these commands where Luhave cannot have shortcuts for the whole system.

### 2.8.1 The AppImage

- `scripts/package-linux.sh` builds on Ubuntu 22.04, so glibc 2.35 is the oldest that works. Newer PipeWire headers are
  only for compiling; the old library is linked.
- GTK, WebKitGTK and GStreamer are inside and find each other by `rpath`, not `LD_LIBRARY_PATH`, so programs Luhave opens
  do not get them. WebKit's built-in path to its own programs is made relative, and `AppRun` starts Luhave in that folder.
- The C library, the graphics driver and its helpers come from the system. For libraries that a system usually has and that
  must fit the driver or desktop (X11, Wayland, PipeWire, VA-API, …), `usr/fallback` has copies that are used only if
  the system lacks them.
- `app/src/menu_entry.rs` writes the menu entry. GNOME knows programs, and their shortcuts, only by that.
- Licenses: `packages.txt` is made from what was really copied; `--sources` gathers the matching source packages, which
  must be published next to the AppImage.

### 2.9 Storage

- **SQLite** via `rusqlite` (bundled SQLite). Clips, screenshots, games, profiles and
  thumbnail cache index are stored there, with WAL mode and versioned migrations.
- Settings live in a **TOML** file (human-readable, easy to export) at:
  - Windows: `%APPDATA%\Luhave\`
  - Linux: `$XDG_CONFIG_HOME/luhave/`
- Writes are atomic: write to a temp file, then rename.
- Library list queries are paginated and indexed (game, date, favorite, name FTS5),
  so thousands of clips never load at once. Thumbnails are generated on a background
  worker pool (decode the first keyframe, scale, then WebP/JPEG) and cached on disk.

### 2.10 Licensing and redistribution (must hold for every release)

- FFmpeg ships as **separate, replaceable DLLs** under the LGPL 2.1 or later, dynamically linked. That is
  compatible with MIT/Apache app code. `luhave-media` has a test that fails if the loaded FFmpeg is not LGPL or
  contains x264, x265 or OpenH264.
- **Own build** (`n9.1-luhave1`, made by `scripts/build-ffmpeg.sh`, verified by SHA-256 in
  `scripts/fetch-ffmpeg.ps1`). It replaced BtbN's ready-made build, which contained about 90 libraries whose license
  texts and sources we could not supply completely, and whose archives get deleted. Ours contains FFmpeg, the NVENC,
  AMF and oneVPL interfaces (MIT), SVT-AV1 and dav1d (BSD) and zlib. AAC is FFmpeg's own encoder.
- The binaries and their **complete source** are published together as the release `ffmpeg-<version>` of this
  repository. A Luhave release must never go out before the FFmpeg release it names.
- `THIRD_PARTY_NOTICES.txt` contains the license text of everything inside the DLLs. `third-party-notices.mjs`
  stops the packaging if a text is missing or an unknown library was added.
- **Decided 2026-12-01: Luhave is dual-licensed MIT OR Apache-2.0.** x264/x265 are GPL and are therefore never
  bundled or linked. Every redistributed dependency must be compatible with permissive licensing (LGPL only via
  dynamic linking).
- Patents: Luhave ships no H.264 or HEVC video encoder of its own. Hardware encoders belong to the GPU driver, and
  software H.264 uses the encoder that is part of Windows (`h264_mf`). OpenH264 was dropped because Cisco's patent
  coverage applies only to Cisco's own binary. FFmpeg's built-in decoders and AAC encoder are included; patent rules
  differ by country, and nobody with legal training has reviewed this.
- WebView2: Evergreen runtime. The installer embeds the bootstrapper for Windows 10
  machines that lack it.

---

### 2.7.2 Share links

On a click, `app/src/share.rs` makes a copy with `luhave_media::share` (decode on the processor, scale to at most 720
lines, at most 60 fps with repeated frames where the clip has gaps, H.264 from the encoder probe at 2.5 Mbit/s average,
the first sound track (the mix) copied) and uploads it to the share server in `share/`: a Cloudflare Worker with the
videos in R2 and the list in D1. The size is estimated before the work and checked after; the server refuses more than
50 MB. The server answers with the link and a delete key, which Luhave keeps in `shares.json` in the data folder
(not in the library database, so older versions still open it). Uploads are plain HTTPS with the same TLS setup as the
updater. The request runs on its own thread; if nothing moves for 90 seconds, or on Stop, Luhave gives up and the thread
ends by itself later (it owns the copy, which is deleted then). The server address is built in
(`LUHAVE_SHARE_URL`); without one there is no Share button. Expiry, limits, reports and deletion are described in
`share/README.md`.

### 2.11 Customizing the look (implemented)

Settings → Customize look and Layout. Everything is stored in `[appearance]` of settings.toml and turned into CSS
custom properties on `<html>` by `ui/src/lib/theme.ts`: own colours per theme (six base colours; the in-between
shades are mixed from them), font family, text size (`--text-scale`, which also scales control height), corners.
A change costs one style recalculation (about 6 ms measured in a debug build) and nothing afterwards; there are no
blur, gradient or animated effects to keep it that way. Home boxes and sidebar pages are stored as an order and a
hidden list by id; unknown ids are ignored and missing ones follow in the default order, so older and newer versions
read each other's files. Settings can never be hidden. Theme files (`.luhavetheme`, TOML) hold only the look, never
paths or other settings, and are checked like the settings before they are used.

## 3. Component layout (Cargo workspace)

```
Luhave/
├── Cargo.toml                    workspace
├── crates/
│   ├── luhave-core/              shared types, error types, clock, ids, config schema
│   ├── luhave-media/             safe libav wrapper: encoder probe, encoder, muxer,
│   │                             remux/trim, thumbnail, metadata read-back
│   ├── luhave-capture/           CaptureSource trait
│   │   ├── src/windows_wgc/      WGC, DXGI duplication, D3D11 video processor
│   │   └── src/linux/            portal + PipeWire
│   ├── luhave-audio/             AudioSource trait; wasapi/, pipewire/, pulse/
│   ├── luhave-engine/            pipeline orchestration, replay ring, recorder,
│   │                             screenshots, A/V clock, fan-out, health/metrics
│   ├── luhave-games/             window scan, game list, current game
│   ├── luhave-hotkeys/           RegisterHotKey / XGrabKey / portal GlobalShortcuts
│   ├── luhave-library/           SQLite schema+migrations, clips, thumbnails, search
│   └── luhave-settings/          TOML settings, profiles import/export, presets
├── app/                          Tauri 2 shell (src-tauri): IPC commands, tray,
│                                 window lifecycle, first-launch wizard backend
├── ui/                           Svelte 5 + TS frontend
├── share/                        share server for links (Cloudflare Worker, R2, D1)
├── packaging/                    NSIS/WiX config, AppImage, Flatpak manifest, .desktop
├── scripts/                      dev setup, FFmpeg fetch, packaging, benchmarks
├── third_party/ffmpeg/           pinned LGPL shared FFmpeg (headers, libs, DLLs) — not committed
└── tests/                        cross-crate integration tests, media fixtures
```

Rules:
- The engine is UI-agnostic. `luhave-engine` exposes `Engine::start(config) ->
  EngineHandle` (commands in, status/events out). It can be driven headless.
  That is used for integration tests and the `luhave-bench` CLI.
- Platform code lives only under `capture/`, `audio/`, `hotkeys/`, `games/`
  `windows`/`linux` modules, behind traits. Shared logic never uses `cfg(target_os)`.
- Errors: `thiserror` enums per crate; `anyhow` only at the app boundary.
  No `unwrap()`/`expect()` in production paths.
- Logging: `tracing` + rolling file appender (daily, 7 days kept) in the app data
  directory, plus a Settings → "Export diagnostics" bundle.
- Threads: capture and encode run on dedicated OS threads with elevated priority
  (`AvSetMmThreadCharacteristics("Capture")` on Windows). Tokio is used only for
  IPC, library I/O and saver jobs.

## 4. Performance budget and measurement

Targets, to be **measured, not assumed** (Phase 10):
- Game FPS impact of continuous replay at 1080p60 NVENC: avg FPS within ~2–3 %, with
  1 % lows reported separately.
- Engine CPU < 2 % of one 12-core system at 1080p60 with hardware encode.
- Engine RAM: base < 120 MB plus the replay ring (shown in the UI). UI window closed:
  WebView memory released.
- Zero CPU readbacks of video frames in the hardware-encode path.

Tooling: the `luhave-bench` headless CLI reports per-stage latency histograms,
dropped frames, encoder queue depth, CPU/RAM, and GPU encoder utilization (NVML
where available). PresentMon captures game-side frame times for A/B runs with and
without Luhave.

## 5. Known platform limitations (honest list)

- **True exclusive-fullscreen** D3D9/legacy games may not be capturable without
  hook injection, which Luhave refuses to do for anti-cheat safety. Modern
  flip-model and borderless games are captured via WGC. For the rest, the UI
  recommends borderless mode.
- **WGC yellow border:** removable on Windows 11 (borderless capture access). It
  is shown on Windows 10.
- **Wayland:** the user must approve the screen-share portal dialog once. Restore
  tokens are used to remember the choice where the portal supports it. Global
  hotkeys depend on GlobalShortcuts portal support in the desktop environment.
- **Linux NVIDIA zero-copy** depends on driver DMA-BUF import support. Otherwise one
  CPU copy per frame is needed.
- **Testing coverage** comes from this machine only: Windows 11 plus NVIDIA Ampere.
  AMD AMF, Intel QSV, AV1 hardware encode, Windows 10 and real Linux desktops are
  **unverified** until tested on matching hardware.
