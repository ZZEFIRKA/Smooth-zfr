# Windows 10 qualification (not supported yet)

Smooth-zfr 1.8.3 remains supported only for **Windows 11 x64**. No alternative platform is qualified, published, or enabled for normal updates. Future shell builds are limited to native Windows x64; no additional architecture is a build, test or release target. The qualification target is **Windows 10 22H2 x64, build 19045**, not all Windows 10 builds or editions. The compatibility manifest and a successful build or `--version` invocation do not establish desktop support.

## What the current code tells us

- The [Win32 Visual Layer](https://learn.microsoft.com/windows/apps/desktop/modernize/using-the-visual-layer-with-win32) and [system media sessions](https://learn.microsoft.com/uwp/api/windows.media.control.globalsystemmediatransportcontrolssessionmanager) predate 22H2. They make a shared codebase plausible, but they do not prove that native Shell, tray, device, graphics and update behaviour match.
- `live_glass_supported()` in [platform util](../crates/platform/src/util.rs) requires build 22000 for live host blur. [Microsoft documents the Win32 host-backdrop attribute](https://learn.microsoft.com/windows/win32/api/dwmapi/ne-dwmapi-dwmwindowattribute#constants) from that build. The [shell app](../crates/shell/src/app.rs) falls back to wallpaper or solid material, and the [overlay](../crates/shell/src/overlay.rs) does not attempt live strip blur below that gate. Actual graphics fallback and redraws still need a Windows 10 desktop. Don't require Windows 11 live material for Windows 10 acceptance.
- [Thumbnails](../crates/compose/src/thumbs.rs) prefer an undocumented DWM export for rounded previews; presence of an ordinal is not ABI proof across Windows builds. Exercise the [documented square-thumbnail fallback](https://learn.microsoft.com/windows/win32/api/dwmapi/nf-dwmapi-dwmregisterthumbnail). [Per-app output routing](../crates/platform/src/audio_route.rs) also uses a build-dependent interface; keep ordinary volume/mute and device selection usable if routing is unavailable. Do not retry a rejected write against a different endpoint.
- [Release workflow](../.github/workflows/release.yml) builds one `smooth.exe` on `windows-latest`. [Release validation](../crates/core/src/release.rs) binds a compiled flavor to one exact asset. Normal Win11 x64 forward updates also verify the staged binary's compiled flavor receipt. Renaming a binary does not change its flavor or authorize a different one; the frozen exact 1.8.3 rollback predates the receipt.

## Review-only diagnostics

The separate review script [Test-PlatformBuild.ps1](../scripts/Test-PlatformBuild.ps1)
can compile/check the Win10 x64 review build and emit an exact SHA256.
It is a **diagnostic artifact**, not an installation or updater variant.
One read-only `--platform` receipt proves the build distinction even for the
two same-machine x64 images. The shell's compile and ordinary runtime gates
reject other architectures, including emulation on a non-x64 native host.
To smoke-test a verified image on the matching native x64 Windows 10 client
OS, supply its SHA256 with `-Smoke -ExistingExecutable PATH -ExpectedSha256 HASH`.
The only render dispatch permitted in a review binary is the script's
synthetic Start image in a fresh isolated temporary fixture on an ordinary
local fixed drive (no network share or redirected parent). The review
writer retains canonical directory handles, exclusively creates a new PNG
and writes the bounded in-memory image once without reopening its pathname.
It never overwrites an existing output or profile. Run this only on Windows 10
22H2 build 19045 x64. Normal startup, shell
takeover, install/uninstall, helper and update/profile/dev operations are
disabled. Windows 10 keeps the existing solid/wallpaper fallback; no
undocumented host-backdrop probe is enabled. No physical shell acceptance or
native Win10 render has yet been reported.

## Native acceptance gate

Use a licensed, disposable 22H2 x64 guest with an interactive desktop and a clean checkpoint. Record edition, `winver` build plus revision, exact source commit, executable SHA-256, GPU/display setup and results. Use synthetic app sessions and account-free fixtures, isolated Smooth data, and no host settings or user data. Check the same artefact on a Windows 11 control desktop to catch regressions.

| Scenario | Required result |
| --- | --- |
| Startup | Native PE loads without missing imports; `--version` and `--platform` agree with source. After synthetic diagnostics, a separately approved isolated native qualification harness is required before `--try` with fresh data can be tested. Open Start, task switcher, Sound and Settings; render solid/wallpaper fallback with transparency on/off; Alt+Tab previews don't crash. Include a display change and scaling. |
| Native Start/tray | On the disposable guest only, test normal startup with replacement off and then on. Win, native Start fallback, tray commands, hide/show, taskbar reservation, Show Desktop and quit preserve the intended ownership. After a controlled shell restart or Smooth failure, native taskbar visibility and previous settings return; verify recovery/uninstall and test update interruption separately. |
| Elevated foreground | Test physical shortcuts with same-user admin consent accepted and cancelled, and test a different-account consent path. Secure desktop stays native. No prompt loop, stuck modifiers or input owner left behind; no silent elevation or forced app exit. |
| Devices and composition | Check Shell layout, virtual desktops and mixed DPI as available; volume, mute, default output and microphone selection with two known endpoints; optional per-app routes only if supported. Validate plain material after graphics/device recovery, and ensure unavailable features fail without changing other devices/settings. VM results cannot certify physical receivers, GPUs, fullscreen or display hot-plug. |
| Install/update/rollback | Only after a compatibility build and channel exist: clean install, same-channel update, missing/incompatible asset, wrong digest, locked file, interrupted handover, restart, rollback and uninstall. Wrong channel/build leaves the running bytes, data and native shell intact. Confirm no Steam/Spotify/account sign-in is needed for base acceptance. |

Use [Microsoft's 22H2 build history](https://learn.microsoft.com/windows/release-health/release-information) and [VM checkpoint guidance](https://learn.microsoft.com/windows-server/virtualization/hyper-v-on-windows/user-guide/checkpoints). Keep failed and unrun cases separate from passes. Do not publish a compatibility claim from a cross-build, hosted Windows check or VM startup alone.

## Packaging after the gate

Prefer one codebase with capability fallbacks, not a separate fork. If users need a separate download, publish the distinguishable flavor asset `smooth-win10.exe` only after qualification. Bind flavour to the build and update validator, not the file's current name, a config string or an arbitrary URL. Use an explicit trusted asset per flavour; validate OS/build and architecture before taking ownership of the desktop or replacing the installation. Keep Windows 11's existing asset selection unchanged, and fail closed if a Windows 10 asset is absent. If the two channels ship on different schedules, give each an explicit trusted update feed rather than inferring the right release from an arbitrary tag suffix.

Keep cache, staged binary and rollback identity flavour-specific. Preserve exact repository/tag/asset/digest/size checks and the existing owned-file transaction. Add fixtures for a release with both assets, wrong-flavour metadata or binary, swapped URL, absent compatibility asset, and stale cross-flavour cache. Retest both channels on their native desktops before enabling automatic update. This plan does not alter current packaging, owner builds, or the release workflow.
