# Optional battery-saver decoration reduction (N96)

Appearance → Motion → Pause music visualization in battery saver. This is
a narrowly scoped opt-in adaptation, not a change to the user's theme,
material, blur, window/reveal timing, or Windows power settings.

The existing startup and power/clock handlers already read
GetSystemPowerStatus. Retain the saver observation from that **same** call
independently of the battery percentage: SystemStatusFlag 0 = off, 1 = on,
every other result or failed read = unknown. The existing battery UI
filter/fields remain unchanged. No added query, timer, notification
registration, battery power-plan change or provider wake.

Only when the user explicitly enables the option and that existing
observation says saver on:
- Retire the existing decorative media-wave LevelFeed generation and its
  idle deadline; stop the existing audio visualization listener (not
  playback or Windows mixer/session controls). Reject queued old samples.
- Paint a static playback-state glyph in the exact previous native
  waveform rectangle, leaving player title, cover, progress strip, click
  target, panel, controls and Spotify transport/volume unchanged.

When saver becomes off or unknown, or the option is disabled, restore the
former decoration. No direct listener start: only the existing current
composed-visible-wave and playing admission can resume that feed. Ordinary
motion settings, actual audio, metadata/transport, user volume, notifications,
active timers/stopwatch, calendar, workspace and unrelated provider demand
remain exactly as before. Unknown preserves the original behavior; we do
not invent saver state from AC status, battery percent or power mode.

The local preference is false/default-omitted and is not included in
themes, workspaces or portable settings import. The only additive rollback
projection is its exact boolean; the frozen 1.8.3 schema remains untouched.

Basis: [Microsoft SYSTEM_POWER_STATUS](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-system_power_status),
[GetSystemPowerStatus](https://learn.microsoft.com/en-us/windows/desktop/api/Winbase/nf-winbase-getsystempowerstatus).
Only the existing power event/clock cadence is used, so observation
latency is that of the previous power read. No claim of measured energy
or performance savings; verify actual saver transitions on a disposable
Windows profile, including unknown/failed reads, active playback/transport,
timers and notification priority, hidden and restored native media pills.
Portable policy/config fixtures and source-native decode/generation/render
fixtures do not themselves prove native battery-life impact.
