# Performance and controls: cumulative review checkpoint

Review-only continuation from `review/next-safety-and-interactions` (`6a73bd6`). The source commit `793ed384` has exactly the same tree (`afc05347baaa24f52c8af924de5592188aaa693b`) as the independently reviewed local merge `15ab4c2` and includes the separately verified Spotify source parent `ef1aa3e`. Commit metadata differs because the connector creates the public commit. Stable 1.2.0 and its release are unchanged.

## Changes
- Spotify: explicitly labeled local Windows per-app audio-session volume when a supported Spotify Connect volume target is unavailable; verified unique local-session/endpoint identity, fresh lease, measured readback, safe recovery after a confirmed zero write. Unverified/ambiguous targets stay read-only; no cross-provider replay or claim to control remote device volume.
- Idle: actual visible keyboard-layout control drives polling and cached labels; disabled native pin sources no longer cause periodic Taskband resolution or unused Start stamp reads. Explicit refresh, native-following and custom alias repair remain.
- Alt+Tab: exact gesture generation, release/cancel and stale-event rejection.
- Accessibility: detached tray groups have distinct generation/monitor/action identity, keyboard focus and semantic role-gated UIA; passive controls remain passive.
- Calendar: date-only versus midnight events, absolute UTC countdown, synthetic-safe source labels, exact removal target, and stricter local import helper validation.
- Inherited optional clock seconds, protected Start layout/pins, running app visibility, elevated-input recovery and Win+D behavior remain in the source. Stats interface-counter changes are separate.

## Gates
Cloud exact merged tree: **210 portable tests passed** (195 core, 6 malformed-input, 6 motion, 3 shapes); supplementary pure fixtures **37 assertions passed** (Spotify lease 9, provider 5, switch session 5, extracted switch machine/capture 18; 3 capture assertions also in core). Full Windows GNU workspace all-target type check passed (expected absent icon/resource warning). Independent merge review verified component files, shared action/role unions, and translation dictionaries.

Native Windows runtime, actual Spotify account/device behavior and desktop regression acceptance **remain pending**. Synthetic checks and a cross-target type check are not a Windows live test or CPU benchmark. No main/tag/release or installed app was changed.
