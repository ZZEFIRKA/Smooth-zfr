# Selective Smooth 0.7.1 review

Source-only checkpoints start at Smooth-zfr `v1.8.3` (`a296e11`), not the
withdrawn 1.9.0. The comparison is original Smooth `v0.6.0` (`f8599a83`) to
`v0.7.1` (`0b93af7`). The upstream lock stays unchanged: these are narrow
ports, not an upstream merge or claims of full 0.7.1 parity. Read the upstream
changelog alongside this ledger; the separate, off-repository impact graph is
an aid for finding sources/tests, not proof of activation or coverage.

| Area | Disposition in the cumulative third review |
| --- | --- |
| Persistent profile, disabled widgets, pins/hidden apps, shortcuts, themes, per-display settings and detached panels | Keep the exact 1.8.3 model and `config.toml` path. New options are opt-in and omitted when inactive. Ignore but do not modify `config-zfr.toml`. No first-run import, layout reset or hidden-widget revival. Test the real loader with a synthetic existing profile. |
| Sound mixer/advanced routing, Spotify/Discord controls, current media, calendar notification center/reminders, tray, remote-device battery | Fork owns these features. Do not copy upstream variants over them. Native device/account tests remain separate; no new permissions. |
| Settings | Port existing search field into the wide-screen sidebar and add section/localized-English matching; preserve categories, controls and compact fallback. No upstream import/export, wholesale reset, reorganized Settings, or general profile watcher. |
| Start, calculator, dates and timers | Port app-only search fallback, safer numeric parsing, explicit ISO date arithmetic and supported timer forms; preserve default sorting and existing Start geometry/start pins. Stopwatch is explicit, never replaces an active timer. Do not claim all upstream date locales, Start sizes/anchors, Windows tools or Everything search. |
| Alt+Tab, taskbar, multiple displays | Reconcile existing Explorer ownership, bound early readiness/retry, and prevent covering with a stale work epoch. Respect existing Smooth Alt+Tab in fullscreen; fix Shift and cancellation focus. Port explicit same-display filtering, off by default. Existing switcher hover already does not select. More modes, flashing attention, work-area/reservation and wallpaper improvements need separate review. No new elevated helper commands, no UAC bypass; protected system contexts cannot be promised. |
| Clock, Weather | Port optional date formats leaving Day and seconds unchanged; preserve true zero, reject missing readings, and ignore forecasts from a former selected city. Keep current provider and units. Choose an existing forecast day to see its already-fetched sampled hours in the same pane. Full seven-day interactive detail, additional conditions and opt-in air quality need separate adoption; no new Windows location access. |
| Vault, Clipboard | Port explicit, local QR preview for a selected ordinary HTTPS link. No automatic clipboard export, network scanning or auto-open. Keep old history and ownership. OCR, color transformations, retention controls, and an encryption migration are separate (do not switch stores in a point update). |
| Notification latency and Electron links, the upstream 0.7.1 point fixes | 1.8.3 already uses bounded 1.5 s polling (not the upstream 0.7.0 folder-watcher regression). Read DB/WAL attributes from shared handles after the same OS grant, with bounded polling if the stamp is unavailable. Physical WPN timing and exact Electron activation still need independent validation. Do not add a generic Electron callback or overwrite the fork's delivery/permission paths. |
| Vertical/ends/continuous bar, islands and Windows-like layout | Not ported; requires adaptation to typed per-display anchors and user-owned groups. No default override, folder loss or forced new islands. Existing status reordering stays. |
| Quick settings, stats, Win+X, touch, virtual desktops and GPU | Port off-by-default Quick slider percentages without resizing/replacing the mixer; display Windows uptime only in existing CPU details. Opt-in Win+X offers fixed local Windows tools in ordinary contexts, keeps native elevated/fullscreen fallback and Start right-click power. Other Quick tiles, touch, GPU and desktop islands remain separate. |
| Appearance, localization, calendar sources and AI changes | Existing styling, independent translation catalogs (including RU/PL), reminders and consent boundaries stay. RTL and alternate calendars, clipboard/OCR, stronger data integrations and broader upstream locales require targeted work rather than file replacement. |
| Packaging, ARM64/Windows 10 and File Explorer | No version, main, tag, release, installer or production workflow change. Win10 capabilities and ARM64 packaging do not establish support without independent builds and disposable native runtime/upgrade tests. Private Files remains separate. |

The guarded **rollback** is an additional fork-only feature, not an upstream
port. Review artifacts still identify as 1.8.3 and cannot perform the action.
See [STABLE-ROLLBACK](STABLE-ROLLBACK.md) for the audited compatibility pair,
profile preflight, safe failure modes and required Windows acceptance.

Required gates: locked portable tests and MSVC/GNU all-targets; independent
offscreen Settings, Start, clock, QR, Quick and Weather tests; on a real physical two-display
Windows machine separately check actual Arknights/elevated-window repeated
Alt+Tab, Escape, taskbar/Explorer restart and registration, retained profiles
including disabled items, and native OS recovery. Do not consider a compile or
offscreen test proof of all fullscreen modes. Do not publish a release from
this branch.

## Fifth cumulative checkpoint

- Keep Spotify volume internal-only. Prior Web reads cannot restore actions
  across the full authorization-scoped shared Retry-After. Identified cached
  playback stays visibly last known; independently proved native playback can
  take precedence. Require live rendered native row/track/control evidence
  for ancillary actions rather than guessing from an ambiguous UIA tree.
- Add explicit CSS RGB/HSL text copy for an exact regular clipboard hex
  color, not automatic paste, history, cloud or permission changes.
- Add an optional pointer-drag layout lock, leaving intentional menu,
  keyboard or Settings changes available. Explicitly changed pins win over
  a retired live preview. Preserve old layout defaults and raw profile.
- Add optional, measured Caps Lock and Num Lock hints on an already visible
  pill. No forced reveal, extra hook, injected input or elevated helper
  command. Actual Windows hook delivery remains a physical test.
- Add a collapsed editor for the eight existing Quick tiles, with exactly
  the old order by default. Change only tile position, not Network, Sound,
  the sliders or the native actions.

Local calendar file preview, OCR, settings file transfer, virtual desktops,
new language catalogs, GPU and vertical bars are separate lanes. Do not
count their prototypes as returned end-user features until their own gates.

## Sixth cumulative checkpoint

- Add 22 upstream left-to-right languages without replacing any existing
  catalog. The menu offers Auto and 38 languages. An explicit old language
  keeps the same stored value and formatting; Auto may now recognize more
  Windows display languages. RTL and wider locale-aware numeric formatting
  are separate. A profile explicitly using a new language is not passed to
  the older rollback target.
- The displayed Home calendar can move one week/month per wheel detent
  only inside its date grid. Timers get an explicit **+5 min** action for
  the same active countdown, including a paused countdown; no timer starts
  automatically or replaces Stopwatch. Existing reminders stay unchanged.
- A small weather header link opens the seven-day outlook inside the
  existing pane, retaining the current next-hours and daily drilldown.
  Add measured rain chance, UV and sunrise/sunset for the selected city
  to the existing forecast request; no additional location access.
- Add optional Windows Documents, Downloads and Pictures links beside the
  current Start power controls. Existing pin geometry, native exclusions,
  folder order and the three original footer actions remain unchanged by
  default. New links launch only from the current visible exact action.
- Add an optional read-only virtual desktop status indicator, off by
  default. It enters the existing typed status order only when explicitly
  enabled. Show an index only after the registry and public Windows desktop
  API agree; do not rename, move or switch desktops.
- Offer Task Manager inside the existing metric popup when its heading
  fits. Use the fixed system executable on an exact current action, not an
  arbitrary command, and do not require enabling Win+X or elevating Smooth.

Clipboard OCR, local calendar previews and privacy-limited settings files
are still isolated candidates. Hardware/UI acceptance still includes real
multiple virtual desktops, actual signed Spotify and Connect devices,
Arknights/other fullscreen apps, and Explorer restart on two displays.

## Seventh cumulative checkpoint

- Add an explicit local text-recognition button for one selected, owned
  clipboard picture. Limits, source reproof and revocable display prevent
  a delayed read from resurfacing after dismissal. Uses an already
  installed Windows OCR language, without uploading or continuous scans.
  Copy is a separate action. A conservative secret heuristic can mask
  ordinary text too; it is not proof that all secrets can be recognized.
- Preview a deliberately chosen local `.ics` for the current session, not
  as a permanent account, source, reminder or file watcher. Local regular
  file checks disable redirects, external links and attachments. A canceled
  or rejected file does not discard an existing calendar preview.
- Offer bounded portable settings files under Appearance. Import previews
  selected safe groups and omits local identities, decorative additions,
  accounts, paths and device data. It requires a separate Apply and permits
  one exact Undo after a confirmed save. Export never replaces a file.
  The separate default appearance review resets only color/effect choices,
  not geometry, font, widgets or entire profiles; it also requires Apply.

The supported native path must still be exercised on a disposable Windows
installation with synthetic local files and an already-installed OCR
language. No production tag, installer, account, profile migration, or
private Files changes; the previous Spotify internal-only volume contract
stays intact.

## Eighth cumulative checkpoint

- Add optional running-app Lines or no ordinary markers. The old Dots,
  positions, window actions and attention warning remain the default.
  Separately hide the decorative edge glow without changing bar reveal,
  reservation, wake timing or existing click targets.
- Customize only passive task hover previews: legacy, several windows on
  that display, or off. Explicit chooser and app/window commands stay
  available. In Start search, plain Right from an exact confirmed field end
  can focus the already-rendered selected result's actions; normal editing,
  IME, Enter, Tab and launch behavior remain unchanged.
- Optionally show Windows-observed regional digits on the taskbar clock and
  date for the selected supported LTR locale. Off/unknown use the old ASCII
  view. Calendar entries, timer, keystrokes, search, commands and input are
  not transformed; this is not RTL support.
- Optional song progress only paints the bottom of the existing media pill
  from a fresh proved source, never requests playback data independently nor
  introduces a new action. An optional measured keyboard-language hint uses
  the existing layout poll and only a currently visible pill, after stronger
  notices/timer priorities; existing keyboard operations are unchanged.
- Add optional paired short/week and per-account compact AI meter modes for
  already-observed seats. The legacy appearance and sampling are unchanged;
  unreported or ambiguous observations are not turned into usage numbers.

Astra's submitted vertical bar, native touch, graphics adapter stats and
Windows 10/ARM64 review builds are independent correction lanes. None is
part of this checkpoint or ready for a production rollout from source review
alone. The optional Shift-click launcher also remains an isolated input
candidate while touch ordering is evaluated.

## Ninth cumulative checkpoint

- Optionally use Shift-click on an exact known taskbar app to request its
  existing normal new-window action. Ordinary clicks, menus, Start pins and
  app drag remain unchanged. No elevation, alternate command or guessed
  executable; a single-instance app can still reuse its own window.
- Optionally group existing AI panel rows by exact service, keeping
  measurements, labels, warnings and reset times separate per account.
  Existing individual panel cards remain the default. Grouping adds no
  account, read, request, refresh, or derived total.
- Choose fixed-width content only for the resting pill. Preserve calendar
  agenda, player, notifications, timers and existing priority. Show the
  existing greeting/year by default; alternative date, greeting, recent
  already-observed weather, short local text, dot and blank do not change
  its space or actions and do not request additional data.
- Optional compact/numeric forms for existing CPU/memory/disk/network
  meters use actual already-observed values, distinguish absence from zero,
  and leave each current popup and click action unchanged. The stock forms
  remain exact and no GPU, driver or adapter probe is part of this block.
- Edit the two original 5/15-minute Home buttons, add up to sixteen timed
  presets or turn presets off. Only an exact current idle control can start
  a countdown; never replace an active Focus, countdown or Stopwatch.
  Long/multiple choices use a bounded menu. Manual entry, +5 and Focus stay.

Astra experimental touch, vertical bar, graphics and platform diagnostics
stay independent from this checkpoint. The user PC and release metadata
remain untouched; physical acceptance, rollout and any new release require
a separate explicit decision.
