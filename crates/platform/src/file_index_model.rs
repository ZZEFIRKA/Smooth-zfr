//! Scope and result policy for the Windows index. No filesystem reads here.
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub name: String,
    pub path: String,
    pub folder: bool,
}

pub const MAX_HITS: usize = 8;
const VOLUME_CANDIDATES: u32 = 64;

/// Every word is a quoted filename literal. Do not interpolate a profile
/// path, wildcard, or user-supplied AQS expression into the index query.
pub fn names(query: &str) -> Option<String> {
    if query.len() > 1024 {
        return None;
    }
    let words: Vec<_> = query.split_whitespace()
        .map(|w| w.replace(['"', '*', '?', '(', ')', ':', '\\', '/', '<', '>', '|'], ""))
        .filter(|w| !w.is_empty() && !w.chars().any(char::is_control))
        .collect();
    if words.is_empty() || words.len() > 16 {
        return None;
    }
    Some(words.iter().map(|w| format!("System.FileName:~=\"{w}\"")).collect::<Vec<_>>().join(" AND "))
}

/// Only ordinary, absolute drive paths. UNC/device paths, streams and dot
/// components never acquire a result identity or a watchable local drive.
pub fn path_key(path: &str) -> Option<String> {
    let path = path.replace('/', "\\");
    let bytes = path.as_bytes();
    if !bytes.first().is_some_and(u8::is_ascii_alphabetic)
        || bytes.get(1..3) != Some(b":\\")
        || path.chars().any(char::is_control)
    {
        return None;
    }
    let mut key = path.get(..3)?.to_ascii_lowercase();
    for piece in path.get(3..)?.split('\\').filter(|s| !s.is_empty()) {
        if piece.ends_with(['.', ' ']) || piece.contains([':', '"', '<', '>', '|', '*', '?']) {
            return None;
        }
        if !key.ends_with('\\') {
            key.push('\\');
        }
        key.push_str(&piece.to_lowercase());
    }
    Some(key)
}

fn within(path: &str, root: &str) -> bool {
    path == root || path.strip_prefix(root).is_some_and(|tail| root.ends_with('\\') || tail.starts_with('\\'))
}

fn visible_key(hit: &Hit) -> Option<String> {
    let key = path_key(&hit.path)?;
    (!hit.name.trim().is_empty() && !key.split('\\').any(|p| matches!(p, "appdata" | "start menu"))).then_some(key)
}

pub fn profile_hits(hits: Vec<Hit>, home: &str, max: usize) -> Vec<Hit> {
    let Some(home) = path_key(home) else { return vec![] };
    let mut seen = HashSet::new();
    hits.into_iter()
        .filter(|h| visible_key(h).is_some_and(|key| within(&key, &home) && seen.insert(key)))
        .take(max.min(MAX_HITS))
        .collect()
}

/// Search the bounded candidate window on each supplied fixed drive.
/// A stale job never visits another drive or returns partial stale results.
pub fn extra_hits(
    drives: impl IntoIterator<Item = char>,
    home: &str,
    known: &[Hit],
    max: usize,
    mut current: impl FnMut() -> bool,
    mut indexed: impl FnMut(&str, u32) -> Vec<Hit>,
) -> Vec<Hit> {
    let Some(home) = path_key(home) else { return vec![] };
    let max = max.min(MAX_HITS.saturating_sub(known.len()));
    let mut seen: HashSet<_> = known.iter().filter_map(|h| path_key(&h.path)).collect();
    let mut roots = HashSet::new();
    let mut out = Vec::new();
    for letter in drives {
        if out.len() == max || !current() {
            break;
        }
        if !letter.is_ascii_alphabetic() {
            continue;
        }
        let letter = letter.to_ascii_uppercase();
        if !roots.insert(letter) {
            continue;
        }
        let dir = format!("{letter}:\\");
        let root = dir.to_ascii_lowercase();
        let hits = indexed(&dir, VOLUME_CANDIDATES);
        if !current() {
            return vec![];
        }
        let hits = hits.into_iter().take(VOLUME_CANDIDATES as usize).filter(|h| {
            visible_key(h).is_some_and(|key| within(&key, &root) && !within(&key, &home) && seen.insert(key))
        });
        out.extend(hits.take(max - out.len()));
    }
    if current() { out } else { vec![] }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    fn hit(path: &str) -> Hit {
        Hit { name: "result".into(), path: path.into(), folder: false }
    }

    #[test]
    fn only_quoted_filename_literals_can_reach_aqs() {
        assert_eq!(names(r#"report "(copy):*<|>?\ /年"#).as_deref(), Some(r#"System.FileName:~="report" AND System.FileName:~="copy" AND System.FileName:~="年""#));
        assert_eq!(names(r#"\"(*:?)"#), None);
        assert!(names(&"x".repeat(1025)).is_none());
    }

    #[test]
    fn local_scope_is_component_bounded_and_case_insensitive() {
        let home = r"C:\Users\Me";
        let docs = hit(r"c:/Users/ME/MyFile.txt");
        let output = profile_hits(vec![docs.clone(), hit(r"C:\users\me\MYFILE.TXT"),
            hit(r"C:\Users\MeMore\x.txt"), hit(r"C:\Users\Me\APPDATA\secret.txt"),
            hit(r"C:\Users\Me\Start Menu\shortcut.lnk"), hit(r"\\host\share\secret.txt")], home, 8);
        assert_eq!(output, [docs]);
        for p in [r"\\?\C:\foo", r"C:relative", r"C:\a\..\secret", r"C:\a\.. \secret", r"C:\a\alias. ", r"C:\a\file:stream", "C:\\bad\u{0}"] {
            assert_eq!(path_key(p), None, "{p:?}");
        }
    }

    #[test]
    fn only_new_visible_hits_on_the_expected_drive_fill_the_eight_hit_budget() {
        let known = [hit(r"C:\Users\Me\n.txt"), hit(r"C:\Users\Me\n2.txt"), hit(r"D:\show.txt")];
        let sibling = hit(r"C:\Users\MeToo\outside.txt");
        let extras = extra_hits(['c', 'C', 'D', 'E'], r"C:\Users\Me", &known, 8, || true, |root, cap| {
            assert_eq!(cap, 64);
            match root {
                "C:\\" => vec![hit(r"C:\Users\ME\N.txt"), sibling.clone(), hit(r"D:\wrong-root.txt")],
                "D:\\" => vec![hit(r"d:/SHOW.txt"), hit(r"D:\Start Menu\link.lnk"), hit(r"D:\real.txt"), hit(r"d:/REAL.txt")],
                "E:\\" => (0..20).map(|i| hit(&format!(r"E:\file{i}"))).collect(),
                _ => panic!("unexpected drive"),
            }
        });
        assert_eq!(extras.len(), 5);
        assert_eq!(extras[0], sibling);
        assert_eq!(extras[1].path, r"D:\real.txt");
        assert_eq!(extras[4].path, r"E:\file2");
    }

    #[test]
    fn stale_job_discards_even_collected_extras_and_does_not_visit_later_drives() {
        let current = Cell::new(true);
        let visited = RefCell::new(Vec::new());
        let extras = extra_hits(['C', 'D', 'E'], r"C:\Users\Me", &[], 2, || current.get(), |root, _| {
            visited.borrow_mut().push(root.to_string());
            if root.starts_with('D') { current.set(false); }
            vec![hit(&format!("{root}example.txt"))]
        });
        assert!(extras.is_empty());
        assert_eq!(visited.into_inner(), ["C:\\", "D:\\"]);
        assert!(extra_hits(['C'], r"C:\Users\Me", &[], 8, || false, |_, _| panic!("stale query touched index")).is_empty());
    }
}
