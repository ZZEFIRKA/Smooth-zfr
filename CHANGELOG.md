# Changelog

## [1.9.2](https://github.com/ZZEFIRKA/Smooth-zfr/releases/tag/v1.9.2)

- One smooth.exe targets Windows 10 22H2 (build 19045) and Windows 11, both x64. Desktop testing on both systems is pending.
- Windows 10 uses standard square window previews and wallpaper or solid backgrounds. Windows 11 retains rounded previews and live blur where available. Windows 10 Start tile import is unavailable.
- Tray actions check that the original process still owns the icon. Sound controls retain readable device names when the device list is incomplete.

## [1.9.1](https://github.com/ZZEFIRKA/Smooth-zfr/releases/tag/v1.9.1)

- Rebuild from Smooth-zfr 1.8.3 with selected upstream additions, preserving existing bars, saved panel layouts and app integrations.
- Spotify progress and library browsing are more responsive. The volume control continues to target Spotify itself, not the Windows mixer.
- Windows capability checks, calendar cancellations, Start pins, battery indicators, shortcut cancellation and search suggestions have been updated.
- Optional controls include clipboard retention details, media previews and Discord confirmation diagnostics.
- Discord reads the current control again after a voice action; Smooth does not show success when it cannot verify the change.
- Eligible Windows x64 installs can return to the verified 1.8.3 build from Settings → About. If the withdrawn 1.9.0 already rewrote your layout, missing settings cannot be recovered automatically. Keep any [pre-1.9.0 backup](docs/STABLE-ROLLBACK.md) intact.

## [1.8.3](https://github.com/ZZEFIRKA/Smooth-zfr/releases/tag/v1.8.3) - 2026-12-28

- Open Notes from the status bar. Search notebooks, tick off tasks and set reminders. Right-click a word or selection to format it.
- Discord controls track microphone and headphone changes more quickly. Mute an app without losing its volume.
- Clear current notifications with ×. Clipboard buttons are larger. Session restore skips running apps and startup entries.
- Arrange panels per display, share themes and try calendar alerts. Spotify and Bluetooth controls have also been updated.

- Заметки открываются с панели. Есть поиск, чеклисты и напоминания. Для оформления нажмите правой кнопкой на слово или выделение.
- Кнопки Discord быстрее реагируют на изменения. В микшере можно отключить звук приложения, сохранив громкость.
- Крестик очищает текущие уведомления. В буфере обмена увеличены кнопки. Восстановление пропускает запущенные приложения и автозагрузку.
- Можно настраивать панели по мониторам, делиться темами и включать напоминания календаря. Обновлено управление Spotify и Bluetooth.

## [1.8.2](https://github.com/ZZEFIRKA/Smooth-zfr/releases/tag/v1.8.2) - 2026-12-27

Based on [Smooth 0.6.0](https://github.com/fursonek/smooth/releases/tag/v0.6.0).

- Spotify keeps your library in memory between visits and refreshes it in the background.
- The Discord dot turns green on microphone activity, grey when quiet and red with a slash when muted.
- Keep panel shortcuts available in fullscreen games. Change this under General.
- Hide login codes in Smooth while keeping one-click copy. Supported incoming call notifications stay visible for 20 seconds.

## [1.8.1](https://github.com/ZZEFIRKA/Smooth-zfr/releases/tag/v1.8.1) - 2026-12-27

Based on [Smooth 0.6.0](https://github.com/fursonek/smooth/releases/tag/v0.6.0).

- Return each panel vertically after fullscreen. Add a fallback pointer over Smooth when the game hides the Windows cursor. Choose Springy, Calm or Off for motion.
- Show a green or red Discord microphone indicator. Grey means unavailable. Voice buttons use accessible Discord desktop controls. Enable the microphone button separately and choose a widget, hover or call mode.
- Scroll over a running app for its Windows volume slider. Refresh missing tray icons from the tray header.
- Show compact notifications and daily tasks above the calendar. Hide the weather icon independently.
- Copy clipboard items without sending a paste command. Open saved images in the default viewer. Existing pins can still be removed.
- Keep colour channels independent. Save a theme and name it in one row.
- Offer to reopen recognised apps after a normal Windows shutdown. Review update highlights in About.


## [1.7.0](https://github.com/ZZEFIRKA/Smooth-zfr/releases/tag/v1.7.0) - 2026-12-27


Based on [Smooth 0.6.0](https://github.com/fursonek/smooth/releases/tag/v0.6.0).

- Choose from sixteen theme cards in Appearance. Adjust blur, frosting and edge fade on the taskbar. Small blur values now produce a subtler effect. Colour sliders sit beside the wheel.
- Simplify Start and remove pin source labels. Find taskbar layout and behaviour under Bar.
- Open **Settings → Shortcuts** to swap Win+A, Win+B and Win+S. Win+Q follows Win+S. Choose Off, Win+Ctrl+V or Win+G for the mixer. Win+G replaces Xbox Game Bar while enabled. Click an extra shortcut and press Ctrl+Shift with a letter, digit or F1–F12 to change it. Reset clears that extra binding.
- Keep an open mixer or player visible when game mode starts. The optional Win+G mixer works in game mode and uses the existing consented input helper for administrator windows.
- Right-click a supported taskbar icon to reach Spotify playback, the sound mixer, a calendar or up to four pinned projects. Start accepts `cursor folder`. Cursor and VS Code also support local App Paths registrations with an editor installation layout.
- Match Spotify search words across title and artist. In a focused player, Ctrl+F selects search. With no field or button focused, Space toggles playback and Ctrl+Left/Right changes tracks. History no longer requires a queue read.
- Check calendar sources under **Settings → Weather and accounts** and refresh them together. A cached calendar and a successful sync have different labels.
- Reduce padding around accessory charge levels. Add Dot's [battery update](https://github.com/ZZEFIRKA/Smooth-zfr/commit/83eb1369e6bd2f6b0dc2d66143a6fcda4a9e8f19) for compatible Bluetooth devices and Attack Shark X11 receivers. Stale readings are marked and expire.

## [1.6.1](https://github.com/ZZEFIRKA/Smooth-zfr/releases/tag/v1.6.1) - 2026-12-27

Based on [Smooth 0.6.0 by fursonek and contributors](https://github.com/fursonek/smooth/releases/tag/v0.6.0).

- Click the cover or song title to open its player. The Spotify pill keeps playback information ready while the library is closed. Controls stay tied to the displayed player.
- Pin multiple wireless batteries. Choose headphones and microphone from compact selectors. Turn on **Show per-app audio routing** in General for the full mixer.
- Add Ctrl+Shift shortcuts for Start, quick settings, Tray, clipboard, notifications and sound. Win+N, Win+Ctrl+V and Ctrl+Esc keep their individual switches.
- Enable the movable **Show desktop** button in Panels. Existing layouts keep the corner shortcut. Refresh Wi-Fi directly in the network list.
- Compose Chinese, Japanese and Korean text inside search fields. The screenshot editor tries Snipping Tool on an editing copy, with Paint as a fallback.
- Use Claude Desktop usage history independently of Claude Code. Codex respects a custom home folder and ignores readings from before a sign-in change.
- Smooth marks transparent shell windows as overlays so Windows can play notification sounds. The microphone indicator follows active Windows capture sessions. It does not record audio.
- Tray menus use the clicked icon's position and size, including on monitors left of the main screen. After Explorer restarts, Smooth asks only verified owners of missing registrations to send their icons again.
- Improved tray registration and repeat clicks, Steam shortcuts, message privacy, keyboard navigation, audio visualization on secondary outputs and notification polling.

Smooth-zfr keeps its separate music and calendar panels, Start folders, taskbar pins, per-display layouts, themes and update channel.

## 1.6.0 (integration build)

First combined build of Smooth 0.6.0 and the final 1.5 handoff. Superseded by 1.6.1 before rollout.

## [1.5.0](https://github.com/ZZEFIRKA/Smooth-zfr/releases/tag/v1.5.0) - 2026-12-27

### Messenger alerts
- Choose Message, App only or Off for Telegram, Discord, WhatsApp, Signal, Slack, Microsoft Teams, Viber, Messenger, WeChat, VK Messenger, Zoom and Element in **Settings → Notifications → Messengers**.
- Windows supplies message previews. If an app uses custom popups, Smooth can show a generic activity hint when its taskbar button flashes. If neither signal is available, no alert appears. Smooth does not sign in to chat accounts.
- App only hides sender details, message text, pictures, links and code offers. Off silences the pill for that app. Windows notification settings stay unchanged.

### Desktop fixes
- The Spotify panel displays the active Spotify Connect computer and targets its device ID for play, pause and track changes. Reopening the player restores controls for the same account while the library refreshes.
- Refresh track details when the player changes songs. Improve tray focus after a fullscreen app, repeated Alt+Tab and snapping windows at the auto-hidden edge.
- Keep the full application strip in the secondary Apps and time layout. Local windows remain optional.
- Improve notification access handling and stale data cleanup. Restore local Claude Desktop usage history as an opt-in under Claude Code.

Based on [Smooth 0.5.0 by fursonek](https://github.com/fursonek/smooth/releases/tag/v0.5.0) with selected changes from the [0.6.0 source](https://github.com/fursonek/smooth/commit/f8599a8).

## [1.4.0](https://github.com/ZZEFIRKA/Smooth-zfr/releases/tag/v1.4.0) - 2026-12-26

- Pick a panel set for each display under **Settings → Bar → On every screen → Panels by display**. **Apps and time** keeps the full app strip and clock. You can hide Start or limit the strip to local windows. **Custom** lets you hide individual panels, Start or the rest of the status controls.
- First-time installs start with Windows. Turn this off under **Settings → General**. Updates preserve your choice.
- Pin project folders in Start. Type `>dir`, `>code` or `>wt` followed by a folder name. About now includes local diagnostics.
- Set app icon size from 16 to 32 px, change the middle-click action, float panels, follow the Windows accent or display disk activity.
- Control playback from window previews. Switcher previews include minimized windows and center the last row. Start watches for installed apps and searches indexed drives.
- Improved HDR brightness, tray menus, notification links, calendar durations and duplicate screenshot handling. File copies support up to 2,000 paths within the size limit.
- Choose from 16 interface languages. Some Smooth-zfr controls still use English. Quick entry understands additional languages and fractional timers.

## [1.3.0](https://github.com/ZZEFIRKA/Smooth-zfr/releases/tag/v1.3.0) - 2026-12-26

- Save panel profiles, switch with `>` in Start and undo the last switch. Adjust panel spacing and corner radius independently.
- Add Fjord, Plum and Glacier. Share a palette by code, preview it and undo imported colours.
- Group settings search results by page. Add a clear button and individual search shortcuts for Spotify, Steam, YouTube Music, Gmail and Google Calendar.
- Add optional clock seconds and opt-in HeadsetControl support. Improve tray keyboard navigation, compact Start actions and scrolling at high DPI.
- Keep calendar entries on failed refreshes. Handle recurring events across daylight saving changes and distinguish midnight from all-day events.
- Offer local Spotify volume when the Windows session can be identified. Improve audio route recovery and reject stale monitor or Wi-Fi targets.
- Keep Alt+Tab selection stable, check search targets before activation and restrict clipboard drops to Stash. Improve notification revocation, idle polling and update recovery.
- Restore the settings page, scroll position and text selection across display changes. Reject stale keyboard events and refresh cached window identities after handle reuse.
- Avoid network speed spikes on interface changes and prevent overlapping reads from slow wireless receivers.
- Protect unreadable settings and local records from accidental replacement. Discard outdated Spotify responses when the account changes or disconnects.

## [1.2.0](https://github.com/ZZEFIRKA/Smooth-zfr/releases/tag/v1.2.0) - 2026-12-26

- Reversible Show Desktop from the thin right-hand taskbar corner; keep Smooth available after Win+D from fullscreen.
- Running apps always appear. Retire Hide and its old list in independent dock profiles; ordinary unpin removes only the idle pin.
- Optional battery badge for compatible Bluetooth and wireless USB devices, including clearly marked estimates and unavailable readings.
- Preserve the last complete Windows Start order on restart. Restore legacy v2 native exclusions once, then honor subsequent unpins and re-pins. Existing local folders and independent dock pins stay intact.
- Edit Windows Start opens the native menu and refreshes supported native order on return. Windows exports apps without folder boundaries; Smooth does not write the native layout.

## [1.1.4](https://github.com/ZZEFIRKA/Smooth-zfr/releases/tag/v1.1.4) - 2026-12-25

- Fix Win and Smooth Start in elevated fullscreen games using an on-demand, UAC-approved input helper. The interface and ordinary app launches stay unelevated; the helper exits with Smooth.
- Fix app and window activation from a second monitor while an elevated fullscreen app is in front.
- Preserve explicit Start removals and re-pins across Windows refresh, app identity changes and restart.

## [1.1.3](https://github.com/ZZEFIRKA/Smooth-zfr/releases/tag/v1.1.3) - 2026-12-25

- Keep the Windows taskbars hidden across fullscreen and monitor changes; improve bare Win handling without taking ordinary Windows shortcuts.
- Improve opening and switching windows from fullscreen, including the dock on another monitor.
- Synchronize native Start pins and apply local Pin/Unpin immediately, preserving known folders and independent taskbar pins.

## [1.1.2](https://github.com/ZZEFIRKA/Smooth-zfr/releases/tag/v1.1.2) - 2026-12-25

- Show the active keyboard layout beside the weather. Click it to cycle input languages. New profiles place the status panel and optional headset charge on the right.
- Keep Start and taskbar pins separate by default. Importing Start pins no longer fills the taskbar.
- Fade panels in together and avoid reserving desktop space again when Smooth announces its own tray.
- Reduce work per search keystroke and limit background updates per frame so input can keep up.

- Drag the clock, weather, sound, network, power, Bluetooth battery and Tray out of the status panel. Drop them onto a detached group or return them to the status panel. Use **Settings → Panels** to hide or restore controls.
- Snap panels to screen edges and beside groups already docked there.
- Search settings across pages. Choose a preset, save a named theme or reset appearance without changing your layout. Panel and strip colours are independent. Under **Bar → Taskbar background**, choose **Transparent** for a clear tint with 16 px blur. Adjust transparency and blur separately. Both stay inside the taskbar.
- Show hidden notification icons and fall back to app artwork for missing or small icons. Wireless Battery can show device symbols with charge bars. Click a tray icon again to minimize a detected window from the same process.
- Import Windows Start pins automatically on a fresh profile or merge them under **Start and search**. Windows may export individual apps without their folder names. Existing Smooth folders are kept.

## [1.1.1](https://github.com/ZZEFIRKA/Smooth-zfr/releases/tag/v1.1.1) - 2026-12-25

- Russian interface translation, locale selection and localized dates.

## [1.1.0](https://github.com/ZZEFIRKA/Smooth-zfr/releases/tag/v1.1.0) - 2026-12-25

- Movable background-app panels: create, merge, split, dock and restore them; larger drag grips and Show Desktop.
- Draggable Settings, numeric size sliders, colour wheel, independent bar background, shadows and account photo.
- Start pins can follow onto the Smooth bar; native Windows pins remain manual.
- Preferred audio output per app, headset charge indicator and improved Spotify controls/setup.
- Local hide/restore for synced calendar events; screenshot edits preserve the original.
- Improved clipboard selection, live previews, notification activation, fullscreen/auto-hide and tray menus.

Spotify volume requires a supported connected Web API playback device. Group merging is limited to background apps; synced calendar hiding does not delete provider events.

## [1.0.0](https://github.com/ZZEFIRKA/Smooth-zfr/releases/tag/v1.0.0) - 2026-12-25

- First public release with expanded Start, folders, sortable search and separate taskbar tools.
- Spotify library and queue, sound mixer, adjustable window previews and Alt+Tab close buttons.
- Independent Smooth-zfr installation, profile and automatic updates.
