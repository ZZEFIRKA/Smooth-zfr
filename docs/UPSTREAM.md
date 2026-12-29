# Updating the Smooth base

Current base is [Smooth 0.7.1](https://github.com/fursonek/smooth/releases/tag/v0.7.1). Keep the upstream merge parent. Use a regular three-way merge for subsequent tags.

## Small review workflow

Run scripts/Sync-Upstream.ps1 -Tag vX.Y.Z to fetch and preview. It reports overlap counts and up to 30 predicted conflict paths. With -Merge it stages the merge and enables reuse of prior resolutions for review. After committing, run the same command with -Verify to check ancestry, identity and public modules.

Extension entry points are shell/src/zfr.rs, shell/src/views/zfr.rs, core/src/zfr_profile.rs and core/src/zfr_text.rs under crates. Keep fork logic in dedicated files and changes in shared files short. Review git diff upstream/vX.Y.Z HEAD --diff-filter=M -- crates for changes to shared files.

## Profile and compatibility

The new config-zfr.toml falls back to config.toml. The importer keeps compatible options, converts pinned folders and maps supported hidden islands. It starts with upstream zones. Old detached groups, named layouts, per-screen anchors and custom shortcut maps do not all have equivalents. Keep the original file. The new status area hosts Notes, Spotify and Discord. The standalone Discord widget and hover mode, full Spotify queue controls and legacy theme/profile tools still need parity checks.

Use a separate LOCALAPPDATA directory for workspace tests on Windows. Do not set SMOOTH_HOME for the full suite because portable mode intentionally disables clipboard sealing. Test-Desktop.ps1 uses portable mode only for renders and notebook controls.

## History

The first shared base is [fursonek/smooth v0.6.0](https://github.com/fursonek/smooth/releases/tag/v0.6.0), recorded in [upstream.lock](../upstream.lock). The first integration reconciled two unrelated Git histories. It records the official commit as a merge parent after porting behavior onto the existing fork. Keep this merge in history. Squashing or rebasing the integration loses that parent.

[Dot's 1.5 handoff](https://github.com/ZZEFIRKA/Smooth-zfr/commit/5203b9d) has the same tree as 4de0b29. The review-only Windows CI branches have independent triggers. The handoff excludes the experimental Explorer ownership work.

## Next release

1. On a clean branch based on main, run `./scripts/Sync-Upstream.ps1 -Tag vX.Y.Z` from PowerShell. This fetches the official tag into a separate namespace and displays changes since the recorded base. Add `-Merge` to create a branch and stage a normal three-way merge. No code is pushed.
2. Keep upstream implementations for shared behavior. Put extensions in separate modules where possible. Review conflicts individually, including profile migrations, live input ownership, access revocation and stale commands. Use `git merge --abort` to cancel.
3. Update the tag and exact commit in the lock, the UPSTREAM constant, fork version, README and changelog. Keep the fork repository, binary identity, installer, storage locations, release workflow and update channel. Never transfer local account settings or personal pins into defaults.
4. Run `cargo test --workspace --locked -- --test-threads=1`, `./scripts/Test-Desktop.ps1` and `cargo build --release --locked -p smooth-shell`. Check the merge base with `git merge-base --is-ancestor <upstream-commit> HEAD` after committing. Merge the PR with a merge commit.
5. The release tag builds the Windows executable, runs tests, creates a checksum and attestation, and prepares a draft release. Verify both assets before publishing. The updater reads published releases of ZZEFIRKA/Smooth-zfr only.

## Intentional differences

- Preserve separate calendar, player, mixer, clipboard and Tray panels. Keep configurable Start folders, taskbar pins, full secondary app strips, per-display settings and themes.
- Keep existing key preferences. Win+N, Win+Ctrl+V and Ctrl+Esc can be enabled in Shortcuts. Extra Ctrl+Shift bindings stay local. The optional desktop button uses the existing detachable controls. The corner remains available.
- Use the verified Spotify device or Windows session. Visualize a confirmed active player output or the default output. Avoid switching to unrelated loud applications. Keep screenshot edits on separate copies.
- Keep local history separate from verified account data. Never retain one-time login codes as ordinary clipboard records. Keep the fork's consent, tray identity, recovery and update checks.
- Shared behavior still has local edits in some of the same Rust files. Future updates require review when both projects change the same code.
