//! An explicit, compatible stable downgrade, not another automatic channel.
use super::*;
use std::io::{self, Read};

#[derive(Clone, Debug)]
pub struct RollbackOffer {
    source: Release,
    target: Release,
}
impl RollbackOffer {
    pub fn version(&self) -> release::Version { self.target.version }
}

pub(super) fn unavailable() -> String {
    tr("A verified stable rollback is not available for this installation.").into()
}

pub(super) fn canonical_install(path: &Path) -> bool {
    if !cfg!(target_arch = "x86_64") || release::ASSET_NAME != "smooth.exe" || std::env::var_os("SMOOTH_HOME").is_some() {
        return false;
    }
    let Some(base) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|p| p.is_absolute()) else { return false; };
    let programs = base.join("Programs");
    let installed = programs.join("Smooth-zfr");
    let profile = base.join("Smooth-zfr");
    path == installed.join("smooth.exe") && smooth_platform::util::data_dir() == profile
        && [&base, &programs, &installed, &profile].iter().all(|p| {
            std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0)
        })
}

pub fn rollback_available() -> bool {
    normal_runtime(false) && release::rollback::supported_source(release::Version::own())
        && smooth_platform::elevated_input::medium_process() && canonical_install(&exe())
}

pub fn rollback_ui_available() -> bool {
    static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AVAILABLE.get_or_init(rollback_available)
}

fn release_json(version: release::Version) -> Result<String, String> {
    let reply = web::response(&format!("https://api.github.com/repos/{REPO}/releases/tags/v{version}"),
        release::RELEASE_METADATA_LIMIT, "Accept: application/vnd.github+json\r\n")
        .map_err(|_| tr("GitHub does not answer").to_owned())?;
    if reply.meta.code != 200 { return Err(unavailable()); }
    String::from_utf8(reply.body).map_err(|_| unavailable())
}

fn offer(path: &Path) -> Result<RollbackOffer, String> {
    if !rollback_available() || !canonical_install(path) { return Err(unavailable()); }
    let own = release::Version::own();
    let source = release::rollback::published_source(&release_json(own)?, own).ok_or_else(unavailable)?;
    let version = release::rollback::target_version(own).ok_or_else(unavailable)?;
    let target = release::rollback::target(&release_json(version)?, own).ok_or_else(unavailable)?;
    let pair = release::rollback::profile_pair(own, target.version).ok_or_else(unavailable)?;
    let proof = RollbackOffer { source, target };
    let (_, actual) = read_artifact(path, false).ok_or_else(unavailable)?;
    if !match_source(&proof, &actual) { return Err(unavailable()); }
    let m = read_memory(&memory_file()).map_err(|_| unavailable())?;
    if !m.can_hold_after_downgrade(own, proof.version()) { return Err(unavailable()); }
    profile_compatible(&smooth_platform::util::data_dir(), pair)?;
    Ok(proof)
}

pub fn look_rollback(link: &Link, ticket: u64) {
    let link = link.clone();
    let done = link.clone();
    if std::thread::Builder::new().name("rollback check".into()).stack_size(1024 * 1024)
        .spawn(move || done.send(Msg::RollbackOffer(ticket, offer(&exe())))).is_err() {
        link.send(Msg::RollbackOffer(ticket, Err(unavailable())));
    }
}

pub fn fetch_rollback(link: &Link, proof: RollbackOffer, trial: bool) {
    fetch_inner(link, proof.target.clone(), trial, Some(proof))
}

fn same_asset(a: &Release, b: &Release) -> bool {
    a.version == b.version && a.url == b.url && a.api == b.api && a.size == b.size && a.sum == b.sum
}

pub(super) fn recheck(path: &Path, expected: &RollbackOffer) -> Result<(), String> {
    // Following an old, visible choice never authorizes a newly replaced,
    // removed, unpublished or quarantined asset. This is a fresh HTTP check.
    let actual = offer(path)?;
    if !same_asset(&expected.source, &actual.source) || !same_asset(&expected.target, &actual.target) {
        return Err(unavailable());
    }
    Ok(())
}

pub(super) fn match_source(offer: &RollbackOffer, actual: &ArtifactIdentity) -> bool {
    offer.source.version == release::Version::own()
        && offer.source.size == actual.size && offer.source.sum == actual.digest
}

pub(super) fn swap_allowed(path: &Path, offer: &RollbackOffer, r: &Release, bytes: &[u8]) -> bool {
    canonical_install(path) && same_asset(&offer.target, r) && release::rollback::amd64_pe(bytes)
        && release::rollback::handover_allowed(release::Version::own(), r.version, &ArtifactIdentity {
            size: r.size, digest: r.sum.clone(), ..Default::default()
        })
        && read_memory(&memory_file()).is_ok_and(|m| m.can_hold_after_downgrade(release::Version::own(), r.version))
}

/// Copy exact profile bytes under a no-write/no-delete handle. Do not recover
/// or default invalid files, follow a reparse point, or overwrite a backup.
fn locked_data(path: &Path, max: u64) -> io::Result<(std::fs::File, Vec<u8>)> {
    let mut f = std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(path)?;
    let m = f.metadata()?;
    if !m.is_file() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 || !(1..=max).contains(&m.len()) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut data = Vec::with_capacity(m.len() as usize);
    (&mut f).take(max + 1).read_to_end(&mut data)?;
    if data.len() as u64 != m.len() { return Err(io::ErrorKind::InvalidData.into()); }
    Ok((f, data))
}

fn read_memory(path: &Path) -> io::Result<Memory> {
    match locked_data(path, 3 * 1024 * 1024) {
        Ok((_lock, raw)) => smooth_core::owned_data::parse_snapshot(raw),
        Err(e) if e.kind() == io::ErrorKind::NotFound && vacant(path) => Ok(Memory::default()),
        Err(e) => Err(e),
    }
}

fn optional_data(path: &Path, max: u64) -> io::Result<Option<Vec<u8>>> {
    match locked_data(path, max) {
        Ok((_lock, raw)) => Ok(Some(raw)),
        Err(e) if e.kind() == io::ErrorKind::NotFound && vacant(path) => Ok(None),
        Err(e) => Err(e),
    }
}

fn rejected_store(label: &'static str) -> String {
    tr("The earlier version cannot safely open: {}. No data was changed.").replace("{}", tr(label))
}

// This is not a format conversion or recovery workflow. The comparison uses
// the pinned 1.8.3 decoder types, which 1.9.0 intentionally retains. Check
// again after the parent exits, before the older process can open any store.
fn profile_compatible(root: &Path, pair: release::rollback::ProfilePair) -> Result<(), String> {
    match pair {
        release::rollback::ProfilePair::Fork183 => compatible_183(root),
    }
}
fn compatible_183(root: &Path) -> Result<(), String> {
    use smooth_core::{config::Config, owned_data::{downgrade_store, Kind}};
    let (_config_lock, cfg) = locked_data(&root.join(smooth_core::config::PROFILE_FILE), 4 * 1024 * 1024)
        .map_err(|_| rejected_store("Settings"))?;
    if !Config::downgrade_profile(cfg) { return Err(rejected_store("Settings")); }
    for kind in [Kind::Todos, Kind::Events, Kind::HiddenEvents, Kind::Stash, Kind::Screen, Kind::Opens, Kind::Timer] {
        let max = match kind { Kind::Timer => 64 * 1024, Kind::Stash => 64 * 1024 * 1024, _ => 8 * 1024 * 1024 };
        if let Some(raw) = optional_data(&root.join(kind.file()), max).map_err(|_| rejected_store(kind.label()))? {
            downgrade_store(kind, raw).map_err(|_| rejected_store(kind.label()))?;
        }
    }
    if let Some(raw) = optional_data(&root.join("calendar-reminders.json"), 192 * 1024)
        .map_err(|_| rejected_store("Calendar notifications"))? {
        let value: serde_json::Value = serde_json::from_slice(&raw).map_err(|_| rejected_store("Calendar notifications"))?;
        if !smooth_core::rollback_schema_183::reminder_ledger(&value) { return Err(rejected_store("Calendar notifications")); }
        let ledger: smooth_core::calendar_reminders::Ledger =
            serde_json::from_value(value).map_err(|_| rejected_store("Calendar notifications"))?;
        if !ledger.valid() { return Err(rejected_store("Calendar notifications")); }
    }
    if let Some(raw) = optional_data(&root.join("notes-settings.json"), 1024 * 1024)
        .map_err(|_| rejected_store("Notes"))? {
        if !serde_json::from_slice::<serde_json::Value>(&raw).is_ok_and(|v| smooth_core::rollback_schema_183::note_preferences(&v)) {
            return Err(rejected_store("Notes"));
        }
    }
    match std::fs::symlink_metadata(root.join("Notes")) {
        Ok(m) if m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 => {},
        Err(e) if e.kind() == io::ErrorKind::NotFound => {},
        _ => return Err(rejected_store("Notes")),
    }
    if let Some(raw) = optional_data(&root.join("previous-session.json"), 128 * 1024)
        .map_err(|_| rejected_store("Restore apps"))? {
        if !smooth_core::owned_data::parse_snapshot::<serde_json::Value>(raw)
            .is_ok_and(|v| smooth_core::rollback_schema_183::resume_list(&v)) {
            return Err(rejected_store("Restore apps"));
        }
    }
    Ok(())
}

fn copy_profile(cfg: &Path, backup: &Path) -> io::Result<()> {
    let (_lock, raw) = locked_data(cfg, 4 * 1024 * 1024)?;
    if !smooth_core::config::Config::downgrade_profile(raw.clone()) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let proof = write_stage(backup, &raw)?;
    if !artifact_matches(backup, &proof) { return Err(io::ErrorKind::InvalidData.into()); }
    Ok(())
}

pub(super) fn backup_and_hold(path: &Path, record: &UpdateArtifacts) -> io::Result<()> {
    // The old application is out. Preserve the final saved profile before
    // the selected build can open it. No configuration field is changed.
    if !canonical_install(path) { return Err(io::ErrorKind::InvalidData.into()); }
    let would_run = release::Version::parse(&record.candidate_version).ok_or(io::ErrorKind::InvalidData)?;
    let from = release::Version::parse(&record.previous_version).ok_or(io::ErrorKind::InvalidData)?;
    let pair = release::rollback::profile_pair(from, would_run).ok_or(io::ErrorKind::InvalidData)?;
    profile_compatible(&smooth_platform::util::data_dir(), pair).map_err(io::Error::other)?;
    // Derive the name from typed versions/numbers already checked by the
    // handover, not from caller-controlled path/label strings.
    let backup = crate::app::file(&format!("config.before-rollback-to-{}-{}-{}.toml",
        would_run, record.parent_pid, record.parent_created));
    copy_profile(&crate::app::file(smooth_core::config::PROFILE_FILE), &backup)?;

    let memory = memory_file();
    let mut m = read_memory(&memory)?;
    // Read by 1.8.3 itself; it suppresses only automatic reinstall of the
    // exact departed version, not later updates or deliberate manual update.
    if !m.hold_after_downgrade(from, would_run) { return Err(io::ErrorKind::InvalidData.into()); }
    store::save(&memory, &m)?;
    if read_memory(&memory)?.auto_allowed(from) { return Err(io::ErrorKind::InvalidData.into()); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_snapshot_preserves_options_and_never_clobbers_a_backup() {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("smooth-manual-rollback-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let cfg = dir.join("config.toml");
        let backup = dir.join("backup.toml");
        let bytes = b"# exact original bytes\n[general]\nupdates = false\n[bar]\nlocked = true\nhidden_controls = [\"control:network\"]\n";
        std::fs::write(&cfg, bytes).unwrap();
        assert!(compatible_183(&dir).is_ok());
        let stash = dir.join("stash.json");
        let opaque = b"Smooth sealed 1\nmock ciphertext";
        std::fs::write(&stash, opaque).unwrap();
        assert!(compatible_183(&dir).is_err());
        assert_eq!(std::fs::read(&stash).unwrap(), opaque);
        assert_eq!(std::fs::read(&cfg).unwrap(), bytes);
        assert!(!backup.exists());
        std::fs::remove_file(&stash).unwrap();
        copy_profile(&cfg, &backup).unwrap();
        assert_eq!(std::fs::read(&cfg).unwrap(), bytes);
        assert_eq!(std::fs::read(&backup).unwrap(), bytes);
        std::fs::write(&cfg, b"[general]\nupdates = true\n").unwrap();
        assert!(copy_profile(&cfg, &backup).is_err());
        assert_eq!(std::fs::read(&backup).unwrap(), bytes);
        std::fs::remove_file(&backup).unwrap();
        let invalid=b"[bar]\nlocked = \"yes\"\n";
        std::fs::write(&cfg,invalid).unwrap();
        assert!(copy_profile(&cfg,&backup).is_err());
        assert_eq!(std::fs::read(&cfg).unwrap(),invalid);assert!(!backup.exists());
        std::fs::write(&cfg, b"[confused").unwrap();
        assert!(copy_profile(&cfg, &backup).is_err());
        assert!(!backup.exists());
        std::fs::remove_file(&cfg).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn exact_asset_lease_ignores_changelog_edits_but_not_asset_replacement() {
        let version = release::Version(1, 8, 3);
        let mut r = Release { version, notes: vec![], url: "one".into(), api: "two".into(),
            size: 33, sum: "verified".into(), page: "page".into() };
        let old = r.clone();
        r.notes.push(release::Note::Text("edited".into()));
        assert!(same_asset(&r, &old));
        r.api.push_str("3");
        assert!(!same_asset(&r, &old));
    }
}
