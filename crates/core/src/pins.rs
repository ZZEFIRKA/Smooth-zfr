//! The independent Smooth bar, explicit Smooth Start pins and a read-only view of Windows pins.
//! None of these functions alter a Windows pin or treat display-name similarity as app identity.
use std::collections::BTreeMap;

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
