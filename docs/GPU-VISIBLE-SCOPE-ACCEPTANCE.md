# GPU visible-scope acceptance (source review candidate)

The upstream-style GPU island is a deliberately absent/default-off built-in.
Only a currently composed visible GPU island or its explicitly opened
panel can grant a nonzero worker lease. Merely launching Smooth, opening
ordinary Settings, showing other stats, or storing a model preference
without the island cannot create a DXGI factory or PerfLib query. A native
call already in progress cannot be forcibly cancelled by a UI event; every
subsequent new factory/enumeration/description/registration/query retry or
process open/read checks the current lease, and revoked results/handles are
discarded/retired. A failed initialization is not retried on each timer.

Data proof: complete unique current DXGI LUID inventory, exact counter set,
registered names/counter IDs and accepted 64-bit counter types, bounded
strict PerfLib wire decoding, currently rechecked factory, process creation
receipt before and after the engine observation, and monotonic bounded
running-time deltas. One missing PID receipt makes the entire intermediate
aggregate observation incomplete: it cannot serve as a baseline for a
later apparent idle or smaller percentage. A bounded identity-proving
budget (1024 distinct PID receipts / 256 ranked active process paths)
fails closed rather than truncating a purported complete result.
The chart is the busiest **reported** engine only. Missing/expired,
ambiguous and partial data remain unavailable, never zero or an inferred
reset. Memory is the measured dedicated/shared bytes from exactly one
reported matching physical counter instance, not a claimed GPU-wide
total, budget, or percentage.

Automatic selection ranks only genuinely measured loads. If there is a
sole enumerated card it may be named without claiming a numeric load.
No sleep/temperature inference. A saved fixed preference is a model
signature, not a serial number. It binds only to a unique model's exact
current LUID in this process, retained across view leases. Removal,
ambiguity or different same-model LUID blocks implicit replacement until
the user explicitly changes selection. Across a fresh Windows process/
boot the saved model is not a physical-device identity promise. The
settings row explains this distinction.

Process labels are only requested by an explicit visible GPU details
panel; the aggregate requires minimal process-birth receipts but never
program path/name reads for the bar alone. Ranking uses the same process
handle for exact identity and path proof; if any positive contributor
cannot be identified the ranking is unavailable, rather than calling a
partial subset the top. Device read paths do not launch Task Manager or
new tools. A previous weak GPU button is intentionally removed; the
independently verified shared metric activation route may be integrated
later.

The old config schema and old accessible island IDs/order are unchanged.
The new GPU island is appended to the built-in ID vocabulary and is not
added to saved orders by startup repair. No broadening of the mechanically
frozen 1.8.3 rollback schema: a profile actually containing the opt-in GPU
island/adapter or GPU in a saved layout is incompatible with that old
decoder and must fail closed, not erase neighboring island order.
Future portable visual settings treat GPU as a local, nonexported slot.

This is source evidence, not proof of actual Windows hybrid-GPU dormancy or
driver compatibility. Windows PerfLib/metadata behavior and registration
formats are validated at runtime and refuse unrecognized data. No
DXGI/D3D device, vendor control, temperature probe or forced wake routine is
added. Some display drivers may still wake a device merely on enabled
metadata/counter observation. Verify enabled and disabled separately on
disposable Windows 11 profiles with iGPU/dGPU and disconnected/identical
adapters, tracing passive OS power state (no additional vendor polling).
Check hidden, game, monitor transitions, exactly disabled startup,
registration unavailable, reset/partial readings, unplug/replace during
query, taskbar moments, panel graph/ranking, memory instance and rollback.
Do not claim native coverage or release readiness before these tests.

## Exact local Settings selection receipt
The fixed-model selector no longer uses live-row generic `Act::Set`: a typed receipt binds the current Settings view/monitor, current visible GPU lease, exact unique `(LUID, model signature)` pair and previous selection. Pointer, keyboard and UIA cannot retarget same-label or recycled rows. Even if hardware is changed between explicit choice and the next sample, the worker receives the exact process-local LUID and refuses a same-model replacement; the persisted preference remains the model signature only. Automatic stays an explicit typed choice without requiring a new GPU read. No new polling, export, hardware or system configuration authority is introduced. Synthetic duplicate/reused/view-lease and before-first-sample replacement fixtures are included; physical GPU hardware acceptance remains separate.
