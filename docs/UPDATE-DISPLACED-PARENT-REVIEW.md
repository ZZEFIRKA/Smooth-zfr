# Interrupted updater retry in the still-running parent

On reviewed source a0b790a, the exact prior/new images were recorded before two
no-replace moves. If the old image moved to its owned backup, the candidate's move
failed and the one-shot restoration also failed behind a transient sharing lock,
the canonical executable name could remain vacant. The still-running parent got
an update failure. A later Settings retry could not clean the recorded backup or
stage because cleanup required the current executable to be readable, and then
the reserved-name check rejected the existing siblings.

The worker now attempts same-parent recovery when the canonical name is absent
before downloading again, and guards subsequent replacement. Require a genuine
NotFound (not a reparse/unknown destination), matching exact saved transaction
path, previous/candidate versions, live parent PID and creation identity, and
exclusive inactive-handover claim. Bounded, nonmutating regular-file reads
preserve the exact ledger even on malformed/unreadable data in repair, cleanup,
replacement and handover. Only true absence can be treated as no previous record.
Re-read after claiming
and hold the exact ledger without sharing writes/deletion through repair. A same-parent
path/version/handover mismatch is blocked, not treated as a normal unrelated record.
Use the existing exact file-ID/hash checked no-replace move, at most four attempts
with short pauses; verify the restored image identity/hash and its bounded
version probe while the restored file is locked. If an earlier attempt restored
the name but verification failed, a matching same-parent retry rechecks it before
normal cleanup/replacement. Recovery itself never deletes or changes any staged
candidate or unknown sibling. A new update may proceed only through the existing
owned-artifact cleanup and release checks after recovery succeeds.

A related interleaving allowed background cleanup to observe the previous
canonical image before acquiring its claim, then delete its now-owned backup
and stage in the gap between renames. The swap now holds the same
parent/creation transaction claim across the local record commit and both
renames (never download or candidate version testing). Cleanup releases its
advisory ledger read handle before attempting the claim, so it cannot block a
concurrent handover's one-shot ledger write. Cleanup rechecks the exact ledger
and current image/own version under that claim and holds their read-only
handles while deleting verified siblings. The old helper may run
after the completed swap and waits at most five seconds for its parent to
release the claim; it still re-reads the one-shot record before marking startup.
A failed helper launch rolls back while the parent retains its claim.

Do not perform this repair in a trial/diagnostic/elevated process or while the
elevated helper remains active. If recovery cannot be proven, report failure
and keep the still-running parent open; do not force a shutdown or overwrite a
surprise object. This is intentionally not a crash/power-loss recovery facility
when no parent survives, nor a retroactive fix to the updater embedded in the
already-distributed 1.2.0 executable. No actual update was installed in testing.

Five portable policy fixtures exercise temporary failure→restored exact prior,
blocked authorization/competing destination, bounded unowned/locked attempts,
failed readback and delayed cleanup interleaving. Three Windows-only synthetic
fixtures test the existing handle-based no-replace primitive with harmless data
files, strict ledger reads preserving invalid/oversize bytes and an existing
recovery copy, and actual claim exclusion/rechecking around the swap. None
launches an executable. Windows hosted gate must run before any release assertion.
