# Safety and interaction checkpoint

**Review source only.** The previous [cohesive checkpoint](NEXT-COHESIVE-REVIEW.md) is the base. Released main and v1.2.0 remain at 954dc75. This milestone does not publish a binary, change the version, or install/update Smooth.

## Changes

- **Clock:** optional Show seconds in General > Clock, off by default. Current wall clock obeys the 12/24-hour choice, updates only while a real applicable rendered clock is visible, and stops ticking when hidden. Calendar event times keep minute precision.
- **Calendar:** coalesced subscription sync, source-identity and freshness checks, last complete snapshot on incomplete/error results, and timezone/DST-aware event interpretation.
- **Search/clipboard:** exact rendered command/target binding for pointer, keyboard and accessibility; stale search results, menu and clipboard item actions cannot redirect to a new item. Login-code offers are temporary and source-aware; revocation purges native offers, not tray/manual clipboard history. Clipboard captures are bounded and obsolete requests rejected.
- **Devices/network:** brightness commands and Wi-Fi actions use exact visible device/adapter/SSID/prompt identity; old queued actions do not control a replaced target. WLAN scanning is asynchronous, bounded/coalesced, reports fresh/unknown/failed state, and disables stale actions without overwriting saved connection profiles.
- **Recovery/notifications:** taskbar crash watcher verifies parent generation, arms recovery before takeover, claims the original instance slot before bounded restore, and never initiates new recovery against a replacement owner. Explicit Windows notification denial revokes cached native notes/faces/toasts/codes; old grant's queued actions and icon results are rejected, even on same-path regrant, while restored empty access and existing raw backlog remain truthful.

See [clock](CLOCK-SECONDS-REVIEW.md), [calendar](CALENDAR-SYNC-REVIEW.md), [search](SEARCH-ACTION-IDENTITY-REVIEW.md), [clipboard](CLIPBOARD-PRIVACY-REVIEW.md), [brightness](BRIGHTNESS-TARGET-SAFETY.md), [Wi-Fi](WIFI-SCAN-FRESHNESS.md), [Guard](GUARD-RECOVERY-SAFETY.md), and [notification access](NOTIFICATION-ACCESS-REVIEW.md) for the component evidence.

## Provenance and gate

Exact local merged source d5147220ceaa95528d783b52d870a82a9fec40da, tree 9ee2cf7ebf57839778ee3a670263619f6c532599. Connector source commit b31bcc3474a5c0cb4e33d076f2ba3b56b4834bd8 has different commit metadata/topology but identical verified source tree. Public parent lineages: prior cohesive f0e403a, brightness 0085dd0, search 10426a6, calendar c242194, clock a248e54 (tree-identical to 3b1e7af). Local reviewed WLAN/OTP integrated c93c548, Guard/notification 5240830, and final integration are preserved in a verified private Git bundle, not substituted with unreviewed changes. This note alone follows the source tree.

- Independent merged-source review: green; preserved release 1.2.0 Win+D, running/unpin, native Start and elevated helper behavior. RU/PL dictionaries unique and complete for the existing Polish keys.
- Linux Rust 1.90.0: **190 portable tests passed, 0 failures** (175 core, 6 garbage, 6 motion, 3 shapes), including red-to-green recovery, notification access, calendar, clock, clipboard, search and freshness cases.
- Cloud Windows GNU target: full workspace/all-targets locked typecheck passed. Only the absent resource compiler/icon warning; no native binary or live Windows test implied. Native synthetic tests for exact activation/provider identity, recovery slot/ready event, old-grant face result and actual rendered clock visibility compile but have not run here.
- Remaining acceptance: full native Windows workspace tests/Clippy/build, isolated Win32/OLE/renderer and DPI tests, observed real driver/audio/WLAN/brightness/permission behavior or authorized live shell/update checks. No real private notification, clipboard, credential, equipment setting, daily profile or input was accessed by the cloud review. Stats and Spotify work are separate future checkpoints.
