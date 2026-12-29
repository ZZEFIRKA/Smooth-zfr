# Optional existing metric forms (N103)

Settings → Bar → Metric display offers Full (the previous/default view),
Compact, and Number only for CPU, RAM, logical-disk and network islands.
The mode is global, visual, default-omitted and never enables a hidden or
missing island, changes its order/anchor, per-display setting, click action
or full widget panel. GPU and side/upright layout paths are not part of this
cohort; a future vertical merge must use its effective axis admission, not
assume this horizontal rendering is validated on a side bar.

Compact keeps a ring/icon and the actual percentage (CPU, used RAM, disk
activity), or measured free bytes with the disk usage gauge. Number only
shows the same value without its gauge. Both retain full contextual
labels/details on hover and through the existing accessibility surface.
The network has no measured capacity denominator: in either short mode it
keeps both actual directional rates in stacked rows, not a fictional ring.

CPU uses one additional validity result from the **same existing**
GetSystemTimes observation and the existing previous counter values. A
nonexistent, first, failed, regressed or impossible interval is unavailable,
not an apparent measured 0%. The historical full-mode field and graph are
unchanged. Memory and disk totals are checked before deriving percentages,
and network readings must be finite nonnegative values in the existing
numeric formatter's range. Missing measurements show a dash/dim icon, not
zero, while a genuine observed zero remains a real reading. There is no
new provider, timer, query, reset, app session, additional sampling or
device write; turning the visual setting on/off simply repaints.

A known exact additive enum value alone is accepted by the rollback
projection; the mechanically frozen 1.8.3 schema remains untouched and
the local raw backup retains the selected preference. The old binary
uses the previous full layout. Other saved layout settings, workspaces,
themes and portable bundle contents remain unchanged.

Portable tests exercise exact absence/zero/error semantics, default
encoding, old profile/display layout preservation, horizontal-only
admission and rollback. Source-native synthetic fixtures additionally
cover the display readout and ignored Windows offscreen width/click/
tooltip/default-pixel restoration across English/Russian/Polish and
mixed DPI. Native graphics and actual shell acceptance remain separate;
no real computer or device provider was accessed by this work.
