# Building Luhave

Only needed to work on Luhave or to build the packages yourself.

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

The first command downloads the FFmpeg that Luhave ships (~19 MB) into `third_party/ffmpeg/sdk` and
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

### Linux

For Ubuntu 24.04, also in WSL 2. Once, from the repository root; the second command builds Luhave's FFmpeg:

```bash
bash scripts/setup-linux-dev.sh
bash scripts/build-ffmpeg-linux.sh
npm --prefix ui install
```

Then the same `cargo` and Tauri commands as above work. `LUHAVE_CAPTURE_TESTS=1 cargo test -p luhave-capture
-p luhave-engine` records the real screen: the desktop asks what to share.

### Build the packages

Writes the installer and the portable zip into `dist`:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1
```

The Linux package is built on Ubuntu 22.04, also in a container. The second command collects the source code of the
libraries inside, which must be published together with the package:

```bash
bash scripts/package-linux.sh
bash scripts/package-linux.sh --sources
```

### Updates

Luhave asks `updates.json` in this repository once a day for a newer version. It only installs packages that are signed
for exactly that version with a key only the publisher has.

- Once: `node scripts/make-update-key.mjs` makes the key and puts its public half into `.cargo/config.toml`. Keep a copy
  of the secret half (`.luhave/update.key` in your user folder) and its password. If they are lost, everyone has to
  install a version with a new key by hand.
- For each version, after both packages are built: `node scripts/sign-update.mjs` signs them and writes
  `updates.json` with the part of the changelog about it. Publish the release **first**, then push `updates.json`.
- To try it: build with another `LUHAVE_UPDATE_KEY` and `LUHAVE_UPDATE_URL` in the environment, and for an address without
  https with `--config '{"plugins":{"updater":{"dangerousInsecureTransportProtocol":true}}}'`.

### Share links

The server is in `share/` (see its README). `npm install` and `npm test` there test it without a Cloudflare account.
Luhave makes links only if `LUHAVE_SHARE_URL` is set (`.cargo/config.toml`, or in the environment when starting it).

### Rebuild FFmpeg

Only needed to change or update the bundled FFmpeg. `scripts/build-ffmpeg.sh` runs as root on a throwaway
Ubuntu 24.04 (for example a separate WSL distribution) and writes two archives into the given folder:

```bash
bash scripts/build-ffmpeg.sh target/ffmpeg-build
```

1. Raise the version in `build-ffmpeg.sh` before building. Published archives are never replaced.
2. Put the new version and the checksum of the `win64.zip` into `scripts/fetch-ffmpeg.ps1`.
3. Publish **both** archives as the release `ffmpeg-<version>` before the next Luhave release. The license
   requires the source to be available next to the binaries.

### Support button

The address behind "Help me buy a fursuit" (sidebar and Settings > About) is `LUHAVE_SUPPORT_URL` in
[.cargo/config.toml](.cargo/config.toml), and nowhere else. To change it, put in another
`https://` link and build again. Without a link there is no button in the sidebar, and the one in
Settings is disabled and says so.
