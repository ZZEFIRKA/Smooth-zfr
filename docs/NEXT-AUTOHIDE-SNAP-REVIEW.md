# Auto-hide and native Snap review

Baseline: `793768f`, 792 Windows-default tests passed. Source-only correction for hidden taskbar interference during native window moves/resizes.

- A WinEvent is only a wake; require two positive live GUI move/size samples with the same external top-level owner, PID/thread and foreground identity. START can recheck at most twice (+25/+65 ms); only a proven active loop uses 200 ms recovery for missed END.
- Yield the invisible auto-hide wake strip and its hidden full-monitor input HWND during that loop. Keep actual visible controls, explicit keyboard panels, shell focus/tray handoffs and fullscreen coverage rules; rearm on release without taking focus.
- No AppBar/work-area mutation, foreign window writes, synthetic dragging or permanent polling. Normal pointer/OLE/own-app drags are not inferred to be native window moves.

Windows MSVC all-target/default tests pending. Validate native left/right and corners on each monitor with auto-hide enabled, then ordinary edge reveal. This removes one concrete hidden-edge interference path, not a guarantee of every Snap gesture; if the symptom remains, inspect actual work-area geometry read-only.
