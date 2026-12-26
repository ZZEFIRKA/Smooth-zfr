//! Exact Chromium profile-pin evidence from a complete, read-only Taskband scan.
//! No filesystem/Windows calls, native pin state, or launch-side effects here.
use crate::files::local_path_key;
use std::collections::{HashMap, HashSet};

#[derive(Clone, PartialEq, Eq)]
pub struct BrowserProfile {
    id: String,
    shortcut: String,
    executable: String,
    arguments: String,
}

impl BrowserProfile {
    pub fn id(&self) -> &str { &self.id }
    pub fn shortcut(&self) -> &str { &self.shortcut }
    pub fn matches_window(&self, id: &str, executable: &str) -> bool {
        self.id.eq_ignore_ascii_case(id) && same_path(&self.executable, executable)
    }
    pub fn executable(&self) -> &str { &self.executable }
    pub fn label(&self) -> &str { profile_argument(&self.arguments).unwrap_or("") }
    pub(super) fn arguments(&self) -> &str { &self.arguments }

    pub(super) fn new(id: &str, shortcut: &str, executable: &str, arguments: &str) -> Option<Self> {
        if id.is_empty() || id.len() > 128
            || !id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'!'))
            || !exact_path_key(shortcut)?.ends_with(".lnk")
            || !browser_name(&exact_path_key(executable)?)
            || arguments.len() > 64 || profile_argument(arguments).is_none()
        {
            return None;
        }
        Some(Self { id: id.into(), shortcut: shortcut.into(), executable: executable.into(), arguments: arguments.into() })
    }

    pub fn same_proof(&self, other: &Self) -> bool {
        self.id.eq_ignore_ascii_case(&other.id)
            && same_path(&self.shortcut, &other.shortcut)
            && same_path(&self.executable, &other.executable)
            && self.arguments == other.arguments
    }
}

pub(super) fn browser_name(executable: &str) -> bool {
    executable.rsplit(['\\', '/']).next().is_some_and(|name| {
        ["chrome.exe", "brave.exe", "msedge.exe"].iter().any(|e| name.eq_ignore_ascii_case(e))
    })
}

// Accept only an existing Chromium profile-directory switch, in the plain,
// value-quoted, or whole-token-quoted spelling. Extra switches, URLs, custom
// profile paths and command-line ambiguities are not treated as this feature.
fn profile_argument(raw: &str) -> Option<&str> {
    let raw = raw.trim_matches([' ', '\t']);
    let flag = "--profile-directory=";
    let value = if let Some(token) = raw.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        token.strip_prefix(flag)?
    } else {
        let v = raw.strip_prefix(flag)?;
        match v.strip_prefix('"') {
            Some(quoted) => quoted.strip_suffix('"')?,
            None if !v.contains(' ') => v,
            None => return None,
        }
    };
    (value == "Default" || value.strip_prefix("Profile ").is_some_and(|n| {
        !n.is_empty() && n.len() <= 8 && !n.starts_with('0') && n.bytes().all(|b| b.is_ascii_digit())
    })).then_some(value)
}

pub(super) fn has_profile_switch(arguments: &str) -> bool {
    arguments.as_bytes().windows(b"--profile-directory".len()).any(|w| w.eq_ignore_ascii_case(b"--profile-directory"))
}

pub(super) fn profile_hint(executable: &str, arguments: &str) -> bool {
    browser_name(executable) && has_profile_switch(arguments)
}

fn exact_path_key(path: &str) -> Option<String> {
    if path.len() > 2048 { return None; }
    local_path_key(path)?;
    let path = path.replace('/', "\\");
    // Do not collapse path spellings or Unicode case mappings into an exact
    // launch identity (Windows ordinal case equality is not Rust lowercase).
    if path.get(3..)?.split('\\').any(str::is_empty) { return None; }
    Some(path.to_ascii_lowercase())
}

pub(super) fn same_path(a: &str, b: &str) -> bool {
    exact_path_key(a).zip(exact_path_key(b)).is_some_and(|(a, b)| a == b)
}

pub(super) fn ordinary_launch_allowed(elevated: Option<bool>) -> bool { elevated == Some(false) }

pub(super) fn corroborate_args(reported: Option<String>, actual: Option<String>) -> Option<String> {
    let actual = actual?;
    if reported.as_ref().is_some_and(|s| s != &actual) { None } else { Some(actual) }
}

fn claim_key(id: &str) -> String {
    // Aliases are deny-only; conservative path normalization can block an
    // ambiguous match, but can never authorize a profile launch.
    local_path_key(id).unwrap_or_else(|| id.to_ascii_lowercase())
}

pub(super) type Observation = (String, bool, Option<String>, Option<BrowserProfile>);

/// In-memory only. A recognized-but-ambiguous/stale identity is distinguished
/// from an ordinary app so the caller cannot fall back to a different profile.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct BrowserProfiles {
    claims: HashSet<String>,
    profiles: Vec<BrowserProfile>,
    // Claim history only prevents unsafe fallback; never copy old launch proofs.
    overflow: bool,
    retired: HashSet<String>,
}

pub enum ProfileLaunch<'a> {
    NotProfile,
    Blocked,
    Ready(&'a BrowserProfile),
}

impl BrowserProfiles {
    pub(super) const MAX_CLAIMS: usize = 8192;
    pub(super) fn overflowed() -> Self { Self { overflow: true, ..Self::default() } }

    pub fn claimed(&self, id: &str) -> bool { self.claims.contains(&claim_key(id)) }
    pub fn uncertain(&self) -> bool { self.overflow }
    pub fn retain_claims(&mut self, previous: &Self) {
        self.overflow |= previous.overflow;
        // Bound memory across repeated refreshes. An indeterminate identity
        // without an exact installed launcher must be refused by the caller.
        for id in &previous.claims {
            if self.claims.len() >= Self::MAX_CLAIMS && !self.claims.contains(id) {
                self.overflow = true;
                continue;
            }
            self.claims.insert(id.clone());
        }
        // A replaced/removed proof might still be held by a UI tile. Retire
        // that ID for the rest of this process, without retaining old records.
        self.retired.extend(previous.retired.iter().filter(|id| self.claims.contains(*id)).cloned());
        for old in &previous.profiles {
            if !self.contains_proof(old) && self.claimed(old.id()) {
                self.retired.insert(old.id().to_ascii_lowercase());
            }
        }
        self.profiles.retain(|p| !self.retired.contains(&p.id().to_ascii_lowercase()));
    }
    pub fn observe_incomplete(&mut self, incoming: &Self) {
        // Incomplete scans never replace the last complete rows or authorize
        // a new proof; only conservatively remember claims. ReadStatus blocks.
        self.overflow |= incoming.overflow;
        for id in &incoming.claims {
            if self.claims.len() >= Self::MAX_CLAIMS && !self.claims.contains(id) { self.overflow = true; continue; }
            self.claims.insert(id.clone());
        }
    }
    pub fn has_browser_executable(&self, exe: &str) -> bool {
        self.profiles.iter().any(|p| same_path(p.executable(), exe))
    }
    pub fn display(&self, id: &str) -> Option<&BrowserProfile> {
        self.profiles.iter().find(|p| p.id().eq_ignore_ascii_case(id))
    }
    pub(super) fn without_proofs(mut self) -> Self {
        self.profiles.clear();
        self
    }
    pub(super) fn collect(rows: Vec<Observation>) -> Self {
        let mut ids = HashMap::<String, usize>::new();
        let mut links = HashMap::<String, usize>::new();
        let mut claims = HashSet::new();
        for (id, hint, shortcut, _) in &rows {
            if *hint && (id.len() > 2048 || shortcut.as_ref().is_some_and(|p| p.len() > 2048)) { return Self::overflowed(); }
            *ids.entry(id.to_ascii_lowercase()).or_default() += 1;
            if *hint {
                claims.insert(claim_key(id));
                // An explicit AUMID does not make the saved .lnk alias safe
                // for generic ShellExecute. Track it separately as deny-only.
                if let Some(link) = shortcut.as_ref().and_then(|p| local_path_key(p)).filter(|p| p.ends_with(".lnk")) { claims.insert(link); }
            }
            if let Some(path) = shortcut.as_ref().and_then(|p| local_path_key(p)) {
                *links.entry(path).or_default() += 1;
            }
        }
        let profiles = rows.into_iter().filter_map(|(id, _, _, profile)| {
            let profile = profile?;
            (ids.get(&id.to_ascii_lowercase()) == Some(&1)
                && local_path_key(profile.shortcut()).is_some_and(|path| links.get(&path) == Some(&1)))
                .then_some(profile)
        }).collect();
        let overflow = claims.len() > Self::MAX_CLAIMS;
        if overflow { return Self { overflow, ..Self::default() }; }
        Self { claims, profiles, overflow, retired: HashSet::new() }
    }

    pub(super) fn select(&self, id: &str, complete: bool, known_browser: impl FnOnce(&BrowserProfile) -> bool) -> ProfileLaunch<'_> {
        if !self.claimed(id) { return ProfileLaunch::NotProfile; }
        if !complete { return ProfileLaunch::Blocked; }
        self.profiles.iter().find(|p| p.id().eq_ignore_ascii_case(id)).filter(|p| known_browser(p))
            .map_or(ProfileLaunch::Blocked, ProfileLaunch::Ready)
    }

    pub(super) fn contains_proof(&self, expected: &BrowserProfile) -> bool {
        self.profiles.iter().any(|actual| actual.same_proof(expected))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const CHROME: &str = r"C:\Program Files\Google\Chrome\Application\chrome.exe";

    fn record(id: &str, link: &str, args: &str) -> Observation {
        (id.into(), profile_hint(CHROME, args), Some(link.into()), BrowserProfile::new(id, link, CHROME, args))
    }

    #[test]
    fn exact_single_profile_argument_only() {
        for args in ["--profile-directory=Default", r#"--profile-directory="Profile 1""#, r#""--profile-directory=Profile 42""#] {
            assert!(BrowserProfile::new("Chrome.Profile", r"C:\Pins\Profile.lnk", CHROME, args).is_some());
        }
        for args in ["--profile-directory=../Default", "--profile-directory=Profile 1", "--profile-directory=Default https://example.invalid",
            "--profile-directory=Default --incognito", r#"--profile-directory="Profile 1" --profile-directory=Default"#, "--profile-directory=Profile0"] {
            assert!(BrowserProfile::new("Chrome.Profile", r"C:\Pins\Profile.lnk", CHROME, args).is_none(), "{args}");
        }
        for link in [r"\\server\Pins\Profile.lnk", r"C:\Pins\Profile.url", r"C:\Pins\.. \Profile.lnk"] {
            assert!(BrowserProfile::new("Chrome.Profile", link, CHROME, "--profile-directory=Default").is_none());
        }
    }

    #[test]
    fn duplicate_native_id_or_link_is_ambiguous_even_before_snapshot_dedup() {
        let profiles = BrowserProfiles::collect(vec![
            record("Chrome.A", r"C:\Pins\A.lnk", "--profile-directory=Default"),
            ("chrome.a".into(), false, None, None),
            record("Chrome.B", r"C:\Pins\B.lnk", r#"--profile-directory="Profile 1""#),
            record("Chrome.C", r"c:/pins/b.LNK", r#"--profile-directory="Profile 2""#),
            record("Chrome.D", r"C:\Pins\D.lnk", "--profile-directory=Default"),
        ]);
        for id in ["Chrome.A", "Chrome.B", "Chrome.C"] {
            assert!(matches!(profiles.select(id, true, |_| true), ProfileLaunch::Blocked));
        }
        assert!(matches!(profiles.select("Chrome.D", true, |_| true), ProfileLaunch::Ready(_)));
    }

    #[test]
    fn elevation_or_unknown_token_never_authorizes_profile_launch() {
        assert!(ordinary_launch_allowed(Some(false)));
        assert!(!ordinary_launch_allowed(Some(true)));
        assert!(!ordinary_launch_allowed(None));
        assert!(!same_path(r"C:\İ\chrome.exe", "C:\\i\u{307}\\chrome.exe"));
        assert!(!same_path(r"C:\Pins\\A.lnk", r"C:\Pins\A.lnk"));
    }

    #[test]
    fn argument_read_failure_or_disagreement_is_not_an_empty_shortcut() {
        assert!(has_profile_switch(r#"--PROFILE-DIRECTORY="Profile 1""#));
        assert!(!has_profile_switch("--other-switch"));
        assert_eq!(corroborate_args(None, Some(String::new())), Some(String::new()));
        assert_eq!(corroborate_args(Some(String::new()), None), None);
        assert_eq!(corroborate_args(None, None), None);
        let profile = "--profile-directory=Default".to_owned();
        assert_eq!(corroborate_args(Some(String::new()), Some(profile.clone())), None);
        assert_eq!(corroborate_args(None, Some(profile.clone())), Some(profile.clone()));
        assert_eq!(corroborate_args(Some(profile.clone()), Some(profile.clone())), Some(profile));
    }

    #[test]
    fn shortcut_alias_claim_is_deny_only_even_after_removal_or_incomplete_read() {
        let previous = BrowserProfiles::collect(vec![record("Chrome.A", r"C:\Pins\A.lnk", "--profile-directory=Default")]);
        assert!(previous.claimed(r"c:/pins/a.LNK"));
        assert!(matches!(previous.select(r"c:/pins/a.LNK", true, |_| true), ProfileLaunch::Blocked));
        assert!(matches!(previous.select(r"C:\Pins\Other.lnk", true, |_| true), ProfileLaunch::NotProfile));
        let mut next = BrowserProfiles::default();
        next.retain_claims(&previous);
        assert!(matches!(next.select(r"C:\Pins\A.lnk", true, |_| true), ProfileLaunch::Blocked));
        let mut incomplete = BrowserProfiles::default();
        incomplete.observe_incomplete(&previous.clone().without_proofs());
        assert!(matches!(incomplete.select(r"C:\Pins\A.lnk", false, |_| true), ProfileLaunch::Blocked));
        // A raw duplicate link counts even when the second observation does
        // not contain valid profile properties or an admissible proof.
        let ambiguous = BrowserProfiles::collect(vec![record("Chrome.A", r"C:\Pins\A.lnk", "--profile-directory=Default"),
            ("Other".into(), false, Some(r"c:/pins/a.lnk".into()), None)]);
        assert!(matches!(ambiguous.select("Chrome.A", true, |_| true), ProfileLaunch::Blocked));
    }

    #[test]
    fn history_blocks_retired_id_and_never_resurrects_old_proof() {
        let row = || record("Chrome.A", r"C:\Pins\A.lnk", "--profile-directory=Default");
        let previous = BrowserProfiles::collect(vec![row()]);
        let proof = previous.display("Chrome.A").unwrap();
        assert!(proof.matches_window("chrome.a", CHROME));
        assert!(!proof.matches_window("Chrome.B", CHROME));
        assert!(!proof.matches_window("Chrome.A", r"D:\Other\chrome.exe"));
        assert!(!proof.matches_window("", CHROME));
        let mut partial = previous.clone();
        partial.observe_incomplete(&BrowserProfiles::collect(vec![record("Chrome.B", r"C:\Pins\B.lnk", "--profile-directory=Default")]));
        assert!(matches!(partial.select("Chrome.B", false, |_| true), ProfileLaunch::Blocked));
        assert!(matches!(partial.select("Chrome.A", false, |_| true), ProfileLaunch::Blocked));
        let mut recovered = BrowserProfiles::collect(vec![row()]);
        recovered.retain_claims(&partial);
        assert!(matches!(recovered.select("Chrome.A", true, |_| true), ProfileLaunch::Ready(_)));
        let mut gone = BrowserProfiles::default();
        gone.retain_claims(&recovered);
        assert!(gone.claimed("chrome.a") && gone.display("Chrome.A").is_none());
        let mut reappeared = BrowserProfiles::collect(vec![row()]);
        reappeared.retain_claims(&gone);
        assert!(matches!(reappeared.select("Chrome.A", true, |_| true), ProfileLaunch::Blocked));
        let mut changed = BrowserProfiles::collect(vec![record("Chrome.A", r"C:\Pins\A.lnk", r#"--profile-directory="Profile 1""#)]);
        changed.retain_claims(&previous);
        assert!(matches!(changed.select("Chrome.A", true, |_| true), ProfileLaunch::Blocked));
    }

    #[test]
    fn claim_history_is_bounded_and_overflow_is_explicit() {
        let mut old = BrowserProfiles::default();
        old.claims.extend((0..BrowserProfiles::MAX_CLAIMS).map(|i| format!("pin{i}")));
        let mut next = BrowserProfiles::collect(vec![record("New", r"C:\Pins\New.lnk", "--profile-directory=Default")]);
        next.retain_claims(&old);
        assert_eq!(next.claims.len(), BrowserProfiles::MAX_CLAIMS);
        assert!(next.uncertain());
        assert!(next.claimed("new"));
        assert!(BrowserProfiles::overflowed().uncertain());
    }

    #[test]
    fn incomplete_native_read_and_changed_launch_proof_fail_closed() {
        let row = record("Chrome.A", r"C:\Pins\A.lnk", "--profile-directory=Default");
        let p = row.3.clone().unwrap();
        let profiles = BrowserProfiles::collect(vec![row]);
        assert!(matches!(profiles.select("Chrome.A", false, |_| panic!("incomplete read")), ProfileLaunch::Blocked));
        assert!(matches!(profiles.select("Chrome.A", true, |_| false), ProfileLaunch::Blocked));
        assert!(matches!(profiles.select("Chrome.A", true, |p| same_path(p.executable(), CHROME)), ProfileLaunch::Ready(_)));
        assert!(matches!(profiles.select("Chrome", true, |_| true), ProfileLaunch::NotProfile));
        let changed = BrowserProfiles::collect(vec![record("Chrome.A", r"C:\Pins\A.lnk", r#"--profile-directory="Profile 12""#)]);
        assert!(profiles.contains_proof(&p));
        assert!(!changed.contains_proof(&p));
        assert!(!same_path(p.executable(), r"C:\Other\chrome.exe"));
    }
}
