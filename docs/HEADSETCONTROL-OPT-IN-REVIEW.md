# Optional HeadsetControl opt-in review

This follow-up extends the verified native battery provider in the `review/desktop-battery-pins` checkpoint. It does not bundle, download, run, or install any external program by default.

## User flow

Wireless devices → Battery sources opens the filtered Settings panel. Choose an official portable Windows x64 HeadsetControl 4.3.0/4.4.0 file. The Windows picker/inspection is asynchronous, read-only, and checks its exact reviewed digest and canonical local path. It does not launch the file. A separate confirmation explicitly permits periodic battery-only execution, then stores the exact path and hash together. An official-release link opens the upstream page only when clicked. Legacy configurations have no provider approval; existing native batteries, Bluetooth badge selection and WirelessBattery tray support are unchanged.

Diagnostic and trial modes cannot launch or configure this external adapter. The picker accepts only a current input-window handle from Smooth's own process. The provider checks ordinary (not administrator) process integrity and the original file identity before any battery-only command. The existing receiver worker keeps one approval instance per configuration (cached private validated image), one bounded in-flight scan and one latest coalesced request. Opening Settings validates the approved file without launching it; polling executes only for an open wireless-device sheet or a pinned receiver. See [the provider security boundary](radio-battery-provider.md) for its reviewed model/command allowlist, isolation, timeout/output and identity constraints.

Disable revokes the shared approval immediately, preventing further queries and stopping only its owned in-flight child, removes the stored pair but never deletes the selected executable, and clears only HeadsetControl-derived readings. Old generation results cannot return; independent battery sources and the user's pin choice remain. Missing, modified, unapproved, unsupported or permission-blocked files fail closed. A verified file is not a promise of supported/connected hardware or a successful reading.

## Verification

The tests use synthetic paths and device rows, never an actual external executable. Config migration preserves existing badge/other fields and rejects an incomplete path/hash pair. Consent tests verify choosing, cancellation, explicit approval, invalid file, revocation, generation and queue semantics, and source-specific removal. The separate Windows offscreen test exercises all status/action combinations in EN/RU/PL and two body widths:

```powershell
cargo test --workspace --locked
cargo check --workspace --all-targets --locked
cargo test -p smooth-shell --locked private_headsetcontrol_settings_requires_explicit_consent_in_every_locale -- --ignored --test-threads=1
smooth --render settings-bar target/headsetcontrol-candidate.png ru headsetcontrol=candidate
smooth --render settings-bar target/headsetcontrol-verified.png pl headsetcontrol=verified
```

No actual supported external headset battery query is claimed; only synthetic integration and existing isolated provider fixtures are verified. The native picker/explicit approval and actual hardware should be exercised later with a willing test user who has a matching device and reviewed official portable file.

