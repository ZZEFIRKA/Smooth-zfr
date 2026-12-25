# Windows shell visibility and fullscreen switching

Checkpoint based on `v1.1.2` (`a4a10a1`). No version bump, installer changes or changes to the separate Start-pins checkpoint.

- Explorer's primary and secondary taskbars are rehidden on the window-event thread, without the old shared debounce or waiting for a Smooth frame. A bounded rescan catches missed events and runs even while fullscreen focus is changing. Only genuine Explorer taskbar windows are affected. Disable/quit revokes in-process takeover first; crash recovery and external `--restore` keep using the saved original state.
- Bare left/right Win queues the mask and matching release in one ordered batch before invoking Smooth Start. If Windows refuses that batch, the physical release stays native instead of opening both menus or leaving Win down. Normal Windows shortcuts, including game-mode combinations, are preserved.
- Game mode hides input only on a covered monitor, not on the visible dock of another monitor. An explicit app/window action can hand off focus from fullscreen; its input-empty focus holder remains available until the handoff ends. Async restore and activation are checked and retried briefly for the requested target only; a different foreground app cancels the request. New launches ignore unrelated windows and verify the app identity.

## Review checks

Run `cargo check --workspace --all-targets --locked` and `cargo test --workspace --locked`. For native taskbar primitives on an unswitched, disposable desktop, also run:

```text
cargo test -p smooth-platform taskbar::tests::native_cover_hides_two_fixture_bars_and_respects_external_restore -- --ignored --exact
```

The native fixture exercises repeated two-window show/hide, a foreign window, pending ownership, and removal of the recovery marker without touching Explorer, the input desktop, installed Smooth or user settings. Keyboard tests cover rapid bare taps, paired releases, shortcuts and failed input injection. Fullscreen tests cover monitor-local input and strict launch identity/foreground provenance. A live end-to-end reproduction with the user's active game, elevated targets and exclusive fullscreen is not established by these tests; Windows can deny foreground handoff or keyboard injection.
