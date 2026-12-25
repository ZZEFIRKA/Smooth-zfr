//! The independent Smooth bar, explicit Smooth Start pins and a read-only view of Windows pins.
//! None of these functions alter a Windows pin or treat display-name similarity as app identity.
use std::collections::BTreeMap;
use serde::{Deserialize, Serialize};

fn contains<T: AsRef<str>>(ids: &[T], id: &str) -> bool {
    ids.iter().any(|x| x.as_ref().eq_ignore_ascii_case(id))
}

/// Keep the independent bar base untouched. Append only known, explicitly pinned Start apps.
/// Start folders store member IDs separately from their names; group names never enter this list.
pub fn project(base: &[String], start: Option<&[String]>, known: &[impl AsRef<str>], follow: bool) -> Vec<String> {
    let mut pins = Vec::new();
    for id in base {
        if !contains(&pins, id) {
            pins.push(id.clone());
        }
    }
    if follow {
        if let Some(start) = start {
            for id in start {
                // Use the current catalog's canonical app ID, never a fabricated shortcut.
                if let Some(app) = known.iter().find(|a| a.as_ref().eq_ignore_ascii_case(id)).map(AsRef::as_ref) {
                    if !contains(&pins, app) {
                        pins.push(app.to_owned());
                    }
                }
            }
        }
    }
    pins
}

/// Only fields the supported Export-StartLayout JSON actually supplies. Unknown entries
/// fail closed rather than becoming unpin instructions or fabricated folder boundaries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartEntry {
    AppId(String),
    Link(String),
}

pub fn parse_start_export(json: &str) -> Option<Vec<StartEntry>> {
    let value: serde_json::Value = serde_json::from_str(json.trim_start_matches('\u{feff}')).ok()?;
    let list = value.get("pinnedList")?.as_array()?;
    if list.len() > 1024 { return None; }
    list.iter().map(|item| {
        let fields = item.as_object()?;
        if fields.len() != 1 { return None; }
        let (kind, value) = fields.iter().next()?;
        let id = value.as_str()?.trim();
        if id.is_empty() || id.len() > 4096 || id.chars().any(char::is_control) { return None; }
        match kind.as_str() {
            "packagedAppId" | "desktopAppId" => Some(StartEntry::AppId(id.into())),
            "desktopAppLink" => Some(StartEntry::Link(id.into())),
            _ => None,
        }
    }).collect()
}

/// Source evidence, not an inferred display name. The primary ID is launchable as it was
/// pinned (an app ID or the actual shortcut). The optional model ID/target can resolve it
/// to a known catalog entry without losing a shortcut's arguments.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NativePin {
    pub id: String,
    pub model: String,
    pub shortcut: String,
    pub target: String,
    pub arguments: String,
}

/// Exact identity or one unique executable+arguments pair only. Two distinct launchers for
/// the same executable are not interchangeable; never use fuzzy window matching here.
pub fn resolve_native(pin: &NativePin, apps: &[NativePin]) -> String {
    let unique = |matches: Vec<&NativePin>| (matches.len() == 1).then(|| matches[0].id.clone());
    if let Some(id) = unique(apps.iter().filter(|a| a.id.eq_ignore_ascii_case(&pin.id)).collect()) { return id; }
    if let Some(id) = unique(apps.iter().filter(|a| !a.shortcut.is_empty() && a.shortcut.eq_ignore_ascii_case(&pin.id)).collect()) { return id; }
    if !pin.model.is_empty() {
        if let Some(id) = unique(apps.iter().filter(|a| {
            let model = a.id.eq_ignore_ascii_case(&pin.model) || !a.model.is_empty() && a.model.eq_ignore_ascii_case(&pin.model);
            // A model ID alone does not prove that two different shortcut modes launch
            // the same thing. Argument-bearing shortcuts require the exact launch pair.
            model && a.arguments == pin.arguments && (pin.arguments.is_empty() || !pin.target.is_empty() && a.target.eq_ignore_ascii_case(&pin.target))
        }).collect()) { return id; }
    }
    if !pin.target.is_empty() {
        if let Some(id) = unique(apps.iter().filter(|a| a.target.eq_ignore_ascii_case(&pin.target) && a.arguments == pin.arguments).collect()) { return id; }
    }
    pin.id.clone()
}

/// An ordered snapshot of native Start. `folders: None` explicitly means that Windows
/// exported a FLAT app list, not that the user has zero folders. A future source with
/// actual folder evidence can supply ordered members; the current cmdlet cannot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NativeStart {
    pub pins: Vec<NativePin>,
    pub folders: Option<BTreeMap<String, Vec<String>>>,
}

/// Identity-only history from the last complete Windows Start export. Stored in
/// the local profile, not sent elsewhere. Display names are never evidence.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativePinObservation {
    pub raw: String,
    pub aliases: Vec<String>,
    pub target: String,
    pub arguments: String,
}
impl NativePinObservation {
    pub fn names(&self, id: &str) -> bool {
        self.raw.eq_ignore_ascii_case(id) || contains(&self.aliases, id)
    }
    fn compatible(&self, other: &Self) -> bool {
        self.raw.eq_ignore_ascii_case(&other.raw) || self.arguments == other.arguments &&
            ((!self.target.is_empty() && self.target.eq_ignore_ascii_case(&other.target))
                || self.aliases.iter().any(|alias| !alias.is_empty() && other.names(alias)))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StartLayout {
    pub pins: Vec<String>,
    pub folders: BTreeMap<String, Vec<String>>,
}

impl NativeStart {
    /// Resolve the catalog IDs and exact aliases for each distinct source pin. If two
    /// different native shortcuts would collapse to one catalog ID, keep both original
    /// launchers. Never use a model shared by multiple source shortcuts as a folder alias.
    pub fn resolved(&self, apps: &[NativePin]) -> Vec<(String, Vec<String>)> {
        let resolved: Vec<_> = self.pins.iter().map(|pin| resolve_native(pin, apps)).collect();
        let mut out: Vec<(String, Vec<String>)> = Vec::new();
        for (i, pin) in self.pins.iter().enumerate() {
            let collision = self.pins.iter().enumerate().any(|(j, other)| j != i && !other.id.eq_ignore_ascii_case(&pin.id) && resolved[j].eq_ignore_ascii_case(&resolved[i]));
            let id = if collision { pin.id.clone() } else { resolved[i].clone() };
            if out.iter().any(|(other, _)| other.eq_ignore_ascii_case(&id)) { continue; }
            let mut aliases = vec![id.clone()];
            for alias in [&pin.id, &pin.shortcut, &pin.model] {
                if alias.is_empty() || contains(&aliases, alias) { continue; }
                let ambiguous = self.pins.iter().enumerate().any(|(j, other)| j != i && !other.id.eq_ignore_ascii_case(&pin.id)
                    && [ &other.id, &other.shortcut, &other.model, &resolved[j] ].iter().any(|v| v.eq_ignore_ascii_case(alias)));
                let model_without_launch_evidence = alias == &pin.model && !pin.arguments.is_empty() && !resolved[i].eq_ignore_ascii_case(alias);
                if !ambiguous && !model_without_launch_evidence && !collision { aliases.push(alias.clone()); }
            }
            out.push((id, aliases));
        }
        out
    }
    /// Record exact native identity alongside the resolver's unique alias evidence.
    pub fn observations(&self, apps: &[NativePin]) -> Vec<NativePinObservation> {
        self.resolved(apps).into_iter().filter_map(|(id, mut aliases)| {
            let pin = self.pins.iter().find(|pin| contains(&aliases, &pin.id))?;
            if !contains(&aliases, &id) { aliases.push(id); }
            Some(NativePinObservation { raw: pin.id.clone(), aliases, target: pin.target.clone(), arguments: pin.arguments.clone() })
        }).collect()
    }

    /// Native list order is authoritative. Only positively matched, explicitly named local
    /// folders are carried forward on flat exports; do not guess membership of new pins.
    /// Neither a refresh nor a missing source mutates the user's saved local layout.
    pub fn layout(&self, apps: &[NativePin], local_folders: &BTreeMap<String, Vec<String>>) -> StartLayout {
        self.layout_with_local_overrides(apps, local_folders, &[], &[])
    }
    /// The native ordering remains authoritative for native items. A deliberate
    /// Smooth-only pin is appended once, and a Smooth-only unpin hides its exact
    /// alias. Never copy the native snapshot to local override lists.
    pub fn layout_with_local_overrides(&self, apps: &[NativePin], local_folders: &BTreeMap<String, Vec<String>>,
        added: &[String], hidden: &[String]) -> StartLayout {
        let resolved = self.resolved(apps);
        let mut result = StartLayout::default();
        let folders = self.folders.as_ref().unwrap_or(local_folders);
        let mut insert = |id: String, aliases: Vec<String>| {
            if contains(&result.pins, &id) || hidden.iter().any(|x| contains(&aliases, x)) { return; }
            result.pins.push(id.clone());
            if let Some((name, _)) = folders.iter().find(|(_, members)| members.iter().any(|m| contains(&aliases, m))) {
                result.folders.entry(name.clone()).or_default().push(id);
            }
        };
        for (id, aliases) in &resolved {
            insert(id.clone(), aliases.clone());
        }
        for added in added {
            if resolved.iter().any(|(_, aliases)| contains(aliases, added)) { continue; }
            insert(added.clone(), vec![added.clone()]);
        }
        result
    }
}

/// Reconcile a complete native snapshot against history and explicit local edits.
/// Old releases did not store removal evidence. Preserve legacy saved Start as
/// explicit user intent: native-only apps already present at migration are
/// excluded, rather than guessing that they are newly pinned. A fresh profile
/// has no legacy guard. After this baseline, newly observed native pins follow
/// Windows. A confirmed native absence retires a matching old exclusion, so an
/// observed remove/re-pin sequence can appear; failed reads never enter here.
pub fn reconcile_start_history(
    current: Vec<NativePinObservation>, manual: &[String], added: &mut Vec<String>,
    hidden: &mut Vec<String>, previous: &mut Option<Vec<NativePinObservation>>, protect_legacy: &mut bool,
) -> Vec<(String, String)> {
    let former = previous.as_deref().unwrap_or_default();
    let mut keep = Vec::new();
    let mut hide = |raw: &str| { if !contains(&keep, raw) { keep.push(raw.to_owned()); } };

    for id in hidden.iter() {
        // Raw IDs take precedence over weaker aliases. This avoids hiding a
        // second distinct shortcut which happens to share one executable.
        if let Some(now) = current.iter().find(|n| n.raw.eq_ignore_ascii_case(id)) {
            hide(&now.raw);
            continue;
        }
        if let Some(old) = former.iter().find(|n| n.raw.eq_ignore_ascii_case(id))
            .or_else(|| former.iter().find(|n| n.names(id))) {
            if let Some(now) = current.iter().find(|n| n.raw.eq_ignore_ascii_case(&old.raw)) {
                hide(&now.raw);
                continue;
            }
            // Raw identity changed. Do not conflate a still-present, distinct
            // former launcher with the vanished hidden pin. New exact aliases
            // or equal launch target+arguments may represent a renamed link;
            // retain the exclusion conservatively for such new candidates.
            let mut matched = false;
            for now in current.iter().filter(|n| old.compatible(n)) {
                if !former.iter().any(|p| !p.raw.eq_ignore_ascii_case(&old.raw) && p.raw.eq_ignore_ascii_case(&now.raw)) {
                    hide(&now.raw);
                    matched = true;
                }
            }
            // Matching complete reads confirm whether a previously observed pin
            // was removed. A later new pin can then show; no partial data retires it.
            if !matched && current.iter().any(|n| n.names(id)) {
                if let Some(now) = current.iter().find(|n| n.names(id)) { hide(&now.raw); }
            }
        } else {
            // A user may unpin before the first native read. Keep that deliberate
            // exclusion, normalizing to raw evidence whenever it becomes known.
            if let Some(now) = current.iter().find(|n| n.names(id)) { hide(&now.raw); }
            else { hide(id); }
        }
    }
    // A Smooth-local addition is durable, but its catalog/span identity can
    // change under an existing native link. Normalize only via exact raw or
    // unique matching launch evidence; never guess which duplicate it is.
    let mut normalized = Vec::new();
    let mut local_alias_changes = Vec::new();
    for id in added.iter() {
        let mut resolved = id.clone();
        if !current.iter().any(|n| n.names(id)) {
            if let Some(old) = former.iter().find(|n| n.names(id)) {
                let exact = current.iter().find(|n| n.raw.eq_ignore_ascii_case(&old.raw));
                let compatible: Vec<_> = current.iter().filter(|n| old.compatible(n)
                    && !former.iter().any(|p| !p.raw.eq_ignore_ascii_case(&old.raw) && p.raw.eq_ignore_ascii_case(&n.raw))).collect();
                let matched = exact.or_else(|| (compatible.len() == 1).then(|| compatible[0]));
                if let Some(now) = matched { resolved = now.aliases.first().cloned().unwrap_or_else(|| now.raw.clone()); }
            }
        }
        if !id.eq_ignore_ascii_case(&resolved) { local_alias_changes.push((id.clone(), resolved.clone())); }
        if !contains(&normalized, &resolved) { normalized.push(resolved); }
    }
    *added = normalized;

    if *protect_legacy && previous.is_none() {
        for now in &current {
            if !manual.iter().chain(added.iter()).any(|id| now.names(id)) { hide(&now.raw); }
        }
        // Explicit older manual pins absent from native Start remain local pins.
        for id in manual {
            if !current.iter().any(|n| n.names(id)) && !contains(added, id) { added.push(id.clone()); }
        }
    }
    *hidden = keep;
    *previous = Some(current);
    *protect_legacy = false;
    local_alias_changes
}

/// Explicit Smooth-only change to a synchronized Start; both override lists and
/// the saved manual fallback are updated. An unpin cannot mutate Windows.
pub fn change_local_start(pins: &mut Vec<String>, added: &mut Vec<String>, hidden: &mut Vec<String>,
    id: &str, aliases: &[String], on: bool, native_key: Option<&str>) {
    let matches = |x: &String| x.eq_ignore_ascii_case(id) || contains(aliases, x);
    if on {
        coalesce_local_alias(pins, id, aliases);
        hidden.retain(|x| !matches(x));
        // Pin to Smooth Start is an explicit local intent even if the last
        // native snapshot also contains this app. The native view deduplicates
        // it while present and a later Windows-only unpin cannot erase it.
        coalesce_local_alias(added, id, aliases);
    } else {
        pins.retain(|x| !matches(x));
        added.retain(|x| !matches(x));
        hidden.retain(|x| !matches(x));
        // Store the immutable raw native identity, not a transient catalog
        // canonical ID. Keep this edit even in manual mode.
        if let Some(key) = native_key { hidden.push(key.to_owned()); }
    }
}

/// Explicit local folder edit: replace the first identified alias at its old fallback slot,
/// remove other identical aliases, and never disturb unrelated local pins/order.
pub fn coalesce_local_alias(pins: &mut Vec<String>, id: &str, aliases: &[String]) {
    let mut present = false;
    pins.retain_mut(|pin| {
        if pin.eq_ignore_ascii_case(id) || contains(aliases, pin) {
            if present { return false; }
            *pin = id.to_owned();
            present = true;
        }
        true
    });
    if !present { pins.push(id.to_owned()); }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReadStatus {
    #[default]
    Unread,
    Reading,
    Read,
    Partial,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Match {
    Detected,
    NotDetected,
    Unresolved,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Comparison {
    pub explicit: bool,
    pub entries: Vec<(String, Match)>,
    pub windows_only: Vec<String>,
    pub folders: Vec<(String, usize)>,
}

/// Compare only explicit pins, never All Apps or an inherited start menu.
/// A missing native entry is not proof that the app is unpinned on Windows.
pub fn compare(start: Option<&[String]>, windows: &[String], known: &[impl AsRef<str>], folders: &BTreeMap<String, Vec<String>>) -> Comparison {
    let Some(start) = start else {
        return Comparison { explicit: false, entries: vec![], windows_only: vec![], folders: vec![] };
    };
    let mut entries: Vec<(String, Match)> = Vec::new();
    for id in start {
        if entries.iter().any(|(x, _)| x.eq_ignore_ascii_case(id)) {
            continue;
        }
        let status = if contains(windows, id) {
            Match::Detected
        } else if contains(known, id) {
            Match::NotDetected
        } else {
            Match::Unresolved
        };
        entries.push((id.clone(), status));
    }
    let mut windows_only: Vec<String> = Vec::new();
    for id in windows {
        if !contains(start, id) && !contains(&windows_only, id) {
            windows_only.push(id.clone());
        }
    }
    let folders = folders
        .iter()
        .filter_map(|(name, members)| {
            let mut seen = Vec::new();
            for id in members {
                if contains(start, id) && !contains(&seen, id) {
                    seen.push(id.clone());
                }
            }
            (!seen.is_empty()).then(|| (name.clone(), seen.len()))
        })
        .collect();
    Comparison { explicit: true, entries, windows_only, folders }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn windows_export_is_strictly_ordered_and_does_not_invent_folders() {
        let json = r#"{"pinnedList":[{"desktopAppLink":"%ALLUSERSPROFILE%\\Programs\\A.lnk"},{"packagedAppId":"Package!App"},{"desktopAppId":"Desk.Id"}]}"#;
        assert_eq!(parse_start_export(json), Some(vec![StartEntry::Link(r"%ALLUSERSPROFILE%\Programs\A.lnk".into()), StartEntry::AppId("Package!App".into()), StartEntry::AppId("Desk.Id".into())]));
        assert_eq!(parse_start_export(r#"{"pinnedList":[]}"#), Some(vec![]));
        for malformed in ["{}", r#"{"pinnedList":[{"folder":{"name":"Art","apps":[]}}]}"#, r#"{"pinnedList":[{"desktopAppId":""}]}"#, r#"{"pinnedList":[{"packagedAppId":"A","desktopAppLink":"B"}]}"#, r#"{"pinnedList":[{"desktopAppId":"A"},{"secondaryTile":{}}]}"#] {
            assert_eq!(parse_start_export(malformed), None);
        }
    }

    fn pin(id: &str) -> NativePin { NativePin { id: id.into(), ..Default::default() } }

    #[test]
    fn exact_shortcut_model_target_arguments_and_ambiguous_identity() {
        let mut a = pin("AppA"); a.model = "Model".into(); a.shortcut = r"C:\A.lnk".into(); a.target = r"C:\same.exe".into(); a.arguments = "--a".into();
        let mut b = pin("AppB"); b.model = "Model".into(); b.target = a.target.clone(); b.arguments = "--b".into();
        let source = NativePin { id: r"C:\New.lnk".into(), target: a.target.clone(), model: "Model".into(), arguments: "--b".into(), ..Default::default() };
        assert_eq!(resolve_native(&pin(r"c:\a.lnk"), &[a.clone(), b.clone()]), "AppA");
        assert_eq!(resolve_native(&source, &[a.clone(), b.clone()]), "AppB");
        assert_eq!(resolve_native(&NativePin { arguments: "--unknown".into(), ..source.clone() }, &[a.clone(), b.clone()]), source.id);
        let mut c = b.clone(); c.id = "AppC".into();
        assert_eq!(resolve_native(&source, &[a.clone(), b.clone(), c]), source.id);
        let wrong = NativePin { arguments: "--different".into(), ..source.clone() };
        assert_eq!(resolve_native(&wrong, &[b.clone()]), wrong.id);
        let same = NativePin { id: r"C:\OtherLink.lnk".into(), ..source.clone() };
        let split = NativeStart { pins: vec![source.clone(), same.clone()], folders: None };
        assert_eq!(split.layout(&[b], &BTreeMap::new()).pins, [source.id.clone(), same.id]);
        let mut local = ids(&["before", r"C:\New.lnk", "middle", "AppB", "after"]);
        coalesce_local_alias(&mut local, "AppB", &[source.id.clone()]);
        assert_eq!(local, ids(&["before", "AppB", "middle", "after"]));
    }

    #[test]
    fn native_order_preserves_known_groups_and_only_new_pins_are_added() {
        let old: Vec<_> = (0..28).map(|n| format!("old{n}")).collect();
        let groups = BTreeMap::from([("Creative".into(), old[0..7].to_vec()), ("Utilities".into(), old[7..10].to_vec()), ("Games".into(), old[10..12].to_vec())]);
        let mut ordered = ids(&["new0", "new1"]);
        ordered.extend(old.clone()); ordered.extend(ids(&["new2", "new3"]));
        let mut source = NativeStart { pins: ordered.iter().map(|x| pin(x)).collect(), folders: None };
        let layout = source.layout(&[], &groups);
        assert_eq!(layout.pins, ordered);
        assert_eq!(layout.folders, groups);
        assert_eq!(layout.folders.values().map(Vec::len).sum::<usize>(), 12);
        source.pins.swap(2, 4); // native order within the Creative group changes
        source.pins.retain(|p| p.id != "old8");
        let updated = source.layout(&[], &groups);
        assert_eq!(updated.folders["Creative"][..3], ids(&["old2", "old1", "old0"]));
        assert_eq!(updated.folders["Utilities"], ids(&["old7", "old9"]));
        assert!(!updated.pins.contains(&"old8".into()));
        assert_eq!(groups["Utilities"].len(), 3, "local fallback untouched");
        // Known shortcut aliases match across the local import and a new canonical app ID.
        let mut alias = pin(r"C:\Creative.lnk"); alias.model = "creative.app".into();
        let aliased = NativeStart { pins: vec![alias], folders: None }.layout(&[pin("creative.app")], &BTreeMap::from([("Art".into(), ids(&[r"c:\creative.lnk"]))]));
        assert_eq!(aliased.pins, ids(&["creative.app"]));
        assert_eq!(aliased.folders["Art"], ids(&["creative.app"]));
        // A source with positively supplied folders must NOT inherit unrelated local groups.
        source.folders = Some(BTreeMap::from([("Native folder".into(), ids(&["old0", "old1"]))]));
        assert_eq!(source.layout(&[], &groups).folders.keys().collect::<Vec<_>>(), vec!["Native folder"]);
        source.folders = Some(BTreeMap::new());
        assert!(source.layout(&[], &groups).folders.is_empty());
    }

    #[test]
    fn explicit_local_edits_survive_native_refresh_without_flattening_or_alias_duplicates() {
        let mut alias = pin(r"C:\Alias.lnk"); alias.model = "appA".into();
        let catalog = [pin("appA"), pin("appB"), pin("appC")];
        let mut native = NativeStart { pins: vec![alias, pin("appB")], folders: None };
        let folders = BTreeMap::from([("Tools".into(), ids(&[r"C:\Alias.lnk"]))]);
        let mut saved = ids(&[r"C:\Alias.lnk", "appB"]);
        let (mut added, mut hidden) = (vec![], vec![]);
        change_local_start(&mut saved, &mut added, &mut hidden, "appC", &[], true, None);
        let visible = native.layout_with_local_overrides(&catalog, &folders, &added, &hidden);
        assert_eq!(visible.pins, ids(&["appA", "appB", "appC"]));
        native.pins.insert(0, pin("appC")); // same app later pinned in native Windows
        assert_eq!(native.layout_with_local_overrides(&catalog, &folders, &added, &hidden).pins, ids(&["appC", "appA", "appB"]));
        change_local_start(&mut saved, &mut added, &mut hidden, "appA", &ids(&[r"C:\Alias.lnk"]), false, Some(r"C:\Alias.lnk"));
        assert_eq!(native.layout_with_local_overrides(&catalog, &folders, &added, &hidden).pins, ids(&["appC", "appB"]));
        let mut renamed = pin("canonicalNew"); renamed.shortcut = r"C:\Alias.lnk".into();
        let new_catalog = [renamed, pin("appB"), pin("appC")];
        assert_eq!(native.layout_with_local_overrides(&new_catalog, &folders, &added, &hidden).pins, ids(&["appC", "appB"]));
        change_local_start(&mut saved, &mut added, &mut hidden, "appA", &ids(&[r"C:\Alias.lnk"]), true, Some(r"C:\Alias.lnk"));
        assert_eq!(native.layout_with_local_overrides(&catalog, &folders, &added, &hidden).pins, ids(&["appC", "appA", "appB"]));
        assert!(hidden.is_empty());
        assert_eq!(native.pins.len(), 3); // Smooth cannot rewrite Windows
    }

    #[test]
    fn legacy_migration_keeps_three_removed_apps_away_and_accepts_later_native_pins() {
        let start = |xs: &[&str]| NativeStart { pins: xs.iter().map(|id| pin(id)).collect(), folders: None };
        let manual = ids(&["present", "localOnly"]);
        let mut native = start(&["present", "removed0", "removed1", "removed2"]);
        let (mut added, mut hidden, mut seen, mut protect) = (vec![], vec![], None, true);
        let migrate = |n: &NativeStart, a: &mut Vec<String>, h: &mut Vec<String>, s: &mut Option<Vec<NativePinObservation>>, p: &mut bool|
            reconcile_start_history(n.observations(&[]), &manual, a, h, s, p);
        migrate(&native, &mut added, &mut hidden, &mut seen, &mut protect);
        assert_eq!(hidden, ids(&["removed0", "removed1", "removed2"]));
        assert_eq!(added, ids(&["localOnly"]));
        assert!(!protect);
        assert_eq!(native.layout_with_local_overrides(&[], &BTreeMap::new(), &added, &hidden).pins, manual);
        native.pins.insert(0, pin("newNative"));
        migrate(&native, &mut added, &mut hidden, &mut seen, &mut protect);
        assert_eq!(native.layout_with_local_overrides(&[], &BTreeMap::new(), &added, &hidden).pins, ids(&["newNative", "present", "localOnly"]));
        migrate(&native, &mut added, &mut hidden, &mut seen, &mut protect);
        assert_eq!(hidden, ids(&["removed0", "removed1", "removed2"]));
        // Other profiles do not inherit this user's known exclusions.
        let (mut other_added, mut other_hidden, mut other_seen, mut other_protect) = (vec![], vec![], None, false);
        reconcile_start_history(native.observations(&[]), &[], &mut other_added, &mut other_hidden, &mut other_seen, &mut other_protect);
        assert!(other_hidden.is_empty());
        assert_eq!(native.layout_with_local_overrides(&[], &BTreeMap::new(), &other_added, &other_hidden).pins.len(), 5);
    }

    #[test]
    fn exclusion_survives_alias_rename_but_observed_native_unpin_then_repin_is_new() {
        let launcher = |raw: &str| NativePin { id: raw.into(), target: r"C:\test.exe".into(), arguments: "--mode".into(), ..Default::default() };
        let native = |raw: &[&str]| NativeStart { pins: raw.iter().map(|id| launcher(id)).collect(), folders: None };
        let (mut added, mut hidden, mut seen, mut protect) = (vec![], ids(&[r"C:\Old.lnk"]), None, false);
        let reconcile = |n: &NativeStart, a: &mut Vec<String>, h: &mut Vec<String>, s: &mut Option<Vec<NativePinObservation>>, p: &mut bool|
            reconcile_start_history(n.observations(&[]), &[], a, h, s, p);
        let first = native(&[r"C:\Old.lnk", r"C:\Other.lnk"]);
        reconcile(&first, &mut added, &mut hidden, &mut seen, &mut protect);
        assert_eq!(first.layout_with_local_overrides(&[], &BTreeMap::new(), &added, &hidden).pins, ids(&[r"C:\Other.lnk"]));
        let renamed = native(&[r"C:\Other.lnk", r"C:\Renamed.lnk"]);
        reconcile(&renamed, &mut added, &mut hidden, &mut seen, &mut protect);
        assert_eq!(hidden, ids(&[r"C:\Renamed.lnk"]));
        assert_eq!(renamed.layout_with_local_overrides(&[], &BTreeMap::new(), &added, &hidden).pins, ids(&[r"C:\Other.lnk"]));
        // A complete source really removed the hidden launcher; the distinct
        // unchanged launcher remains visible and cannot inherit its exclusion.
        let absent = native(&[r"C:\Other.lnk"]);
        reconcile(&absent, &mut added, &mut hidden, &mut seen, &mut protect);
        assert!(hidden.is_empty());
        reconcile(&renamed, &mut added, &mut hidden, &mut seen, &mut protect);
        assert_eq!(renamed.layout_with_local_overrides(&[], &BTreeMap::new(), &added, &hidden).pins, ids(&[r"C:\Other.lnk", r"C:\Renamed.lnk"]));
        // A local unpin followed by deliberate local repin clears the tombstone.
        let mut saved = ids(&[r"C:\Other.lnk", r"C:\Renamed.lnk"]);
        change_local_start(&mut saved, &mut added, &mut hidden, r"C:\Renamed.lnk", &[], false, Some(r"C:\Renamed.lnk"));
        assert_eq!(hidden, ids(&[r"C:\Renamed.lnk"]));
        change_local_start(&mut saved, &mut added, &mut hidden, r"C:\Renamed.lnk", &[], true, Some(r"C:\Renamed.lnk"));
        assert!(hidden.is_empty());
    }

    #[test]
    fn explicit_local_pin_alias_change_deduplicates_against_the_same_native_launcher() {
        let before = NativeStart { pins: vec![NativePin { id: r"C:\Old.lnk".into(), target: r"C:\App.exe".into(), arguments: "--mode".into(), ..Default::default() }], folders: None };
        let after = NativeStart { pins: vec![NativePin { id: r"C:\Renamed.lnk".into(), target: r"C:\App.exe".into(), arguments: "--mode".into(), ..Default::default() }], folders: None };
        let catalog = |id: &str| [NativePin { id: id.into(), target: r"C:\App.exe".into(), arguments: "--mode".into(), ..Default::default() }];
        let (mut added, mut hidden, mut seen, mut protect) = (vec!["oldApp".into()], vec![], None, false);
        reconcile_start_history(before.observations(&catalog("oldApp")), &[], &mut added, &mut hidden, &mut seen, &mut protect);
        reconcile_start_history(after.observations(&catalog("newApp")), &[], &mut added, &mut hidden, &mut seen, &mut protect);
        assert_eq!(added, ids(&["newApp"]));
        assert_eq!(after.layout_with_local_overrides(&catalog("newApp"), &BTreeMap::new(), &added, &hidden).pins, ids(&["newApp"]));
        let absent = NativeStart { pins: vec![], folders: None };
        reconcile_start_history(absent.observations(&catalog("newApp")), &[], &mut added, &mut hidden, &mut seen, &mut protect);
        assert_eq!(absent.layout_with_local_overrides(&catalog("newApp"), &BTreeMap::new(), &added, &hidden).pins, ids(&["newApp"]));
    }

    #[test]
    fn follow_is_reversible_and_independent_of_native_and_manual_pins() {
        let base = ids(&["Native", "Manual", "Both"]);
        let known = ids(&["Both", "AppB", "AppC", "AllAppsOnly"]);
        let start = ids(&["appb", "Both", "AppB", "Missing", "AppC"]);
        assert_eq!(project(&base, Some(&start), &known, true), ids(&["Native", "Manual", "Both", "AppB", "AppC"]));
        assert_eq!(project(&base, Some(&start), &known, false), base);
        assert_eq!(project(&base, None, &known, true), base);
        assert_eq!(project(&base, Some(&ids(&["AppC"])), &known, true), ids(&["Native", "Manual", "Both", "AppC"]));
        // A manual pin of a previously followed app is independent of future Start edits.
        let mut base = base;
        base.push("AppB".into());
        assert_eq!(project(&base, Some(&[]), &known, true), base);
    }

    #[test]
    fn reports_unresolved_apps_and_virtual_groups_without_suggesting_native_removal() {
        let start = ids(&["Music", "Browser", "music", "Gone", "oldnative"]);
        let windows = ids(&["MUSIC", "oldnative", "WindowsOnly", "windowsonly"]);
        let known = ids(&["Music", "Browser", "AllAppsOnly"]);
        let folders = BTreeMap::from([("Tools".into(), ids(&["Gone", "Browser", "gone", "AllAppsOnly"]))]);
        let got = compare(Some(&start), &windows, &known, &folders);
        assert!(got.explicit);
        assert_eq!(got.entries, vec![
            ("Music".into(), Match::Detected),
            ("Browser".into(), Match::NotDetected),
            ("Gone".into(), Match::Unresolved),
            ("oldnative".into(), Match::Detected),
        ]);
        assert_eq!(got.windows_only, ids(&["WindowsOnly"]));
        assert_eq!(got.folders, vec![("Tools".into(), 2)]);
        let inherited = compare(None, &windows, &known, &folders);
        assert!(!inherited.explicit);
        assert!(inherited.entries.is_empty() && inherited.windows_only.is_empty() && inherited.folders.is_empty());
    }
}
