# Local image OCR (selective upstream addition)

Ported upstream 0.7.1 OCR concept/Windows OCR engine from fursonek/smooth
(GPL-3.0). The fork retains its original clipboard storage, preview, icons,
configuration, and privacy policy; upstream vault migration and automatic
text copy are intentionally not included.

The one entry point is the text-recognition button in an explicitly selected
owned PNG's detail in Win+V (including stored screenshots). It does not scan
on copy, on hover, on startup, in Home, or on external file-list items. It does
not add an island or a background service. Only an existing Windows user-
profile OCR language is used; no language packs or network services are
requested. If Windows cannot provide a recognizer, the picture is unsuitable,
the legacy file identity does not round-trip, or an exact source cannot be
proven, show an unavailable label.

An exact live stash item ID/path/size/dimensions must match the capture
store's 16-hex content directory or legacy single PNG. Local fixed disk only;
check the exact native file path, no reparse ancestors, no multi-link file,
no write/delete-sharing file handle, bounded PNG envelope, matching decoded
premultiplied pixel hash. Existing 64-bit pixel hash is a legacy integrity
check (not a cryptographic signature). Some alpha encoders can legitimately
fail to round-trip and are not recognized. File and pixels are limited to
16 MiB PNG / 12 Mi pixels / 4096 longest side and Windows' own limit.

A single worker and revocable scene generation binds the result to the
explicit selected picture. Revocation/selection/lock/display rebuild/close
retire the preview; a late worker cannot resurface it. Recognized text stays
in memory only, limited to 4096 bytes / 1200 Unicode characters. The detail
clearly labels a preview. Possible codes and authentication material are
conservatively blocked, including bare numeric and mixed codes and known
fresh code offers. This heuristic can reject legitimate text, including
dates or part numbers, and cannot prove that arbitrary OCR prose contains no
private information. It is not a general secret detector. No text is
published to the pill, UIA action label, logs, settings or history. Only a
second explicit Copy action, bound to the same accepted result, writes to
the clipboard using the existing Windows private-history/cloud-exclusion
markers. No synthesized paste.

Acceptance: portable policy tests for source grammar and bounds, OTP
rejection, stale selection and exact copy authority. The native synthetic
PNG fixture tests canonical file/PNG/pixel proof without accessing any owner
data. Also run a disposable Windows session with a synthetic text image and
an installed OCR language, verify reading/explicit copy, rotated/transparent
and over-size rejection, missing engine, history/cloud exclusion, stale
selection, no automatic capture, mixed-DPI detail geometry and copy/close.
No owner image or installed shell is used to qualify this source branch.
