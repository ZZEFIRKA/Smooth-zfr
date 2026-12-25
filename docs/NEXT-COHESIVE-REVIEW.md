# Cohesive stability checkpoint after 1.2.0

**Review source only.** Released main and v1.2.0 remain at `954dc75b7c93e2092b235a559bdddd32dce00157`. No version bump, binary release, update publication, OS settings or user profile change.

## Scope

- Alt+Tab selection and window identity remain stable through filtering/closure; stale visualizer and AI-quota samples expire instead of showing invented values. Calculator locale, calendar time and verification-code parsing are stricter. Scrollable pages have a dedicated draggable scrollbar.
- External drag data is read only for an enabled, explicit Stash destination; other regions allow at most deliberate hover. The native Show Desktop corner remains a left-click action, not a drop zone.
- Compact/high-DPI Settings, Start and search keep all actions reachable. Optional HeadsetControl battery support requires an explicitly selected, verified official portable file and approval, is revocable, and never auto-installs or executes in trial/diagnostic mode.
- Bluetooth battery identities reject conflicting/duplicate weaker reports. Wi-Fi connection attempts preserve saved profiles and confirm negotiated mode; audio routing reports partial rollback failures.
- Updater respects HTTP rate limits/caches, keeps failed versions quarantined, verifies asset identity and bounded version output, and uses owned-file/PID/creation proofs for handover and rollback. Trial/diagnostic copies cannot check, fetch, replace or clean updater state.

The tested 1.2.0 Win+D shortcut, fullscreen shell helper, native Start migration/editor and ordinary running/unpin semantics are preserved. Codex API research is excluded.

## Provenance and verification

Exact reviewed contributor tips: [stability and drag](DRAG-STASH-REVIEW.md) `c5e40449`, [network/audio](PLATFORM-BATTERY-WIFI-SAFETY.md) `a7b35b08`, [UI/receivers](NEXT-UI-RECEIVERS-REVIEW.md) `6fe84f31`, [updater](UPDATE-RESILIENCE-REVIEW.md) `35b76dfb`. All four lineages are parents of the cloud source commit.

The Windows merge source `5c8ccc21880a3261a118c4973abfdd21aa09123f` was recovered cryptographically in cloud, including all six original merge objects. GitHub connector commit `4a68e7129f45a8486eb3febd2100ea8dba42c2a8` has different commit metadata/merge topology but the exact same verified source tree `2a9df1ff510dc6465c35c0b73c890885b389b731`. Only this review note follows that source tree. RU/PL dictionaries retain 917/655 unique keys with complete RU coverage of PL.

- Independent immutable merged-source review passed. On Windows, exact `5c8ccc2` passed `cargo check --workspace --all-targets --locked --offline --profile fast` before the PC disconnected.
- On Linux with Rust 1.90.0, `cargo test --locked -p smooth-core -p smooth-motion -p smooth-shapes -- --test-threads=1` passed **146 tests, 0 failures**.
- On cloud Windows GNU target, `cargo check --workspace --all-targets --target x86_64-pc-windows-gnu --locked -j2` passed. No Windows binary or native launch is implied; the resource compiler is unavailable (no icon warning).
- Contributor-specific native/test gates are documented in their individual reviews; do not sum overlapping test suites.

**Remaining combined native gate:** run the full Windows workspace tests, Clippy and build; isolated native taskbar/Show Desktop, read-only Start import, offscreen scrollbar/Stash/compact Settings/Start/search/locale/consent renderers, synthetic COM drop and locked staged version probes. The PC disconnected before the combined Windows test run completed. No actual new Wi-Fi connection, audio routing, external headset command, live updater handover or physical input experiment was performed on the user's daily shell. A later release requires those appropriate gates, not merely this source checkpoint.
