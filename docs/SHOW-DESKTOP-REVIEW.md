# Show Desktop review

## User-facing requirements
A narrow, invisible target at the outer right of each enabled taskbar spans its actual taskbar height and toggles Windows Show Desktop for the whole desktop. A second click restores the previous native window set. Top-mounted bars use the top-right edge. Full-screen and auto-hidden bars preserve their existing visibility policy; no new bar is created on a disabled monitor.

## Observed cause
On the actual host with the installed 1.1.3 build, user-operated Win+D while Arknights (UnityWndClass) was fullscreen caused foreground to switch to genuine Explorer Progman. Smooth's render HWND remained hidden and its input region stayed empty until another application became foreground. Both HWNDs stayed noniconic/uncloaked. The old code treated the first *catalogued* application on each monitor as covering the desktop, including a fullscreen application beneath the raised native desktop. Explorer's native desktop was absent from this catalogue. WinEvent foreground handling also returned after updating its position watcher rather than reporting a list change.

## Repair and verification
- Fresh stack ranks exclude apps beneath the genuine desktop (GetShellWindow or shell-owned WorkerW hosting SHELLDLL_DefView) only from visibility/coverage decisions. The apps and their identities remain in task/dock catalogues. Foreground changes schedule a list/coverage refresh; pseudo/minimized windows are not fullscreen.
- Native show state is reconciled for owned Smooth overlay windows only according to scene/animation/game policy. Nonactivating restore is used; no uncloak, arbitrary HWND restoration, keyboard injection or app focus steal.
- Hit target is 6 interface units wide and aligned to the full reserved edge strip, with the exact rounded physical DPI boundary. It accepts normal left-click only, with a bounded movement; active menu, neighbouring content, fullscreen and hidden edge are not hijacked. The native IShellDispatch4::ToggleDesktop call is serialized on a separate bounded worker, preserving Shell's own reversible window history.
- Optional shell diagnostics record only numeric coverage changes and native toggle outcomes.
- Native before/after test should include actual elevated fullscreen game -> desktop, repeated native Win+D, and left-click of the corner twice with visible windows on both monitors and a previously minimized window. Verify no hidden native taskbar/foreground theft, restoration, autohide/fullscreen and old elevation/pin behavior.

## Checkpoint test results (not a release)

Source and fixture commit: 7052b219f0ff76420d133dcc65c3cc4766d0f7b6. Production logic is unchanged from e7763032.

- Exact Windows workspace: 237 passed, 0 failed, 15 ignored; all-target check and Clippy exited 0 (style warnings only). An independent exact archive also passed the native fixture, desktop rank and DPI/geometry regressions.
- Explicitly run on private, unswitched Windows desktops: production render/input overlay pair fixture restored two sets of hidden/iconic HWNDs with original positions, regions and style, no focus change; unrelated fixture windows untouched. Existing native two-bar ownership/recovery fixture also passed. Actual `--try` and `--quit` on a separate private profile/desktop exposed one Smooth host and four overlay HWNDs and exited 0 without switching the launcher's desktop.
- Unpublished fast-profile x64 candidate built successfully. 6,699,008 bytes; version metadata remains 1.1.4. SHA-256 0A67900BAD406D6054C0BDE7246818750ACFE31BA38E7B6C23358CB263018CCF.
- The old bug was directly observed on the user's prior installed game/Windows session; candidate behavior has **not** yet been demonstrated in that live fullscreen game. Do not promote to main or mark interactive acceptance complete solely from the private fixtures. Repeat the real Win+D and corner toggle/restoration with user participation before a stable release.

## Live 5aec175 acceptance correction

Actual Win+D from the elevated fullscreen game was successful: the authentic Progman desktop moved to rank 32 and coverage cleared in 47 ms. Both bars were visible after the desktop transition. The corner itself was **RED**: more than twenty real corner presses/releases reached the old COM call (HRESULT success), but foreground and desktop stacking did not change. The user explicitly confirmed neither click performed Show Desktop. Independent 75 ms observations covered two click pairs and showed the same ordinary foreground/desktop rank and exposed anchor windows. Do not treat COM return codes as proof.

The successor uses the documented native Win+D shortcut, only as the equivalent of an explicit corner click, with the fixed sequence and cleanup in keys.rs. It never keeps a minimize/restore list, writes Explorer state, uses the elevated input helper to inject a command, or retries a toggle automatically. An ordinary or desktop foreground is left alone; only a real click on an enabled bar can borrow medium foreground from an otherwise unreachable elevated app. The guard checks unchanged foreground, same-session/equal-or-lower integrity and no physical keys held. Partial injection is cleaned up without replaying the shortcut. The corrected corner must be verified with two deliberately spaced physical clicks and actual desktop/restore state, separately from native Win+D.

## Corrected live acceptance, source 19e79d1

The same Windows host was tested twice under explicit interactive consent. In the corrected candidate, real corner click one changed the ordinary foreground to the genuine desktop after the fixed native shortcut was accepted; an independent 75 ms observer saw the desktop raised, both monitor anchor windows behind/minimized, both Smooth bars visible/noniconic and both original native bars hidden. The separately spaced second click restored the same original foreground and both anchor windows without losing the Smooth bars. Additional full cycles also succeeded. Ordinary and desktop clicks stayed passive. Mixed-key/unstable-foreground guards correctly declined unrelated extra gestures rather than injecting a shortcut. The user specifically confirmed both clicks and the corrected behavior. The prior native Win+D-from-elevated-fullscreen desktop coverage transition was independently distinguished from the rejected COM prototype.

The temporary candidate's exact original installed 1.1.4 executable and daily profile were preserved, and all candidate/helper/guard processes exited gracefully before the original shell was restarted. No live user settings were migrated by this trial.
