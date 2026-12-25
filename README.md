# Smooth-zfr

A Windows 11 taskbar based on [Smooth by fursonek](https://github.com/fursonek/smooth). **Smooth-zfr 1.0.0** builds on **Smooth 0.4.1** with [one subsequent upstream fix](https://github.com/fursonek/smooth/commit/be7aef9).

[Download smooth.exe](https://github.com/ZZEFIRKA/Smooth-zfr/releases/latest/download/smooth.exe) · [Release notes](https://github.com/ZZEFIRKA/Smooth-zfr/releases)

## What's different from Smooth 0.4.1

- **Start:** The pinned grid grows to five rows. Drag one pin onto another to make a folder, or sort search results by relevance, most opened or newest.
- **Taskbar:** Open the calendar, clipboard, sound and background apps separately. The player and screenshot preview share an adjustable width. Choose a flat black background or use the configured glass style.
- **Sound:** Switch Windows playback and recording devices from the Sound panel. Microphone and master volume controls sit below the per-app mixer.
- **Media:** Use Windows media sessions, including YouTube in supported browsers, or show Spotify only. An optional Spotify connection adds the library, queue and listening history.
- **Windows:** Change the size and hover delay of window previews and show close buttons in Alt+Tab. Clicking a notification brings its app forward.
- **Calendar:** The clock opens the calendar on its own, and settings link directly to Google Calendar setup. The iCal subscription is still read-only; edit synced events in their source calendar.

Smooth-zfr has its own releases, automatic update setting and local profile. It does not replace the upstream project's release channel.

## Run

Quit any running copy of Smooth first. Run `smooth.exe --try` to preview alongside the Windows taskbar, or `smooth.exe --install` to install for your account. The executable is unsigned. Quit from **Settings → About** to bring the Windows taskbar back. Use `smooth.exe --restore` for recovery.

**Settings → Bar** controls the layout, player width, previews, folders, All apps and combined Home panel. **Appearance** controls tint, blur, glass and animation. Turn off the black background to apply glass to the bar.

**In this review build**, **Settings → Bar → Start and Windows taskbar pins** can follow explicit Smooth Start pins on the Smooth bar without altering its independent pins. It also shows a read-only comparison against detected Windows pins and how to adjust them through Windows itself. Smooth folders are kept in Start; their recognized members can appear individually on the Smooth bar. Turning off following removes only Start-derived pins. Native Windows changes remain manual.

**Settings → About → Automatic updates** is on by default. Smooth-zfr checks this repository, verifies the GitHub asset digest and executable version, then restarts to apply a newer stable release. Upstream Smooth releases are merged separately.

## Optional connections

Open **Settings → Weather and accounts**.

- **Spotify only** hides other media sessions. Basic playback uses Windows. Desktop browsing depends on the controls Spotify exposes. For library access while minimized, create a personal app in the [Spotify dashboard](https://developer.spotify.com/dashboard), register `http://127.0.0.1:43827/callback`, enter its client ID and press Enter. Approve access in your browser. No client secret is needed. Spotify account, playlist and playback restrictions apply. Start playback on a device before selecting a track.
- **Google Calendar** opens calendar settings. Under **Integrate calendar**, copy the secret iCal address into **Add a calendar** and press Enter. Smooth-zfr reads the feed every five minutes and when you open the calendar. Add events through Google Calendar or a connected assistant. The local calendar is separate.

Settings, clipboard history, calendar cache and other local data live under `%LOCALAPPDATA%\Smooth-zfr`. Keep this folder private. Calendar addresses are stored in the profile. Spotify credentials are encrypted for your Windows account using DPAPI. Disconnect removes the local session. To revoke access, use Spotify account settings.

## Roadmap

The aim is a taskbar that feels like a natural part of Windows, while keeping its own layout and controls. Priorities are:

- Make the taskbar behave reliably alongside fullscreen apps, multiple monitors, auto-hide and different Windows display scales.
- Let people arrange apps, tray items and media controls into their own panels and manage their appearance without editing configuration files.
- Improve compatibility with Windows sound devices, headphones, Spotify, calendars and screenshot workflows.
- Keep updates recoverable and maintain a clear record of changes. See the [changelog](CHANGELOG.md).

These are development priorities, not a schedule or promise of a particular release. Feedback, reproducible bug reports and suggestions are welcome.

## Feedback and support

Share feature ideas in [Discussions](https://github.com/ZZEFIRKA/Smooth-zfr/discussions/categories/ideas). If you need help or found a bug, see [where to ask and what to include](SUPPORT.md).

## Build

On Windows with stable Rust (MSVC), Visual Studio C++ Build Tools and a Windows SDK, run `cargo build --release --locked -p smooth-shell`. Run `cargo test --workspace --locked --profile fast` for the test suite. Before the first launch you can run `.\Import-Start.ps1` to seed pins from a Windows Start layout export. Folder mappings depend on what Windows exports.

## Credits and license

Original shell by fursonek and Smooth contributors. Fork maintained by [ZZEFIRKA](https://github.com/ZZEFIRKA), December 2026. [GPL-3.0-only](LICENSE). The motion, shapes and compose crates keep their MIT or Apache-2.0 licenses. Weather data by [Open-Meteo](https://open-meteo.com), CC BY 4.0. This independent fork is unaffiliated with Microsoft, Spotify and Google.
