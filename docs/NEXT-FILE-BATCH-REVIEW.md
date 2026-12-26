# Review: complete file-list batches

Candidate only; no installed runtime, real clipboard or user files exercised. Requires exact hosted Windows compile and synthetic tests plus independent peer before merge. The 2000-path limit must land with all decoder/output/admission changes, not alone.

- Full 1–2000 ANSI/Unicode DROPFILES paths, ≤8 MiB complete UTF-16 encoding after conversion; strict native ANSI decoding and UTF-16 validity, no fallback prefix.
- Conservative 32 MiB escaped JSON cost for new stored file lists, including pinned rows. Reject before mutation on invalid/over-budget input; do not migrate or purge on rejection. Existing normal unpinned retention and OTP/consent policies remain.
- Explicit output validates and prepares the whole batch before emptying clipboard; OLE drag refuses a null/missing Shell item or incomplete item array. Windows may still reject a prepared write or a file may disappear afterward. No protected/native state or clipboard is changed during review.
- CAPACITY rejection and explicit invalid output use generic localized notices without paths. OLE COPY receipt never requests a source move; actual history admission can still reject after receipt.
