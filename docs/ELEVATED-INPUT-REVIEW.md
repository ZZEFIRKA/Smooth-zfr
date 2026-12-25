# Elevated-game input review

## Reproduced cause

On Windows 11 with an actual elevated fullscreen Arknights client, 1.1.3's medium-integrity keyboard hook received no real Windows-key event at all. A controlled, Win-only observer measured normal Smooth key masking outside the high-integrity game, and the native Start panel instead opened from the game. The second-monitor overlay remained visible and received pointer interaction, but the elevated game retained foreground focus. Another retry/debounce alone cannot fix these paths.

## Design

- Keep the normal Smooth interface, app launcher, data, updater and installer at the user's normal integrity. The default-on administrator compatibility setting requests standard UAC consent once per session when an actually elevated foreground app is detected. Decline leaves the medium shell running; an explicit settings retry is available. No login task, service, UAC-policy change or UIAccess bypass.
- The limited helper takes Win-key ownership only after an authenticated parent handshake; it receives real physical key gestures, preserves native combinations, and ignores externally injected input. It never launches programs or reads the user's configuration. Its lifetime is bound to that of the verified parent. The parent-owned input surface may request narrow foreground handoff tied to that recent real action; arbitrary target windows are not a privileged endpoint.
- The second-monitor pointer path activates the Smooth input HWND only for an actual eligible app-opening or Start click. Hover, passive controls and context actions remain non-activating; cancellation returns the borrowed foreground only if that exact input HWND still owns it.
- If UAC is declined or Windows denies a permitted operation, the native Windows path remains available; no stuck physical modifier and no repeated foreground claims.

## Live acceptance

With consent, run a disposable real-shell candidate and its isolated profile, let the user approve UAC and return to their existing game. Confirm that a physical Win press brings the Smooth Start surface to actual keyboard focus (not merely drawing it), and that clicking an app on the second monitor gives the selected ordinary application foreground. Then verify normal shortcuts and prompt/refusal/exit recovery. No typed text is recorded. Optional `SMOOTH_SHELL_TRACE` writes bounded numeric shell status to a newly created file only; it is off by default and does not log other keystrokes, titles or paths.

Result on the affected Windows host with candidate `ad0ed24`: the consented helper ran at high integrity and the GUI remained at medium integrity. Four observed physical Win cycles gave Smooth Start actual keyboard foreground and returned it to the high-integrity game; no native Start/Search foreground appeared in those cycles. Seven second-monitor selections gave the requested ordinary windows foreground. The user confirmed both corrections. The helper, GUI and recovery guard all exited; the original executable and config matched their previous bytes after restart. Ordinary native-shortcut preservation and malformed/unauthorized IPC are additionally covered by automated tests, not a claim about every third-party hook or game.
