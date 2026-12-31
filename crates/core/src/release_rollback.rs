//! Strict downgrade eligibility. A version number alone grants no permission.
//! This list is reviewed against the older build's profile and updater format
//! before adding a target. Do not populate it from arbitrary tags or assets.
use super::{ArtifactIdentity, RELEASE_METADATA_LIMIT, REPO, Release, Version};
use serde_json::Value;

const TARGET: Version = Version(1, 8, 3);
const SOURCE: Version = Version(1, 9, 2);
const ID: u64 = 500361276;
const ASSET: u64 = 956248478;
const SIZE: u64 = 9_717_248;
// GitHub Actions run 52225034876, release SHA256SUMS.txt and GitHub's
// provenance bundle for this exact digest. The reviewed binary itself is
// the trust anchor: the endpoint cannot substitute a same-tag rebuild.
const SUM: &str = "abec96c28502999717ae86040c1f4d812a77d1dd186bba7a0374981745b40474";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfilePair {
    /// Confirmed by the fork's original 1.8.3 readers, not upstream 0.7.1.
    Fork183,
}
struct Bridge {
    from: Version,
    to: Version,
    profile: ProfilePair,
    release_id: u64,
    asset_id: u64,
    size: u64,
    sum: &'static str,
}

/// Stable-only compatibility matrix. New releases add a reviewed row, not
/// an unrestricted range: older schemas and release assets are not fungible.
const BRIDGES: &[Bridge] = &[Bridge {
    from: SOURCE, to: TARGET, profile: ProfilePair::Fork183,
    release_id: ID, asset_id: ASSET, size: SIZE, sum: SUM,
}];

fn bridge(own: Version) -> Option<&'static Bridge> {
    BRIDGES.iter().filter(|row| row.from == own && row.to < own).max_by_key(|row| row.to)
}

pub fn target_version(own: Version) -> Option<Version> { Some(bridge(own)?.to) }
pub fn profile_pair(own: Version, destination: Version) -> Option<ProfilePair> {
    let row = bridge(own)?;
    (destination == row.to).then_some(row.profile)
}
pub fn supported_source(own: Version) -> bool { bridge(own).is_some() }

fn published(json: &str, version: Version) -> Option<(u64, u64, Release)> {
    if json.len() > RELEASE_METADATA_LIMIT { return None; }
    let raw: Value = serde_json::from_str(json).ok()?;
    let tag = format!("v{version}");
    if raw.get("tag_name")?.as_str()? != tag
        || raw.get("draft")?.as_bool()? || raw.get("prerelease")?.as_bool()?
        || raw.get("published_at")?.as_str()?.is_empty() { return None; }
    let id = raw.get("id")?.as_u64()?;
    let mut files = raw.get("assets")?.as_array()?.iter()
        .filter(|a| a.get("name").and_then(Value::as_str) == Some("smooth.exe"));
    let file = files.next()?;
    if files.next().is_some() || file.get("state")?.as_str()? != "uploaded" { return None; }
    let asset = file.get("id")?.as_u64()?;
    let release = super::read(json)?;
    (id != 0 && asset != 0 && release.version == version
        && release.api == format!("https://api.github.com/repos/{REPO}/releases/assets/{asset}"))
        .then_some((id, asset, release))
}

pub fn published_source(json: &str, own: Version) -> Option<Release> {
    if !supported_source(own) { return None; }
    published(json, own).map(|(_, _, r)| r)
}

pub fn target(json: &str, own: Version) -> Option<Release> {
    let row = bridge(own)?;
    let (id, asset, release) = published(json, row.to)?;
    (id == row.release_id && asset == row.asset_id && release.size == row.size && release.sum == row.sum)
        .then_some(release)
}

pub fn handover_allowed(own: Version, destination: Version, candidate: &ArtifactIdentity) -> bool {
    bridge(own).is_some_and(|row| destination == row.to && candidate.size == row.size && candidate.digest == row.sum)
}

/// The installed desktop build and the pinned downgrade are AMD64 PE32+.
/// Refuse to run a mismatched or truncated candidate even for --version.
pub fn amd64_pe(bytes: &[u8]) -> bool {
    if !bytes.starts_with(b"MZ") { return false; }
    let Some(offset) = bytes.get(60..64).and_then(|b| <[u8; 4]>::try_from(b).ok())
        .map(|b| u32::from_le_bytes(b) as usize).filter(|n| *n >= 64) else { return false; };
    let Some(header) = bytes.get(offset..).and_then(|b| b.get(..26)) else { return false; };
    header[0..4] == *b"PE\0\0" && header[4..6] == [0x64, 0x86] && header[24..26] == [0x0b, 0x02]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture(version: Version, id: u64, asset: u64, size: u64, sum: &str) -> Value {
        let tag = format!("v{version}");
        json!({
            "id": id, "tag_name": tag, "draft": false, "prerelease": false,
            "published_at": "2026-12-28T04:42:47Z",
            "html_url": format!("https://github.com/{REPO}/releases/tag/{tag}"),
            "assets": [{
                "id": asset, "name": "smooth.exe", "state": "uploaded", "size": size,
                "digest": format!("sha256:{sum}"),
                "url": format!("https://api.github.com/repos/{REPO}/releases/assets/{asset}"),
                "browser_download_url": format!("https://github.com/{REPO}/releases/download/{tag}/smooth.exe")
            }]
        })
    }

    #[test]
    fn published_pinned_target_only() {
        let f = fixture(TARGET, ID, ASSET, SIZE, SUM);
        assert!(target(&f.to_string(), SOURCE).is_some());
        assert!(target(&f.to_string(), TARGET).is_none());
        assert_eq!(target_version(SOURCE), Some(TARGET));
        assert_eq!(profile_pair(SOURCE, TARGET), Some(ProfilePair::Fork183));
        assert!(target_version(TARGET).is_none());
        assert!(profile_pair(SOURCE, Version(1, 8, 2)).is_none());
        for (k, bad) in [("draft", json!(true)), ("prerelease", json!(true)), ("published_at", Value::Null),
            ("id", json!(ID + 1)), ("tag_name", json!("1.8.3"))] {
            let mut other = f.clone(); other[k] = bad;
            assert!(target(&other.to_string(), SOURCE).is_none(), "{k}");
        }
        let mut dup = f.clone(); let row = dup["assets"][0].clone();
        dup["assets"].as_array_mut().unwrap().push(row);
        assert!(target(&dup.to_string(), SOURCE).is_none());
        for (k, bad) in [("state", json!("new")), ("id", json!(ASSET + 1)), ("size", json!(SIZE - 1)),
            ("digest", json!(format!("sha256:{}", "a".repeat(64)))), ("browser_download_url", json!("https://example.test/smooth.exe"))] {
            let mut other = f.clone(); other["assets"][0][k] = bad;
            assert!(target(&other.to_string(), SOURCE).is_none(), "{k}");
        }
    }

    #[test]
    fn source_must_be_an_exact_published_binary_not_a_unreleased_tag() {
        let src = fixture(SOURCE, 900, 901, 4_000_000, &"1".repeat(64));
        assert!(published_source(&src.to_string(), SOURCE).is_some());
        assert!(published_source(&src.to_string(), TARGET).is_none());
        assert!(published_source(r#"{"ref":"refs/tags/v1.9.2"}"#, SOURCE).is_none());
        for excluded in [Version(1, 9, 0), Version(1, 9, 1), Version(1, 9, 3)] {
            let other = fixture(excluded, 900, 901, 4_000_000, &"1".repeat(64));
            assert!(!supported_source(excluded));
            assert!(published_source(&other.to_string(), excluded).is_none());
            assert!(target(&fixture(TARGET, ID, ASSET, SIZE, SUM).to_string(), excluded).is_none());
        }
        let mut draft = src.clone(); draft["draft"] = json!(true);
        assert!(published_source(&draft.to_string(), SOURCE).is_none());
    }

    #[test]
    fn downgrade_transaction_cannot_select_an_unreviewed_target() {
        let mut candidate = ArtifactIdentity { size: SIZE, digest: SUM.into(), ..Default::default() };
        assert!(handover_allowed(SOURCE, TARGET, &candidate));
        assert!(!handover_allowed(SOURCE, Version(1, 8, 2), &candidate));
        assert!(!handover_allowed(Version(2, 0, 0), TARGET, &candidate));
        candidate.size -= 1;
        assert!(!handover_allowed(SOURCE, TARGET, &candidate));
    }

    #[test]
    fn requires_bounded_amd64_pe32_plus() {
        let mut f = vec![0; 110];
        f[..2].copy_from_slice(b"MZ"); f[60..64].copy_from_slice(&64u32.to_le_bytes());
        f[64..68].copy_from_slice(b"PE\0\0"); f[68..70].copy_from_slice(&[0x64, 0x86]);
        f[88..90].copy_from_slice(&[0x0b, 0x02]);
        assert!(amd64_pe(&f));
        assert!(!amd64_pe(&f[..89]));
        f[68..70].copy_from_slice(&[0x64, 0xaa]); assert!(!amd64_pe(&f));
        f[60..64].copy_from_slice(&u32::MAX.to_le_bytes()); assert!(!amd64_pe(&f));
    }
}
