# Smooth-zfr review checklist

Review the unreleased changes on a separate branch. Keep the public release at **Smooth-zfr 1.0.0 / Smooth 0.4.1** and leave version files, tags, release assets, and the installed profile unchanged for this review. Do not put private user paths, account data, saved profiles, calendar URLs, logs, or personal screenshots in commits.

## Source baseline

- Published release: `5e022a2` (v1.0.0).
- Preserved local review baseline: `453a339`. This commit retains pre-existing unreleased work. Its diff against the release is the basis for this checklist; it is not a new released build, and its runtime behavior has not yet been certified here.
- Settings: excluded settings from normal focus-loss dismissal, preserved scroll offsets during settings repaints and recreation after size/layout changes, and kept the settings panel open when following links. Free movement of the settings window remains to be addressed.
- Bar: added configurable outline width/opacity with bounds in config, and delayed activation of an existing app window when a dragged file is held over its icon. The general shadow/material redesign and ordinary bar group dragging are separate work.
- Sound: reorganized Bluetooth and sound into a shared route and added expandable output/input selectors. The request now calls for a different per-app output-routing interaction; don't mistake this existing selector for per-app routing.
- Spotify: waited for Windows media-session command completion, avoided dropping queued controls, de-duplicated reads, introduced transport fallback for connected web playback, validated track identity by URI, preserved native album/playlist playback context and queue continuation, and added a playback-context unit test. Wider controls, active state and status feedback are also present in source. Absolute app-volume behavior and easier Redirect URI setup still need work. The ignored personal-account checks are not suitable for routine unattended tests.
- Persisted ordering of background icons exists in the release; expanded grouping and reversible placement still need acceptance work. The existing calendar exposes read-only subscribed iCal items and deletable local events; changing or hiding synced events requires an explicit, safe behavior.

## Acceptance checklist

Status convention: **Source** = present in source, verification outstanding; **Partial** = some related behavior exists but does not meet the full request; **Pending** = not established in the review baseline. Check an item only when its requested behavior and relevant regression are verified. Do not describe an item marked pending as shipped.

| Status at baseline | Area / expected behavior | Acceptance evidence |
| --- | --- | --- |
| Partial | Settings stay open across focus changes, can be moved, and preserve scroll on edits. | Move the panel; activate another window; edit a setting near the bottom; verify position and scroll survive, including a size change. |
| Pending | Invisible show-desktop control at the bottom-right edge. A second click restores previous windows. | Test with several windows, already-minimized windows, multiple displays and restoration; do not leave unrelated windows minimized. |
| Pending | Player volume is absolute for Spotify, not a multiplier of its current volume. | Repeat the same target with different starting volume and verify the result; check unavailable-session behavior. |
| Partial | Smooth Start app/folder edits synchronize with the taskbar, including existing profiles. Native Windows pin changes remain manual; the review offers read-only comparison and explicit Start-app following inside Smooth. | Test reversible source removal, pre-existing manual/native pins, folders, and migration without pinning All Apps. Detect incomplete native snapshots honestly. Confirm native changes through Windows only. |
| Pending | Redirect URI is easy to copy; Spotify setup has a readable step-by-step guide. | The copy button writes the exact callback URI; link opens the developer dashboard; setup instructions don't expose or ask for a client secret. |
| Pending | Configurable headset battery indicator. | A supported connected headset shows a percentage; missing/unavailable hardware shows an honest unavailable state, not a fabricated value. |
| Pending | Background apps can be promoted to their own bar widgets. | Drag from the background list to the bar; icon remains usable and state survives restart. |
| Pending | Language uses a dropdown. | Switch language from the menu; selected value persists and settings remain usable. |
| Pending | Color settings use presets and a color wheel/custom selection. | Select a preset, a custom color and automatic where available; verify saved values, reopening and live preview. |
| Pending | Screenshot editing works. | Capture, open editor, draw, finish and inspect the resulting image; confirm drag/copy behavior still works. |
| Pending | Only Smooth appears when enabled, including repeated taskbar interactions in fullscreen. | Use repeated Windows-key and edge interactions in normal, borderless and fullscreen apps; verify the native bar stays hidden while Smooth controls it. Verify deliberate restore/quit still restores Windows. |
| Partial | Sound supports per-app output device assignment, with removable assignments and dropdown to add a device. | Configure two test apps on separate endpoints, remove a route and reassign; verify actual routing, disconnected devices and restart. Default input/output switching must still work. |
| Pending | Remove Power and Background from the brightness/quick settings panel. | Confirm they are no longer in that panel and still accessible from their own controls. |
| Partial | Easier drag handles for bar app groups and draggable player. | Drag without pixel-perfect targeting; ordinary launch/activate clicks still work. |
| Pending | Existing groups can be ungrouped and new bar groups created. | Create, ungroup and regroup items; persisted layout is stable. |
| Pending | Entire bar and its background respond to Smooth context menu. | Right-click spaces between islands, empty bar and bar items; native taskbar context menu does not appear. |
| Pending | Bar panels can move left and right as well as center. | Move groups to both edges, resize/restart, verify clipping, DPI and alignment. |
| Pending | Any compatible bar widgets can be combined by dragging, moved, ungrouped, removed individually or as a group, and restored centrally. | Promote two tray apps, combine by dragging, add to another group, move one out, remove one/group and restore from settings. Removal must not terminate the app or remove it from Background. Check persistence and no duplicates. |
| Source | Reorder apps in Background. | Drag several items, restart and recheck order, including icon disappearance/reappearance. |
| Pending | Agent-added synchronized calendar events can be removed from the schedule. | Verify local and synced event behavior are distinct. A local hide must not falsely claim remote deletion; any real remote deletion needs a writable authorized source. Test refresh, duplicates, unrelated events and restoration. |
| Partial | Panel and bar appearance: configurable shadows (enabled, color, opacity), material color/transparency, uniform/vertical-fade blur, vertical offset, outline and independent lower-bar background. | Test dark and light wallpaper/theme combinations, low/high opacity, all position and shadow settings and config reload. Existing outline controls alone are insufficient. |
| Pending | Opening menus does not stop visible dynamic wallpaper/other background content. | Open different menus with animated wallpaper running; verify wallpaper updates without breaking idle dismissal. |
| Pending | Windows/Start panel consistently opens centered at the bottom of the monitor. | Verify multi-monitor and mixed-DPI placement, including near edges and repeated opens. |
| Pending | Background app context menus (including Steam) appear above Smooth. | Open multiple tray app menus; verify layering and dismissals without stuck topmost windows. |
| Pending | Auto-hide does not leave a desktop gap beneath maximized or fullscreen windows. | Switch auto-hide modes and verify no exposed sliver on fullscreen/maximized screens; restore reserved work area on exit. |
| Partial | Slim bar preserves color and uses current selected material. | Toggle Slim on/off while using a custom color and glass/flat styles; verify no color reset after restart. |
| Partial | All size settings have sliders with numeric readouts rather than fixed presets. | Exercise min/max, keyboard operation and immediate preview; ensure valid persisted bounds. |
| Pending | English public discussion for ideas, support and bug reports. | Check existing Discussions before posting to avoid duplicates. Link the discussion after publication is confirmed. |
| Pending | Explain actual differences from original Smooth. | Compare with Smooth 0.4.1 + upstream fix `be7aef9`; document release facts and distinguish reviewed but unreleased features. |

Also review earlier unfinished tasks against the source baseline. New items should be listed here with an expected result; avoid treating a related implementation as proof of completion.

For the current integrated source review, see the [revision handoff and remaining live acceptance checks](REVISION.md). The status table above records the original baseline, not the later checkpoint result.

## Review checkpoints

Each cohesive checkpoint should have a review-branch commit, a concise list of accepted checklist rows, concrete validation, and known gaps. Keep source changes and their target tests together. Do not push to main, retag, or publish a release during this review.

| Checkpoint / commit | Change scope | Verification | Outstanding |
| --- | --- | --- | --- |
| Preserved baseline (`453a339`) | Pre-existing unreleased fixes; see above. | Source diff against `5e022a2` inspected. | All Windows acceptance checks and integrated regression suite. |

Use `cargo test --workspace --locked --profile fast`, `cargo clippy --workspace --locked --all-targets`, and a Windows build of `smooth-shell` as the integrated gates. Exercise the ordinary UI on the intended Windows host without overwriting the active user profile. Distinguish automated checks from hardware-, account- or fullscreen-dependent manual checks.

Handoff for each checkpoint:

- **Commit and branch:** exact hash and review branch name.
- **Changes:** concrete behaviors added/fixed; list acceptance rows covered.
- **Evidence:** exact test command/result; Windows interaction tested, profile used and limitations (without private data).
- **Outstanding / risk:** what remains unverified, missing, or still needs review; recovery behavior where applicable.
