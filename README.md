# Smooth-zfr

A customisable taskbar and Start menu for Windows 11 x64. **Smooth-zfr 1.9.0 (integration build)**, maintained by [ZZEFIRKA](https://github.com/ZZEFIRKA), builds on [Smooth 0.7.1 by fursonek](https://github.com/fursonek/smooth/releases/tag/v0.7.1).

[**Download smooth.exe**](https://github.com/ZZEFIRKA/Smooth-zfr/releases/latest/download/smooth.exe)

## Testing 0.7.1

This branch imports compatible preferences and saves changes to config-zfr.toml. The download link points to the latest published version. See [integration notes](docs/UPSTREAM.md) for known differences.

## Prior features in 1.8.2

- Spotify keeps your library in memory between visits and refreshes it in the background.
- The Discord dot turns green on microphone activity, grey when quiet and red with a slash when muted.
- Keep panel shortcuts available in fullscreen games. Change this under General.
- Hide login codes in Smooth while keeping one-click copy. Supported incoming call notifications stay visible for 20 seconds.

## Desktop controls

- **Win+N** opens the calendar and notifications on new profiles. Choose the number of rows under Extra tools. Select the month heading for a week.
- **Win+V** copies the selected item. Paste it yourself when ready.
- **Panels** controls Discord status, voice buttons and per-app volume. With the pointer over an app, turn the wheel once to show the slider, then scroll to adjust it.
- **General** can offer to reopen recognised apps after sign-in. It does not restore documents, window positions or command lines.

[Release notes](CHANGELOG.md) · [Accessory battery support](docs/BATTERY-COMPATIBILITY.md)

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
