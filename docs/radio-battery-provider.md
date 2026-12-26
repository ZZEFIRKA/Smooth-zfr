# Optional HeadsetControl battery provider (review-stage)

Smooth's native Windows/HID battery and allowlisted Logitech G703 telemetry remain
independent. For supported proprietary USB radio gaming headsets, the optional
`radio_battery::scan_with_headsetcontrol(Some(&approved))` extends the existing
snapshot. `scan()` continues to make no external process calls. This is an
integration API, not an enabled setting or bundled dependency.

The [opt-in review UI](HEADSETCONTROL-OPT-IN-REVIEW.md) asks the user to select their trusted local standalone
HeadsetControl executable explicitly and explains that Smooth will periodically
launch it for battery reads. `ApprovedHeadsetControl::inspect(path)` checks that
file without running it; persist its canonical `path()` and `sha256()` only after
the user approves. Restore with `ApprovedHeadsetControl::restore(...)` once per selected configuration (keep and clone the resulting approved object across worker scans so the validated private image is reused), and retain
an obvious disable/remove control. Use `available()` for the read-only selection/integrity check (no launch). On opt-out, replacement or shutdown call `revoke()` on the retained approval before dropping it: every clone shares permanent cancellation; the worker stops its owned child promptly and does not initiate another query. Always discard stale generation results, since a physical read already in flight cannot be unsent. Re-enable only with a fresh approval object. Pass this optional config only to the existing
background battery worker, never to the elevated input helper. Invalid, missing,
changed or unsupported files silently fail closed; surface an optional status to
the user rather than searching PATH or installing anything automatically.

## Verified upstream boundary

- [HeadsetControl 4.4.0](https://github.com/Sapd/HeadsetControl/tree/4.4.0) and
  [4.3.0](https://github.com/Sapd/HeadsetControl/tree/4.3.0): these tagged sources
  expose the same reviewed battery-only argument and standard output contract.
- [4.4.0 official Windows portable asset SHA-256](https://github.com/Sapd/HeadsetControl/releases/expanded_assets/4.4.0)
  and [4.3.0 official portable asset SHA-256](https://github.com/Sapd/HeadsetControl/releases/expanded_assets/4.3.0):
  only the exact upstream standalone x64 `.exe` hash is accepted, not setup EXEs,
  custom builds or future unreviewed updates. This is digest verification, not a
  claim of Authenticode signature verification. No downloaded executable is
  shipped or launched by the default Smooth installation.
- [CLI implementation](https://github.com/Sapd/HeadsetControl/blob/4.4.0/cli/main.cpp),
  [`outputStandard`](https://github.com/Sapd/HeadsetControl/blob/4.4.0/cli/output/output.cpp).
  `--output json`, YAML and ENV **enable all readable features** upstream even
  when battery is requested; the adapter deliberately does not use them. Fixed
  invocation: `--battery --output standard --device VID:PID --timeout 500`.
  The device filter constrains discovery and requests, and the standard format
  leaves unrelated information requests disabled. There are no user-defined
  command arguments, SET actions, raw/dev commands, notifications, lights, EQ,
  pairing, firmware or polling/follow options.
- Device drivers: [official 4.4.0 source](https://github.com/Sapd/HeadsetControl/tree/4.4.0/lib/devices).
  Reviewed battery paths for Logitech G533/G535, SteelSeries Arctis 1/7X/7P
  Wireless and 7+, Arctis Nova 5/5X and Nova 7/7P variants, HyperX Cloud II,
  Alpha and Alpha 2 Wireless. Older/coarse and voltage-calibrated measurements
  are marked estimated. Incoming values outside 0–100, unknown/disconnected,
  mismatched IDs, multiple receivers, timeout or errors yield no percentage.
  Charging with no percentage is displayed as charging/unknown. Models that
  do not expose a charging indicator do not get an invented false state.

## Identity and execution safety

The upstream CLI deduplicates by VID/PID, not individual unit. Therefore matching
USB HID metadata and exactly one present physical USB parent are required using
[Windows Configuration Manager](https://learn.microsoft.com/windows/win32/api/cfgmgr32/nf-cfgmgr32-cm_get_device_id_listw).
The same container/node must remain unique after the read. Model names alone are
not used as identities. No device instance ID or serial is logged; the existing
hashed `receiver:` namespace/container key is used to merge native and adapter
rows. The adapter uses distinct `Source::HeadsetControl` provenance, so disabling it can remove only its cached readings while keeping native/other vendor rows. No broad probing occurs on unknown USB IDs or Bluetooth peripherals.

The selected executable must be absolute, canonical, on a fixed local drive,
with a reviewed official digest, checked under a retained read-only file handle
that denies write/delete. Execution is forbidden outside the ordinary medium
integrity token. The selected file is never launched in its original directory: both official portable images were inspected without execution (4.4.0 imports ADVAPI32/KERNEL32; 4.3.0 KERNEL32; neither has delay imports). Because runtime HIDAPI can still load system DLLs dynamically, Smooth stages the verified bytes once in an unpredictable, newly created private LocalAppData folder with an explicit user/SYSTEM-only DACL. It protects the exact executable against write/delete, seals the directory against ordinary child-file creation, confirms only that one verified file exists, and holds the image and directory locks. This removes the original download folder from DLL search. The retained approved object reuses the staged image; every query still rechecks the original approved file/digest. It uses an explicit binary path and system working directory with
minimal environment, hides only the child console, captures at most 16 KiB, and
has a bounded per-query/snapshot deadline. Errors or over-limit output stop the
owned subprocess; no external running program is terminated. A stuck owned
child quarantines future launches. This is not a sandbox for arbitrary binaries;
only the known hashes are accepted, and the user must choose a trusted external
file/location. The same user can reset their own ACLs; this is defense in depth, not a sandbox or tamper-proof boundary. On disable/drop the adapter removes only the file it created and its own empty directory, never recursive cleanup. An abrupt process/OS exit may leave a sealed inert temporary copy; nothing autoruns and there is no broad directory sweep. No attempt is made to modify the user's hardware or install it.

Tests use deterministic upstream-format fixtures and an isolated test executable
for subprocess output/timeout behavior, not a real headset or third-party live
process. Additional headset models and mouse/keyboard protocols require explicit
upstream review and real opt-in hardware validation. This is not universal device
coverage. Actual radio-path hardware compatibility must still be verified with
owners of the listed supported receivers.

### Standard HID battery read recovery

The standard Feature GET caller still waits at most 300 ms. Formerly one timeout
permanently blocked standard HID battery reads for every receiver, even if the driver
completed immediately afterwards. A single shared permit now covers both waiting caller
and actual in-flight driver operation. The timed-out caller gets no result; a late
reply cannot update its snapshot. If the native operation truly stalls, the permit
remains held and no additional generic Feature GET worker is started. Once it finishes,
other collections can proceed. The slow collection is suppressed for 60 seconds after
timeout/late completion; its in-memory hashed collection key is not logged, and the
cooldown ledger is pruned and bounded to 512 entries. No additional report type, HID
write, provider CLI operation or inferred percentage is introduced. Windows battery
properties and the separate reviewed HID++/HeadsetControl paths remain independent.

Four portable fixtures exercise a blocked fake driver returning late, a held worker
permit (no second operation), normal completion/other collection and bounded cooldown
expiry. No live hardware or vendor executable was queried in this review.
