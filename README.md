# Smooth-zfr

A Windows 11 taskbar based on [Smooth by fursonek](https://github.com/fursonek/smooth). **Smooth-zfr 1.0.0** builds on **Smooth 0.4.1** with [one subsequent upstream fix](https://github.com/fursonek/smooth/commit/be7aef9).

[Download smooth.exe](https://github.com/ZZEFIRKA/Smooth-zfr/releases/latest/download/smooth.exe) · [Release notes](https://github.com/ZZEFIRKA/Smooth-zfr/releases)

## What changes

- **Start** grows to five rows. Drag one pin onto another to create a folder. Search sorts by relevance, launches or recent additions.
- **Taskbar** separates the calendar, clipboard, sound and background apps. The player and screenshot preview share a fixed width. The bar can use a flat black background or the configured glass style.
- **Sound** switches Windows playback and recording devices. The microphone and output sliders stay below the per-app mixer.
- **Media** follows Windows media sessions, including YouTube in supported browsers. The Spotify panel adds a library, queue, listening history and playback controls.
- **Windows** get wider previews, adjustable hover timing and close buttons in Alt+Tab. Clicking a notification brings its app forward.

## Run

Quit any running copy of Smooth first. Run `smooth.exe --try` to preview alongside the Windows taskbar, or `smooth.exe --install` to install for your account. The executable is unsigned. Quit from **Settings → About** to bring the Windows taskbar back. Use `smooth.exe --restore` for recovery.

**Settings → Bar** controls the layout, player width, previews, folders, All apps and combined Home panel. **Appearance** controls tint, blur, glass and animation. Turn off the black background to apply glass to the bar.

**Settings → About → Automatic updates** is on by default. Smooth-zfr checks this repository, verifies the GitHub asset digest and executable version, then restarts to apply a newer stable release. Upstream Smooth releases are merged separately.

## Optional connections

Open **Settings → Weather and accounts**.

- **Spotify only** hides other media sessions. Basic playback uses Windows. Desktop browsing depends on the controls Spotify exposes. For library access while minimized, create a personal app in the [Spotify dashboard](https://developer.spotify.com/dashboard), register `http://127.0.0.1:43827/callback`, enter its client ID and press Enter. Approve access in your browser. No client secret is needed. Spotify account, playlist and playback restrictions apply. Start playback on a device before selecting a track.
- **Google Calendar** opens calendar settings. Under **Integrate calendar**, copy the secret iCal address into **Add a calendar** and press Enter. Smooth-zfr reads the feed every five minutes and when you open the calendar. Add events through Google Calendar or a connected assistant. The local calendar is separate.

Settings, clipboard history, calendar cache and other local data live under `%LOCALAPPDATA%\Smooth-zfr`. Keep this folder private. Calendar addresses are stored in the profile. Spotify credentials are encrypted for your Windows account using DPAPI. Disconnect removes the local session. To revoke access, use Spotify account settings.

## Build

On Windows with stable Rust (MSVC), Visual Studio C++ Build Tools and a Windows SDK, run `cargo build --release --locked -p smooth-shell`. Run `cargo test --workspace --locked --profile fast` for the test suite. Before the first launch you can run `.\Import-Start.ps1` to seed pins from a Windows Start layout export. Folder mappings depend on what Windows exports.

## Credits and license

Original shell by fursonek and Smooth contributors. Changes by ZFR, December 2026. [GPL-3.0-only](LICENSE). The motion, shapes and compose crates keep their MIT or Apache-2.0 licenses. Weather data by [Open-Meteo](https://open-meteo.com), CC BY 4.0. This independent fork is unaffiliated with Microsoft, Spotify and Google.
