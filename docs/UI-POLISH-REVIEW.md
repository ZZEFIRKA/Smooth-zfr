# Responsive Settings and Start review

Scope: 1.1.4 source checkpoint; no persistent configuration or installed shell changes.

- Settings keeps its normal text sidebar on roomy screens. Compact logical work areas use an adaptive icon grid with full accessible names and tooltips for all 12 pages. Narrow headings place search on its own row. Rows measure the same wrapped title and subtitle during both layout passes; controls move below text when necessary instead of stealing its width. Dialog controls and their existing actions are retained.
- Start uses the same width-dependent tile columns in sizing, rendering, pin drag/drop, and all-apps scrolling. Small layouts use a single recent-item column, reserve the three system actions before the account area, and hide key hints that cannot fit completely. Large Start retains eight tile columns and the current ordering/folders.

## Evidence and reproduction

Renderer uses disposable synthetic state only. Before/after screenshots (local ignored artifacts) are in `target/ui-polish-before` and `target/ui-polish-after` in the review worktree. In Russian at 640x460 logical DIP / 150%, the old Settings sidebar cut off lower pages and clipped the Windows permission explanation; all page links now fit, with that explanation fully wrapped. At 440x460 / 150%, the old Start forced eight columns and abbreviated Explorer/Notepad/Calculator; it now shows five columns and retains the system footer. The 320x400 Start fixture shows three columns. English at 480x270 / 200% retains all Settings navigation, and Polish light-theme rendering remains usable. No claim of translating previously untranslated Polish strings.

```powershell
cargo build -p smooth-shell --locked
smooth --render settings-keys target/ui-polish-after/keys-ru-small.png ru viewport=640x460 scale=1.5
smooth --render start target/ui-polish-after/start-narrow.png ru dense-pins viewport=440x460 scale=1.5
cargo test -p smooth-shell --locked ui_polish_settings -- --ignored --test-threads=1
cargo test -p smooth-shell --locked ui_polish_start -- --ignored --test-threads=1
```

Off-screen Windows assertions exercise all 12 Settings pages at four logical sizes (three locales; synthetic monitor 2), exact measured-vs-rendered scroll heights and control geometry, plus 30 Start pins and footer across three sizes. Native rendering tests must run in separate processes because the Windows graphics/COM dispatcher is process-local. This is off-screen verification, not a live desktop replacement test.
