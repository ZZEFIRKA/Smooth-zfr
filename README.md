# Smooth-zfr

A customisable taskbar and Start menu for Windows 11 x64. **Smooth-zfr 1.6.1**, maintained by [ZZEFIRKA](https://github.com/ZZEFIRKA), builds on [Smooth 0.6.0 by fursonek](https://github.com/fursonek/smooth/releases/tag/v0.6.0).

[**Download smooth.exe**](https://github.com/ZZEFIRKA/Smooth-zfr/releases/latest/download/smooth.exe)

## In development · 1.7.0

[Changes and controls](CHANGELOG.md) include editable panel keys, optional Win+G audio, taskbar app actions, Spotify search and [accessory battery support](docs/BATTERY-COMPATIBILITY.md). The download above follows stable releases.

### Smooth Files preview

Right-click the taskbar and choose **Smooth Files**. **Choose** opens a folder picker. **Gallery** lists pictures and folders at the current level. Double-click to open an item. Use Page Up, Page Down, Home, End or the wheel to browse. Alt+Left, Alt+Right and Alt+Up navigate folders.

Use **Windows view** for native file operations and **Explorer** for the full Windows application. The gallery skips hidden, system, offline and reparse entries. Its theme and thumbnail options apply to new windows. The embedded Windows list uses system styling. This preview leaves Win+E, file associations and the system shell unchanged.

Turn on **File Explorer → Desktop context menu** to add per-user commands under **Show more options**. Right-click a folder to open it directly in Gallery. Right-click the desktop for settings. You can also run `smooth.exe --gallery "D:\Pictures"` or `smooth.exe --files`.

## Features

- Multiple wireless battery pins, compact device selectors, custom Ctrl+Shift shortcuts and a detachable Show desktop button.

- Per-app messenger alerts in **Settings → Notifications → Messengers**. Choose full previews, app name only or silence for each app. Windows supplies previews. For Telegram and other apps with custom popups, enable Windows notifications in the app for message text. Taskbar flashes provide an optional activity hint without message content.
- Windows Start pin sync, local folders, sortable search and a native Start editor shortcut. Taskbar pins stay separate.
- Detach the clock, weather or keyboard layout under **Settings → Panels**. Click the layout to switch input languages.
- Search settings, save themes and adjust taskbar tint and blur independently.
- Running-app taskbar, standard pin/unpin and reversible Show Desktop.
- Spotify, Windows media, per-app audio routing and optional Bluetooth/compatible USB wireless battery.
- Calendar, clipboard, screenshot editing and adjustable live window previews.
- Independent updates, local settings, and 16 languages for the base interface. Some fork-specific controls fall back to English.

## Getting started

Quit any running copy first. Run `smooth.exe --try` to preview alongside Windows, or `smooth.exe --install` to install. The executable is unsigned.

Manage updates or quit under **Settings → About**. Use `smooth.exe --restore` if you need to recover the Windows taskbar.

Optional Spotify and Google Calendar connections are explained in the [setup guide](SUPPORT.md#optional-connections), including their limitations.

## Try the new controls

- Pick a panel set for each display under **Settings → Bar → On every screen → Panels by display**. **Apps and time** keeps the full app strip and clock. You can hide Start or limit the strip to local windows. **Custom** lets you hide individual panels, Start or the rest of the status controls. The shared layout supplies the order and available panels. Windows display names identify saved choices.
- First-time installs start with Windows. Turn this off under **Settings → General**. Updates preserve your choice.
- Pin project folders in Start. Type `>dir`, `>code` or `>wt` followed by a folder name. About now includes local diagnostics.

- **Settings → Panels → Panel profiles** saves a named layout and its appearance. Type `>` in Start to switch profiles or jump to a settings page. Use **Restore previous layout** to undo a switch. Pins, integrations and permissions stay unchanged.
- **Bar** adjusts panel spacing and corner radius. **Appearance → Share colours** copies a short code for six colour slots and light, dark or system mode. Paste it into the import field, preview the colours and choose **Apply**. An A means automatic. Codes contain no paths, app lists or account details.
- **Start and search → Search shortcuts** controls each integration. Try `sp jazz` in Spotify, `steam portal` in the Steam store, `ytm piano` in YouTube Music, `cal rehearsal` in Google Calendar or `mail invoice` in Gmail. Spotify requires a desktop handler. Web services use your browser session. Select a result to send the query.

## Feedback and roadmap

[Report a bug](https://github.com/ZZEFIRKA/Smooth-zfr/issues) · [Suggest a feature](https://github.com/ZZEFIRKA/Smooth-zfr/discussions/1) · [Help and build instructions](SUPPORT.md) · [Changelog](CHANGELOG.md)

See the [roadmap](ROADMAP.md) for per-monitor profiles, app integrations, audio scenes and accessibility work.

[How to integrate upstream changes](docs/UPSTREAM.md)

Original shell by fursonek and Smooth contributors. [GPL-3.0-only](LICENSE).
