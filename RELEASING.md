# Releasing Smooth-zfr

1. Merge changes from fursonek/smooth on a review branch. Preserve the fork's update channel and data directory. Record the base tag and commit in README.md, UPSTREAM in crates/core/src/release.rs and the changelog. Keep the Windows FileDescription and ProductName in crates/shell/build.rs as Smooth-zfr.
2. Bump workspace.package.version in Cargo.toml and regenerate Cargo.lock. Run the workspace tests and Clippy. Test the executable with --try and verify --version.
3. Build a release on Windows x64 with local source paths remapped. Check FileDescription and ProductName (both Smooth-zfr), OriginalFilename (smooth.exe) and the version with `Get-Item .\target\release\smooth.exe | Select-Object -ExpandProperty VersionInfo`. Check for personal strings in source and binary. Keep the Windows profile, logs, screenshots, tokens, PDBs and calendar feeds out of Git and release assets.
4. Draft a stable vMAJOR.MINOR.PATCH release from main. Include the upstream version and attach smooth.exe. Check the GitHub SHA-256 digest against Get-FileHash before publishing. Publishing a newer stable version starts automatic rollout to enabled installations.

### Windows desktop checks

Run `./scripts/Test-Desktop.ps1` from PowerShell on a Windows desktop. The native graphics fixtures isolate their WinRT dispatchers in child processes even when run as a group. Add `-MeasureInstalledApps` to benchmark search against the installed app catalogue. Timings cover computation and offscreen drawing only.

For the interrupted-swap test, set `SMOOTH_QA_PREVIOUS_FILE` and `SMOOTH_QA_VERSION_FILE` to trusted previous and current release binaries. Run `cargo test --locked --profile fast -p smooth-shell interrupted_swap_restores_real_binaries -- --ignored`. It checks version output, simulates a failed startup and restores the previous executable in a disposable directory. Use the same `SMOOTH_HOME` when starting and quitting a separate trial.
