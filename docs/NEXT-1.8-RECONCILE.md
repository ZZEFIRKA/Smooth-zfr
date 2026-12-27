# Smooth-zfr continuation checklist

Baseline: public 1.8.2, `609bbbd68cd03d04c05df266af8118a39d40e8c8`. Verify a behavior in this tree before porting it from an older review. Keep work on a separate review branch; do not change the release workflow, main, user settings or taskbar installer during a source review.

## Already shipped in the baseline

- Appearance/Bar separation, colour wheel with sliders alongside it, 16 theme cards, gradual blur, frosting/fade, independent HSL adjustments, and one name-and-save theme row.
- Click-to-record and Reset for supported extra shortcuts; predefined panel key reassignment and optional Win+G for the mixer. Do not change defaults to Win+G for everyone; verify the owner's existing preference only when the PC is available.
- Compact accessory percentages, multiple pins, last-known battery values, X11 USB/2.4 GHz and Windows Bluetooth/HFP/BAS reported battery fallback. Hardware telemetry still depends on what the device and driver expose.
- Spotify background metadata/library refresh, search/keyboard/volume improvements; right-click taskbar actions for Spotify, calendars, sound and projects; Discord status and voice controls. The compact center above the calendar currently shows ordinary received notices and tasks, not event reminder stages.

## Reconciled in the review branch (not a release)

- Calendar notifications are opt-in. Start alerts and up to 16 advance intervals are local to Smooth, and the calendar center retains only the latest stage of each occurrence. Check the same behavior on a real recurring calendar and through sleep/resume.
- Existing Status controls and individual pinned devices can be reordered within the right panel. The old accessory underline is gone; percentage and charging details are still available. Validate pointer cancellation and actual mixed-DPI displays.
- The active Smooth process is last in the mixer, not other similarly named programs. Bluetooth queries read only exact bounded Windows metadata. X11-specific live BLE reporting and individual Space Travel earbud/case levels are not promised.
- Spotify collection refreshes respect the newest foreground observation. The Discord taskbar menu opens verified voice controls on the live selected app. Playback on a different Connect device and Discord call/control behavior still need real sessions.
- Elevated menu shortcuts bind to the original foreground and screen, with a physical-input deadline across helper/owner queues and the same consented fixed command set. Check denial, desktop changes, rapid taps, fullscreen, the tray and Win+G on real Windows.
- Status order has a keyboard path in Settings and an explicit per-logical-display override; shared order and pin identities survive reset and reconnect. Verify real drag, docking and mixed-DPI behavior.
- Calendar occurrences may carry an explicitly opened HTTPS event link. The local action refuses configured feed endpoints, ambiguous/stale occurrences and elevated or unknown Smooth tokens; no calendar writes.
- Full visual SZ2 theme codes preserve SZ1 compatibility, local fonts, layouts and private records. Preview and scoped undo require the exact current appearance/workspace revision. Nothing is shared automatically.

These four follow-ups are in the cumulative source-only [display/theme review](https://github.com/ZZEFIRKA/Smooth-zfr/tree/review/1.8.2-next-display-theme), whose exact tree passed GNU/MSVC checks, 375 portable tests and 951 native tests (including three synthetic offscreen fixtures). Earlier review commits are its ancestors.

The cumulative [display/grouping review](https://github.com/ZZEFIRKA/Smooth-zfr/tree/review/1.8.2-next-display-grouping) adds explicit display-local left/centre/right anchors for stable built-in panels and keyboard-accessible grouping of existing saved background panels. Local anchors never change the shared strip order; compact profiles preserve dormant choices. Group preview identifies exact source/destination, appends items within the 12-item limit, rejects unequal visibility across saved displays, and offers one scoped Undo. Its exact source passed GNU/MSVC checks, 385 portable and 962 native tests (two explicit offscreen fixtures).

A further source-review proposal adds [default-off, preview-only display profile suggestions](NEXT-WORKSPACE-SUGGESTIONS.md): an existing saved shared workspace may be linked explicitly to a complete logical display layout. Incomplete native enumeration freezes actions; the user must choose Apply, Dismiss or remove the rule. No automatic switch, background popup, account access or new mail/phone runtime.

## Still open

- Windows 10 isn't supported or advertised. First test 22H2 x64 in a disposable VM, then consider a separately named binary and matching update/rollback channel. See [the Windows 10 gate](WINDOWS-10-ACCEPTANCE.md).
- Verify reported accessory models, Spotify Connect/client behavior, duplicate tray icons, repeated tray click and any owner-only Win+G preference on the appropriate PC; do not make Win+G everyone's default.
- Detached group-anchor identities, real mixed-DPI drag/Narrator/focus behavior, display diagnostics and physical validation of preview-only profile suggestions still require work. Automatic profile triggers are not implemented.
- Audio scenes remain test-only until exact current-session/endpoint reproof, explicit preview, cancellation and writes/rollback have been validated; never apply to a different device. The [notification/mail/phone feasibility review](NOTIFICATION-ACTIONS-AND-COMPANIONS.md) documents public platform contracts and consent/testing gates; no new account or calling/messaging runtime is shipped. Review other app integrations and read-only provider usage against the [roadmap](../ROADMAP.md).

Smooth Files and Explorer changes are deferred until the other work is complete. Keep prior private source unchanged, never expose an experimental binary in public releases, and do not replace an owner installation in a way that removes features it already has. Synthetic/hosted tests do not establish physical acceptance.
