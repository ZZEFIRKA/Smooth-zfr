//! Updating. The new version is fetched, checked and tried before anything is replaced. The old file
//! stays next to it, and that old program watches over the first seconds of the new one: if it does not
//! start, everything goes back to how it was.
use crate::jobs::{Link, Msg};
use crate::{guard, win};
use smooth_core::i18n::tr;
use smooth_core::release::{self, CheckCache, CheckIssue, HttpMeta, Memory, Release, LARGEST, REPO};
use smooth_core::store;
use smooth_platform::util::{sha256, thread};
use smooth_platform::web;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::process::CommandExt;
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use windows::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, DETACHED_PROCESS};

/// What came of looking for a new version.
pub struct Answer {
    pub cache: CheckCache,
    pub result: Result<Release, CheckIssue>,
}

pub fn check_message(issue: CheckIssue, wait: i64) -> String {
    let reason = match issue {
        CheckIssue::Network => tr("GitHub does not answer"),
        CheckIssue::RateLimited => tr("GitHub temporarily limits update checks."),
        CheckIssue::NoVerifiedRelease => tr("No verifiable release was returned by GitHub."),
        CheckIssue::Unavailable => tr("The update check is unavailable."),
    };
    if wait > 0 { format!("{reason} {}", tr("Retry allowed in {}.").replace("{}", &smooth_core::date::exact(wait))) }
    else { reason.into() }
}

/// What is remembered between two runs.
pub fn memory_file() -> PathBuf {
    crate::app::file("update.json")
}
fn exe() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}
/// The files next to the program that updating needs: the one to come and the one before.
fn new(exe: &Path) -> PathBuf {
    exe.with_extension("new.exe")
}
fn old(exe: &Path) -> PathBuf {
    exe.with_extension("old.exe")
}
/// Once nobody needs them any more.
pub fn clean() {
    if !smooth_platform::elevated_input::medium_process() { return; }
    for f in [new(&exe()), old(&exe())] {
        let _ = std::fs::remove_file(f);
    }
}

/// GitHub shows a private repository only to those who have signed in, and `gh` has, if it is there.
/// Smooth itself never sees a password or a token.
fn gh(args: &[&str]) -> Option<Vec<u8>> {
    let out = Command::new("gh").arg("api").args(args).env("GH_PROMPT_DISABLED", "1").stdin(Stdio::null()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW.0).output().ok()?;
    out.status.success().then_some(out.stdout)
}

pub fn look(link: &Link, mut cache: CheckCache) {
    let link = link.clone();
    thread("update", move || {
        let path = format!("repos/{REPO}/releases/latest");
        let headers = cache.conditional_etag().map_or_else(String::new, |etag| format!("If-None-Match: {etag}\r\n"));
        let result = match web::response(&format!("https://api.github.com/{path}"), release::RELEASE_METADATA_LIMIT, &headers) {
            Ok(reply) => {
                let now = smooth_platform::util::now();
                // Preserve the existing signed-in CLI path for a private
                // repository, never as a workaround for rate limiting.
                let signed_in = if reply.meta.code == 404 && reply.meta.rate_remaining != Some(0)
                    && reply.meta.retry_after.is_none() { gh(&[&path]) } else { None };
                if let Some(bytes) = signed_in.filter(|b| b.len() <= release::RELEASE_METADATA_LIMIT) {
                    let doc = String::from_utf8_lossy(&bytes);
                    cache.apply(now, &HttpMeta { code: 200, ..Default::default() }, &doc)
                } else {
                    cache.apply(now, &reply.meta, &String::from_utf8_lossy(&reply.body))
                }
            }
            Err(_) => Err(cache.network_error(smooth_platform::util::now())),
        };
        link.send(Msg::Release(Answer { cache, result }));
    });
}

/// Fetch it and put it in place. When that has worked, this program only has to end.
pub fn fetch(link: &Link, r: Release, trial: bool) {
    let link = link.clone();
    thread("update", move || {
        let done = if !smooth_platform::elevated_input::medium_process() {
            Err(tr("Restart Smooth normally to install an update.").into())
        } else {
            bytes(&link, &r).and_then(|b| {
                let at = Instant::now();
                // App requested normal broker shutdown before fetching. Do not
                // write anything while the high-integrity process/UAC launch
                // is active. Wait on this worker only, and never end it forcibly.
                while smooth_platform::elevated_input::broker_active() && at.elapsed() < Duration::from_secs(10) {
                    std::thread::sleep(Duration::from_millis(100));
                }
                if smooth_platform::elevated_input::broker_active() {
                    Err(tr("The elevated input helper is still closing. Try again after it exits.").into())
                } else { replace(&exe(), &b, &r, trial) }
            })
        };
        link.send(Msg::Updated(done));
    });
}
fn bytes(link: &Link, r: &Release) -> Result<Vec<u8>, String> {
    let mut told = 0;
    let part = |n: usize| {
        let p = (n as u64 * 100 / r.size.max(1)).min(100);
        if p >= told + 2 {
            told = p;
            link.send(Msg::Fetched(p as f32 / 100.0));
        }
    };
    let b = match web::fetch(&r.url, LARGEST as usize, part) {
        Err(e) if web::missing(&e) => {
            let path = r.api.strip_prefix("https://api.github.com/").unwrap_or(&r.api);
            gh(&["-H", "Accept: application/octet-stream", path]).ok_or(e.message())?
        }
        b => b.map_err(|e| e.message())?,
    };
    if !verified_bytes(&b, r) {
        return Err(tr("What arrived is not what was published").into());
    }
    Ok(b)
}

fn verified_bytes(bytes: &[u8], r: &Release) -> bool {
    (1..=LARGEST).contains(&r.size) && bytes.len() as u64 == r.size && sha256(bytes) == r.sum
}

fn write_stage(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    // Never follow/overwrite an existing staging link or file.
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true)
        .share_mode(FILE_SHARE_READ.0).open(path)?;
    let result = f.write_all(bytes).and_then(|_| f.sync_all());
    drop(f);
    if result.is_err() { let _ = std::fs::remove_file(path); }
    result
}

/// Refuse a reparse point and keep the verified staged executable locked
/// without share-write/delete throughout its version probe.
fn lock_verified_stage(path: &Path, r: &Release) -> Option<std::fs::File> {
    use std::io::Read;
    let mut f = std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(path).ok()?;
    let meta = f.metadata().ok()?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || meta.len() != r.size || !(1..=LARGEST).contains(&r.size) { return None; }
    let mut bytes = Vec::with_capacity(r.size as usize);
    (&mut f).take(r.size + 1).read_to_end(&mut bytes).ok()?;
    verified_bytes(&bytes, r).then_some(f)
}

fn replace(exe: &Path, bytes: &[u8], r: &Release, trial: bool) -> Result<(), String> {
    if !smooth_platform::elevated_input::medium_process() || smooth_platform::elevated_input::broker_active() {
        return Err(tr("Restart Smooth normally to install an update.").into());
    }
    if r.version <= release::Version::own() || !verified_bytes(bytes, r) {
        return Err(tr("What arrived is not what was published").into());
    }
    let (new, old) = (new(exe), old(exe));
    write_stage(&new, bytes).map_err(|e| format!("{} {e}", tr("Smooth cannot change its own file:")))?;
    let Some(lock) = lock_verified_stage(&new, r) else {
        let _ = std::fs::remove_file(&new);
        return Err(tr("What arrived is not what was published").into());
    };
    let starts = says(&new).as_deref() == Some(&format!("{} {}", smooth_core::APP, r.version));
    drop(lock);
    if !starts {
        let _ = std::fs::remove_file(&new);
        return Err(tr("The new version does not start on this computer").into());
    }
    let _ = std::fs::remove_file(&old);
    // Windows lets a program that is running be renamed, but not overwritten.
    let swapped = std::fs::rename(exe, &old).and_then(|_| std::fs::rename(&new, exe).inspect_err(|_| drop(std::fs::rename(&old, exe))));
    swapped.map_err(|e| format!("{} {e}", tr("Smooth cannot change its own file:")))?;
    let mut c = Command::new(&old);
    c.args(["--handover", &std::process::id().to_string(), &r.version.to_string()]).args(trial.then_some("--try"));
    c.creation_flags(CREATE_NEW_PROCESS_GROUP.0 | DETACHED_PROCESS.0).spawn().map(drop).map_err(|e| {
        let _ = restore_previous(exe, &old);
        e.to_string()
    })
}
/// What a program answers to `--version`, if it does so within a moment.
fn says(exe: &Path) -> Option<String> {
    let mut p = Command::new(exe).arg("--version").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW.0).spawn().ok()?;
    // Whoever looks for viruses wants to see a new program first, and may take a while.
    let end = wait(&mut p, Duration::from_secs(20));
    if end.is_none() {
        let _ = p.kill();
    }
    let out = p.wait_with_output().ok()?;
    end.filter(|ok| *ok).map(|_| String::from_utf8_lossy(&out.stdout).trim().to_string())
}
/// `Some(true)`: it has ended well. `None`: it is still running after that time.
fn wait(p: &mut Child, time: Duration) -> Option<bool> {
    let since = Instant::now();
    loop {
        if let Ok(Some(s)) = p.try_wait() {
            return Some(s.success());
        }
        if since.elapsed() > time {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The old program, started under its new name: wait for the running copy to end, start the new one,
/// and take its place again if it ends badly or never gets anywhere.
pub fn hand_over(pid: u32, version: &str, args: &[String]) {
    if !smooth_platform::elevated_input::medium_process() || pid == 0 || release::Version::parse(version).is_none()
        || !(args.is_empty() || args == ["--try"]) { return; }
    let me = exe();
    // smooth.old.exe → smooth.exe
    let exe = me.with_extension("").with_extension("exe");
    if exe == me || me != old(&exe) { return; }
    if !guard::ended(pid, Duration::from_secs(30)) {
        // The old caller did not end. Do not kill an arbitrary PID; leave
        // its running process alone and recover the old file if possible.
        rollback_files(&exe, &me, version);
        return;
    }
    let start = || Command::new(&exe).args(args).creation_flags(CREATE_NEW_PROCESS_GROUP.0 | DETACHED_PROCESS.0).spawn();
    let ok = start().is_ok_and(|mut p| {
        let at = Instant::now();
        let mut seen = false;
        loop {
            // A window from any other process cannot acknowledge this launch.
            seen |= win::there_as(p.id());
            match p.try_wait() {
                Ok(Some(status)) => break seen && status.success(),
                Ok(None) if at.elapsed() < Duration::from_secs(20) => std::thread::sleep(Duration::from_millis(50)),
                _ => {
                    if seen && p.try_wait().is_ok_and(|s| s.is_none()) { break true; }
                    // Only the child created just above, never the parent PID.
                    let _ = p.kill();
                    let _ = p.wait();
                    break false;
                }
            }
        }
    });
    if ok {
        return;
    }
    // Its guard may still be busy with the taskbar, so the file can be renamed but not deleted.
    if rollback_files(&exe, &me, version) { let _ = start(); }
}

fn restore_previous(exe: &Path, old: &Path) -> bool {
    let failed = new(exe);
    // Never clobber another artifact (including a dangling reparse link).
    if !std::fs::symlink_metadata(&failed).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        || std::fs::rename(exe, &failed).is_err() { return false; }
    if std::fs::rename(old, exe).is_err() {
        let _ = std::fs::rename(&failed, exe);
        return false;
    }
    true
}

fn rollback_files(exe: &Path, old: &Path, version: &str) -> bool {
    if !restore_previous(exe, old) { return false; }
    let mut m: Memory = store::load(&memory_file());
    m.failed = version.into();
    let _ = store::save(&memory_file(), &m);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_of_the_files() {
        let exe = Path::new(r"C:\Some.folder\smooth.exe");
        assert_eq!(new(exe), Path::new(r"C:\Some.folder\smooth.new.exe"));
        assert_eq!(old(exe).with_extension("").with_extension("exe"), exe);
    }
    #[test]
    fn staging_file_is_create_only_and_digest_locked_without_executing_test_data() {
        let dir = std::env::temp_dir().join(format!("smooth-stage-fixture-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let victim = dir.join("original-data");
        let stage = dir.join("smooth.new.exe");
        std::fs::write(&victim, "do not overwrite").unwrap();
        std::fs::hard_link(&victim, &stage).unwrap();
        assert!(write_stage(&stage, b"payload").is_err());
        assert_eq!(std::fs::read(&victim).unwrap(), b"do not overwrite");
        std::fs::remove_file(&stage).unwrap();
        let bytes = b"synthetic payload, never executed";
        write_stage(&stage, bytes).unwrap();
        let r = Release { version: release::Version(9, 9, 9), notes: vec![], url: String::new(), api: String::new(),
            size: bytes.len() as u64, sum: sha256(bytes), page: String::new() };
        let lock = lock_verified_stage(&stage, &r).expect("exact verified bytes");
        assert!(std::fs::OpenOptions::new().write(true).open(&stage).is_err(), "protected while version is tested");
        drop(lock);
        std::fs::write(&stage, b"changed payload").unwrap();
        assert!(lock_verified_stage(&stage, &r).is_none());
        std::fs::remove_file(&stage).unwrap();
        std::fs::remove_file(&victim).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn rollback_preserves_both_versions_without_clobbering_preexisting_artifacts() {
        let dir = std::env::temp_dir().join(format!("smooth-rollback-fixture-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let exe = dir.join("smooth.exe");
        let backup = old(&exe);
        let failed = new(&exe);
        std::fs::write(&exe, b"new").unwrap();
        std::fs::write(&backup, b"previous").unwrap();
        std::fs::write(&failed, b"preserve this").unwrap();
        assert!(!restore_previous(&exe, &backup));
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert_eq!(std::fs::read(&backup).unwrap(), b"previous");
        assert_eq!(std::fs::read(&failed).unwrap(), b"preserve this");
        std::fs::remove_file(&failed).unwrap();
        assert!(restore_previous(&exe, &backup));
        assert_eq!(std::fs::read(&exe).unwrap(), b"previous");
        assert_eq!(std::fs::read(&failed).unwrap(), b"new");
        assert!(!backup.exists());
        std::fs::remove_file(&failed).unwrap();
        std::fs::remove_file(&exe).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    /// Something that is not the program must leave the running one alone.
    #[test]
    fn a_wrong_file_changes_nothing() {
        let dir = std::env::temp_dir().join(format!("smooth-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("smooth.exe");
        std::fs::write(&exe, "the old one").unwrap();
        let r = Release { version: release::Version(9, 9, 9), notes: vec![], url: String::new(), api: String::new(), size: 0, sum: String::new(), page: String::new() };
        assert!(replace(&exe, b"not a program", &r, false).is_err());
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "the old one");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod version_probe_fixture {
    use super::*;
    #[test]
    #[ignore = "read-only version probe of an explicitly supplied verified Smooth binary; no shell/install"]
    fn locked_staged_version_probe_runs_without_live_install() {
        let source = std::env::var_os("SMOOTH_QA_VERSION_FILE").expect("explicit verified version fixture");
        let bytes = std::fs::read(source).unwrap();
        let path = std::env::temp_dir().join(format!("smooth-locked-version-{}.exe", std::process::id()));
        let r = Release { version: release::Version::own(), notes: vec![], url: String::new(), api: String::new(),
            size: bytes.len() as u64, sum: sha256(&bytes), page: String::new() };
        write_stage(&path, &bytes).unwrap();
        let lock = lock_verified_stage(&path, &r).expect("verified locked stage");
        let reply = says(&path);
        drop(lock);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(reply.as_deref(), Some(format!("{} {}", smooth_core::APP, r.version).as_str()));
    }
}
