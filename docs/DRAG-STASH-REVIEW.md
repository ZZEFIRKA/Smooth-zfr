# Drag / Stash checkpoint

Source-only successor to `review/work-stability-next3` (`7a04de2`). Review independently before integrating with the 1.2 desktop-corner and dock changes; no version bump or release here.

## Changes

- [Upstream #211](https://github.com/fursonek/smooth/issues/211) prompted a review of drag/drop. The fork accepted any file or text from any overlay area as `COPY`, even when Stash was disabled. Only the enabled, visible Home Stash list (including empty state) or its Pill now accepts supported file/text drops. Occluded layers, transparent edge strips, app/launch tiles, unrelated widgets, own drags and disabled Stash never request payloads.
- Honor the source's advertised effect mask throughout `DragEnter`, `DragOver` and `Drop`; explicit move/link requests are not silently converted to copy. App tiles are hover-only, with a held physical left button, current cursor, actual window/PID, current gesture and configured delay required before best-effort native restore. No synthetic keys, forced focus fallback, drag forwarding or clipboard transfers.
- The source object can reenter while supplying data. Check the same gesture, current geometry and consent immediately before `GetData`, again before decoding its returned memory, and after `ReleaseStgMedium` before enqueue. Only the advertised file or Unicode text format is fetched; malformed files never fall back to a different text payload. Always release the returned medium. Optional shell drag-image helper removed because it can request source data itself; standard OLE source feedback still receives `COPY`/`NONE`.
- Bound data before allocation: file block 8 MiB, valid complete `DROPFILES` offset/list/terminators, at most 500 paths of up to 32,767 units each; Unicode text block 400,016 bytes including allocation rounding, NUL-terminated and below the existing 200,000 UTF-8 byte limit. Reject malformed/oversize values rather than keep a partial list. Payload diagnostics are redacted.

Microsoft API references: [IDropTarget::DragEnter](https://learn.microsoft.com/en-us/windows/win32/api/oleidl/nf-oleidl-idroptarget-dragenter), [IDropTarget::DragOver](https://learn.microsoft.com/en-us/windows/win32/api/oleidl/nf-oleidl-idroptarget-dragover), [IDropTarget::Drop](https://learn.microsoft.com/en-us/windows/win32/api/oleidl/nf-oleidl-idroptarget-drop), [DROPFILES](https://learn.microsoft.com/en-us/windows/win32/api/shlobj_core/ns-shlobj_core-dropfiles).

## Verification

- `cargo test --workspace --locked -j2`: 265 passed, 17 ignored. `cargo check -p smooth-shell --all-targets --locked -j2`: passed.
- Isolated direct COM mock callback test: positive synthetic Unicode and native `CF_HDROP` paths; 0 `GetData` calls at app/blank/disabled/move-only/shift targets; exactly one read at accepted Stash; revoked during `GetData` does not call decoder; oversized block and malformed advertised file reject. No actual drag loop, mouse input, registered desktop drop target, clipboard, or real files.
- Offscreen Windows Home rendering fixture: empty enabled Stash has an exact drop zone; Todo and disabled Stash do not. Pure geometry tests cover masking, scale, scrolling, and consent revocation against still-painted maps. Lifecycle tests cover stale origins, one-shot hover, cancellation and redacted diagnostics.
- Native foreground permission can still deny restoring an app hovered during a drag. The handler deliberately does not synthesize input or use the elevated focus broker to overcome that. A physical Windows Explorer drag-to-app and drag-to-Stash end-to-end test remains a live-user acceptance check, not claimed here.

The first independent source review caught a consent reentry between `GetData` and memory decoding, unbounded medium reads, and optional helper-mediated reads. The final fix above is covered by the COM fixture and keeps the last policy recheck after release.
