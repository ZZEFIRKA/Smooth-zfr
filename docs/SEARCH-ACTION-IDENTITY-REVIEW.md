# Review: exact Start search action identity

Base: the recovered combined source at `5c8ccc21880a3261a118c4973abfdd21aa09123f` (published equivalent source tree plus review notes in `f0e403a`). No version bump or installation change.

## Defect and fix

- A file/catalogue refresh could sort or replace the result behind an old index while a pointer press, detail-side Open/Admin/Uninstall control, or queued UI Automation callback was pending. The wide detail card's generic button label was not a target identity.
- Results now carry immutable typed command/target keys. Each rendered activation includes query, rank, browsing generation, target and requested primary/secondary/context command. A row may resolve to the same unique target after a reorder; the detail card additionally requires the current selected identity. A changed selection, duplicate ambiguous relocation, replaced launcher or changed offered action is rejected.
- Refresh retains the selected identity rather than inheriting the item at its index. If a prior selection disappears, it leaves no selection until explicit navigation or a fresh query; arrows, Enter and Ctrl+Enter are safe.
- Mouse press/release, keyboard focus/activation and UI Automation snapshots/queued requests compare the typed identity. Matching generic labels or reused positional accessibility IDs are not sufficient. Existing compact result rows, More menus, context actions and wide detail layout remain.
- Search-origin app/file menus retain their original activation guard through uninstall confirmation and Move To. Final dispatch revalidates the exact launcher and allowed command. Running-window activation checks both listed PID and fresh owning HWND PID before using the existing bounded focus request.
- This fixes search UI action retargeting; it is not a general guarantee against filesystem contents changing after the same path was selected.

## Evidence

- Three portable binding regressions reproduced the previous index-only behavior (red); exact binding, relocation and selection policy then passed all three (green).
- Actual portable `cargo test -p smooth-core --locked --offline -j2`: 134 unit tests plus 6 garbage-input tests passed.
- Windows GNU `cargo check --target x86_64-pc-windows-gnu -p smooth-shell --all-targets --locked --offline -j2`: passed, including compilation of eight new synthetic shell/UIA tests and updated existing narrow/wide search and scroll render fixtures. Only the existing absent cloud resource-icon warning.
- The eight synthetic shell/UIA cases cover inserted/replaced commands, generic detail controls, same-ID launcher mutation, changed pin command, nested uninstall confirmation, raw/listed window PID mismatch, new query/rank, preserved async selection/exact file path and positional UIA reuse. Actual Windows runtime/offscreen execution is pending the reconnected Windows host. No live profile, user file, launch, admin or uninstall action was executed.

Future clipboard/Stash exact activation keys can reuse the same `ActivationKey` layer after merging that independently reviewed work.
