# Stable rollback

Settings → About → Return to an earlier stable version is separate from the
existing local Dev switch. The first compatible pair is the published standard
Windows x64 1.9.0 → 1.8.3. Tag-only, draft, prerelease, local preview, portable,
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
