# Optional grouped AI panel (N118)

Separate from the optional session/week and alternate-ring **bar** displays,
Settings → AI limits → In the panel offers “Accounts of one service together”.
It is off by default and absent from the legacy encoded profile. Changing
this option only repaints existing cached observations; the previous AI
source/refresh policy and provider permissions remain unchanged.

A group is a **visual card** for the exact existing case-sensitive service
name. Order of first service appearance and account order inside each service
are stable. Hidden seats remain hidden. Historical local logs (unverified
accounts), blank/control-containing producer names and different service names
remain independent; singleton cards use the original renderer. Identically
named accounts are separate rows, never merged, summed, deduplicated, or
assigned new identities. No account IDs or source details are newly exposed.

The group shares only its service header and outer padding. Every account
keeps its existing window labels, measured used/left percentages, explicitly
unmeasured/expired readings, reset information, pace marker, warnings and
manual reset count. Compact full-width rows avoid loss/truncation of evidence
from a narrow two-column layout. Read-only tooltips/accessibility labels
preserve long text without adding a clickable action. A reserved line for
potential time-dependent pace warnings keeps the multi-account card height
stable over a reset; scroll extent and painting use the same height formula.
The original separate-card path, click/gear action and bar layouts are
unchanged when disabled.

The exact additive boolean is the only new rollback projection; the frozen
1.8.3 schema stays unchanged and the raw backup retains the option. An older
binary displays its prior separate cards. No provider, data/account lookup,
CLI invocation, new poll, profile reset, live install or release is part of
this source change.

Portable tests exercise exact grouping, hidden/history isolation, duplicate
account-name preservation, default omission and rollback, and no refresh
from the visual option. The source also contains an ignored Windows
offscreen fixture for English/Russian/Polish, mixed DPI, all visible window
labels, scroll extent, read-only action roles, settings reachability and
legacy pixel restoration. Native graphics tests and real-profile acceptance
are separate from the portable suite and must not be claimed without being run.
