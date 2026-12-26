# Native tray popup observation

Review checkpoint only, after the 0.5.0 integration. Extends **detached bar
tray icons and the rendered legacy WirelessBattery headset badge** with a limited part of upstream `4c2bc55`'s left/double-click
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

The legacy WirelessBattery badge is a movable **control**, not a native icon
pinned into its group. Its prior detached click was rejected by the group-only
guard. The current visible Status or detached control marker, exact live
fallback selection (no pinned measured-device badge), actual rendered
rectangle, stable native callback identity and monitor/group generation now
share one guard. Measured Bluetooth/radio controls, ordinary application pins,
dragging the control, its right-click bar menu and Quick Tray closing behavior
are unchanged. Native live validation still required.

A real expanded Quick Tray may use Slot::Bar(Status) with floating panels
disabled; its actual panel/surface/rectangle is recognised as ordinary Quick
Tray (including unknown pin keys), never as a resting-bar native-popup
source. Only the exact legacy control:headset marker gets the extra Status
binding. For that legacy badge only, the cached WirelessBattery path must
still equal the actual full executable path of the live callback PID before
dispatch and each popup observation. The final callback dispatch checks
PID/path again, refusing a changed owner PID or a different executable rather than
trusting the cache or the executable basename. No new focus/IPC behavior.
