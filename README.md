# Smooth-zfr

A Windows 11 taskbar based on [Smooth by fursonek](https://github.com/fursonek/smooth). **Smooth-zfr 1.1.0** builds on **Smooth 0.4.1** with [one subsequent upstream fix](https://github.com/fursonek/smooth/commit/be7aef9).

[Download smooth.exe](https://github.com/ZZEFIRKA/Smooth-zfr/releases/latest/download/smooth.exe) · [Release notes](https://github.com/ZZEFIRKA/Smooth-zfr/releases)

## What's different from Smooth 0.4.1

- **Start:** The pinned grid grows to five rows. Create and rearrange folders by dragging. Search sorts by relevance, most opened or newest. Show your Windows account photo, a custom portrait or initials.
- **Taskbar:** Open the calendar, clipboard, sound and background apps separately. Promote background apps to their own panels, group and split them, and position panels at the left, centre or right. Easily drag islands and the player, right-click the bar's empty backing to open Smooth's menu, and toggle Windows Show Desktop from the bottom-right corner.
- **Appearance:** Move Settings, choose a language, adjust sizes with numerical sliders, and pick presets or custom colours. Configure glass, transparency, shadows, outlines, bar offset and an independent background with blur and fade. The player and screenshot preview share an adjustable width.
- **Sound:** Switch Windows playback and recording devices from the Sound panel. Set a preferred output per app or clear it to use Windows defaults on supported Windows builds. Microphone and master volume controls stay below the mixer. An optional headset badge displays battery charge reported by Windows.
- **Media:** Use Windows media sessions, including YouTube in supported browsers, or show Spotify only. The optional Spotify Web API connection provides access to available library, queue and listening history; absolute player volume requires a supported active playback device.
- **Windows:** Adjust preview size and hover delay, close windows from Alt+Tab, and hold a dragged file over an app icon to raise its window. Notification activation and foreground behavior have been refined.
- **Calendar and clipboard:** Open the calendar directly from the clock, browse longer agendas, and hide or restore synced entries locally. Edit a screenshot copy without overwriting the original clipboard item.

Smooth-zfr has its own releases, optional automatic updates and local profile. It does not replace the upstream project's release channel.

## Run

Quit any running copy of Smooth first. Run `smooth.exe --try` to preview alongside the Windows taskbar, or `smooth.exe --install` to install for your account. The executable is unsigned. Quit from **Settings → About** to bring the Windows taskbar back. Use `smooth.exe --restore` for recovery.

**Settings → Bar** controls panel groups, layout, player width, previews, folders, All apps, the combined Home panel and the independent taskbar backing. **Appearance** controls tint, blur, glass, shadows and animation.

**Settings → Bar → Start and Windows taskbar pins** can follow explicit Smooth Start pins on the Smooth bar without altering its independent pins. It also shows a read-only comparison against detected Windows pins and how to adjust them through Windows itself. Smooth folders are kept in Start; their recognized members can appear individually on the Smooth bar. Turning off following removes only Start-derived pins. Native Windows changes remain manual.

**Settings → About → Automatic updates** is on by default. Smooth-zfr checks this repository, verifies the GitHub asset digest and executable version, then restarts to apply a newer stable release. Upstream Smooth releases are merged separately.

## Optional connections

Open **Settings → Weather and accounts**.

- **Spotify only** hides other media sessions. Basic transport uses Windows. Follow the in-app Spotify guide: copy the redirect URI, create a personal app in the [Spotify dashboard](https://developer.spotify.com/dashboard), register the exact address `http://127.0.0.1:43827/callback`, enter its client ID and approve access in your browser. No client secret is needed. Absolute player volume requires a connected Spotify Web API playback device that supports volume. The Windows app-session mixer is separate. Library access while minimized, queue capabilities and playback depend on Spotify account, API and device restrictions. Start playback on a device before selecting a track.
- **Google Calendar** opens calendar settings. Under **Integrate calendar**, copy the secret iCal address into **Add a calendar** and press Enter. Smooth-zfr reads the feed every five minutes and when you open the calendar. Add events through Google Calendar or a connected assistant. Delete local calendar entries or hide synced entries in Smooth and restore them from settings; hiding never deletes the provider's event.

Settings, clipboard history, calendar cache and other local data live under `%LOCALAPPDATA%\Smooth-zfr`. Keep this folder private. Calendar addresses are stored in the profile. Spotify credentials are encrypted for your Windows account using DPAPI. Disconnect removes the local session. To revoke access, use Spotify account settings.

## Compatibility and limits

Native Windows taskbar pins remain manual, and only background/tray applications can be merged into movable groups at present. Explicit Start pins can follow onto the Smooth bar without changing Windows' pins. Subscribed calendar events are read-only at their source. Some apps need playback restarted after a preferred audio output is changed; a headset with no Windows battery report shows no invented percentage. Fullscreen behavior, live wallpapers, tray context menus and external image editors can vary across applications and Windows builds. Please report reproducible problems rather than assuming every configuration has been tested.

## Roadmap

The aim is a taskbar that feels like a natural part of Windows, while keeping its own layout and controls. Priorities are:

- Make the taskbar behave reliably alongside fullscreen apps, multiple monitors, auto-hide and different Windows display scales.
- Let people arrange apps, tray items and media controls into their own panels and manage their appearance without editing configuration files.
- Improve compatibility with Windows sound devices, headphones, Spotify, calendars and screenshot workflows.
- Keep updates recoverable and maintain a clear record of changes. See the [changelog](CHANGELOG.md).

These are development priorities, not a schedule or promise of a particular release. Feedback, reproducible bug reports and suggestions are welcome.

## Feedback and support

Share feature ideas in the [feedback discussion](https://github.com/ZZEFIRKA/Smooth-zfr/discussions/1). If you need help or found a bug, see [where to ask and what to include](SUPPORT.md).

## Build

On Windows with stable Rust (MSVC), Visual Studio C++ Build Tools and a Windows SDK, run `cargo build --release --locked -p smooth-shell`. Run `cargo test --workspace --locked --profile fast` for the test suite. Before the first launch you can run `.\Import-Start.ps1` to seed pins from a Windows Start layout export. Folder mappings depend on what Windows exports.

## Credits and license

Original shell by fursonek and Smooth contributors. Fork maintained by [ZZEFIRKA](https://github.com/ZZEFIRKA), December 2026. [GPL-3.0-only](LICENSE). The motion, shapes and compose crates keep their MIT or Apache-2.0 licenses. Weather data by [Open-Meteo](https://open-meteo.com), CC BY 4.0. This independent fork is unaffiliated with Microsoft, Spotify and Google.
