# Upstream 0.6 source review checkpoint

Review source only, not a public release or tag. Base: fork `eaf609c1c6e91036d1011c768f3bb639ccdb8a55` (635 Windows default tests passed, 32 ignored). Official upstream source `f8599a83c7216d11eca02cb884f4af203839281f` declares 0.6.0; the reviewed range is `54532c464760170e32c128003fa35e560bff170e..f8599a83c7216d11eca02cb884f4af203839281f` (111 revisions). This is a semantic integration in fork history, not a merge of upstream ancestry or an announcement of a 0.6 binary. Fork version/product/updater/release identity unchanged.

## Main changes

- 16 selectable languages with exact existing Russian and Polish overlays, fallback for fork-only strings, Windows UI/keyboard locale discovery, localized dates/timers and regional-decimal independence. Auto now follows the display language, not the regional format; explicit saved languages are unchanged. See `NEXT-UPSTREAM-0.6-LOCALES-REVIEW.md` and `NEXT-CORE-06-REVIEW.md`.
- Current notification consent/demand and exact dismiss identity; no stale worker tombstone mutation. Visible-only capacity/activity/process statistics, PID + birth, known/unknown metrics; revoke stale leases before a panel/monitor change or visibility loss, grant only after successful composition. WPA3 SAE-CCMP and bounded URL parser.
- Cross-monitor keyboard-panel movement, bounded physical Win observation/replay, and bounded owned-strip recheck with child-time authority, request nonce and unconfirmed-exit block. No arbitrary native shortcut replay, no broad tray/Taskband or system ownership writes.
- Prior exact tray/browser/UWP/Show Desktop/Spotify/brightness/Start-pin safeguards retained. Separate future candidates (not included) cover audio analysis, DWM recovery, painter locale/IME and AI plan provenance. Ctrl+Esc retains the native-editor pass-through; Win+N and Win+Ctrl+V need a discrete scoped broker policy before adoption.

All component pure/deterministic gates and independent source reviews preceded integration; new full native default-suite validation must run on the exact combined commit. No live hardware, PC, customer media, or game input claim.

## All upstream revisions, in order

Adapted means a bounded semantic port, not that every line of the upstream change was copied. Retained means fork behavior remains; deferred/not imported is deliberately not implemented by this checkpoint.

1. `9f53fea` Keep notifications audible while the bar is shown (#203) — Deferred: keep current verified taskbar/tray/Explorer and monitor ownership; no unproven native replacement.
2. `b1602cf` Make room for the bar when space is reserved for it (#482) — Adapted: bounded exact-owned strip recheck; child identity/nonce, confirmed registration and fail-closed timeout.
3. `3ab5d1f` Ask apps to restore tray icons lost when Explorer restarts (#362) — Deferred: keep current verified taskbar/tray/Explorer and monitor ownership; no unproven native replacement.
4. `2f6f4fc` Do not hold up Explorer while it starts its taskbar (#221) — Deferred: keep current verified taskbar/tray/Explorer and monitor ownership; no unproven native replacement.
5. `5b43c62` Stay aside while the Start menu of Windows is open over a game (#483) — Deferred: keep current verified taskbar/tray/Explorer and monitor ownership; no unproven native replacement.
6. `f978e7e` Keep the input window as small as the bar and its panels (#415) — Deferred: keep current verified taskbar/tray/Explorer and monitor ownership; no unproven native replacement.
7. `075b74c` Bring window previews back after a reset of the graphics device (#477) — Deferred: keep exact preview/switcher behavior; graphics-reset recovery in separate candidate.
8. `ad20899` Get along with other programs that hold back the Windows key (#449) — Adapted: bounded physical Win defer/replay and early marker, not arbitrary synthetic or privileged input.
9. `15fa435` Reserve the space of the bar once at the start (#431) — Adapted: bounded exact-owned strip recheck; child identity/nonce, confirmed registration and fail-closed timeout.
10. `97db6fc` Keep cleared notifications from coming back (#310) — Adapted: exact notification dismissal, UI-owned tombstones and current consent/visibility generation.
11. `4651969` Show the volume in the pill when a touchpad gesture changes it (#196) — Deferred: preserve existing device/audio/brightness routes, identities and privacy; native semantics need targeted gate.
12. `38c99de` Read the Codex limits of the plan from the latest session (#361) — Deferred: account-bound AI metadata/setup needs separate provenance and privacy; no new local discovery.
13. `da239a0` Keep a Codex reading without the time of its reset (#485) — Deferred: account-bound AI metadata/setup needs separate provenance and privacy; no new local discovery.
14. `2bec862` Show a Steam game once when its names differ (#435) — Deferred: preserve exact app/browser launch, explicit elevation and immutable screenshot edits.
15. `1321cfb` Ask the sound system who is using the microphone (#429) — Deferred: preserve existing device/audio/brightness routes, identities and privacy; native semantics need targeted gate.
16. `59c5b34` Keep all the files of a large copy (#501) — Retained fork: already exact all-or-none bounded clipboard files (500 / 8 MiB).
17. `6d23aa1` Keep the arguments of a shortcut started as administrator (#509) — Deferred: preserve exact app/browser launch, explicit elevation and immutable screenshot edits.
18. `5b6cebb` Do not mix up processes that get the same number (#264) — Adapted: PID + birth/monotonic counters and visibility-scoped metrics; unknown is not zero.
19. `8d7b8c4` Ignore the bar behind an open menu (#285) — Deferred: protect current exact input geometry, panel focus and secrets; IME/render work separate.
20. `23f4c4f` Let an icon in the tray be clicked twice (#303) — Retained fork: prior exact native callback/group/menu proof, no speculative custom menu support.
21. `0bbc052` Open a picture in the Snipping Tool that no longer takes a file (#304) — Deferred: preserve exact app/browser launch, explicit elevation and immutable screenshot edits.
22. `47e7883` Light up the edge only when the pointer is there (#324) — Deferred: protect current exact input geometry, panel focus and secrets; IME/render work separate.
23. `81afc0a` Keep the strips of a panel from sharing a pixel (#345) — Deferred: protect current exact input geometry, panel focus and secrets; IME/render work separate.
24. `92ed0aa` Show the icon of a window whose program has none (#208) — Deferred: keep exact preview/switcher behavior; graphics-reset recovery in separate candidate.
25. `0b0c1bf` Offer to connect Claude Code again when that copy of Smooth is gone (#259) — Deferred: account-bound AI metadata/setup needs separate provenance and privacy; no new local discovery.
26. `35b0f9f` Refresh the Wi-Fi list on demand and when a scan is done (#360) — Deferred: preserve existing device/audio/brightness routes, identities and privacy; native semantics need targeted gate.
27. `a948983` Show events of your own in the pill (#487) — Deferred: own-event pill projection not changed; existing calendar retained.
28. `24f9b2f` Show a picture of minimized windows in Alt+Tab (#488) — Deferred: keep exact preview/switcher behavior; graphics-reset recovery in separate candidate.
29. `8331c23` Read 5,000 as five thousand in the calculator (#135) — Adapted: existing regional decimal policy; strict grouped numbers, no bare number or invalid adjacency.
30. `a7e8fd4` Do not take a price for a time in quick add (#136) — Adapted: localized strict quick-add/timer parser, selected-day and explicit-day semantics, reject ambiguity.
31. `6d5e4d3` Find login codes that look like a year (#137) — Retained fork: stricter explicit year-code policy.
32. `4a98087` Do not read "5-10 min" as 510 minutes (#159) — Adapted: localized strict quick-add/timer parser, selected-day and explicit-day semantics, reject ambiguity.
33. `087a12c` Keep repeating events to the months they name (#160) — Adapted: exact recurrence month filter before COUNT and explicit RDATE PERIOD; preserve identity/cache.
34. `e33333f` Begin the weeks of a repeating event where its calendar does (#161) — Retained fork: bounded calendar, recurrence/WKST and single escape decoding.
35. `7405df6` Show the dates that were added to an event (#162) — Adapted: exact recurrence month filter before COUNT and explicit RDATE PERIOD; preserve identity/cache.
36. `22c9ad3` Read backslashes in calendars one at a time (#163) — Retained fork: bounded calendar, recurrence/WKST and single escape decoding.
37. `b436086` Know more addresses in search, and no mail addresses (#166) — Deferred: broader fuzzy/address/uninstall changes require exact identity and separate parser review.
38. `60ff8de` Find names with more accents without typing them (#167) — Deferred: broader fuzzy/address/uninstall changes require exact identity and separate parser review.
39. `645170a` Do not cut uninstall commands at the wrong place (#219) — Deferred: broader fuzzy/address/uninstall changes require exact identity and separate parser review.
40. `83213d7` Find the right login code after accents and emoji (#229) — Adapted: original Unicode offsets, constrained verification labels, reject phone/date fragments.
41. `7a96443` Ask Windows for the power mode away from the interface (#255) — Deferred: preserve existing device/audio/brightness routes, identities and privacy; native semantics need targeted gate.
42. `0e9214e` Let the bars of the player fall when the music pauses (#263) — Deferred: audio visualization DSP is separate; preserve current Spotify/session path.
43. `c08614d` Ask the disks only when something shows them (#268) — Adapted: PID + birth/monotonic counters and visibility-scoped metrics; unknown is not zero.
44. `7ee2b71` Ask for the notifications only when there are new ones (#254) — Deferred: database-watermark optimization not imported; demand/consent + bounded poll retained.
45. `03bc359` Open the menu of a tray icon next to it on a left click (#250) — Retained fork: prior exact native callback/group/menu proof, no speculative custom menu support.
46. `9ace39d` Close the preview with its last window (#257) — Deferred: keep exact preview/switcher behavior; graphics-reset recovery in separate candidate.
47. `4e029a3` Open Start where the pointer is, with the first press (#258) — Adapted: first keyboard shortcut moves the same panel to the pointer monitor, preserving focus lease.
48. `f5dce12` Draw text that is being composed inside our own fields (#387) — Deferred: protect current exact input geometry, panel focus and secrets; IME/render work separate.
49. `035533e` Take "sun" and "sat" for days only where a day is meant (#148) — Adapted: localized strict quick-add/timer parser, selected-day and explicit-day semantics, reject ambiguity.
50. `608bfc5` Do not take a telephone number for a login code (#158) — Adapted: original Unicode offsets, constrained verification labels, reject phone/date fragments.
51. `6aa7b0f` Do not join numbers across a space in the calculator (#165) — Adapted: existing regional decimal policy; strict grouped numbers, no bare number or invalid adjacency.
52. `3272f4f` Let "today" mean today on the page of another day (#193) — Adapted: localized strict quick-add/timer parser, selected-day and explicit-day semantics, reject ambiguity.
53. `9f3cf5b` Add checksums and an attestation to releases (#464) — Not imported: upstream release/attestation/Discord policy and external identity; fork publishing unchanged.
54. `e5a47cd` Take a Win key sent by a program for a press — Adapted: bounded physical Win defer/replay and early marker, not arbitrary synthetic or privileged input.
55. `0f58916` Show the icon of a minimized window that has no picture — Deferred: keep exact preview/switcher behavior; graphics-reset recovery in separate candidate.
56. `8750c98` Keep the short name in Task Manager — Retained fork: Smooth-zfr process identity.
57. `5897e1e` Tell programs the size of their tray icon — Deferred: keep current verified taskbar/tray/Explorer and monitor ownership; no unproven native replacement.
58. `70c336c` Point to the Discord server — Not imported: upstream release/attestation/Discord policy and external identity; fork publishing unchanged.
59. `6c11a98` Tell the Discord server about new versions — Not imported: upstream release/attestation/Discord policy and external identity; fork publishing unchanged.
60. `918c62f` Invite people to Discord with a picture — Not imported: upstream release/attestation/Discord policy and external identity; fork publishing unchanged.
61. `3fd634f` Fetch addresses without a path, and refuse an empty one (#515) — Adapted: strict URL host, pathless/query/fragment request targets and validated native host range.
62. `4b196a1` Leave nothing behind when Smooth is removed (#534) — Not imported: no broad deletion of unowned/per-app data; existing owned updater/uninstall safeguards retained.
63. `69d73e8` Hide the taskbar when Smooth starts before Explorer (#552) — Deferred: keep current verified taskbar/tray/Explorer and monitor ownership; no unproven native replacement.
64. `9bd6590` Drop a repeated word in the update paragraph (#571) — Not imported: upstream documentation/release wording does not describe the fork; this review ledger records disposition.
65. `6d7c9fc` Say what Smooth looks for in the updating section (#572) — Not imported: upstream documentation/release wording does not describe the fork; this review ledger records disposition.
66. `8a4aa8a` Keep the Start menu of Windows closed under load (#546) — Adapted: bounded physical Win defer/replay and early marker, not arbitrary synthetic or privileged input.
67. `007c6fc` Read the brightness of a laptop screen for the power source in use (#532) — Deferred: preserve existing device/audio/brightness routes, identities and privacy; native semantics need targeted gate.
68. `11e1151` Look at power mode and brightness again after sleep and on the charger (#560) — Deferred: preserve existing device/audio/brightness routes, identities and privacy; native semantics need targeted gate.
69. `34add31` Open Start only when Win was pressed alone (#581) — Retained fork: exact Win-alone policy and authorized physical-input broker.
70. `4498463` Join Wi-Fi with the right adapter and the right kind of security (#539) — Adapted: exact SAE + CCMP temporary Wi-Fi profile; no downgrade or saved-profile overwrite.
71. `9c37613` Close the gap at once when a window is closed in Alt+Tab (#598) — Deferred: keep exact preview/switcher behavior; graphics-reset recovery in separate candidate.
72. `19fb503` Keep the settings open when another window takes the focus (#522) — Deferred: protect current exact input geometry, panel focus and secrets; IME/render work separate.
73. `c4416a4` Let the bars of the player dance — Deferred: audio visualization DSP is separate; preserve current Spotify/session path.
74. `70764a4` Put limits on calendars from the internet — Retained fork: bounded calendar, recurrence/WKST and single escape decoding.
75. `07d4f48` Never write login codes to the disk — Retained fork: private/OTP policies; no broader persistence of login secrets.
76. `a32f6ac` Read notifications only while something needs them — Adapted: exact notification dismissal, UI-owned tombstones and current consent/visibility generation.
77. `fc9081f` Keep the bar while the menu of a tray icon is open — Retained fork: prior exact native callback/group/menu proof, no speculative custom menu support.
78. `1043222` Release with a job that may write and one that may not — Not imported: upstream release/attestation/Discord policy and external identity; fork publishing unchanged.
79. `d307a63` Open Start with Ctrl+Esc (#588) — Deferred: fixed discrete shortcuts require an exact active policy/broker lease; preserve native Ctrl+Esc editor fallback.
80. `7a7a141` Open the sound mixer with Win+Ctrl+V (#556) — Deferred: fixed discrete shortcuts require an exact active policy/broker lease; preserve native Ctrl+Esc editor fallback.
81. `943a41e` Open the notifications with Win+N (#531) — Deferred: fixed discrete shortcuts require an exact active policy/broker lease; preserve native Ctrl+Esc editor fallback.
82. `c439d43` Open the player with a click on the cover or the title (#575) — Deferred: preserve existing device/audio/brightness routes, identities and privacy; native semantics need targeted gate.
83. `3404d21` Clear the clipboard list, and act on a row where it is (#554) — Deferred: clipboard list/row actions require explicit identity/consent; no broad clear imported.
84. `b4a0cf3` Read the plan limits the Claude app writes down (#520) — Deferred: account-bound AI metadata/setup needs separate provenance and privacy; no new local discovery.
85. `c49b76c` Follow the shortcut settings in full-screen games (#562) — Deferred: no speculative Win/game replay or arbitrary native RPC; retain tested elevated fullscreen and separate-monitor policy.
86. `66d8544` Keep the Start menu of Windows closed while a game refuses our keys — Deferred: no speculative Win/game replay or arbitrary native RPC; retain tested elevated fullscreen and separate-monitor policy.
87. `7efc5e6` Give every language a file of its own, and add Russian (#475) — Adapted: 16 catalog files, typed locale and parser, legacy RU/PL unchanged; full fork strings/CJK renderer not claimed.
88. `a7032ff` Let a language bring its own words and order — Adapted: 16 catalog files, typed locale and parser, legacy RU/PL unchanged; full fork strings/CJK renderer not claimed.
89. `7bbd2e0` Add Simplified Chinese (#10) — Adapted: 16 catalog files, typed locale and parser, legacy RU/PL unchanged; full fork strings/CJK renderer not claimed.
90. `53a84f3` Add Traditional Chinese (#505) — Adapted: 16 catalog files, typed locale and parser, legacy RU/PL unchanged; full fork strings/CJK renderer not claimed.
91. `902e6fd` Add Japanese (#27) — Adapted: 16 catalog files, typed locale and parser, legacy RU/PL unchanged; full fork strings/CJK renderer not claimed.
92. `ab5f2a3` Add Korean (#523) — Adapted: 16 catalog files, typed locale and parser, legacy RU/PL unchanged; full fork strings/CJK renderer not claimed.
93. `20a7996` Add French (#249) — Adapted: 16 catalog files, typed locale and parser, legacy RU/PL unchanged; full fork strings/CJK renderer not claimed.
94. `16ac087` Add Czech (#567) — Adapted: 16 catalog files, typed locale and parser, legacy RU/PL unchanged; full fork strings/CJK renderer not claimed.
95. `78843e9` Add Turkish (#36) — Adapted: 16 catalog files, typed locale and parser, legacy RU/PL unchanged; full fork strings/CJK renderer not claimed.
96. `4e8f0c8` Add Spanish (#105) — Adapted: 16 catalog files, typed locale and parser, legacy RU/PL unchanged; full fork strings/CJK renderer not claimed.
97. `9104742` Add Portuguese (#177) — Adapted: 16 catalog files, typed locale and parser, legacy RU/PL unchanged; full fork strings/CJK renderer not claimed.
98. `cd601ee` Add Vietnamese (#456) — Adapted: 16 catalog files, typed locale and parser, legacy RU/PL unchanged; full fork strings/CJK renderer not claimed.
99. `19b8395` Add German, Italian and Hungarian (#414) — Adapted: 16 catalog files, typed locale and parser, legacy RU/PL unchanged; full fork strings/CJK renderer not claimed.
100. `cf372bf` Test what is understood in every language — Adapted: 16 catalog files, typed locale and parser, legacy RU/PL unchanged; full fork strings/CJK renderer not claimed.
101. `7f634dc` Understand "30 seconds" and "1 minute" in a timer (#609) — Adapted: localized strict quick-add/timer parser, selected-day and explicit-day semantics, reject ambiguity.
102. `e1d6fb9` Read the time in "3 pm, room 5" (#610) — Adapted: localized strict quick-add/timer parser, selected-day and explicit-day semantics, reject ambiguity.
103. `c98cd63` Write down what is new since 0.5.0 — Not imported: upstream documentation/release wording does not describe the fork; this review ledger records disposition.
104. `9f3bfee` Add a button that shows the desktop (#463) — Retained fork: tested intentional Show Desktop corner and Win+D behavior; no new native game guarantee.
105. `e2db693` Show the desktop the same way in games — Retained fork: tested intentional Show Desktop corner and Win+D behavior; no new native game guarantee.
106. `375c3fc` Mention the button for the desktop in the changes — Not imported: upstream documentation/release wording does not describe the fork; this review ledger records disposition.
107. `fa2490d` Do not type a space when Space presses a button (#612) — Deferred: protect current exact input geometry, panel focus and secrets; IME/render work separate.
108. `f07db06` Ask the Snipping Tool the way that works first (#619) — Deferred: preserve exact app/browser launch, explicit elevation and immutable screenshot edits.
109. `e52d047` Center the last row in Alt+Tab when it is not full (#611) — Deferred: keep exact preview/switcher behavior; graphics-reset recovery in separate candidate.
110. `0fc496b` Open the Run window in games without a detour — Deferred: no speculative Win/game replay or arbitrary native RPC; retain tested elevated fullscreen and separate-monitor policy.
111. `f8599a8` Version 0.6.0 — Source provenance only: upstream main 0.6.0; fork candidate stays 1.4.0, public release untouched.
