# Combined Astra experiments

This source-only candidate starts with the exact native-tested thirteenth ordinary
review checkpoint. It adds only the separately reviewed GPU, vertical and
touchscreen changes. The independent Windows platform diagnostics are not
included. No production release, upgrade, installer or profile migration is
implied.

All three experiments are unused by an ordinary existing profile. GPU is an
explicitly added island; providers are not opened for an unrequested, hidden or
retired lease. Touchscreen handling is opt-in. Left or Right is an explicit
per-screen or shared configuration; a side that cannot fit all fixed controls
uses the previous horizontal arrangement without editing the saved preference.
An older binary must reject a profile containing new GPU or side information
rather than remove it. Only a reviewed typed touch preference may be ignored
by older code, with the original raw profile still backed up by rollback.

The combined path retains exact owner/scene receipts when geometry changes.
An upright screen-edge hit projects to its actual row in both click maps; a
vertical bar measures and paints ordinary metrics in their full mode. The same
admitted floating viewport drives size, painted controls and later scroll
rendering. A constrained keyboard cannot create usable room beneath its
reported bounds; an insufficiently visible editor retains its draft, not
command authority. Native mouse modifiers never appear in direct touch replay.
The existing Spotify and Sound renderer/transport semantics are unchanged.
A withdrawn native media receipt still retires only native media. Start keeps
its saved optional size and placement; explicit anchors use the actual
admitted side, and a docked keyboard uses the constrained safe placement.
Side or blocked editor retirement withdraws affected group brightness and
Recent receipts; a rebuilt display cannot keep an earlier key-feedback cue.
Hibernate and the session-only disk Activity selection retain their exact
original source requirements. An affected side or obstructed keyboard viewport
retires the old power or disk Settings control without admitting a replacement
action. No experimental state is included in portable settings export.

Synthetic Windows testing does not verify physical AppBar ownership, mixed
DPI repositioning, real Windows touch/IME, hybrid GPU wake or provider counter
availability. Test these separately in ordinary and fullscreen/elevated
scenarios on Windows x64, with a disposable profile. Windows 10 compatibility
has its own diagnostic gate; neither this branch nor that gate grants native
Win10/installer support.
