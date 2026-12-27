# 1.5 controls and player review

Based on the exact preceding review source `f9c76bc4`, whose pinned Windows MSVC all-target check and default suite passed (829 tests, 35 ignored). This candidate changes source only, not the released version, main, installer or release documentation. Its own native checks and real hardware acceptance are still pending.

- Spotify: keep genuine native/Connect player data warm only for an actually visible composed media consumer, renew source authority on Music open, and separate background player reads from explicit library/queue navigation. No account setup, external launch or fallback transport write.
- Sound: compact current output and microphone selectors; ordinary app volume remains visible, optional per-app routing controls default off, without changing saved Windows routes.
- Batteries: multiple saved exact device identities with reported/unknown values, bounded bar display and full list in Bluetooth/settings; migrate old single pin, never infer percentage or combine unrelated devices.
- Shortcuts: optional local physical Ctrl+Shift panel bindings; preserve Windows defaults, reserved combinations, existing permissions and native elevated/fullscreen behavior. No helper expansion or synthetic replay.
- Tray: create local icons only on observed registration; exact GUID or legacy HWND/UID updates, positive native lifetime retirement, forward unknown requests without inventing success. No app-name/image filter, and no claimed Task Manager native trace.

Separate component notes retain the precise limitations. All new regression fixtures are synthetic; no user Spotify account, real Bluetooth/audio devices, clipboard, or Windows desktop session was used.
