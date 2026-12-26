# Audio routing rollback evidence

The old per-app audio route transaction returned only the original setter error;
if a subsequent attempt to restore a previously changed role failed, that error
was silently discarded. RED fake setter fixture reproduced `Err("apply rejected")`
when restoration was also rejected. There was therefore no reliable warning that
some routes could remain changed.

The fix still reads the original eMultimedia/eConsole values before attempting
any route change and uses precisely those same roles. If a setter rejects, every
previously successful role is restored in reverse order, continuing after any
individual restoration error. All touched roles, including the rejected setter,
are read back against the saved values. A restore error, mismatched value or
unreadable confirmation produces an honest uncertain-restoration warning. No
speculative second write is made to a rejected role or any untouched role. A read
failure before writes reports that no change was attempted. A verified restored
failure is distinct from an uncertain one; successful routing is unchanged.

The user sees a localized EN/RU/PL message via the existing app-output notice,
without endpoint IDs, PIDs, executable paths or raw OS error strings. The notice
is delivered once per route action even while a slider owns the displayed volume;
slider values are not replaced just to show an error.

Tests are purely synthetic: rejected role restored, failed restore with further
rollback, false success/readback mismatch, readback unavailable, successful
routing and one-notice-per-serial with deferred sliders. No actual audio device
routing, volume, endpoint reads or configuration changes were performed. The
specific Win32 audio policy ABI is unchanged; live hardware validation remains a
separate explicit test.
