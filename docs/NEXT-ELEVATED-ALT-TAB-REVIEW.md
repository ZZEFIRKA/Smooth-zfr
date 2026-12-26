# Elevated Alt+Tab review

Baseline: `789b324` (782 Windows-default tests passed). Source-only successor for the reported second Alt+Tab opening Windows' switcher after visiting an elevated app.

- Use the physical low-level event's Alt context and observed modifier sides when asynchronous state is unavailable. Keep one native-or-Smooth route for each gesture, pair consumed Tab releases, dismiss an ambiguous old Alt before a fresh context-free press, and do not let injected input complete the physical selection. A refused initial capture stays native.
- Bind the switcher's origin, selected HWND/PID and actual foreground holder to its gesture. A newer physical gesture retires stale focus retries and compatibility borrowing; an own-only gesture keeps its actual input monitor.
- No new elevated broker command, synthetic replay path, game-mode interception, or permissions change. Exact keyboard/focus fixtures cover repeated and rapid gestures, missing Alt releases, dual modifiers, policy revocation, stale holder and monitor transitions.

Review gate: pinned Windows MSVC all-target check and default suite pending. Actual elevated-app/Arknights repeated Alt+Tab still needs a user's native desktop test; this change cannot guarantee interception if Windows does not deliver the physical hook record.
