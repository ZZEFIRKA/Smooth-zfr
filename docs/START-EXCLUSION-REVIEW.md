# Start pin exclusion repair

Base: Smooth-zfr 1.1.3 (6179300). No version, native Windows pin store or installed profile changes.

**Cause.** Earlier profiles stored the edited Smooth Start list, but not its
removals from the native Windows list. When 1.1.3 first followed Windows,
entries the user had already unpinned locally were indistinguishable from new
Windows pins and reappeared. Windows still exported these exact shortcuts, so
this was not a search-catalogue auto-pin.

**Migration.** Pin policy 2 protects an existing explicit local list. Before
the first complete native observation has been reconciled with the app catalogue,
Smooth displays its saved list. Native entries already present but absent from
that older saved layout become local exclusions. Explicit older local-only pins
are retained. Fresh profiles without a manual layout follow the full native
list. This conservative one-time rule cannot distinguish an old deletion from a
new native pin made before the first observation; the user can explicitly pin a
wanted item from Smooth search or choose Reset Smooth Start pin overrides.
Thereafter newly observed native pins follow Windows in their native order.

**Persistence.** Local unpin actions (including folder member removal and
successful app uninstall) use the same exclusion path, including in manual
mode. Complete native observations persist local raw shortcut IDs, alias and
launch evidence; failures/partial exports never retire exclusions. A renamed
shortcut remains excluded when supported exact identity evidence ties it to a
previous hidden launcher; an already-known distinct duplicate does not inherit
its sibling's hide. A confirmed complete native removal followed by a newly
observed re-pin is new evidence and can show again. An explicit Smooth repin
removes the exclusion immediately. An explicit Smooth pin remains local even if the last native observation was positive; it stays visible if Windows later unpins that app. While the app is also native, only one tile is rendered. Native-only pins still follow native Windows removals. A proven local pin identity rename also updates its exact saved manual slot and folder membership, avoiding a stale local duplicate. All data is local to each user's profile,
and the independent dock is not changed. Known local folders are preserved;
no native folder membership is guessed.

**Validation.** Config migration and round trip, synthetic three-old-removal
case, failure/restart, raw alias rename and duplicate, native removal/re-pin,
explicit Smooth actions, manual-mode history, fresh profiles and separate
profiles. The opt-in host probe can compare a sanitized copy of the older
profile against the current supported Windows export; reconciliation is done
only in memory, and the file and native UI are not changed.

Workspace test run: 222 passed, 0 failed, 14 intentionally ignored.
All-target workspace check and Clippy exited 0. On the target Windows host,
33/33 exact native identities were resolved, all 27 saved pins and three
existing groups (12/12 members) were retained, six native-only legacy
entries excluded, and all three specifically reported unwanted entries
verified absent through the named probe. Five custom dock pins stayed
independent. The daily profile hash remained byte-for-byte unchanged.
