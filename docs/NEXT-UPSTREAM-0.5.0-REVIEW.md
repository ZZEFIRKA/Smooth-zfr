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
| `9c714f1` | Preserve maximized-window bar recovery and the fork's fullscreen and Win+D routing. |
| `27523e4` | Content-only transitions with focus/hover/capture invalidation instead of reusing stale controls. |
| `89d5f12` | Keep the active colour preview above the hidden bar. |
| `213743d` | Existing strict brightness identity/visibility lease retained. |
| `7815378` | Deferred as a separate task: strict Chromium profile proof has isolated tests but is not wired into the taskbar yet. Existing pin IDs and launch behavior stay intact. |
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
| `4c2bc55` | Verified native right-click menu handoff only. Left-click behavior stays unchanged because a normal app activation is not proof of a context menu. |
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
