# Releasing Smooth-zfr

1. Merge changes from fursonek/smooth on a review branch. Preserve the fork's update channel and data directory. Record the base tag and commit in README.md, UPSTREAM in crates/core/src/release.rs and the changelog. Keep the Windows FileDescription and ProductName in crates/shell/build.rs as Smooth-zfr.
2. Bump workspace.package.version in Cargo.toml and regenerate Cargo.lock. Run the workspace tests and Clippy. Test the executable with --try and verify --version.
3. Build a release on Windows x64 with local source paths remapped. Check FileDescription and ProductName (both Smooth-zfr), OriginalFilename (smooth.exe) and the version with `Get-Item .\target\release\smooth.exe | Select-Object -ExpandProperty VersionInfo`. Check for personal strings in source and binary. Keep the Windows profile, logs, screenshots, tokens, PDBs and calendar feeds out of Git and release assets.
4. Draft a stable vMAJOR.MINOR.PATCH release from main. Include the upstream version and attach smooth.exe. Check the GitHub SHA-256 digest against Get-FileHash before publishing. Publishing a newer stable version starts automatic rollout to enabled installations.

### Windows desktop checks

Run `./scripts/Test-Desktop.ps1` from PowerShell on a Windows desktop. It runs each selected graphics, calendar and input fixture in its own test process. Running multiple WinRT graphics fixtures inside one test binary can cause an access violation even with one test thread. Add `-MeasureInstalledApps` to benchmark search against the installed app catalogue. Timings cover computation and offscreen drawing only.
