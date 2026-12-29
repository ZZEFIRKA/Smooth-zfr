# Optional grouped-app preview

The default taskbar button still follows the existing next-window behavior.
Opt in under Bar settings to show the existing exact same-app window list for
a multi-window button. Pins, app order, window membership, Alt+Tab and physical
modifier routes are unchanged.

Each displayed preview binds its current owner, window, monitor and lifetime.
Close, activation, drag and OLE restoration must still match that receipt.
Unknown identity or a retired source makes the row unavailable; it never
falls through to an unproved HWND. This also applies to legacy hover preview
rows, so protected or inaccessible windows may be unavailable from that view.
No new hook, provider poll, persistence or elevation route is introduced.

Synthetic tests do not verify physical fullscreen/elevated windows or mixed-DPI
OLE behavior. The optional control has no installer or release in this review.
