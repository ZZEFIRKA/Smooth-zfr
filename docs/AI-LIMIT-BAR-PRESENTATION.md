# Optional AI limit presentation

Port the upstream 0.7.1 session/week pair and per-account compact layout
ideas into the existing AI island. Settings → AI limits → On the bar:

- Classic: the existing 'How much to show' choice remains unchanged.
- Separate rings: one quiet marked ring set per already visible account.
- Marked numbers: the same mark and rings, with numbers instead of a
  duplicate full account name. Marks are the existing account name's first
  alphanumeric character, not a new provider integration or claimed logo.
- Session and week together: use the unique aggregate positive sub-day
  window and unique exact seven-day window, session outside the week.
  In a numeric style, show the two names and numbers on compact lines.
  Missing, duplicate, model-only, unknown-duration or expired observations
  never become a fabricated scalar or a second alias of one window.

Hover/accessibility gives actual account names, the selected window labels,
the existing used/left interpretation and missing/unmeasured status. The
full panel and existing click behavior, account seats, current source
consent, polling policy, notification observations, account history and
local data remain unchanged. Editing these two new visual controls only
redraws already held observations; it cannot start an additional provider
refresh. Historical local logs remain panel-only.

Both settings are default-off/absent in old profile encoding; an explicit
new bar style never overwrites the user's old detail preference. The
rollback 1.8.3 frozen schema is untouched: only the reviewed new enum and
boolean are projected for compatibility and retained in the exact backup.
Old 1.8.3 cannot honor these new opt-ins.

Portable fixtures cover missing/invalid/expired/ambiguous readings,
duplicate-alias refusal, default encoding, exact rollback projection, and
visual-only edit policy. The native source also contains an ignored
synthetic offscreen fixture for English/Russian/Polish, mixed DPI and
unchanged click/restore. Native rendering requires its Windows graphics
acceptance environment; no actual accounts, providers, devices, CLI,
or profile data were accessed or changed.
