# Optional network speed units (N105)

Settings → Bar → Network speeds offers the existing byte-per-second display
(default, unchanged for valid observations) or decimal SI **bit/s**. The chosen
unit applies consistently to the existing full and compact/number-only
network bar, its hover/accessibility detail, the open network panel's transfer
values and its graph scale label. Directions, current network observation,
graph samples, chart scaling, click action and provider demand are unchanged.

Bit mode multiplies already measured bytes/second by eight and uses
1000-based kbit/s, Mbit/s, Gbit/s, Tbit/s, Pbit/s, Ebit/s as appropriate.
Decimal punctuation follows the current display language; Russian uses
unambiguous localized bit units and other languages can use canonical SI
labels. Missing/nonfinite/negative/out-of-range values are unavailable,
actual observed zero is a true zero, and positive values below the display
resolution are explicitly shown as less-than rather than apparent idle.
The previous valid byte formatting and reserve width are exactly retained
when the option is off. No adapter selection, data source, native operation,
timing or additional query is added.

The new local boolean is default-omitted and is the only additional reviewed
rollback scalar; the frozen 1.8.3 schema remains untouched. Its exact raw
backup retains the preference while an older binary uses bytes/second.
No island is enabled, hidden or rearranged, and existing workspaces, theme
data and portable import behavior keep their prior meanings.

N104 disk selection is deliberately not included: the existing capacity-only
disk read has a drive letter/label, not a proven stable volume GUID. Exact
volume identity is currently established only as part of the already
authorized Activity query. A persisted drive letter could silently be reused
by a new volume. Do not turn on Activity or add volume queries solely to
support a visual preference; a separate bounded identity design and Windows
acceptance are needed before supporting persistent exact-volume selection.

Portable conversion/config/rollback fixtures and source-native synthetic
labels are included. The ignored Windows offscreen fixture covers all
existing meter formats, network panel, settings reachability, locale and DPI
and default pixel restoration. Native graphics and actual shell acceptance
remain separate; no network provider or actual user device was queried.
