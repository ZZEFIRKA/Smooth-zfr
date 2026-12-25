# Bluetooth battery evidence checkpoint

A paired-device snapshot previously combined every matching battery report using
one minimum. A unique stable container/AEP identity could report 80%, yet a
legacy name-only report of 20% would overwrite it in either order. The fixture
`stable_identity_beats_legacy_report_in_both_orders` reproduced the failure before
the fix (actual 20, expected 80).

The snapshot now accumulates evidence per paired device without changing its
public device identity/configuration. A unique **exact stable identity** takes
precedence over legacy friendly-name or incomparable-namespace fallback. The
lowest valid value at the same rank remains conservative for paired accessories
with multiple battery reports. A numeric authoritative unknown/out-of-range
report (including `255`) never becomes a fabricated lower-confidence percentage;
another valid same-rank report still supplies its value. If no exact numeric
report exists, the existing guarded legacy fallback is available. The fallback
cannot win duplicate names, comparable but different identities, an incomplete
paired inventory, or a disconnected device. A missing reporter display name
cannot discard an otherwise exact match. A fresh snapshot owns all evidence;
previous readings are not carried forward here.

Validation is synthetic: exact-vs-legacy permutation, valid/unknown same-rank
samples, incompatible identity namespace, duplicate exact ID, offline state and
incomplete inventory. Existing Bluetooth matching tests remain. No live Bluetooth
query, pairing, connection, firmware or configuration change during this review.
