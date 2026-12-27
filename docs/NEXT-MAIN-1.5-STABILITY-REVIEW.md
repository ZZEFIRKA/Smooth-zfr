# Smooth-zfr 1.5 stability review

Base: the actual released 1.5.0 commit `20a592ed` (main/tag). The previous review `9801c4a` passed 794 Windows-default tests; 265 of 286 union tree entries match exactly, with 21 release-specific path changes. This work starts from 1.5.0 rather than replaying the old review, retaining the release metadata, messenger settings, and Spotify Connect functionality.

- Messenger: exact native activity identities, content-free dismiss-only hints, and scoped ephemeral-code privacy without disturbing independent offers.
- AI: separate opt-in local historical usage from current-account quotas; bounded source/identity/consent checks, no borrowed reset or inferred renewal, explicit hidden preferences preserved.
- Settings: current typed action identity for pointer/UIA, keyboard page navigation across actual freshly rendered rows, without intercepting text input.
- Spotify: bind playback, volume, provider and queued selection to the displayed player/device/collection. Native seek remains source-bound; the Connect timeline is display-only rather than controlling the wrong native session. Reject stale or mismatched actions.
- Catalogue: exact Steam manifest AppIDs and native launch identities, source-specific last-good handling for partial/failed reads, no persisted pin repair on incomplete evidence, and no first-match actions for duplicate IDs.

Source-only review; all-target pinned Windows MSVC and default suite pending. No changes to README, public changelog, version or release. Explorer recovery hardening and any newly reported volume fallback are separate follow-ups; actual elevated games, Spotify accounts and native desktop actions require a real Windows acceptance test.
