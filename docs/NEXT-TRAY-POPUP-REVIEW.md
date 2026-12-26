# Native tray popup observation

Review checkpoint only, after the 0.5.0 integration. Extends **detached bar
tray icons** with a limited part of upstream `4c2bc55`'s left/double-click
menu behavior.

- A click binds the currently rendered group's monitor, input window, full
  group generation, stable icon key, callback window/UID, message/version and
  live owner PID. A changed callback message or SETVERSION publishes and
  invalidates the old group/action lease even with identical artwork.
  Double clicks cannot cross any of those identities. This compares the
  current received tray snapshot and live native owner; it is not an atomic
  acknowledgment of a concurrent registration change on the receiver thread.
  Ordinary Quick Tray activation and right-click handoff keep their existing
  behavior. Failed callback dispatch arms neither a second-click latch nor a
  successful tray-toggle record; hands-off fixtures do not send callbacks.
- Read-only Win32 `GetGUIThreadInfo` must show a known idle callback thread
  before the successfully queued/sent tray notification, then a native popup
  owned by that **exact** callback HWND and foreground thread. Process/thread
  creation times must still match. Only a fresh proof can suppress the ordinary
  raise of that monitor's bar. Unknown state, ordinary app activation, a
  pre-existing menu, a system menu, another owner, a stale group or a changed
  monitor does not suppress it. The unconfirmed observation expires after
  one second; proven state is rechecked and cancelled on loss.
- No lowering/hiding, extra native focus change, input hook, registry write,
  tray pin migration, or user profile operation. Custom Electron/Steam menus,
  menus owned by a different native window, and unsupported GUI observations
  remain unchanged instead of being inferred from ordinary app activation.

Pure model tests include all-negative provenance, expiry and terminal loss.
Windows runtime evidence is still required: two separate tray groups/monitors,
normal app activation, Win32 left/double menu opening and dismissal, no overlap
or foreground theft. This checkpoint does not test a real tray icon or
publish an update.
