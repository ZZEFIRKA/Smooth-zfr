# Review: native track metadata without opening the player

Source-only follow-up on the exact urgent tray review `44fb51988d773aa5b6c3c5036c19d1747d2d750d`, preserving its callback, physical foreground and denied-only fallback constraints. Related VPN/game behavior still needs actual user acceptance; see `NEXT-TRAY-FOREGROUND-REVIEW.md`.

- An empty but actually rendered visible Pill, media-enabled Home, or Music surface can refresh native Windows media metadata without opening the player. Current display/profile/native HWND visibility and Spotify-only policy determine the exact consumer; hidden or retired surfaces stop supplemental demand. One in-flight lease at a time, bounded four-second cadence, clear/regrant on current composition and explicit close/reopen; retry initial manager failure.
- Native metadata read is separate from preview/transport/provider operations; stale leases and replaced/unproved sessions cannot preserve or publish old data. Only the exact same-session transient receives the existing short grace. No extra OAuth, Spotify account, library or Web polling or writes.
- Native rendered playback/seek commands carry the selected source serial through pointer/keyboard/UIA activation and worker dispatch. A changed native session cannot receive an earlier displayed source's command. Existing Spotify Web transport and exact per-window preview controls remain separate; no new speculative session selection/action.
- Both focused bug reports are addressed at source level, not assumed reproduced on a user's machine. Synthetic scope/transport fixtures and independent static reviews precede the exact hosted default Windows MSVC gate. No real Spotify account/session, VPN tray callback, physical game/input, PC, public release, or main branch operation was tested or changed by this source review.

## Additional upstream async reliability fixes (separate source candidate)

- Upstream `3f988628` and `6467d762` are selectively ported: one
  monotonic three-second command budget for existing native media manager,
  metadata, thumbnail, and awaited transport operations. Optional art leaves
  a 200 ms reserve for exact source/control proof; pending timed-out or
  revoked WinRT operations are canceled on a best-effort basis. A late
  completion isn't a false action acknowledgment and cannot authorize
  another transport request. No new polling, account access, generic media
  keys, audio mixer volume route, or launch/foreground requirement.
- A cover is read to actual EOF in at most 64 KiB chunks, supports unknown
  reported size, rejects an empty body, positive declared-length mismatch,
  overrun, revocation and timeout, and retains the 20,000,000-byte/8-million
  source-pixel bounds. A missing/slow thumbnail does not itself invalidate
  good metadata or previously proved same-track artwork. Existing bounded
  artwork retry cadence is reused.
- Supplemental reads still honor the exact visible composition and selected
  session lease. A timeout without post-read exact source proof is not a
  same-session transient. Ordinary metadata events don't adopt a late
  result or art, and re-prove the selected WinRT object after sampling.
  Timeout/unproved selection retires the rendered source serial (including
  A → B → A before the next command); actual replacement drops its watch.
  Read-only invalidation clears controls without scheduling the separate
  Spotify Web/library provider; next genuine native event or already
  authorized visible refresh can recover. Existing preview fire-and-forget
  operations do not wait on the worker, and are not converted into retries.
  Normal event-driven provider routing is unchanged. The asynchronous
  budget is not a hard real-time guarantee: synchronous COM methods,
  cancellation and WIC work cannot be preempted by this worker; late
  return values cannot be made fresh again.
- Portable fake clock/operation/chunk regression fixtures and a Windows
  synthetic in-memory PNG fixture (no account/device) exercise the bounded
  policy. Actual Spotify process hidden/minimized and unresponsive third-party
  media provider acceptance remains a physical Windows test, separate from
  this source candidate.
