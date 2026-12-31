# Stable rollback

Settings → About → Return to an earlier stable version is separate from the
existing local Dev switch. The first compatible pair is the published standard
Windows x64 1.9.2 → 1.8.3, contingent on an eligible published binary. Tag-only, draft, prerelease, local preview, portable,
Dev, diagnostics, and Files-enabled binaries are not eligible. No version
is downloaded or installed merely because it appears on GitHub.

The running binary must equal the current tag's published GitHub asset, and
the previous version must match the pinned official release, asset ID, byte
count and SHA-256. The 1.8.3 pin was checked against release [500361276](https://github.com/ZZEFIRKA/Smooth-zfr/releases/tag/v1.8.3),
the published checksums, and the [provenance-producing workflow](https://github.com/ZZEFIRKA/Smooth-zfr/actions/runs/52225034876)
for source a296e11fce60621751fd75f61d91586f23d10f18. Runtime uses that exact
digest as its trust anchor rather than accepting a new attestation or
same-tag replacement. Older targets require separate review of profile and
handover compatibility before they can be offered. This does not claim
online Sigstore verification.

The visible version pair needs explicit confirmation. Smooth proves the
release again, validates PE architecture, size, hash and `--version`, and
uses the existing exact file-object swap, normal quit and watcher. Before the
older copy starts, it saves a create-only local `config.before-rollback-*.toml`
snapshot beside the profile. It does not import, reset or overwrite settings.
The existing auto-update setting is unchanged; the legacy updater's exact
version quarantine prevents immediate automatic reinstall of the version
just left, while future versions may still install normally. The existing
watcher restores the verified departing executable on launch failure. If a
newer field cannot be used by the earlier app, the saved raw profile still
contains it; this does not promise that arbitrary later profiles can be
downgraded or that all their fields are supported by old builds.

Verify on a disposable standard Windows x64 install only, never on a user's
Files-enabled copy. Test accepting/canceling, stale confirmation, malformed
profile, stale metadata, renamed or tag-only asset, candidate launch failure,
and normal autostart with both auto-update preferences. Synthetic fixtures
do not launch a live updater or touch a user's installed profile.

## 1.8.3 profile compatibility

| Store | Check before offering, during approval, and after normal quit |
| --- | --- |
| `config.toml` | Typed TOML with no lost values. Reviewed additive date, same-screen switcher, slider-label and Win+X options remain in the raw backup and are unavailable in 1.8.3. |
| To-dos, events, hidden events, clipboard, usage, screen time, timer | Exact 1.8.3 plain JSON types and value retention; no defaulting malformed or incompatible data. A sealed clipboard store from the rejected 1.9.0 is a blocker, not a request to decrypt or delete it. |
| Calendar reminder ledger, note preferences, resume list | Bounded original JSON structures; no guessing or rewrite on failure. |
| Note bodies, clipboard images, Spotify credentials and caches | Same readers and format in this compatible pair; no content scan, decryption, migration, or modification in the rollback flow. Check the Notes root is local and not a reparse point. |

The mutable schema readers are version-pair dependencies. A change to one of
them is a release blocker for this downgrade unless the 1.8.3 reader remains
compatible, or the allowlist entry is removed. Metadata and tagged source
compatibility are separate from an actual successful downgrade test.

## Extending the rollback table

`crates/core/src/release_rollback.rs` contains an audited one-way matrix.
The only reviewed source row is 1.9.2. It still needs an eligible published
binary before it can match an installation. The existing withdrawn 1.9.0
tag cannot activate rollback; do not repoint it.

If the withdrawn build already rewrote a profile, rollback cannot reconstruct
layout or values absent from the saved data. Keep both the current profile
and any user-owned backup from before 1.9.0 intact. If one exists, use a
duplicate of the backup with isolated `SMOOTH_HOME` and a disposable copy
of 1.8.3 to check it first. Do not point the trial at the installed profile
or the only copy of a backup.

Each additional row must specify its own source version, stable target
release ID, executable asset ID, byte count and provenance-checked digest,
and an explicit stored-data compatibility policy. Review all writing
formats and launch/recovery guarantees, then run cancellation, failed
startup, incompatible profile, Dev/preview exclusion and successful reboot
tests on a disposable installed Windows client. The UI offers the newest
compatible reviewed target for the running version, not all GitHub tags.

The frozen target-side encoded shape allowlist lives in
`crates/core/src/rollback_schema_183.rs`, independent of the current config
and JSON readers. It freezes nested keys, map boundaries and presentation
enum values for the target. A key becoming typed in a later build must not
make it pass automatically. Only the audited additive date, same-screen
switcher, slider-label and Win+X settings can bypass that old shape check;
their values still have to match the reviewed type and remain in the full
raw config snapshot.
