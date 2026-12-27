# Sloppify on Windows

## Just running it

`sloppify.exe` is a single file. Put it anywhere (for example `C:\Program Files\Sloppify\`) and start it.
Windows 10 or newer. Nothing else has to be installed.

Optional:
- **Video backgrounds** need `ffmpeg.exe`: put it next to `sloppify.exe` (or anywhere on your PATH).
- Settings, playlists and profiles are kept in `%APPDATA%\sloppify`, covers in `%LOCALAPPDATA%\sloppify`.
- Moving over from Linux: copy `~/.config/sloppify` to `%APPDATA%\sloppify`.

What works the same as on Linux: playback (WASAPI), crossfade / gapless, lyrics, Last.fm, Discord presence
(through its named pipe), profiles and `.zcfg` files, the tools page, Ctrl+R restart, pick-up-where-I-left-off.

What is different:
- File choosers are the normal Windows dialogs (shown through PowerShell, which every Windows has).
- The media keys and the "now playing" overlay work through Windows' system media controls.
- "update my app launcher entry" does nothing here: the taskbar already uses the window's name and icon.
- The window title is the name you set in settings.

If the app cannot start, it shows why in a box and saves it to `%APPDATA%\sloppify\crash.txt`.

## Installer (optional)

`windows/sloppify.iss` is an [Inno Setup](https://jrsoftware.org/isinfo.php) script. Put `sloppify.exe` next to it and
compile it: it installs the app, adds a start menu entry and makes double-clicking a `.zcfg` file open it in Sloppify.

## Building it yourself

1. Install Rust (https://rustup.rs). Let it install the Visual Studio C++ build tools when it offers.
2. In this folder run `cargo build --release`. The program is `target\release\sloppify.exe`.

`powershell -ExecutionPolicy Bypass -File install.ps1 -Build` does both and installs the result.
