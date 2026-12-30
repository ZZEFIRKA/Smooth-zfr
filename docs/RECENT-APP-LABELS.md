# Upstream Recent items (bounded partial N56)

This additive app context menu exposes a deliberately read-only subset of the
0.7.1 Jump List feature. It requires the user to select **Recent items (read
only)** on a current, exactly identified installed app's taskbar menu.
Ordinary clicks, pinned layout, startup, settings, and other apps are unchanged.

The official Windows `IApplicationDocumentLists` interface is queried once
for the exact AppUserModelID, using `ADLT_RECENT`, at most five objects with
`IShellItem::GetDisplayName(SIGDN_NORMALDISPLAY)`. Only sanitized, bounded
display labels are retained in the current menu's ephemeral memory; duplicate
labels and controls, bidirectional spoofing and apparent path/URL strings are
discarded. Shell-link objects are skipped, not resolved. There is no file
path lookup, custom-destination parsing, executable argument extraction, task
execution, history indexing, persistence or automatic refresh.

Admission requires a complete unambiguous exact installed catalog identity,
matching native ID/model and no launcher args, with a current locally displayed
task. Unknown/partial IDs, browser profile launchers, Steam and unresolved
windows are not substituted. The request binds the exact rendered source menu
row, catalog identity digest, screen, input window and display epoch; a
closed/replaced/stale menu discards the result and requests worker cancellation.
A native call already in progress may finish but its result is not retained.
Explicit Windows `Start_TrackDocs=1` and both
`SHRestricted(REST_NORECENTDOCSHISTORY)==0` and
`SHRestricted(REST_NORECENTDOCSMENU)==0` are required before and after the
official GetList call and before UI acceptance. A smaller administrator
`REST_MaxRecentDocs` value reduces the maximum. Unknown/disabled user setting
or active administrator restriction discloses nothing. Recheck only the
privacy policy during the current explicit view, not any history; denial
retires its worker/labels permanently for that view. It takes another
explicit click after re-enabling, never automatic re-reading or replay.
Windows settings-change events close the view. Labels are inert, with only a
Close command. No document is launched. The feature cannot claim the full
upstream Jump List experience, including custom tasks, Frequent and open/replay.

Native interface references:
- [IApplicationDocumentLists](https://learn.microsoft.com/en-us/windows/win32/api/shobjidl_core/nn-shobjidl_core-iapplicationdocumentlists)
- [SetAppID](https://learn.microsoft.com/en-us/windows/win32/api/shobjidl_core/nf-shobjidl_core-iapplicationdocumentlists-setappid)
- [GetList](https://learn.microsoft.com/en-us/windows/desktop/api/shobjidl_core/nf-shobjidl_core-iapplicationdocumentlists-getlist)
- [SIGDN](https://learn.microsoft.com/en-us/windows/win32/api/shobjidl_core/ne-shobjidl_core-sigdn)
- [GetDisplayName](https://learn.microsoft.com/en-us/windows/win32/api/shobjidl_core/nf-shobjidl_core-ishellitem-getdisplayname)
- [SHRestricted](https://learn.microsoft.com/en-us/windows/win32/api/shlobj_core/nf-shlobj_core-shrestricted)
- [RESTRICTIONS](https://learn.microsoft.com/en-us/windows/win32/api/shlobj_core/ne-shlobj_core-restrictions)

Pure identity/label and request tests use synthetic input only. Windows
source integration and native menu behavior with real Recent items and
tracking enabled/disabled still need independent validation.

## N126 deferred: open via tray

Upstream's `bar.by_tray` preference reroutes ordinary app clicks to a matching
tray icon (and uses process-path heuristics for one matching owner). The fork
instead verifies the actual native tray receipt and popup owner, and explicitly
rejects this path when an app context menu is open. It cannot safely infer a
same-user, canonical tray-only app identity from that menu. No new automatic
callback, invented pointer receipt, title/process guess, replay or escalation
is added. Existing native tray interaction remains unchanged; this feature
requires a separately proved route before it can be offered.
