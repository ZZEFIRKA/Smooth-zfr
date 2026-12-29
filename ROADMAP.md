# Smooth-zfr roadmap

## 1.9 integration checks

- [x] Make Smooth 0.7.1 the merge base. Keep extension code separate.
- [ ] Compare real monitor layouts, saved themes and legacy keyboard mappings on a disposable copy of a profile.
- [ ] Exercise the switcher in exclusive games and after Explorer restarts. Verify desktop recovery on exit.
- [ ] Check Discord placement modes, Spotify queue, native volume and session restore against 1.8.3 before distribution.

The first milestone shipped in 1.3.0. Later milestones describe planned work. Their order can change with bug reports.

## 1.3 · Panel profiles and faster navigation

- [x] Save layout, tray groups, spacing, shape, clock and appearance under a name. Keep pins, account settings and permissions independent.
- [x] Restore the previous layout after a profile switch, including after a restart.
- [x] Type `>` in Start to open a settings page or apply a saved profile. Keep this search local.
- [x] Group settings results by page. Add per-service search shortcuts and a clear button.
- [x] Share six colours and theme mode by code. Preview and undo imports.
- [x] Integrate the pending Windows work on Spotify session volume, calendar refresh, device changes, drag and drop, Alt+Tab, notification access and updater recovery.
- [x] Check Spotify session, library and queue reads. Test file recovery after an interrupted update on disposable copies of both releases.
- [ ] Verify remote playback control and physical monitor hot-plug during a brightness drag.

## 1.4 · Displays, projects and diagnostics

- [x] Select shared, custom or local windows and time for each Windows display. Keep the primary layout intact.

- [x] Pin project folders from a Windows picker. Open them from Start in File Explorer, Windows Terminal or VS Code without invoking a command shell. Unpinning leaves the folder on disk.
- [x] Show local redraw timing, graphics recovery counts and data age in About. Keep only the latest 120 measurements in memory.

## 1.5 · Notifications and desktop fixes

- [x] Add per-app message privacy and taskbar activity hints for twelve messengers.
- [x] Improve tray focus, native track refresh, repeated Alt+Tab and edge snapping.
- [ ] Verify custom popups and native banners with live messages across desktop and Store builds.

## 1.6 · Smooth 0.6 and desktop controls

- [x] Record the upstream tag and commit in Git ancestry for three-way updates.
- [x] Integrate the 1.5 handoff for Spotify, shortcuts, tray, wireless batteries and audio.
- [x] Port inline composition, Wi-Fi refresh, notification polling and player links.
- [ ] Verify physical receiver reconnects, native IME candidate windows and mixed-DPI fullscreen transitions on additional devices.

## 1.7 · Shortcuts, app actions and devices

- [x] Separate appearance and layout settings and add a theme grid with frosting and edge fade.
- [x] Swap panel shortcuts, record extra key chords and restore default mappings.
- [x] Add an optional game-mode Win+G mixer with a single input owner.
- [x] Add taskbar actions for projects, playback, calendars and sound.
- [x] Extend project launching to Cursor and registered local editor installations.
- [x] Show calendar source status and support manual refresh.
- [x] Add accessory battery fallback and compact charge indicators.
- [ ] Verify consent cancellation, switching desktops, elevated games and mixed-DPI fullscreen transitions on physical hardware.
- [ ] Evaluate Windows 10 22H2 x64 in a disposable VM. Check startup, native Start and tray behavior, Explorer recovery, device selection, graphics fallback, update and rollback before advertising support.

## 1.8 · Desktop controls

- [x] Add compact local Notes, checklist progress, calendar reminders, inline formatting and persistent column widths.
- [x] Clear the current notification snapshot, improve Discord controls and skip running and startup programs during session restore.

- [x] Add Discord desktop status, per-app volume, a compact calendar inbox and optional session recovery at sign-in.
- [ ] Verify game pointer recovery in exclusive fullscreen, Discord call detection across clients, and session restoration after a physical reboot.
- [x] Cache Spotify collections, mask login codes and recognise incoming call notices.
- Deferred by owner. Mail, phone and messenger reply integrations remain outside the public builds.

## Next · Per-monitor controls

- Allow independent ordering and anchors by display. Preview a move before applying it and provide a keyboard path back to the primary display.
- Handle docking, mixed display scaling and sleep without losing detached controls. Test disconnecting a screen with a menu open.
- Test display changes with the diagnostics view open. Compare redraw timing at common scaling factors.

## Next · App integrations

- Save optional audio scenes with device availability checks and a preview of every affected session. Preserve routing on missing devices.
- Add read-only calendar event links. Keep external writes separate from subscriptions.
- Keep Codex account usage experimental until provider identity, cancellation, timeout and no-prompt behavior can be verified. See [protocol notes](docs/CODEX-LIMITS-PROTOTYPE.md).

## Later · Sharing and accessibility

- Export themes without profile paths, tray identifiers, account data or local programs. Preview imports and support rollback.
- Make panel movement and regrouping accessible from the keyboard. Test focus order with Narrator in all three languages.
- Add optional local profile triggers for connected displays, with manual override and a visible off switch.

[Report a regression](https://github.com/ZZEFIRKA/Smooth-zfr/issues) · [Suggest a change](https://github.com/ZZEFIRKA/Smooth-zfr/discussions/1)
