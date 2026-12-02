# Luhave

A low-overhead game clipping and recording app, written in Rust.

> **Status: pre-alpha, Windows only.** Working: instant replay, recording, NVIDIA hardware encoding,
> system and microphone audio, global hotkeys, a recording profile editor, and a clip library with a player and lossless trimming.
> Not yet: game detection, screenshots, and Linux. AMD and Intel encoders are
> written but untested. See [TODO.md](TODO.md) for progress and [ARCHITECTURE.md](ARCHITECTURE.md) for design.

## For users
There is no public release yet. The packages need only Windows 10 or 11 and an up-to-date GPU driver:
- **Installer** (`Luhave_<version>_x64-setup.exe`): installs for the current user, no admin rights.
- **Portable zip**: unpack and run `luhave.exe`. Everything stays in that folder.

To build both into `dist` (needs the development setup below):

```powershell
powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1
```

## Development setup (Windows)

These tools are needed **only to build** Luhave. End users never need them.

| Tool | Why |
|---|---|
| Rust (rustup, stable, MSVC target) | Compiler |
| Visual Studio 2022 Build Tools (C++ workload + Windows SDK) | Linker for the MSVC target; compiles bundled SQLite |
| LLVM (libclang) | `bindgen` generates the FFmpeg bindings |
| Node.js LTS | Builds the Svelte UI bundle |
| Git | Version control |

Run from an **elevated** PowerShell (the VS Build Tools installer needs admin):

```powershell
powershell -ExecutionPolicy Bypass -File scripts\setup-dev.ps1
```

Then open a **new** terminal so PATH changes apply.

### Build and run

From the repository root, once per checkout:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\fetch-ffmpeg.ps1
```

```powershell
npm --prefix ui install
```

The first command downloads the pinned LGPL FFmpeg SDK (~80 MB) into `third_party/ffmpeg/sdk` and
verifies its checksum.

```powershell
.\ui\node_modules\.bin\tauri dev
```

`tauri dev` starts the Vite dev server with hot reload and runs the app. Other commands:

| Command | What it does |
|---|---|
| `cargo test --workspace` | Rust unit/integration tests |
| `cargo clippy --workspace --all-targets` | Lints |
| `npm --prefix ui run check` | Svelte/TypeScript type check |
| `.\ui\node_modules\.bin\tauri build --debug --no-bundle` | Debug exe with the bundled UI |

Run the Tauri CLI from the repository root: it looks for `app/tauri.conf.json` in subfolders.

Environment variables useful during development:
- `LUHAVE_DATA_DIR=<dir>` keeps all settings, logs and the database in one folder.
- `LUHAVE_LOG=debug` sets more verbose logging. Logs are written to `<data>/logs`.

Linux development (Ubuntu 24.04 / WSL2) is not set up yet; see TODO.md.
