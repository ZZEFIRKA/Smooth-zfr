# Upstream 0.5.0 integration review

This is a non-release source checkpoint. Review combines Smooth-zfr 1.3.0
(`8bd81bc`), its verified stability work (`758937f`), project folders
(`de38f35`), and the completed portions of the interrupted working tree.
The resulting fork still uses its own product, updater, data and version
channel. Upstream `be7aef9..54532c4` (0.5.0 plus two follow-ups) was
reviewed commit by commit, not fast-forwarded. No native Start layout or
user profile is modified by this integration.

| Upstream | Review disposition |
| --- | --- |
| `1179883` | Whole-row settings switches, retaining focus and accessible hit targets. |
| `8f6d907` | Coverage respects click-through windows without treating ordinary fullscreen as transparent. |
| `76023b3` | One screenshot flight per accepted content identity. The sequence-only early-read skip is intentionally not imported: delayed rendering can defer a clipboard sequence advance. Explicit paste is unchanged. |
| `fd52037` | Debounced Start/app/Steam catalogue notifications; bounded rescan generation and lease outside hands-off/trial. |
| `9c714f1` | Preserve maximized-window bar recovery and the fork's fullscreen and Win+D routing; rearm an exact still-hidden monitor edge once its fullscreen coverage clears. |
| `27523e4` | Content-only transitions with focus/hover/capture invalidation instead of reusing stale controls. |
| `89d5f12` | Keep the active colour preview above the hidden bar. |
| `213743d` | Existing strict brightness identity/visibility lease retained. |
| `7815378` | Verified Chromium profile separation for eligible native Taskband pins: exact local Chrome/Edge/Brave executable and single explicit profile argument, read-only fresh proof for launch/ownership. Ambiguous profile windows stay running-only; no generic/elevated fallback or profile-specific drag. |
| `be32b30` | Retain stronger fork behavior: pointer motion never changes the keyboard Alt+Tab selection. |
| `eef4aaa` | Fractional quick timers and no negative-zero calculator display. |
| `7b3c5c0` | Explicit notification open uses an exact live lease and a bounded HTTP(S) URL only; otherwise focus its sender. |
| `3be4863` | IANA zones and bounded custom VTIMEZONE definitions; unsupported/ambiguous definitions fail closed. |
| `39a6305` | Windows 10 static glass fallback; retain fork tray artwork, sizes and groups. |
| `821fa33` | RRULE weekday filters and nominal/elapsed iCalendar DURATION, with malformed-input checks. |
| `e0c7cf4` | Keep Quick open under the explicitly chosen, verified tray menu without taking foreground from another window. |
| `ff61748` | Retain verified exact non-primary internal display identity. |
| `a144d15` | Bounded, cached GameConfigStore detection for non-Steam fullscreen games, without widening the Win-key hook policy. |
| `5629389` | Older system icon font fallback. |
| `abd1736` | Scoped SDR-content brightness for a verified active HDR external target; no nearest-display or DDC fallback on failure. |
| `11af355` | Profile results first, then Windows indexes of local fixed drives; current visible Start query and cancellation only. |
| `0744e16` | Preserve settings position/scroll while restyling, including fork layout options. |
| `1e4397c` | Optional middle-click close uses the captured app identity and current monitor scope. |
| `381f834` | Consistent app icon setting/normalization and geometry. |
| `044c390` | Window previews offer an exact live session's controls only; ambiguous/shared sources and replacement keys are refused. |
| `79a7ece` | Quick Sound links to the existing protected application mixer; no second volume-routing implementation. |
| `65247ff` | Opt-in logical-volume activity through read-only PDH; unknown is distinct from measured idle. No physical-disk IOCTL. |
| `a86c1df` | Floating panel measurement/placement share geometry; retain the fork's centred Start behavior. |
| `e0e661d` | Windows accent selection without replacing explicit custom colors. |
| `707a421` | Per-monitor task projection and preview/close/drop scope; process-wide End task not offered in monitor-local mode. |
| `b09a0ef` | Existing richer persistent tray groups and exact item identities retained, with a Quick Tray entry. |
| `4c2bc55` | Preserve the explicit right-click handoff; bounded detached bar left/double-click observation suppresses raise only for a freshly proved native popup. Unknown/custom menu behavior stays unchanged. |
| `4eb91c4` | Expose the verified Explorer Taskband only through Smooth's receiver; native pins remain read-only. |
| `42bcc18` | Integrated 0.5.0 sources; the fork's existing candidate version remains 1.4.0, not published. |
| `87022a4` | Omit upstream's binary-size claim: no new public executable was published. |
| `54532c4` | Bounded settle wait only for the exact prior owned update transaction and verified sibling identities. Preserve legacy or unowned files. |

## Validation and release boundary

Portable tests and the Windows cross-target typecheck are separate from
actual Windows runtime tests. Before release, run the Windows MSVC
workflow and use an isolated profile for offscreen and native fixtures.
Full-screen game behavior on multiple monitors, physical HDR monitors,
real browser profile launch, and actual disk activity need hardware/user
verification beyond synthetic checks. This checkpoint does not change
`main`, tags, public releases, updater assets, or the user's PC.


## Compatibility follow-up

The predecessor review source (`e0c49a96add7015412f7562802f3562b802e5c48`)
passed the standard hosted Windows MSVC all-target check and 613 default tests
with zero failures; 32 opt-in tests remained ignored.

This source adds exact fullscreen edge recovery, native detached-tray popup
observation with callback/version invalidation, and narrowly proven Chromium
profile pin ownership/launch. Profile aliases, changed/missing proof, unknown
pinned launchers and ambiguous windows are not guessed; unsupported ordinary
links and native tray menu shapes are not treated as verified profiles or
menus. Profile launch requires a confirmed non-elevated caller. Neutral
unresolved windows cannot become persistent pins or folders.

These follow-up sources require their own Windows-native gate. Synthetic
fixtures do not establish real browser, game, multi-monitor or native tray
behavior on the user's hardware. The candidate version and public release
remain unchanged.


## Regression follow-up

The compatibility source (`c1f9c42fc72e8a7e6d0e7a63c33224ed0cf5c545`)
passed the standard hosted Windows MSVC all-target check: 630 default tests,
zero failures and 32 opt-in tests ignored. Two source regressions were found
after that review and are addressed here:

- Preserve the legacy WirelessBattery badge's actual Status or detached
  headset-control identity, and retain ordinary inline Quick Tray activation.
  A stale full executable path/PID is not accepted as a legacy headset click.
  Current exact native popup proof still governs optional bar-raise suppression.
- Hosted Store/UWP task and search window activation retains both listed
  content PID and raw frame HWND PID in its bounded focus retries, including
  the original monitor-local lease. Ordinary raw-PID switcher activation and
  existing Chromium profile proof remain separate.

These targeted fixes have deterministic model fixtures and require a fresh
hosted Windows check. No real user headset, Store app, game, or multi-monitor
desktop has been tested by this review. No new public release or version.
