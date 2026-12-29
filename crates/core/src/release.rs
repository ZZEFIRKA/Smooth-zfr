//! New versions: what GitHub says about the newest one, and what is remembered from one run to the next.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
#[path = "release_rollback.rs"] pub mod rollback;

/// Where releases come from.
pub const UPSTREAM: &str = "0.6.0";
pub const REPO: &str = "ZZEFIRKA/Smooth-zfr";
#[path="release_platform.rs"] mod platform;
pub use platform::{BuildFlavor,FLAVOR};
/// Only consume updates for the exact compiled flavor.
pub const ASSET_NAME:&str=FLAVOR.asset();
/// Nothing this program has a reason to be bigger than.
pub const LARGEST: u64 = 64 << 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);
impl Version {
    /// `0.2.0`, also with a `v` in front. A beta has more after that and is not for everybody, so it is none.
    pub fn parse(s: &str) -> Option<Version> {
        let mut n = s.trim().trim_start_matches('v').split('.').map(|p| p.parse::<u32>().ok().filter(|_| p.bytes().all(|b| b.is_ascii_digit())));
        let v = Version(n.next()??, n.next()??, n.next()??);
        n.next().is_none().then_some(v)
    }
    /// The one that is running.
    pub fn own() -> Version {
        Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or_default()
    }
}
impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    Head(String),
    Item(String),
    Text(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: Version,
    pub notes: Vec<Note>,
    /// Where the program can be fetched, and the same for somebody who has signed in.
    pub url: String,
    pub api: String,
    pub size: u64,
    /// SHA-256 in small hexadecimal letters.
    pub sum: String,
    pub page: String,
}

/// Check the PE machine type before handing a downloaded image to Windows.
pub fn native_executable(bytes: &[u8]) -> bool {
    FLAVOR.machine().is_some_and(|machine|rollback::pe_for_machine(bytes,machine))
}

/// The answer of `/repos/…/releases/latest`. A release that lacks anything needed to check the file is none.
pub fn read(json: &str) -> Option<Release> {
    (!ASSET_NAME.is_empty()).then(||read_for_asset(json,ASSET_NAME)).flatten()
}

fn read_for_asset(json: &str, file_name: &str) -> Option<Release> {
    // Forward packaging is x64-only. Even a well-formed foreign asset is
    // never a selectable target, including in an explicitly named lookup.
    if !matches!(file_name,"smooth.exe"|"smooth-win10.exe"){return None;}
    let v: Value = serde_json::from_str(json).ok()?;
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    if ["draft", "prerelease"].iter().any(|k| v.get(k).and_then(Value::as_bool).unwrap_or(false)) {
        return None;
    }
    let mut matching = v.get("assets")?.as_array()?.iter().filter(|a| text(a, "name") == file_name);
    let file = matching.next()?;
    if matching.next().is_some() { return None; }
    let digest = text(file, "digest").to_lowercase();
    let tag = text(&v, "tag_name");
    let version = Version::parse(&tag)?;
    if tag != version.to_string() && tag != format!("v{version}") { return None; }
    let r = Release {
        version,
        notes: notes(&text(&v, "body")),
        url: text(file, "browser_download_url"),
        api: text(file, "url"),
        size: file.get("size")?.as_u64()?,
        sum: digest.strip_prefix("sha256:")?.into(),
        page: text(&v, "html_url"),
    };
    let ours = r.url == format!("https://github.com/{REPO}/releases/download/{tag}/{file_name}")
        && r.api.strip_prefix(&format!("https://api.github.com/repos/{REPO}/releases/assets/"))
            .is_some_and(|id| !id.is_empty() && id.bytes().all(|c| c.is_ascii_digit()))
        && r.page == format!("https://github.com/{REPO}/releases/tag/{tag}");
    let whole = r.sum.len() == 64 && r.sum.bytes().all(|b| b.is_ascii_hexdigit()) && (1..=LARGEST).contains(&r.size);
    (ours && whole).then_some(r)
}

/// The Markdown of a release as plain lines.
fn notes(md: &str) -> Vec<Note> {
    let mut v: Vec<Note> = vec![];
    // Whether the next line still belongs to the last one.
    let mut on = false;
    for l in md.lines().map(str::trim) {
        if l.is_empty() || l.starts_with("<!--") {
            on = false;
        } else if l.starts_with('#') {
            v.push(Note::Head(plain(l.trim_start_matches('#'))));
            on = false;
        } else if let Some(t) = l.strip_prefix("- ").or(l.strip_prefix("* ")) {
            v.push(Note::Item(plain(t)));
            on = true;
        } else if let (true, Some(Note::Item(t) | Note::Text(t))) = (on, v.last_mut()) {
            *t = format!("{t} {}", plain(l));
        } else {
            v.push(Note::Text(plain(l)));
            on = true;
        }
    }
    v.retain(|n| !matches!(n, Note::Head(t) | Note::Item(t) | Note::Text(t) if t.is_empty()));
    v.truncate(60);
    v
}
/// Without the signs that make words bold, and with links reduced to their words.
fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(a) = rest.find('[') {
        let Some((b, c)) = rest[a..].find("](").and_then(|b| Some((a + b, a + b + rest[a + b..].find(')')?))) else { break };
        out += &rest[..a];
        out += &rest[a + 1..b];
        rest = &rest[c + 1..];
    }
    out += rest;
    out.replace("**", "").replace('`', "").trim().chars().take(400).collect()
}

/// The public latest-release document is small. Cache the validated original
/// JSON, not a deserialized trust bypass, and validate it again when loading.
pub const RELEASE_METADATA_LIMIT: usize = 512 * 1024;
pub const CHECK_COOLDOWN: i64 = 60;
pub const NORMAL_CHECK: i64 = 6 * 60 * 60;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HttpMeta {
    pub code: u32,
    pub retry_after: Option<String>,
    pub rate_remaining: Option<u32>,
    pub rate_reset: Option<i64>,
    pub etag: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CheckIssue { Network, RateLimited, NoVerifiedRelease, Unavailable }

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CheckCache {
    json: String,
    etag: String,
    pub checked_at: Option<i64>,
    pub retry_at: i64,
    pub issue: Option<CheckIssue>,
    failures: u8,
}

fn safe_etag(s: &str) -> bool {
    let quoted = s.strip_prefix("W/").unwrap_or(s);
    quoted.len() >= 2 && quoted.starts_with('"') && quoted.ends_with('"')
        && s.len() <= 256 && s.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

fn retry_after_utc(now: i64, value: &str) -> Option<i64> {
    let v = value.trim();
    if let Ok(seconds) = v.parse::<i64>() {
        return (seconds >= 0).then(|| now.saturating_add(seconds));
    }
    // IMF-fixdate, the current HTTP-date format, in UTC rather than local time.
    let items: Vec<_> = v.split_whitespace().collect();
    if items.len() != 6 || !items[0].ends_with(',') || items[5] != "GMT" { return None; }
    let month = ["Jan","Feb","Mar","Apr","May","Jun","Jul","Aug","Sep","Oct","Nov","Dec"]
        .iter().position(|m| *m == items[2])? as u8 + 1;
    let date = crate::date::Date::new(items[3].parse().ok()?, month, items[1].parse().ok()?);
    if !(1970..=9999).contains(&date.y) || date.d == 0 || date.d > date.month_len() { return None; }
    let mut hms = items[4].split(':').map(|n| n.parse::<i64>().ok());
    let (h,m,s) = (hms.next()??,hms.next()??,hms.next()??);
    if hms.next().is_some() || !(0..24).contains(&h) || !(0..60).contains(&m) || !(0..60).contains(&s) { return None; }
    Some(date.at(h * 60 + m) + s)
}
impl HttpMeta {
    /// HTTP Retry-After as a nonnegative delay from now. A valid decimal
    /// that exceeds representable time stays blocked instead of falling back
    /// to a short retry. No change to release-specific retry policy.
    pub fn retry_after_seconds(&self,now:i64)->Option<i64>{
        let value=self.retry_after.as_deref()?.trim();
        if !value.is_empty()&&value.bytes().all(|b|b.is_ascii_digit()){
            return Some(value.bytes().fold(0i64,|seconds,b|
                seconds.saturating_mul(10).saturating_add(i64::from(b-b'0'))));
        }
        retry_after_utc(now,value).map(|t|t.saturating_sub(now).max(0))
    }
    fn deadline(&self, now: i64) -> i64 {
        let retry = self.retry_after.as_deref().and_then(|v| retry_after_utc(now, v)).unwrap_or(now);
        let reset = if self.rate_remaining == Some(0) { self.rate_reset.unwrap_or(now) } else { now };
        // Do not retry at the boundary itself. Saturation avoids overflow; a
        // scheduler can wake at bounded intervals to check a distant deadline.
        retry.max(reset).max(now).saturating_add(1)
    }
    fn limited(&self, body: &str) -> bool {
        self.code == 429 || self.code == 403 && (self.rate_remaining == Some(0)
            || self.retry_after.is_some() || body.to_ascii_lowercase().contains("rate limit"))
    }
}
impl CheckCache {
    pub fn cached(&self) -> Option<Release> {
        if self.json.len() > RELEASE_METADATA_LIMIT { return None; }
        read(&self.json)
    }
    pub fn conditional_etag(&self) -> Option<&str> {
        (safe_etag(&self.etag) && self.cached().is_some()).then_some(&self.etag)
    }
    pub fn wait_seconds(&self, now: i64) -> i64 { self.retry_at.saturating_sub(now).max(0) }

    /// Only HTTP 200 with fully verified release metadata, or a 304 against the
    /// exact validated cached document, confirms a latest release.
    pub fn apply(&mut self, now: i64, meta: &HttpMeta, body: &str) -> Result<Release, CheckIssue> {
        let parsed = match meta.code {
            200 if body.len() <= RELEASE_METADATA_LIMIT => read(body),
            304 if self.conditional_etag().is_some() => self.cached(),
            _ => None,
        };
        if let Some(release) = parsed {
            if meta.code == 200 {
                self.json = body.to_owned();
                self.etag = meta.etag.as_deref().filter(|e| safe_etag(e)).unwrap_or_default().to_owned();
            }
            self.checked_at = Some(now);
            self.issue = None;
            self.failures = 0;
            self.retry_at = now.saturating_add(CHECK_COOLDOWN).max(meta.deadline(now));
            return Ok(release);
        }
        let issue = if meta.limited(body) { CheckIssue::RateLimited }
            else if matches!(meta.code, 200 | 404) { CheckIssue::NoVerifiedRelease }
            else { CheckIssue::Unavailable };
        self.fail(now, meta, issue);
        Err(issue)
    }
    pub fn network_error(&mut self, now: i64) -> CheckIssue {
        self.fail(now, &HttpMeta::default(), CheckIssue::Network);
        CheckIssue::Network
    }
    fn fail(&mut self, now: i64, meta: &HttpMeta, issue: CheckIssue) {
        // A failure must never be a successful last-check timestamp. Keep the
        // previously validated document for conditional requests and details,
        // but do not offer automatic installation from this failed look.
        self.failures = self.failures.saturating_add(1);
        self.issue = Some(issue);
        let base = if issue == CheckIssue::RateLimited { 60i64 } else { 30 * 60 };
        let delay = (base * (1i64 << (self.failures.saturating_sub(1).min(8)))).min(NORMAL_CHECK);
        self.retry_at = now.saturating_add(delay).max(meta.deadline(now));
    }
}

/// Local ownership evidence for exactly one updater transaction, kept next to
/// the update memory. The executable path is native UTF-16, not a lossy path
/// or a caller-provided path to delete. Never send these records off the PC.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactIdentity {
    pub volume: u64,
    pub file_id: [u8; 16],
    pub size: u64,
    pub digest: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateArtifacts {
    pub executable: Vec<u16>,
    pub previous_version: String,
    pub candidate_version: String,
    pub parent_pid: u32,
    pub parent_created: u64,
    pub handover_started: bool,
    pub manual_rollback: bool,
    pub previous: ArtifactIdentity,
    pub candidate: ArtifactIdentity,
}

/// Kept in `update.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    /// The version that ran last.
    pub ran: String,
    /// The newest one the user was told about.
    pub told: String,
    /// One that did not start and was taken back, awaiting a one-time notice.
    pub failed: String,
    /// A failed rollback version stays quarantined for automatic installation
    /// even after its notice has been displayed.
    pub rolled_back: String,
    pub check: CheckCache,
}
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    Updated,
    Failed(String),
}
impl Memory {
    /// Called once at every start: is there something to say about the version now running?
    pub fn begin(&mut self, own: Version) -> Option<News> {
        let was = Version::parse(&std::mem::replace(&mut self.ran, own.to_string()));
        match std::mem::take(&mut self.failed) {
            f if !f.is_empty() => {
                self.rolled_back = f.clone();
                Some(News::Failed(f))
            }
            _ => {
                if Version::parse(&self.rolled_back).is_some_and(|f| own >= f) { self.rolled_back.clear(); }
                was.filter(|w| *w < own).map(|_| News::Updated)
            }
        }
    }
    /// Legacy-compatible suppression after an explicit downgrade. An
    /// unchanged automatic-updates preference must not immediately reinstall
    /// the version just left. Newer unrelated releases keep normal semantics.
    pub fn can_hold_after_downgrade(&self, previous: Version, destination: Version) -> bool {
        destination < previous && self.failed.is_empty()
            && (self.rolled_back.is_empty() || Version::parse(&self.rolled_back) == Some(previous))
    }
    pub fn hold_after_downgrade(&mut self, previous: Version, destination: Version) -> bool {
        // The legacy reader has one quarantine slot. Do not lose evidence
        // about a different failed release or allow begin() to replace a hold
        // before its next automatic update check.
        if !self.can_hold_after_downgrade(previous, destination) { return false; }
        self.rolled_back = previous.to_string();
        true
    }
    pub fn auto_allowed(&self, version: Version) -> bool {
        Version::parse(&self.rolled_back) != Some(version) && Version::parse(&self.failed) != Some(version)
    }
    /// Whether this version is still news. It is only once.
    pub fn tell(&mut self, v: Version) -> bool {
        let new = Version::parse(&self.told).is_none_or(|t| t < v);
        if new {
            self.told = v.to_string();
        }
        new
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(change: impl Fn(&mut Value)) -> String {
        let mut v = serde_json::json!({
            "tag_name": "v0.3.0", "draft": false, "prerelease": false, "html_url": "https://github.com/ZZEFIRKA/Smooth-zfr/releases/tag/v0.3.0",
            "body": "## New\r\n\r\n- **Updates** from the [program](https://x.y/z) itself,\r\n  with `notes`\r\n* Second\r\n\r\nThanks!\r\n",
            "assets": [{
                "name": ASSET_NAME, "size": 3000000, "digest": "sha256:BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD",
                "url": "https://api.github.com/repos/ZZEFIRKA/Smooth-zfr/releases/assets/1",
                "browser_download_url": format!("https://github.com/{REPO}/releases/download/v0.3.0/{ASSET_NAME}"),
            }],
        });
        change(&mut v);
        v.to_string()
    }
    fn answer(change: impl Fn(&mut Value)) -> Option<Release> { read(&fixture(change)) }

    #[test]
    fn versions() {
        let v = |s| Version::parse(s);
        assert_eq!(v("v0.2.10"), Some(Version(0, 2, 10)));
        assert!(v("0.2.10") > v("0.2.9") && v("1.0.0") > v("0.99.99"));
        for bad in ["", "v", "1.2", "1.2.3.4", "0.3.0-beta", "1.+2.3", "1.2.99999999999"] {
            assert_eq!(v(bad), None, "{bad}");
        }
        assert_eq!(Version::own().to_string(), env!("CARGO_PKG_VERSION"));
    }
    #[test]
    fn a_release() {
        let r = answer(|_| {}).unwrap();
        assert_eq!((r.version, r.size), (Version(0, 3, 0), 3_000_000));
        assert!(r.sum.starts_with("ba7816bf"));
        assert_eq!(r.notes, [Note::Head("New".into()), Note::Item("Updates from the program itself, with notes".into()), Note::Item("Second".into()), Note::Text("Thanks!".into())]);
    }
    #[test]
    fn each_build_accepts_only_its_own_asset() {
        let names = ["smooth.exe", "smooth-win10.exe"];
        let json = fixture(|v| {
            let item = v["assets"][0].clone();
            v["assets"] = names.iter().enumerate().map(|(i, name)| {
                let mut asset = item.clone();
                asset["name"] = (*name).into();
                asset["size"] = (i as u64 + 1).into();
                asset["browser_download_url"] = format!("https://github.com/{REPO}/releases/download/v0.3.0/{name}").into();
                asset
            }).collect::<Vec<_>>().into();
        });
        // A foreign name with otherwise valid metadata is a rejection
        // fixture, never another build or approved packaging flavor.
        let mut foreign:Value=serde_json::from_str(&json).unwrap();
        let mut row=foreign["assets"][0].clone();
        row["name"]="smooth-arm64.exe".into();
        row["browser_download_url"]=format!("https://github.com/{REPO}/releases/download/v0.3.0/smooth-arm64.exe").into();
        foreign["assets"].as_array_mut().unwrap().push(row);
        assert!(read_for_asset(&foreign.to_string(),"smooth-arm64.exe").is_none());
        assert!(read_for_asset(&foreign.to_string(),"smooth.exe").is_some());
        for (i, name) in names.into_iter().enumerate() {
            assert_eq!(read_for_asset(&json, name).unwrap().size, i as u64 + 1);
            let mut wrong_url: Value = serde_json::from_str(&json).unwrap();
            wrong_url["assets"][i]["browser_download_url"] = wrong_url["assets"][(i + 1) % names.len()]["browser_download_url"].clone();
            assert!(read_for_asset(&wrong_url.to_string(), name).is_none());
            let mut missing: Value = serde_json::from_str(&json).unwrap();
            missing["assets"].as_array_mut().unwrap().remove(i);
            assert!(read_for_asset(&missing.to_string(), name).is_none());
            let mut duplicate: Value = serde_json::from_str(&json).unwrap();
            let asset = duplicate["assets"][i].clone();
            duplicate["assets"].as_array_mut().unwrap().push(asset);
            assert!(read_for_asset(&duplicate.to_string(), name).is_none());
        }
    }

    /// Whatever cannot be checked, or comes from somewhere else, is not offered.
    #[test]
    fn not_a_release() {
        assert_eq!(answer(|v| v["prerelease"] = true.into()), None);
        assert_eq!(answer(|v| v["assets"][0]["name"] = "other-asset.exe".into()), None);
        assert_eq!(answer(|v| v["assets"][0]["digest"] = Value::Null), None);
        assert_eq!(answer(|v| v["assets"][0]["digest"] = "sha256:12".into()), None);
        assert_eq!(answer(|v| v["assets"][0]["size"] = (1u64 << 40).into()), None);
        assert_eq!(answer(|v| v["assets"][0]["browser_download_url"] = "https://github.com/ZZEFIRKA/Smooth-zfr-shell/releases/download/v0.3.0/smooth.exe".into()), None);
        assert_eq!(answer(|v| v["assets"][0]["browser_download_url"] = "http://github.com/ZZEFIRKA/Smooth-zfr/releases/download/v0.3.0/smooth.exe".into()), None);
        assert_eq!(answer(|v| v["assets"][0]["browser_download_url"] = "https://github.com/ZZEFIRKA/Smooth-zfr/releases/download/v9.9.9/smooth.exe".into()), None);
        assert_eq!(answer(|v| v["assets"][0]["url"] = "https://api.github.com/repos/ZZEFIRKA/Smooth-zfr/releases/assets/../other".into()), None);
        assert_eq!(answer(|v| v["html_url"] = "https://github.com/ZZEFIRKA/Smooth-zfr/releases/tag/v0.3.0?redirect=other".into()), None);
        assert_eq!(read(r#"{"message": "Not Found"}"#), None);
    }
    #[test]
    fn successful_etag_cache_and_rate_limit_failure_survive_restart_without_false_latest() {
        let now = 1_800_000_000;
        let mut cache = CheckCache::default();
        let metadata = fixture(|_| {});
        let ok = HttpMeta { code: 200, etag: Some(r#"W/"abc""#.into()), ..Default::default() };
        let release = cache.apply(now, &ok, &metadata).unwrap();
        assert_eq!(cache.checked_at, Some(now));
        assert_eq!(cache.wait_seconds(now + 5), 55);
        assert_eq!(cache.conditional_etag(), Some(r#"W/"abc""#));
        let reset = now + 1800;
        let forbidden = HttpMeta { code: 403, rate_remaining: Some(0), rate_reset: Some(reset), retry_after: Some("120".into()), ..Default::default() };
        assert_eq!(cache.apply(now + 60, &forbidden, r#"{"message":"API rate limit exceeded"}"#), Err(CheckIssue::RateLimited));
        assert_eq!(cache.retry_at, reset + 1);
        assert_eq!(cache.checked_at, Some(now), "403 did not confirm latest");
        assert_eq!(cache.cached(), Some(release.clone()));
        let mut cold: CheckCache = serde_json::from_str(&serde_json::to_string(&cache).unwrap()).unwrap();
        assert_eq!(cold.wait_seconds(reset - 1), 2);
        assert_eq!(cold.issue, Some(CheckIssue::RateLimited));
        assert_eq!(cold.conditional_etag(), Some(r#"W/"abc""#));
        // A later actual 304 revalidates the cached document, not a failed response.
        let unchanged = HttpMeta { code: 304, ..Default::default() };
        assert_eq!(cold.apply(reset + 1, &unchanged, "").unwrap(), release);
        assert_eq!(cold.checked_at, Some(reset + 1));
        assert!(cold.issue.is_none());
        assert_eq!(cold.wait_seconds(reset + 1), CHECK_COOLDOWN);
    }

    #[test]
    fn exact_retry_after_never_shortens_a_real_server_deadline() {
        let delay=|header:&str|HttpMeta{retry_after:Some(header.into()),..Default::default()}.retry_after_seconds(10);
        assert_eq!(delay("3600"),Some(3600));
        assert_eq!(delay("999999999999999999999999999999"),Some(i64::MAX));
        assert_eq!(delay("Thu, 01 Jan 1970 00:10:00 GMT"),Some(590));
        assert_eq!(delay("Thu, 01 Jan 1970 00:00:01 GMT"),Some(0));
        assert_eq!(delay("-2"),None);
    }
    #[test]
    fn secondary_retry_after_http_date_and_error_classes_are_distinct() {
        let mut cache = CheckCache::default();
        let secondary = HttpMeta { code: 429, retry_after: Some("120".into()), ..Default::default() };
        assert_eq!(cache.apply(100, &secondary, "rate limited"), Err(CheckIssue::RateLimited));
        assert_eq!(cache.retry_at, 221);
        let date = HttpMeta { code: 403, retry_after: Some("Thu, 01 Jan 1970 00:10:00 GMT".into()), ..Default::default() };
        assert_eq!(cache.apply(221, &date, "secondary limit"), Err(CheckIssue::RateLimited));
        assert_eq!(cache.retry_at, 601);
        let permission = HttpMeta { code: 403, ..Default::default() };
        assert_eq!(cache.apply(601, &permission, "Forbidden"), Err(CheckIssue::Unavailable));
        let missing = HttpMeta { code: 404, ..Default::default() };
        assert_eq!(cache.apply(8000, &missing, "{}"), Err(CheckIssue::NoVerifiedRelease));
        let invalid = HttpMeta { code: 200, ..Default::default() };
        assert_eq!(cache.apply(20000, &invalid, &fixture(|v| v["assets"][0]["digest"] = Value::Null)), Err(CheckIssue::NoVerifiedRelease));
        assert_eq!(cache.checked_at, None);
        assert_eq!(cache.cached(), None);
        assert_eq!(cache.network_error(50000), CheckIssue::Network);
        let not_modified = HttpMeta { code: 304, ..Default::default() };
        assert_eq!(cache.apply(80000, &not_modified, ""), Err(CheckIssue::Unavailable));
        assert_eq!(cache.checked_at, None);
        assert!(cache.wait_seconds(80000) > 0);
    }

    #[test]
    fn malformed_cached_validator_and_document_do_not_bypass_verification() {
        let mut cache = CheckCache { json: fixture(|_| {}), etag: "W/\"x\"\r\nAuthorization: unexpected".into(), ..Default::default() };
        assert!(cache.conditional_etag().is_none());
        cache.etag = r#""valid""#.into();
        cache.json = fixture(|v| v["assets"][0]["digest"] = "sha256:broken".into());
        assert!(cache.cached().is_none());
        assert!(cache.conditional_etag().is_none());
    }

    #[test]
    fn explicit_downgrade_holds_only_the_departed_version_in_legacy_memory() {
        let prior = Version(1, 9, 0);
        let mut m = Memory { ran: prior.to_string(), ..Default::default() };
        assert!(m.hold_after_downgrade(prior, Version(1, 8, 3)));
        let mut loaded: Memory = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
        assert_eq!(loaded.begin(Version(1, 8, 3)), None);
        assert!(!loaded.auto_allowed(prior));
        assert!(loaded.auto_allowed(Version(1, 9, 1)));
        assert_eq!(loaded.begin(prior), Some(News::Updated));
        assert!(loaded.auto_allowed(prior));
    }
    #[test]
    fn a_manual_downgrade_never_clears_an_older_failed_update_receipt() {
        let prior = Version(1, 9, 0);
        let target = Version(1, 8, 3);
        let mut m = Memory { failed: "1.9.1".into(), ..Default::default() };
        assert!(!m.hold_after_downgrade(prior, target));
        assert_eq!(m.failed, "1.9.1");
        m.begin(prior);
        assert!(!m.hold_after_downgrade(prior, target));
        assert_eq!(m.rolled_back, "1.9.1");
    }
    #[test]
    fn rollback_failure_notice_does_not_erase_automatic_quarantine() {
        let installed = Version(1, 1, 4);
        let bad = Version(1, 1, 5);
        let mut m = Memory { failed: bad.to_string(), ran: installed.to_string(), ..Default::default() };
        assert_eq!(m.begin(installed), Some(News::Failed(bad.to_string())));
        assert!(!m.auto_allowed(bad));
        let mut cold: Memory = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
        assert_eq!(cold.begin(installed), None);
        assert!(!cold.auto_allowed(bad));
        assert!(cold.auto_allowed(Version(1, 1, 6)));
        cold.begin(bad);
        assert!(cold.rolled_back.is_empty());
    }

    #[test]
    fn told_once() {
        let mut m = Memory::default();
        assert!(m.tell(Version(0, 3, 0)) && !m.tell(Version(0, 3, 0)) && !m.tell(Version(0, 2, 9)) && m.tell(Version(0, 3, 1)));
    }
    #[test]
    fn after_an_update() {
        let mut m = Memory::default();
        // The very first start is no update.
        assert_eq!(m.begin(Version(0, 2, 0)), None);
        assert_eq!(m.begin(Version(0, 3, 0)), Some(News::Updated));
        assert_eq!(m.begin(Version(0, 3, 0)), None);
        // Back to an old one by hand.
        assert_eq!(m.begin(Version(0, 2, 0)), None);
        m.failed = "0.3.1".into();
        assert_eq!(m.begin(Version(0, 2, 0)), Some(News::Failed("0.3.1".into())));
        assert_eq!(m.begin(Version(0, 2, 0)), None);
    }
}
