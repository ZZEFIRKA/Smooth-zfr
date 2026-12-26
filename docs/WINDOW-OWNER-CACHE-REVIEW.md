# Window owner cache review

Base: `15ab4c2` (next performance/controls candidate). Source-only checkpoint.

The running-window lister previously reused PID, AUMID, executable and minimized size by numeric HWND alone. If a different process reuses a handle between enumerations, the new window could remain grouped under the old app until some later enumeration omitted that handle. PID-validated consumers could also reject the resulting stale tile.

- Sample the existing listed PID on each eligible window; hosted Store windows retain the content-PID rule. Keep the expensive owner metadata cache only for the same HWND and PID. Recheck after metadata lookup before accepting a new owner.
- A different PID starts with no prior metadata or minimized extent. A zero PID or racing lookup cannot publish an old owner. Ordinary stable windows still use cached metadata, and unresolved executable lookups have a five-second retry interval.
- The change does not modify Start pins, taskbar order, Windows state, process privileges or normal window-activation policy. The inexpensive PID check is not an absolute proof of identity for a theoretically simultaneous HWND+PID reuse or a changed application model inside the same still-running process.

Validation: the synthetic reused-handle fixture against the extracted original handle-only lookup failed (old AppA/PID100 returned for AppB/PID200). The same fixture and five more against the production cache passed with the portable Rust test harness: new minimized extent, distinct HWNDs of one PID, zero/racing read, unresolved metadata backoff, same-process partial metadata recovery, disappeared-handle eviction. Windows target type-check and independent source review are separate gates. No native desktop session or live application was opened or changed.
