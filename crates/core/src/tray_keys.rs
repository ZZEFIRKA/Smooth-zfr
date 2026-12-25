//! Persistent tray identity and conservative migration of keys written by old builds.
use crate::config::Bar;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    stable: Option<String>,
    legacy: Vec<String>,
}

fn normalized(s: &str) -> String {
    s.replace('/', "\\").to_lowercase()
}

impl Identity {
    pub fn new(guid: u128, path: Option<&str>, tip: &str, uid: u32) -> Self {
        let path = path.filter(|s| !s.is_empty());
        // The previous shell used the process path or, if unavailable, the tooltip.
        // Both aliases must be considered, even if a path is available this time.
        let mut legacy = Vec::new();
        for name in [path, (!tip.is_empty()).then_some(tip)].into_iter().flatten() {
            let alias = format!("{}:{uid}", normalized(name));
            if !legacy.contains(&alias) {
                legacy.push(alias);
            }
        }
        let stable = if guid != 0 { Some(format!("guid:{guid:032x}")) } else { path.map(|s| format!("path:{}:{uid}", normalized(s))) };
        Identity { stable, legacy }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Keys {
    // None means that an icon still works normally in the tray, but cannot be persistently
    // assigned: the executable path could not be found, or two non-GUID icons have the same key.
    by_index: Vec<Option<String>>,
    aliases: HashMap<String, String>,
    observed: HashMap<String, String>,
    conflicts: HashSet<String>,
}

impl Keys {
    pub fn new(identities: impl IntoIterator<Item = Identity>) -> Self {
        let identities: Vec<_> = identities.into_iter().collect();
        let mut stable_counts = HashMap::new();
        let mut alias_counts = HashMap::new();
        for i in &identities {
            if let Some(key) = &i.stable {
                *stable_counts.entry(key).or_insert(0_usize) += 1;
            }
            for key in &i.legacy {
                *alias_counts.entry(key).or_insert(0_usize) += 1;
            }
        }
        let mut out = Keys::default();
        out.conflicts = alias_counts.iter().filter(|(_, count)| **count > 1).map(|(key, _)| (*key).clone()).collect();
        for i in &identities {
            let key = i.stable.as_ref().filter(|k| stable_counts.get(k) == Some(&1));
            if let Some(key) = key {
                for legacy in &i.legacy {
                    if alias_counts.get(legacy) == Some(&1) {
                        out.aliases.insert(legacy.clone(), key.clone());
                    }
                }
            } else if i.stable.is_some() {
                // A non-GUID path/UID collision does not support even a tooltip-based migration.
                out.conflicts.extend(i.legacy.iter().cloned());
            }
            out.by_index.push(key.cloned());
        }
        out.aliases.retain(|alias, _| !out.conflicts.contains(alias));
        out
    }

    /// Keep history only for existing legacy preferences. Once they are known to describe two
    /// icons, an app exiting or registering its icon later cannot make the same alias safe.
    pub fn refresh(&self, identities: impl IntoIterator<Item = Identity>, bar: &Bar) -> Self {
        let tracked: HashSet<_> =
            bar.tray_order.iter().chain(bar.tray_groups.iter().flat_map(|g| &g.icons)).filter(|s| !s.starts_with("guid:") && !s.starts_with("path:")).map(|s| normalized(s)).collect();
        let mut next = Keys::new(identities);
        next.observed = self.observed.iter().filter(|(k, _)| tracked.contains(*k)).map(|(k, v)| (k.clone(), v.clone())).collect();
        next.conflicts.extend(self.conflicts.iter().filter(|k| tracked.contains(*k)).cloned());
        for (alias, key) in &next.aliases {
            if tracked.contains(alias) {
                if next.observed.get(alias).is_some_and(|was| was != key) {
                    next.conflicts.insert(alias.clone());
                } else {
                    next.observed.insert(alias.clone(), key.clone());
                }
            }
        }
        next.aliases.retain(|alias, _| !next.conflicts.contains(alias));
        next.conflicts.retain(|alias| tracked.contains(alias));
        next
    }

    pub fn get(&self, i: usize) -> Option<&String> {
        self.by_index.get(i)?.as_ref()
    }

    pub fn index(&self, key: &str) -> Option<usize> {
        self.by_index.iter().position(|k| k.as_deref() == Some(key))
    }

    /// A legacy key is an alias only if that particular tray snapshot resolves it uniquely.
    /// Do not permanently replace it when programs are still registering icons on startup.
    pub fn resolve<'a>(&'a self, saved: &'a str) -> &'a str {
        if saved.starts_with("guid:") || saved.starts_with("path:") {
            return saved;
        }
        self.aliases.get(&normalized(saved)).map_or(saved, String::as_str)
    }

    /// The explicit canonical assignment takes precedence over a pre-migration alias.
    /// Otherwise the first saved group wins. One live icon cannot appear in two panels.
    pub fn group_of(&self, bar: &Bar, key: &str) -> Option<u16> {
        bar.tray_groups.iter().find(|g| g.icons.iter().any(|i| i == key)).or_else(|| bar.tray_groups.iter().find(|g| g.icons.iter().any(|i| self.resolve(i) == key))).map(|g| g.id)
    }

    /// Convert aliases for an explicitly edited live icon. Unknown or ambiguous aliases and
    /// preference positions for other icons are untouched. Config::repair cleans empty panels.
    pub fn migrate_one(&self, bar: &mut Bar, key: &str) {
        if self.index(key).is_none() {
            return;
        }
        let group = self.group_of(bar, key);
        let mut seen = false;
        for g in &mut bar.tray_groups {
            g.icons.retain_mut(|saved| {
                if self.resolve(saved) != key {
                    return true;
                }
                if group == Some(g.id) && !seen {
                    *saved = key.into();
                    seen = true;
                    true
                } else {
                    false
                }
            });
        }
        let mut seen = false;
        bar.tray_order.retain_mut(|saved| {
            if self.resolve(saved) != key {
                true
            } else if !seen {
                *saved = key.into();
                seen = true;
                true
            } else {
                false
            }
        });
    }

    /// Find the next order slot for a known icon, including a unique legacy alias.
    pub fn order_index(&self, bar: &Bar, key: &str) -> usize {
        bar.tray_order.iter().position(|saved| self.resolve(saved) == key).unwrap_or(usize::MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    const LEGACY: &str = r"C:\Apps\Example.exe:7";
    fn icon(guid: u128) -> Identity {
        Identity::new(guid, Some(r"c:\apps\Example.exe"), "example", 7)
    }

    #[test]
    fn same_executable_and_uid_do_not_alias_different_guids() {
        let a = Keys::new([icon(0x123), icon(0x456)]);
        let (one, two) = (a.get(0).unwrap().clone(), a.get(1).unwrap().clone());
        assert_ne!(one, two);
        assert_eq!(a.resolve(LEGACY), LEGACY, "ambiguous old key cannot select either icon");
        let mut c = Config::default();
        let g = c.bar.place_tray_icon(one.clone(), None, None).unwrap();
        c.bar.place_tray_icon(two.clone(), Some(g), Some(&one));
        c.bar.tray_order = vec![two.clone(), one.clone()];
        let c = Config::parse(&toml::to_string_pretty(&c).unwrap());
        let restarted = Keys::new([icon(0x456), icon(0x123)]);
        assert_eq!(restarted.get(0), Some(&two));
        assert_eq!(restarted.get(1), Some(&one));
        assert_eq!(restarted.group_of(&c.bar, &two), Some(g));
        assert_eq!(restarted.group_of(&c.bar, &one), Some(g));
        assert_eq!(c.bar.tray_group(g).unwrap().icons, [two.clone(), one.clone()]);
        assert_eq!(restarted.order_index(&c.bar, &two), 0);
        assert_eq!(restarted.order_index(&c.bar, &one), 1);
    }

    #[test]
    fn legacy_aliases_are_reversible_and_migrate_only_on_a_unique_explicit_edit() {
        let mut c = Config::default();
        let g = c.bar.place_tray_icon(LEGACY.into(), None, None).unwrap();
        c.bar.tray_order = vec!["offline:3".into(), LEGACY.into()];
        let first = Keys::new([icon(0x123)]);
        let key = first.get(0).unwrap();
        assert_eq!(first.group_of(&c.bar, key), Some(g), "legacy grouping works immediately");
        assert_eq!(first.order_index(&c.bar, key), 1);
        assert_eq!(c.bar.tray_group(g).unwrap().icons, [LEGACY], "registration alone never rewrites the preference");
        let full = Keys::new([icon(0x123), icon(0x456)]);
        full.migrate_one(&mut c.bar, key);
        assert_eq!(c.bar.tray_group(g).unwrap().icons, [LEGACY], "an ambiguous alias must stay as it was");
        assert_eq!(c.bar.tray_order, ["offline:3", LEGACY]);
        first.migrate_one(&mut c.bar, key);
        c.repair();
        assert_eq!(c.bar.tray_group(g).unwrap().icons, [key.as_str()]);
        assert_eq!(c.bar.tray_order, ["offline:3", key.as_str()]);
        let c = Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert_eq!(full.group_of(&c.bar, full.get(0).unwrap()), Some(g));
        assert_eq!(full.group_of(&c.bar, full.get(1).unwrap()), None);
    }

    #[test]
    fn an_alias_stays_ambiguous_when_icons_arrive_late_or_exit() {
        let mut c = Config::default();
        let g = c.bar.place_tray_icon(LEGACY.into(), None, None).unwrap();
        let first = Keys::default().refresh([icon(1)], &c.bar);
        assert_eq!(first.group_of(&c.bar, first.get(0).unwrap()), Some(g));
        let full = first.refresh([icon(1), icon(2)], &c.bar);
        let remaining = full.refresh([icon(2)], &c.bar);
        let key = remaining.get(0).unwrap();
        assert_eq!(remaining.group_of(&c.bar, key), None);
        remaining.migrate_one(&mut c.bar, key);
        assert_eq!(c.bar.tray_group(g).unwrap().icons, [LEGACY]);
        let only_later = first.refresh([icon(2)], &c.bar);
        assert_eq!(only_later.resolve(LEGACY), LEGACY, "sequential observations are also ambiguous");
    }

    #[test]
    fn fallback_normalizes_path_and_refuses_unidentifiable_or_duplicate_icons() {
        let one = Keys::new([icon(0)]);
        let restarted = Keys::new([Identity::new(0, Some("C:/Apps/EXAMPLE.EXE"), "different tip", 7)]);
        assert_eq!(one.get(0), restarted.get(0));
        assert_eq!(restarted.resolve(LEGACY), restarted.get(0).unwrap());
        let duplicate = Keys::new([icon(0), icon(0)]);
        assert!(duplicate.get(0).is_none() && duplicate.get(1).is_none());
        assert_eq!(duplicate.resolve(LEGACY), LEGACY);
        let missing_path = Keys::new([Identity::new(0, None, "volatile tooltip", 7)]);
        assert!(missing_path.get(0).is_none());
        let known_guid = Keys::new([Identity::new(0x123, None, "volatile tooltip", 7)]);
        assert_eq!(known_guid.get(0), Keys::new([icon(0x123)]).get(0));
    }

    #[test]
    fn explicit_group_wins_over_legacy_alias_without_dropping_other_members() {
        let mut c = Config::default();
        let keys = Keys::new([icon(0x123)]);
        let key = keys.get(0).unwrap();
        let old = c.bar.place_tray_icon(LEGACY.into(), None, None).unwrap();
        c.bar.place_tray_icon("unrelated".into(), Some(old), None);
        let explicit = c.bar.place_tray_icon(key.clone(), None, None).unwrap();
        assert_eq!(keys.group_of(&c.bar, key), Some(explicit));
        keys.migrate_one(&mut c.bar, key);
        c.repair();
        assert_eq!(c.bar.tray_group(old).unwrap().icons, ["unrelated"]);
        assert_eq!(c.bar.tray_group(explicit).unwrap().icons, [key.as_str()]);
    }
}
