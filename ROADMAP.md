# Smooth-zfr roadmap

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

## Next · Per-monitor controls

- Save separate layouts by display. Preview a move before applying it and provide a keyboard path back to the primary display.
- Handle docking, mixed display scaling and sleep without losing detached controls. Test disconnecting a screen with a menu open.
- Add a local diagnostic page for frame timing, service freshness and recovery state. Leave event titles, clipboard data and account identifiers out of reports.

## Next · App integrations

- Offer pinned project folders with explicit targets for Explorer, Windows Terminal and VS Code. Validate paths and avoid shell command strings.
- Save optional audio scenes with device availability checks and a preview of every affected session. Preserve routing on missing devices.
- Add calendar source status, refresh and read-only event links. Keep external writes separate from subscriptions.
- Keep Codex account usage experimental until provider identity, cancellation, timeout and no-prompt behavior can be verified. See [protocol notes](docs/CODEX-LIMITS-PROTOTYPE.md).

## Later · Sharing and accessibility

- Export themes without profile paths, tray identifiers, account data or local programs. Preview imports and support rollback.
- Make panel movement and regrouping accessible from the keyboard. Test focus order with Narrator in all three languages.
- Add optional local profile triggers for connected displays, with manual override and a visible off switch.

[Report a regression](https://github.com/ZZEFIRKA/Smooth-zfr/issues) · [Suggest a change](https://github.com/ZZEFIRKA/Smooth-zfr/discussions/1)
