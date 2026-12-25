# Windows Start pin live-sync checkpoint

Base: Smooth-zfr 1.1.2, a4a10a1. Ports the independently reviewed ordered identity
resolver from d7b1df1; no version bump or installed settings changed.

- 1.1.2 imported native Start only once (when the saved list was absent) or on manual Import. New Windows pins now appear via bounded, read-only Export-StartLayout refresh when Start opens, on source metadata changes, periodically and via Settings Refresh. Separate Start and taskbar workers ensure a stalled Taskband query cannot block Start sync. Incomplete reads keep the last complete layout (or saved fallback when first launching). Exact shortcut ID, app identity or a unique target-and-arguments pair resolves pins; no fuzzy names or catalog auto-pinning. A stale recognized local shortcut remains represented instead of blocking an entire otherwise-valid snapshot.
- Pin/Unpin to Smooth Start is an explicit local edit in both modes. It changes tiles and search actions immediately and persists without rewriting Windows or the dock. Native order is authoritative for matching entries; locally added items append once, and exact raw-source aliases persist local hides across catalog ID changes. Reset local overrides in Start and search to return to the Windows order. Turning off native Start restores the saved manual layout; old manual pins not in native Start are available there, not treated as new Windows pins.
- The 1.1.2 dock stays independent and custom by default, including fresh profiles; native taskbar following is opt-in. The old Start-to-dock projection is off unless explicitly selected in fully manual mode.
- Windows 11's supported export is a flat ordered app list, with no folder names or boundaries. Known local folders are kept, ordered by first matching native member; new pins stay separate until grouped locally. New Windows folder creation/rename/membership cannot be inferred from the export. Neither native Windows pin store nor policy is modified.

## Verification

Workspace: 207 passed, zero failed, 13 ignored. All-target Clippy exited 0.

Synthetic tests cover actual Start tile ordering, a 28-to-32 native add/reorder/unpin sequence, three known groups, independent dock, partial reads, exact identity collisions, local Pin/Unpin actions while native sync is pending and complete, persisted overrides, and raw shortcut identity surviving catalog changes. A separate opt-in Windows metadata test reads the supported native source into the same tile construction with a sanitized pin-only profile. It activates no foreground UI and changes no user's native pins.

Host probe: the current Windows 26H2 layout exported 33 entries, all 33 exact
launcher identities, with 24 visible tiles (three known groups, all 12 members).
All 27 saved Start identities matched; the native order had changed, and six
new native positions appeared. Native taskbar and effective custom dock both
contained five entries. The observed config hash was unchanged.

Interactive limitation: the visible user's Start or Explorer was not activated,
no actual native pin/unpin was sent, and this candidate was not installed.
The regression exercises the same Start action model/menu and rendered tiles.
