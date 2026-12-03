# Luhave

Records your games and saves the last seconds when something good happens. Free, light, and made in Rust.

> **Status: early test version, Windows only.** It works on the computer it is developed on (Windows 11,
> NVIDIA RTX 3060). Other computers are untested; see [what has been tested](#what-has-been-tested).

## Install

You need Windows 10 or 11 and an up-to-date graphics driver. Nothing else. Pick one:

- **Installer**: run `Luhave_<version>_x64-setup.exe`. It needs no admin rights.
- **Portable**: unpack `Luhave_<version>_x64-portable.zip` and run `luhave.exe`. Everything stays in that folder.

Test versions are on the [releases page](https://github.com/luhrux/luhave/releases). Windows may warn about an unknown publisher, because the files are not signed.

## Use

1. Start Luhave. The first time, it tests what your computer can record and asks a few questions. After that, instant
   replay runs by itself and keeps running in the tray when you close the window.
2. Play. Luhave recognizes the game and files your clips under it.
3. Press **Alt+F10** to save the last 30 seconds, or **Alt+Shift+F10** for the last 15. **Alt+F9** starts and stops a
   recording, and **Alt+Shift+F9** pauses it. A small overlay shows what is going on; it is not in your clips.
4. Press **Alt+F11** to take a screenshot. It is saved in `Pictures\Luhave` and shown on the **Screenshots** page.
5. Watch, trim, rename and find clips on the **Clips** page. The files are normal MP4s in `Videos\Luhave`.

| Want to… | Go to |
|---|---|
| Change length, quality or frame rate | Recording |
| Choose the screen, window or game to record | Recording |
| Record your microphone, or only the game's sound | Recording |
| Add a game, ignore one, or give it its own quality | Games |
| Change hotkeys, the overlay, folders or colors | Settings |

Luhave records the primary display unless you choose another screen, a window or the running game. It reads only the names of open windows and programs to recognize
games. It never touches a game's memory or files.

## What has been tested

| | NVIDIA | AMD | Intel |
|---|---|---|---|
| **Windows 11** | Works (RTX 3060: H.264, HEVC) | Written, never run on real hardware | Starts; saving failed until 0.1.3. Fixed in 0.1.4, not confirmed yet |
| **Windows 10** | Not tested | Not tested | Not tested |
| **Linux** | In development, no download yet | In development | In development |

Without a supported graphics card, Luhave encodes on the processor. That takes power away from the game; if it
stutters, choose 720p or 30 FPS in the profile. This is tested only with the graphics card switched off in
Luhave, not on a computer without one.

The overlay cannot appear above games in exclusive fullscreen; use borderless or windowed there. Games running as
administrator are not tested.

## More

[Building it yourself](DEVELOPMENT.md) · [Progress](TODO.md) · [Design](ARCHITECTURE.md) · [Changes](CHANGELOG.md)
