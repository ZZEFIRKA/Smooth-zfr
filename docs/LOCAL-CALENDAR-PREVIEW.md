# Local calendar preview (private source review)

This is the additive counterpart of Smooth 0.7.1's local calendar file support,
not a new URL scheme or a migration. Settings → Integrations → Calendars →
Local calendar file uses the explicit Windows file picker. An admitted file
adds a read-only preview to Home and Calendar until Smooth exits or the
preview is removed. An unsuccessful, canceled or superseded selection does
not replace the previous preview.

The import uses the existing bounded iCalendar parser and its normal window
of 60 days behind to 370 days ahead. Recurrence, timed midnight, all-day spans
and timezone conversion retain existing semantics. Plain UTF‑8 (including a
BOM) and BOM-marked UTF‑16 LE/BE are accepted. It only opens one regular
`.ics` on a fixed local disk; network/relative/device paths, alternate
streams, reparse points, substituted drive aliases, ambiguous short names,
multi-link files, malformed text and files over 8 MiB fail closed. Canonical
held file and ancestor identities must stay on the selected fixed volume;
unsupported file identity APIs fail closed. The modal picker is the explicit
selection authority even if Settings loses focus or closes when the native
dialog is shown; a missing/recycled owner at opening, global visibility
retirement, exit or a display change cancels that worker instead.

The selected source file, its path and its parsed rows are not saved to
Smooth's profile. No subscription refresh reads this source later; no event
links, attachments or notification/alarm actions run. This does not alter
online calendars or user-created appointments. 1.8.3 rollback has no new
persisted data to migrate and cannot offer this session-only preview.

Windows review: select a synthetic file from the direct Settings row and from
search; cancel and replace; try a redirected/junction folder and wrong
extension; verify both Calendar views, date spanning and scrolling. Lock
or change displays during a slow test import and confirm the old worker
cannot restore a preview. No personal calendar file is needed.
