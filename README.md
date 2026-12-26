# Smooth-zfr

A customisable taskbar and Start menu for Windows 11 x64. **Smooth-zfr 1.3.0**, maintained by [ZZEFIRKA](https://github.com/ZZEFIRKA), builds on [Smooth 0.4.1 by fursonek](https://github.com/fursonek/smooth/releases/tag/v0.4.1) and [upstream fix be7aef9](https://github.com/fursonek/smooth/commit/be7aef9).

[**Download smooth.exe**](https://github.com/ZZEFIRKA/Smooth-zfr/releases/latest/download/smooth.exe)

## Features

- Windows Start pin sync, local folders, sortable search and a native Start editor shortcut. Taskbar pins stay separate.
- Detach the clock, weather or keyboard layout under **Settings → Panels**. Click the layout to switch input languages.
- Search settings, save themes and adjust taskbar tint and blur independently.
- Running-app taskbar, standard pin/unpin and reversible Show Desktop.
- Spotify, Windows media, per-app audio routing and optional Bluetooth/compatible USB wireless battery.
- Calendar, clipboard, screenshot editing and adjustable live window previews.
- Independent updates, local settings, and English, Polish and Russian languages.

## Getting started

Quit any running copy first. Run `smooth.exe --try` to preview alongside Windows, or `smooth.exe --install` to install. The executable is unsigned.

Manage updates or quit under **Settings → About**. Use `smooth.exe --restore` if you need to recover the Windows taskbar.

Optional Spotify and Google Calendar connections are explained in the [setup guide](SUPPORT.md#optional-connections), including their limitations.

## Try the new controls

- **Settings → Panels → Panel profiles** saves a named layout and its appearance. Type `>` in Start to switch profiles or jump to a settings page. Use **Restore previous layout** to undo a switch. Pins, integrations and permissions stay unchanged.
- **Bar** adjusts panel spacing and corner radius. **Appearance → Share colours** copies a short code for six colour slots and light, dark or system mode. Paste it into the import field, preview the colours and choose **Apply**. An A means automatic. Codes contain no paths, app lists or account details.
- **Start and search → Search shortcuts** controls each integration. Try `sp jazz` in Spotify, `steam portal` in the Steam store, `ytm piano` in YouTube Music, `cal rehearsal` in Google Calendar or `mail invoice` in Gmail. Spotify requires a desktop handler. Web services use your browser session. Select a result to send the query.

## Feedback and roadmap

[Report a bug](https://github.com/ZZEFIRKA/Smooth-zfr/issues) · [Suggest a feature](https://github.com/ZZEFIRKA/Smooth-zfr/discussions/1) · [Help and build instructions](SUPPORT.md) · [Changelog](CHANGELOG.md)

See the [roadmap](ROADMAP.md) for per-monitor profiles, app integrations, audio scenes and accessibility work.

Original shell by fursonek and Smooth contributors. [GPL-3.0-only](LICENSE).
