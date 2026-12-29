# Optional Windows volume-key sound (upstream N29, narrow)

- Default off, Settings → General → Sound → Volume keys sound. This
  optional subset covers only already consumed, unmodified physical local
  master-volume up/down keys. The existing hook must actually accept the
  key; injected, pass-through, helper, ordinary wheel/slider/UIA, mute,
  microphone, app volume and all Spotify operations retain prior behavior
  and never request an extra cue. Windows-classified mouse messages alone
  cannot establish a strictly physical input origin, so sliders are
  deliberately not included.
- The system-default event alias (not a bundled/delivered sound file) is
  invoked via Windows `PlaySoundW` with `SND_SYSTEM|SND_ALIAS|SND_ASYNC|
  SND_NODEFAULT|SND_NOSTOP`. No synthesized key, generic/default fallback,
  setting changes, new polling, account/device searches, or foreground
  change. The user's existing system sound scheme and notification mixer
  apply. Microsoft documents that the system notification session uses
  the default render eConsole role:
  https://learn.microsoft.com/en-us/windows/win32/coreaudio/notification-sounds-for-legacy-audio-applications
- Fresh exact local key receipt (450 ms), current opt-in generation,
  same normal medium foreground process/thread/window + process birth,
  no fullscreen/covered/sensitive mode, and actual before/after master
  endpoint observation are required. Both active eConsole and eMultimedia
  must identify that same exact endpoint, setter and mute operation must
  succeed, and actual unmuted scalar change must be near the request.
  Known suppression, mute, endpoint mismatch, ambiguity, or no change
  stays silent. Recheck Windows notification/presentation state and
  WinRT notification mode; missing/unavailable state is silent. Limit
  attempts to one per 350 ms, including unavailable alias. The bounded
  event-driven sound worker is launched lazily only for an accepted
  master adjustment; it re-reads the exact endpoint and original
  acknowledged scalar. A delivered device change or a newer local
  master-volume command revokes its generation; full-queue, stale,
  changed or disconnected requests are silently discarded.
  DND/sound checks cannot block the normal master-volume command worker.
- Device/foreground state can change after the final OS queries; the
  legacy OS sound mechanism offers no atomic explicit endpoint argument.
  This is a conservative current receipt, not a guarantee of transactional
  routing, and the worker never forces or substitutes a device. Native
  notification and default-device calls are synchronous OS operations;
  a late check cannot authorize sound. No detached retry, timer or
  polling work is scheduled. No sound API invoked in tests.
- The separate rollback projection accepts only the new Boolean setting
  and preserves the raw backup. The portable settings bundle/legacy
  defaults and Spotify volume modes are unchanged. Physical multi-output,
  mute/DND/foreground and responsive key-repeat acceptance require an
  actual Windows x64 test on a consenting user's disposable VM/device.

The optional key cue also respects Smooth's own quiet toggle and active Focus
countdown, not just Windows notification state. Transitions revoke the queued
cue generation without changing the existing timer-completion sound.
