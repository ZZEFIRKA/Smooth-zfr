# Portable settings bundle v1 (review candidate)

A privacy-preserving adaptation of the upstream 0.7.1 settings transfer.
It is not a copy or backup of config.toml and does not reload raw TOML.
Existing SZ1/SZ2 and local saved themes/workspaces remain unchanged.

Selected groups:
- Visual appearance: a strict existing SZ2 code only (no font).
- Global bar geometry, existing relative built-in island order. Source-only
  islands are ignored; target-only islands and all local tray-group slots
  keep their existing position. No per-monitor identities/options, dynamic
  Status/battery order, widget membership, autohide or reservation is copied.
- UI formatting only: language, scale, date/time/calendar-week formatting,
  temperature units/display, slider labels and visibility of the existing
  advanced sound-routing controls. Actual app routes are never copied.

The bounded JSON envelope rejects unknown fields, duplicates, unknown format
versions, invalid values, malformed or oversized inputs and raw profiles.
The selected sections can be narrowed before the typed preview is made.
Preview is pure: it exposes the sanitized before/after fields and the number
of source-only islands that remain disabled. Apply requires a nonzero exact
current settings revision and the same selected baseline; it modifies only
the explicitly allowed keys, without loading a profile or calling global
normalization. A reverse preview is available only against the exact
applied state at a newer revision.

No names, arbitrary text, paths, calendar URLs, account/provider data, app
IDs, monitor/device IDs, privileges, hotkeys, wallpaper files, local theme
names, workspace names, pin/unpin history, or permission settings enter the
file.

Appearance → Portable settings file presents explicit Export and Import.
Export generates only the allowlisted bytes and creates a new local JSON file
chosen in the Windows dialog; it never replaces an existing file. Import
reads one explicitly chosen ordinary JSON file through a bounded reader. It
rejects mapped network drives, UNC/device paths, ADS, directory/file reparse
points and aliases; ancestor handles are inspected and retained without
write/delete sharing, and the final OS file handle must resolve to the chosen
path before content access. Dialogs run in an isolated STA, with exact
same-process owner check. Chosen paths are neither stored nor logged.

A valid import becomes an unreviewed ephemeral draft, never an automatically
loaded profile. The user can exclude any present group, and must explicitly
Review then Apply the same visible current Appearance card. Preview lists
the sanitized changes and omitted widget count. Closing or switching views,
configuration/workspace/display changes, and stale control stamps retire
apply/undo authority. A retained draft can be reviewed again; a cancelled or
invalid new file choice cannot leave an older preview armed. The actual
normalization is preflighted on a clone and refused on any unexpected
additional change. Normal transactional config persistence follows only
the explicit Apply; Undo is offered only on observed write success at the
new exact revision.

The same card separately offers an explicit default-Appearance preview: only
the SZ2 palette and visual effects, never font, geometry, widgets or saved
themes. Nothing resets without review and Apply, and the same exact Undo
can reverse the saved change.

No automatic import/reset, profile backup/restore, remote fetching, or actual
device/account integration. A failed new-file write may leave an incomplete
new file; no unsafe textual-path deletion or overwrite cleanup occurs.
The file dialog and profile validation use normal local Windows filesystem
semantics rather than a proof against a hostile kernel/filesystem provider.

Source review and the synthetic portable model tests validate structure and
noninterference, not native modal behavior, real live profile/multi-monitor
placement or file picker acceptance. Verify those on a disposable Windows
profile, including mixed DPI, view closure during dialog, new/existing
filename, inaccessible/invalid/too-large JSON, aliases and local reparse
points, configuration save failure, imported layout changes, and physical
review/apply/undo before publication. No existing public release is changed.
