# Stability checkpoint (review only)

Base: released 1.1.4, `8d69d180`. This branch does not change the release version or the installed shell. Merge after review against the latest release.

- `ed722f8`: reject overflowing/invalid typed calendar clock times before multiplying; preserve unrecognized text and legitimate midnight/noon/23:59. The overflow reproduction initially panicked.
- `051b10b`: generation-gate visualizer samples across stop/restart/reduced-motion/game transitions, reject nonfinite values, and clear the last wave on silence or failed capture. A delayed worker callback can no longer revive idle UI.
- `3a7df94`: select Alt+Tab relative to the actual foreground window, keep hover independent of selection, navigate only real window tiles, preserve the selected HWND when another preview closes, and cancel delayed Alt-up after explicit actions. Tests first failed against arbitrary first-window and interleaved close/search hit indices.
- `22d36ff`: distinguish measured quota from an expired cached reading. Unknown limits remain neutral rather than 0%, time alone does not generate a recovery notification, independent valid rate-limit windows remain usable, and Codex JSONL uses its event time. `2702058` also rejects missing rolling reset boundaries as unknown rather than indefinitely fresh. Peer review caught relative reset fallback to file modification time; 51ed6b2 requires the semantic event timestamp. Tests first showed invented 0% after reset and acceptance of NaN.

Validation: `cargo check -p smooth-shell --locked --all-targets`; `cargo test --workspace --locked` passed 244 tests, zero failures, 14 existing machine/graphics/account-specific tests intentionally ignored. Focused suites passed 3 calendar, 2 visualizer, 5 switcher, 14 usage tests. No live audio routing, physical keyboard, shell replacement, account requests or user desktop interactions were performed; interactive behavior deserves a separate native acceptance pass when convenient.
