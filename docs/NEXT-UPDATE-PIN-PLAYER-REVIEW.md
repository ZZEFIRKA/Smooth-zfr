# Update, pinned apps and adaptive player — review checkpoint

This is a source-only review branch on released Smooth-zfr 1.3.0, `8bd81bc85d30b44b06e7a97cec7a573d86ce3e79`. The exact source tree `051973b66b1ae26d1a20bfe11e3dd5ec6f4bdbf2` is independently reviewed; local merge `2123470fede1372ff2669f8697e3b484a3ffa204`, source-equivalent remote commit `b7cebfdbf026cecb6fb78329a9e50a0c66870058`. It incorporates the previous reviewed sixth source `13c002fe2655ea463eab469455cc64af48c547ca` without changing the 1.3.0 version, changelog, existing features or release asset.

- **Updater:** recover a proved previous executable from a temporary vacant canonical path only while the same parent is still alive, with bounded retry, strict ledger reads, no-replace file ownership checks and serialization against cleanup. This is not a crash/power-loss repair or a retroactive fix for a distributed updater.
- **Pins/settings:** save explicit pin changes promptly; retain failed writes as pending, retry, display localized status and make a bounded best-effort flush on normal exit. Do not begin an update with outstanding unsaved config. Existing first-write and owned-data startup safeguards remain.
- **Player:** one shared layout drives rendering and wheel hit geometry, restoring nonzero Spotify volume and transport targets on narrow/high-DPI windows and a queue row on short screens. Wide geometry and exact provider/track bindings remain; no Spotify-account action.

Independent component gates: runtime pin-save `a1deee1`, 220 portable tests and real permission-denial red→green retry; adaptive player `442a2b5`, three actual portable production-geometry tests; updater `26e291c`, five portable policy tests and two legacy red fixtures. These are component results, not a newly executed combined suite. Fresh merge review preserved both parents' intended changes, locale union (981 RU / 719 PL keys) and all remaining 1.3.0 files. Repeated cloud re-provisioning prevented a further merged portable build.

At publication the combined Windows-native build/default tests and separate isolated synthetic player renderer probe are pending. Earlier native results belong to earlier checkpoints. No actual update, game, account, hardware or user desktop operation was performed. No release, installed binary, main or tag change.

## Native compile follow-up

The first isolated [Windows-native run](https://github.com/ZZEFIRKA/Smooth-zfr/actions/runs/51877470442) failed the all-targets compile with Rust E0308 in `update.rs:525`: an inner trailing semicolon converted the intended recovery error to `()`. The one-line successor returns the intended `Err(recovery_error())` value. Both default tests and the synthetic offscreen fixture were skipped on that run; a new independently reviewed isolated CI run is required. No live action or release was performed.
