# Changelog

This records changes made in the Smooth-zfr fork. Upstream Smooth has its own history. Entries under Unreleased describe changes in development, not a published update.

## Unreleased

## [1.1.0](https://github.com/ZZEFIRKA/Smooth-zfr/releases/tag/v1.1.0) - 2026-12-25

Based on Smooth 0.4.1 and upstream correction `be7aef9`.

### Added

- Start can use the current Windows account photo locally, with a custom-photo override or initials as a fallback.
- Drag background-app icons onto the taskbar to create panels, combine or split them, move icons between panels, and remove or restore them in Bar settings. Panels can be positioned at the left, centre or right. Removing a shortcut does not stop its app.
- Toggle Show Desktop in the bottom-right corner. The action uses Windows' reversible Show Desktop command.
- Follow explicitly pinned Smooth Start apps on the Smooth bar, with independent bar pins preserved. A read-only comparison helps users adjust native Windows taskbar pins themselves.
- Set a preferred playback output for each app in the Sound mixer on supported Windows builds, or clear that preference to use the system default. Some apps require playback to restart.
- Optionally display a connected Bluetooth headset's Windows-reported battery percentage, matched by stable device identity with conservative migration from legacy names.
- Copy the Spotify redirect URI directly from Settings and follow the in-app connection guide. Absolute player volume is available on the active, supported playback device when connected through the Spotify Web API. The Windows session mixer remains separate.
- Hide synced calendar entries locally and restore them in Weather and accounts. A paged agenda makes days with more than four entries accessible. This does not delete events from Google Calendar or other subscribed calendars.
- Move the Settings window by dragging its title bar. Added a language dropdown, adjustable interface scale, numerical size sliders, and palettes with a custom colour wheel.
- Configure glass, panel shadows and outlines, vertical bar offset, and independent taskbar backing colour, opacity, blur and edge fade.
- Added a roadmap, support and bug-reporting instructions, and a clearer comparison with upstream Smooth.

### Changed

- Power and Background apps have their own controls instead of occupying the brightness and quick settings panel. Global sound-device choices remain directly visible; per-app device routing has a selector and reset.
- Widened the drag grips on taskbar islands, including the player. Right-clicking an empty part of the visible taskbar opens Smooth's menu.
- Opening pointer-only panels no longer requests foreground focus unnecessarily.
- Screenshot editing prepares a separate copy, preserving the original in the clipboard stash.
- Windows executable metadata uses the friendly application name Smooth-zfr; the executable remains `smooth.exe`.

### Fixed

- Preserve the settings scroll position while appearance or display geometry changes, and retain configured colours when switching Slim bar mode.
- Synchronize preview frame movement and live window thumbnails. Keep screenshot and player dimensions equal without bouncing the player when a screenshot lands.
- Center the clipboard glyph without a notification dot, and switch selected clipboard rows without repainting unchanged list textures.
- Improve fullscreen and auto-hide handling, position Start relative to the active monitor, and clear the Smooth tray popup before forwarding a background-app context menu.
- Use stable Spotify track identifiers, preserve album or playlist context when starting playback, and keep subsequent tracks in the playback list. Prefer observed Windows media state when available and use the connected Spotify session as a fallback.
- Keep an in-progress Spotify volume edit scoped to the selected device, and handle empty and non-JSON successful provider responses without reporting a JSON error.
- Activate the app associated with a notification without toggling or activating an unrelated window. Preserve successful Spotify transport commands when library refresh is stale, without retrying the command. Distinguish tray icons with native GUIDs and refuse ambiguous legacy aliases.
- Restore an app window when a file drag is held over its taskbar icon for the configured delay.

Native Windows taskbar pins are not modified automatically; background-app group merging is limited to tray items, and synced calendar hiding never deletes the provider's record. Spotify account/device support, fullscreen behavior, animated wallpapers, tray menus and audio routing across different physical devices may vary. See [the revision handoff](docs/REVISION.md) for verification and limitations.

## [1.0.0](https://github.com/ZZEFIRKA/Smooth-zfr/releases/tag/v1.0.0) - 2026-12-25

The first public Smooth-zfr release, based on Smooth 0.4.1 by fursonek and the subsequent upstream correction `be7aef9`.

- Expanded Start with five rows, folders and search ranking.
- Separated taskbar calendar, clipboard, sound and background app tools, with a configurable fixed-width player, screenshot preview and optional solid taskbar backing.
- Added Windows audio device selection and per-app volume controls, plus Spotify library browsing, queue and listening history.
- Improved window previews, Alt+Tab closing and notification activation.
- Added fork-specific installation, release and update handling under the Smooth-zfr name and the local profile directory.
