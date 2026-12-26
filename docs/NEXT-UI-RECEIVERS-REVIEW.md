# Next UI and receiver checkpoint

Base: released Smooth-zfr 1.2.0, `954dc75b7c93e2092b235a559bdddd32dce00157` (remote main and peeled `v1.2.0` verified). This source-only review branch does not change the version or publish a release.

- Responsive Settings and Start: measured/wrapped labels, compact full navigation, adaptive pins/recent items/footer; compact search keeps result/selection details, full context actions, and identity-safe launch/menu hitboxes. See [UI polish](UI-POLISH-REVIEW.md) and [search](SEARCH-COMPACT-REVIEW.md).
- Optional HeadsetControl provider: reviewed battery-only commands, separate source provenance, exact official local file/hash verification, explicit two-step consent and prompt revocation. Disabled by default and in trial/hands-off; no bundled executable or automatic download. See [consent](HEADSETCONTROL-OPT-IN-REVIEW.md) and [provider boundary](radio-battery-provider.md).

Reviewed unique source changes: `4b8eb68`, `8146477`, provider sequence `c406088` → `f80178e` → `a3cfc52` → `792ab4e`, `3f25dac`. Integrated tested code: `c1b1a36838fd56a4c28a4783901eb296d43f953e`. Win+D, fullscreen/dock, native Start pins/editor and existing 1.2 config mechanisms were retained. The Win/overlay/input/layout/taskbar/core-pins files and root manifest/lock are byte-identical to the 1.2 base. Native provider implementation matches `792ab4e`; all 879 Russian and 617 Polish preexisting translation pairs are unchanged, with 22 additional keys in each locale. The separate scrollbar/stability work is intentionally not included.

## Verification

Independent integration peer review found no blocking conflicts. Bounded `cargo check --workspace --all-targets --locked -j2`, `cargo test --workspace --locked -j2` (289 passed, 21 ignored), and `cargo build -p smooth-shell --locked -j2` passed. Six separately executed native offscreen tests passed: all Settings pages at four logical sizes, Start pins/footer at three sizes, compact search at five sizes, ten consent states at two widths (all EN/RU/PL), existing light/dark Settings controls and Russian glyphs. Seven synthetic after-render images were inspected in the review worktree's ignored `target/next-ui-and-receivers-qa` folder. No actual external provider executable was run; real additional USB-headset telemetry remains a hardware opt-in test, not a release claim.
