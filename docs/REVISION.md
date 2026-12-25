# Smooth-zfr revision handoff

This records the pre-release review checkpoint and the later live verification of the **Smooth-zfr 1.1.0** candidate, still based on **Smooth 0.4.1** plus upstream correction `be7aef9`. At the checkpoint, 1.0.0 was the latest published release. The upstream author is [fursonek](https://github.com/fursonek); this fork is maintained by [ZZEFIRKA](https://github.com/ZZEFIRKA). This evidence is not a publication receipt; final versioned build, release and asset verification must be recorded separately.

## Historical checkpoint scope and exact state

| Record | Value |
| --- | --- |
| Published source | `5e022a2` / `v1.0.0` |
| Preserved, previously unfinished work | `453a339` |
| Integrated source inspected for this handoff | `10112069c674830841a87a03409a3de2b4a7373c` |
| Final tested integration commit | `bf7d1cb7fd6aa0b2dd4659675e2991ba685fa986` (local integration lineage; published checkpoint contains the same source, plus this evidence record) |
| Final ordinary workspace tests | 186 passed / 0 failed / 9 ignored, exact archive in a fresh Cargo target: `cargo test --workspace --offline --locked --profile fast -j 4` |
| Final additional native or off-screen tests | Exact candidate: targeted off-screen material and both-theme Settings checks, isolated local Calendar bridge, current-account image probe (in memory only), Bluetooth and Windows audio policy read-only probes; 14 synthetic off-screen views rendered from the fresh released-profile binary. No live routing writes, real Spotify playback changes or installed profile changes. |
| Final all-target check, Clippy and Windows build | All-target check and Clippy passed (style warnings only). `cargo build --release --offline --locked -p smooth-shell -j 3` passed in a fresh target. Uninstalled `smooth.exe` 4,191,744 bytes; FileDescription `Smooth-zfr`, FileVersion/ProductVersion `1.0.0`; SHA-256 `7888B56A1B1B7346899F23A9B236256F6C580B195B58BAA169225ECAADF0D350`. |

Control snapshots were kept separate during pre-release review. The 1.1.0 candidate proceeds through the final release gate below without moving or overwriting the old 1.0.0 tag or asset. The [original acceptance checklist](REVIEW.md) records the initial baseline and detailed pass conditions; later live observations are recorded separately rather than retroactively marking every task complete.

**Evidence terminology:** Implemented means the requested behavior has a source path in the inspected build. Automated evidence means a deterministic logic test, native Windows executable test, or off-screen rendering test was run; these are not equivalent to interactive acceptance. Partial means the implementation intentionally stops short of the requested behavior. Live checks require the real app, device or Windows interaction. Results cited from individual work slices were run on those slices and are not substituted for the final combined test totals above.

## Local integration lineage (pre-squash; retained in local review branches)

| Integrated commit | Review scope |
| --- | --- |
| `096a32f` | Original comparison, support guide and acceptance checklist |
| `539b67b` | Calendar visibility, agenda and screenshot edit copies |
| `433a609`, `d7a3eea`, `1011206` | Spotify setup, absolute device volume, transport, provider response handling and queue correctness |
| `16ea91b` | Draggable settings, sliders, palette and material changes |
| `6210044` | Background-app panels, docking, taskbar input, Show Desktop and fullscreen changes |
| `86131cc` | Roadmap, release documentation and Windows executable metadata |
| `79c5d8d` | Per-app playback output preferences |
| `a8649c1` | Passive pointer-driven popups and outside-click behavior |
| `41a2bc5` | Notification destination activation |
| `a992a94` | Opt-in Bluetooth battery badge |
| `abdd27c` | Explicit Start-to-Smooth-bar projection and read-only native pin review |
| `450ad76` | Fullscreen keyboard input wake-before-focus ordering |
| `e650cb7`, `f57dde4` | Synchronized previews, steady screenshot/clipboard layout, palette-aware icon cache |
| `10c46e6` | Native GUID identities and conservative legacy tray group migration |
| `6a66a2a` | Current Windows account portrait; local custom override and fallback |
| `b336728`, `bf7d1cb` | Stable Bluetooth device identity, reject conflicting authoritative IDs, and accepted Spotify writes despite stale library reads |

## Earlier unfinished work

| Request | Status and source evidence in inspected snapshot | Acceptance remaining |
| --- | --- | --- |
| Start folders, ordering, search and app identity | Implemented across release and review. Five-row pins, drag-created folders and rename/ungroup actions; relevance, usage and recent-install sorting; installed application IDs and shortcut/window matching (including argument-bearing shortcuts). Tests: `pins_grow_to_five_rows`, `private_folders_survive_restart_and_unpin`, `private_search_sorts_and_filters`, `whose_window`, `a_shortcut_with_arguments_does_not_own_the_program`. | Interactive drag and launch checks with unusual shortcuts, games and installed apps. |
| Separate player, calendar, clipboard, sound and background popups; toggle from the same anchor | Implemented by distinct popup actions and layout; native geometry test `private_popovers_leave_toggle_targets_exposed`; pointer-focused panels avoid unnecessary activation. | Click each anchor twice, switch directly between panels, check mouse/keyboard focus and multi-display behavior. |
| Clipboard island and badge responsiveness | Implemented in release via `Act::Toggle(What::Clips)`, with later changes centering the icon, removing the blue badge, updating selection without repainting unchanged list textures, and preserving stash behavior. Stash and selection regression tests cover ordering, pinned entries and screenshots. | Live clipboard event, image, text, repeated badge updates and Win+V responsiveness. |
| Spotify, Windows/YouTube media sessions, stable pill width and queue | Implemented. Fixed non-toast pill width with adjustable slider; continuous media watcher and source arbitration; Windows media source takes priority with optional provider fallback; URI-based selection, queue/history and album/playlist continuation; successful mutation decoding. Tests include `playback_keeps_following_tracks_and_native_context`, `native_transport_state_takes_priority_and_web_is_a_fallback` and `provider_transport_uses_current_playback_and_refuses_to_guess`. | Real browser YouTube/Spotify transitions, art and live queue, seek/shuffle/repeat, account sign-in or device behavior under Spotify's restrictions. |
| Preview size and delay, Alt+Tab/close | Implemented; numeric preview sizes and hover delay, close buttons in Alt+Tab, immediate preview switching and matching integer-pixel window-frame/thumbnail animation. Native switcher geometry and animation tests cover wide previews. | Hover timing, real window thumbnails, focus and close actions on mixed DPI. |
| Notification app activation | Implemented. Notification destination no longer uses unrelated active app or toggles the target window. Deterministic `notification_focus_never_uses_an_unrelated_active_app`. | Click live toast/archive notifications to confirm correct app across packaged apps and desktop apps. |
| Drag a file over an app icon to restore/activate its window | Implemented in preserved baseline via hold-delay timer, drop-enter/leave cancellation and stable target. Delay in Bar settings. | Actual OLE file drag, hold over minimized app, change target, cancel and drop. |
| User settings, identity and persistence | Implemented: profile name, settings controls, theme/material preferences, local profile, config repair/round-tripping and separation from Smooth upstream. Start can load the current Windows account portrait in memory by default, with custom-file override, reset and opt-out/initials fallback. Demo/off-screen profiles never request the account image. An isolated real API probe confirmed a decodable current account image without logging its pixels or path. | Restore old preferences, exercise portrait selection/reset/fallback and live UI controls. |
| Fork-specific update channel and disable switch | Implemented in published release: About toggle, fork-specific release source, newer-version detection, asset digest/version checks, recovery path. Tests include `a_wrong_file_changes_nothing` and release rejection/selection fixtures. The metadata check in the appearance work slice confirmed the friendly PE description while keeping version and filename. | Never trigger a customer update during review; verify enable/disable and recovery against a safe synthetic release scenario, not a production rollout. |
| Calendar import and assistant integration | Implemented in published release and extended. Subscribed iCal feeds visible in distinct calendar panel, local calendar bridge and refresh handling; local event identity/dedup and synced hiding in review. Local PowerShell bridge test passed with a temporary profile. ICS support is read-only. | Real provider subscription changes and refresh timing; no cloud mutation or credential exposure during review. |

## Playtest feedback and requested fixes

| Request | Implementation / evidence at inspected commit | What remains before full acceptance |
| --- | --- | --- |
| Move Settings, keep it open after app switch, retain scroll | Implemented with title-bar dragging, monitor-clamped geometry, focus policy and scroll restoration. `moved_settings_are_clamped_to_their_monitor`; config, off-screen light/dark settings and compositor checks passed in appearance slice. | Interactively drag and edit near the bottom, change UI scale and monitor; verify focus/scroll and position. |
| Invisible bottom-right reversible Show Desktop | Implemented rectangular hit control and native Shell ToggleDesktop. Geometry test `start_and_desktop_corner_follow_the_screen_not_the_bar_button`. | Real reversible Windows interaction with previously minimized windows, multiple displays and auto-hide. |
| Absolute Spotify player volume | Implemented independent desktop accessibility ranges and supported active Spotify Web API device, source-specific pending UI and mute restoration. Target/round-trip, device validation and acknowledgement tests. A writable native Spotify slider was observed without changing playback. | Test actual volume writes at multiple starting levels and verify device switches/unavailable state with consent; no claims of live volume mutation. |
| Retrospective Start apps/folders reflected in the standard Windows taskbar | **Partial by design.** Explicit Start IDs from older profiles project onto Smooth; deduplication, preservation of independent native/manual base, source removal, toggle, native comparison and manual workflow. Pure migration/projection tests, native malformed/unknown/empty snapshot parser test and native shell arrangement test passed. Folders remain virtual Start groups; recognized members are eligible individually. | Native Windows pins are read only; perform native pin/unpin manually through Windows. Do not write undocumented registry data or claim silent Windows mirroring. |
| Easy Redirect URI copying and tutorial | Implemented Settings Copy control that keeps settings open, shared callback value and short guide to create a Spotify app and enter Client ID without a secret. Callback fixtures verified. | Real clipboard copy, link and optional Spotify app setup in an authorized test profile. |
| Configurable headset charge badge | Implemented opt-in selector, supported Windows-reported percentage and unavailable state. Stable device IDs, conservative legacy-name migration, matching and persistence fixtures; one real Bluetooth battery report read successfully in the isolated media work slice. | Check actual headset, reconnections, absent reports and multiple devices. No fabricated charge values. |
| Promote tray apps into separate panels; group, split, move, remove and re-add them | Implemented for background/tray apps with native GUID identity when available, conservative migration of unique legacy keys, config repair and allowed anchors, group/item drag paths, context operations, and central settings add/remove. `background_panels_round_trip_split_move_and_remove`, `anchored_groups_stay_apart_and_at_the_edges`. | Live tray apps, merging into existing groups, moving members out, restart and absent/reappearing icons. **Arbitrary mixtures of non-tray widgets are not implemented.** |
| Language dropdown | Implemented in settings and persisted config. Native light/dark off-screen settings test covered controls at slice level. | Interactive selection and reopening. |
| Colour palette, hue wheel and exact custom colour | Implemented common editor for glass, accent, shadow, outline and background, with presets, automatic where appropriate, colour wheel and exact value. Config roundtrip and native material/off-screen controls checks. | Verify actual custom selections, contrast and persistence across live theme changes. |
| Screenshot editor | Implemented preparing a fresh editable copy under Pictures, retaining the original stash item. Immutable copy/no overwrite fixture and off-screen shot UI rendering passed. | Launch real Paint/editor, draw/save, inspect output and test copy/drag; no actual Paint launch claim. |
| Native taskbar must remain hidden when Smooth owns it, including fullscreen repeated presses | Implemented foreground rehide checks and bare-Win behavior for fullscreen games while passing other combinations; policy tests cover bare Win and game combinations. Purposeful restore/quit and trial mode still expose native Windows. | Live repeated Windows-key sequence, exclusive and borderless fullscreen on multiple displays, admin/elevated limitations. Native suppression is not yet certified for every application. |
| Per-app sound output; clear selected device and choose new one via dropdown | Implemented preferred endpoint per app with reset to Windows default, capability gating, endpoint identity and rollback when a role fails. Global output/input options remain directly visible. Native Windows route query succeeded read-only; synthetic rollback/identity tests passed. | Actual two-app/two-device route writes, playback restart where required, disconnected devices and persistence. **No endpoint write was performed on the review host.** |
| Remove Power and Background from brightness panel | Implemented separate status controls; brightness/quick settings still exposes brightness and other ordinary controls. | Live reachability and panel layout at narrow scale. |
| Accessible hit grips, movable player, movable left/right/centre panels | Implemented larger island grip, drag threshold and anchored layout including player. Native/pure layout tests cover accessible anchor and side placement. | Actual drag from grip and normal clicks; mixed-DPI/auto-hide interactions. |
| Entire bar clickable with Smooth context menu | Implemented blank-strip right-click and island context menus; the edge strip is excluded when hidden so fullscreen content does not receive a surprise overlay. | Right-click between islands and on blank backing with both visible and hidden states. |
| Background icon ordering | Implemented inherited persistent tray ordering, preserved by promotion and grouping. | Reorder actual icons, reboot/reappear and verify no duplicates. |
| Delete agent-added schedule items | **Partial by design.** Local events can be deleted; subscribed iCal events can be hidden locally and restored. Stable feed/UID/occurrence keys, renewal, hidden agenda/next-pill and inbox dedup tests; local PowerShell bridge passed with temporary profile. Paged agenda. | Real feed refresh/recurrent occurrence and local restore. Google Calendar or other remote event deletion requires its authorized writable interface; Smooth hiding never deletes provider records. |
| Shadows, transparency, background, blur fade, vertical position, outlines and independent lower bar | Implemented extensive material configuration and numeric sliders. Premultiplied shadow/compositor tests, off-screen light/dark appearance and config migration tested independently. | Appearance with actual light/dark animated wallpapers, theme switching, glass fade and different GPU/display scaling. |
| Dynamic wallpaper/background continues when opening menus | Implemented passive pointer-driven focus policy, explicit keyboard promotion when typing, outside-click monitor coordinates. Native policy tests and integrated targeted checks. | Live Wallpaper Engine, other background sources and switching among menus. Do not claim vendor-specific animation verified. |
| Start opens centered at monitor bottom | Implemented monitor-relative placement rather than the clicked island anchor. Geometry tests cover placement, bounds and corner. | Mixed DPI, negative-coordinate secondary monitors and actual repeated Start opens. |
| Steam/background app context menus appear above Smooth | Implemented clearing the open tray popup before right-click forwarding and proper monitor-coordinate conversion. | Live Steam and multiple tray vendors; confirm topmost ordering, dismissal and no stranded overlay. |
| Auto-hide has no desktop gap below fullscreen apps | Implemented reserved-area/near-fullscreen fixes and hidden strip logic. Native/pure boundary fixtures. | Visual proof with maximized and exclusive/borderless full-screen apps, display edges, monitor scale and restoration. |
| Slim bar retains chosen colour | Implemented retaining configured material paths on resize/recreation; config custom-colour roundtrip and light/dark render checks. | Actual Slim toggle/restart with custom glass, independent backing and light wallpaper. |
| Numeric sliders for size settings | Implemented for interface scale, app icons, player width, window previews, outline widths, bar offset and other relevant material sizes. Config bounds and off-screen controls tests. Timing choices such as hover delay are not size settings. | Operate by mouse/keyboard, check min/max and labels; exercise UI accessibility. |
| Public English discussion for suggestions, feedback and help | Published and verified under the repository owner: [What should I add to Smooth-zfr next?](https://github.com/ZZEFIRKA/Smooth-zfr/discussions/1). It links to Ideas, Issues and Q&A/support. | Monitor feedback as appropriate; avoid duplicate threads. |
| Explain the fork's differences from original | Implemented README release comparison against Smooth 0.4.1 and upstream correction; docs include true upstream and fork maintainer attribution. Changelog separates Unreleased from 1.0.0. | Keep claims accurate as review commits are added; do not call unreleased changes downloadable from the stable release. |

## Verified work slices (not final aggregate)

- Appearance: native all-target check and 145 regular workspace tests at its slice; ignored native `private_settings_controls_render_in_both_themes` and `private_live_material` explicitly passed. Light and dark off-screen Settings renders inspected. PE metadata checked after build.
- Calendar/screenshot: 145 workspace tests at its slice, including identity/dedup, hidden agenda/next-pill and fresh screenshot copy; optional PowerShell bridge test passed with temporary local data. Off-screen calendar, shot and feed-settings images rendered. Passive popup slice subsequently passed 147 tests; targeted integrated policy test and check at `a8649c1` passed.
- Media: 152 workspace tests and 7 ignored at its slice. Real read-only observations: Spotify writable slider exposed, Windows preferred-output query worked, and a Bluetooth battery report was available. Playback and routes were not changed.
- Taskbar/notification: 148 regular workspace tests and 6 ignored at the notification work slice, including real config serialization, group membership operations, anchor/grip/corner geometry, borderless fullscreen tolerance, bare-Win keyboard policy and notification destination selection. No live Show Desktop action, Steam menu, OLE drag, or auto-hide work-area transition was reproduced.
- Pins: 83 core unit tests; one native parser fixture and one native shell scenario passed; Windows shell check passed. No writes to Windows taskbar pins.

Counts above refer to overlapping suites from separate checkpoints, so do not add them. Final combined verification and actual candidate hash belong in the first table.

## Live verification after checkpoint 66ac93e

These observations came from the Windows host after the 186-test checkpoint. The earlier automated and 14 off-screen render results remain distinct from real interactions.

| Workflow | Observed evidence | Remaining limitation |
| --- | --- | --- |
| Google Calendar subscription | Actual synchronization was checked against the expected entries and matched. Local calendar operations and feed identity/hiding had already passed isolated tests. | The subscribed feed is read-only. Hiding/restoring in Smooth is not editing or deleting an event at Google. |
| Screenshot editing | A synthetic screenshot actually opened in Paint and was edited during the Windows acceptance work, using the editable-copy workflow. | Do not assume every external image editor has been verified. |
| Windows per-app output routing | A silent synthetic audio session on Windows was assigned an output and reset. Only one physical output was available in the test. | Switching a real pair of physical output devices and hardware-specific restart behavior still need verification. This was a controlled test, not a claim that unrelated user audio routes were changed or tested. |
| Spotify volume | The native accessibility control was exposed but the real native volume operation did not produce the required result. The supported connected Web API playback-device path is the advertised absolute-volume mechanism for 1.1.0; the native path must not be presented as verified. | Record the final media correction and its tests. Real Web API volume requires an authenticated supported device; account/device restrictions remain. |
| Other shell controls | Prior in-process fixtures and native Windows off-screen graphics views exercise settings, popovers, geometry, identity, grouping, preview synchronization, clipboard and palette behavior. | These are not proof of every interactive Steam, game/fullscreen, wallpaper, multi-display, Bluetooth or Spotify behavior; retain the earlier live-acceptance distinctions where no live observation was recorded. |

## 1.1.0 release gate

| Record | Value |
| --- | --- |
| Final versioned source commit | **TO FILL AFTER MEDIA CORRECTION AND VERSIONED INTEGRATION** |
| Final workspace tests and all-target/Clippy results | **TO FILL: exact commands and results** |
| Release-profile Windows build | **TO FILL: executable size, SHA-256 and PE version metadata, with local source paths remapped** |
| Isolated trial and outstanding runtime caveats | **TO FILL: verified behavior and limitations** |
| Stable release/tag and verified uploaded asset | **TO FILL ONLY AFTER PUBLICATION AND DOWNLOAD VERIFICATION** |

Before publishing, verify all six inherited workspace packages are 1.1.0 with dependency resolution unchanged; check `smooth.exe --version` reports `Smooth 1.1.0`, the PE product version is 1.1.0 and the original filename remains smooth.exe. Build without including private profile data or credentials. Verify the exact GitHub asset size and digest against the local release executable. Publish the new stable tag only after final acceptance because enabled installations will start automatic updates when GitHub marks that release latest.

## Historical release and live Windows review gates

1. Review the final diff and ensure only the review branch is updated. Confirm version and original executable name are still 1.0.0 / smooth.exe. Verify the working tree is clean and no personal data, tokens, calendar feed URLs, media metadata, screenshots, debug dumps or local paths entered the commit.
2. Record exact commands and results for workspace tests, all-target build/check and Clippy. Run supported native off-screen/material/geometry fixtures under isolated data where needed. Do not blindly run ignored tests involving a real Spotify account or physical audio devices.
3. Test the real Windows shell in a controlled trial or approved isolated profile. Verify exit and restore before testing fullscreen suppression, repeated Windows-key actions, mixed DPI, multiple monitors, context menu layering, taskbar recovery, tray groups, Show Desktop and settings movement.
4. Use the actual Spotify/YouTube/Wallpaper Engine, Steam, Paint and audio endpoints only where needed and authorized; record observed outcome, not assumptions. For calendar check provider integration read-only; never pretend local hide is remote deletion.
5. Review portrait fallback and the actual application UI in an isolated profile; update the handoff and Unreleased changelog for further changes.
6. Return the review-branch commit, exact test totals, artifact hash (if built), limitations and requests requiring interactive acceptance to the main reviewer. No automatic release, tag or main-branch merge.
