# Development checkpoint: desktop and device batteries

This is a review branch based on released 1.1.4 (8d69d180). Source merge 4a1c62e combines Show Desktop checkpoint 83c62b3, radio battery backend 6ad1c373 and UI cf272a7. It does not change the public executable or release version.

- Fresh stack-aware fullscreen coverage and native reversible Show Desktop, plus narrow invisible corner. See SHOW-DESKTOP-REVIEW.md for the old live repro and private fixtures; real game/corner acceptance is still pending.
- Shared device battery selector for Bluetooth and supported wireless USB/receiver telemetry. Valid, available readings only; approximate values marked as estimates; no claim every 2.4 GHz accessory exposes its charge. Independent controlled G703 C090 direct charging connection reported approximately 100%, C539 receiver did not respond while cable attached. No actual wireless receiver acceptance or other hardware support is inferred.

Exact intermediate Windows all-target check and workspace tests (fast profile): 249 passed, 0 failed, 16 ignored. Fast executable build succeeded (6863360 bytes, SHA-256 83369ECBC60AE17C806AAB1EC808E55D118703C6908A78F4A6DC1B11CC45395C). No installed program or daily profile changes.

Pending: reviewed Start last-good cache/policy3 migration, final combined full/native/offscreen tests, actual user-assisted Win+D and corner acceptance. Do not merge main or publish this checkpoint as a stable release.
