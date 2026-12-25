# Compact Start search review

Independent follow-up to the responsive Settings/Start checkpoint `4b8eb68`. No new setting or version, no change to pin ordering, ranking, keyboard shortcuts, context-menu contents, or scroll/corner/input layers.

At 320×400 logical DIP / 200%, the old split panel truncated all three rank choices (R…, M…, N…) and even “Notepad”; only a fragment of its administrator action fit. At 440×460 / 150% in Russian, the rank and selected-result commands were clipped and later actions disappeared. A physically wide but short logical viewport has the same vertical problem. The compact panel uses a single-column result list, leaves the rank row full width, and retains the result's selected state, full accessibility/tooltip details and selected file thumbnail. Its explicit ellipsis opens the existing complete app/file menu, with distinct non-overlapping launch and context hitboxes. The app context menu still includes administrator, native/local pin options and uninstall confirmation; the file menu retains reveal and copy. A narrow right gutter stays clear of the old scroll mark and remains compatible with the independent outside-body scrollbar rail. The launch and context spot labels include exact app/file identity to reject a changed same-name result between pointer press and release. Opening an explicit context menu also selects its matching search result even after a reorder. The Ctrl+Enter hint appears only when the selected result actually offers an administrator action.

Large logical screens retain the two-column preview/action card and current behavior. Height-constrained cards also expose the complete context menu. No search isolation or action security is relaxed.

## Evidence

Before/after screenshot fixtures are local ignored artifacts in `target/search-before` and `target/search-compact-qa`. Before images were rendered using the exact `4b8eb68` baseline. After fixtures include Russian narrow, English tiny, Polish short/wide, and a synthetic selected-file image. Native offscreen tests verify EN/RU/PL, all actual rank/launch/context hitboxes, exact scroll height, selected result/thumbnail request, and the unchanged complete app/file menu actions across five logical viewports.

```powershell
cargo test --workspace --locked
cargo check --workspace --all-targets --locked
cargo test -p smooth-shell --locked ui_polish_search_compact -- --ignored --test-threads=1
smooth --render search target/search-compact-qa/search-ru-small.png ru viewport=440x460 scale=1.5
smooth --render search target/search-compact-qa/search-en-tiny.png viewport=320x400 scale=2
smooth --render search target/search-compact-qa/search-pl-short.png pl viewport=950x330 scale=1.5
smooth --render search-file target/search-compact-qa/search-file-pl.png pl viewport=440x460 scale=1.5
```

No actual file, application launch, menu command or desktop replacement is exercised by the offscreen renderer.

