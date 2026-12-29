//! Updating. The new version is fetched, checked and tried before anything is replaced. The old file
//! stays next to it, and that old program watches over the first seconds of the new one: if it does not
//! start, everything goes back to how it was.
use crate::jobs::{Link, Msg};
use crate::{guard, win};
use smooth_core::i18n::tr;
use smooth_core::release::{self, ArtifactIdentity, CheckCache, CheckIssue, Memory, Release, UpdateArtifacts, LARGEST, REPO};
use smooth_core::store;
use smooth_platform::util::{sha256, thread};
use smooth_platform::web;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use windows::core::HSTRING;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, GENERIC_READ, GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::{self, BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_RENAME_INFO, FILE_SHARE_READ, FileDispositionInfo, FileIdInfo, FileRenameInfo};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use windows::Win32::System::Threading::{CreateMutexW, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, DETACHED_PROCESS};
#[path="update_displaced.rs"] mod displaced;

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
/// A distinct reserved namespace avoids mistaking leftovers from the legacy
/// updater (smooth.old.exe/smooth.new.exe) for owned artifacts.
fn new(exe: &Path) -> PathBuf {
    exe.with_extension("update-owned-new.exe")
}
fn old(exe: &Path) -> PathBuf {
    exe.with_extension("update-owned-old.exe")
}
fn artifacts_file() -> PathBuf { crate::app::file("update-artifacts.json") }
pub(crate) fn runtime_updates_allowed(trial: bool, hands_off: bool) -> bool {
    !release::FLAVOR.review_only()&&!trial&&!hands_off
}
fn normal_runtime(trial: bool) -> bool {
    runtime_updates_allowed(trial, std::env::var_os("SMOOTH_TEST").is_some())
}
fn path_key(path: &Path) -> Vec<u16> { path.as_os_str().encode_wide().collect() }

/// Clean only our own transaction's exact old/new file objects, never any
/// user's preexisting reserved name or an unrelated replacement.
pub fn clean() {
    if !normal_runtime(false) || !smooth_platform::elevated_input::medium_process() { return; }
    let path = exe();
    // A background cleanup must never quarantine or default the same
    // record the still-running updater may need for recovery.
    let Ok(Some((ledger,record)))=read_recovery_record(&artifacts_file())else{return;};
    // Advisory precheck only. Never keep this read lock while waiting for
    // a claim: it could otherwise block a concurrent handover's ledger write.
    drop(ledger);
    clean_owned(&path,&artifacts_file(),&record,release::Version::own());
}

pub fn look(link: &Link, mut cache: CheckCache) {
    let link = link.clone();
    thread("update", move || {
        let path = format!("repos/{REPO}/releases/latest");
        let headers = cache.conditional_etag().map_or_else(String::new, |etag| format!("If-None-Match: {etag}\r\n"));
        let result = match web::response(&format!("https://api.github.com/{path}"), release::RELEASE_METADATA_LIMIT, &headers) {
            // Releases are public. A 404 is an unavailable verified release,
            // never permission to launch a PATH-resolved external CLI.
            Ok(reply) => cache.apply(smooth_platform::util::now(), &reply.meta, &String::from_utf8_lossy(&reply.body)),
            Err(_) => Err(cache.network_error(smooth_platform::util::now())),
        };
        link.send(Msg::Release(Answer { cache, result }));
    });
}

#[path = "update_manual_rollback.rs"]
mod manual;
pub use manual::{fetch_rollback, look_rollback, rollback_available, rollback_ui_available, RollbackOffer};

/// Fetch it and put it in place. When that has worked, this program only has to end.
pub fn fetch(link: &Link, r: Release, trial: bool) {
    fetch_inner(link, r, trial, None);
}
fn fetch_inner(link: &Link, r: Release, trial: bool, rollback: Option<RollbackOffer>) {
    let link = link.clone();
    thread("update", move || {
        let done = if !normal_runtime(trial) || !smooth_platform::elevated_input::medium_process() {
            Err(tr("Restart Smooth normally to install an update.").into())
        } else {
            let path=exe();
            let wait_helper=||{
                let at=Instant::now();
                while smooth_platform::elevated_input::broker_active()&&at.elapsed()<Duration::from_secs(10){
                    std::thread::sleep(Duration::from_millis(100));
                }
                if smooth_platform::elevated_input::broker_active(){
                    Err(tr("The elevated input helper is still closing. Try again after it exits.").to_owned())
                }else{Ok(())}
            };
            // Repair a vacated installation name before an unrelated download
            // failure, but never move files while an elevated helper remains.
            let recovered=if vacant(&path){wait_helper().and_then(|_|repair_displaced_self(&path))}else{Ok(())};
            recovered.and_then(|_| {
                if let Some(offer) = rollback.as_ref() { manual::recheck(&path, offer)?; }
                bytes(&link, &r)
            }).and_then(|b|{
                // Existing normal update closes its helper before replacement.
                wait_helper().and_then(|_|replace_with(&path,&b,&r,trial,rollback.as_ref()))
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
    let b = web::fetch(&r.url, LARGEST as usize, part).map_err(|e| e.message())?;
    if !verified_bytes(&b, r) {
        return Err(tr("What arrived is not what was published").into());
    }
    Ok(b)
}

fn verified_bytes(bytes: &[u8], r: &Release) -> bool {
    (1..=LARGEST).contains(&r.size) && bytes.len() as u64 == r.size && sha256(bytes) == r.sum
}

fn vacant(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

/// Rename the already-verified file object, with ReplaceIfExists=false.
/// A competing source or destination path mutation cannot turn our operation
/// into movement or replacement of an unowned object.
fn move_owned(from: &Path, to: &Path, identity: &ArtifactIdentity) -> std::io::Result<()> {
    let (locked, actual) = read_artifact(from, true).ok_or_else(|| std::io::Error::other(tr("Smooth cannot verify its own file")))?;
    if actual != *identity || !to.is_absolute() {
        return Err(std::io::Error::other(tr("Smooth cannot verify its own file")));
    }
    let name = path_key(to);
    let name_bytes = name.len().checked_mul(size_of::<u16>()).and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| std::io::Error::other(tr("Smooth cannot verify its own file")))?;
    let offset = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
    let bytes = (offset + name_bytes as usize + size_of::<u16>()).max(size_of::<FILE_RENAME_INFO>());
    // The variable-length Win32 structure needs native alignment and a
    // zeroed trailing terminator. RootDirectory and ReplaceIfExists stay 0.
    let mut storage = vec![0u64; bytes.div_ceil(size_of::<u64>())];
    let info = storage.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    unsafe {
        (*info).FileNameLength = name_bytes;
        std::ptr::copy_nonoverlapping(name.as_ptr(), std::ptr::addr_of_mut!((*info).FileName).cast::<u16>(), name.len());
        FileSystem::SetFileInformationByHandle(HANDLE(locked.as_raw_handle()), FileRenameInfo, info.cast(), bytes as u32)
            .map_err(std::io::Error::other)
    }
}

fn file_identity(f: &std::fs::File, digest: String) -> Option<ArtifactIdentity> {
    let meta = f.metadata().ok()?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || !(1..=LARGEST).contains(&meta.len()) || digest.len() != 64 { return None; }
    let handle = HANDLE(f.as_raw_handle());
    let mut id = FILE_ID_INFO::default();
    let mut legacy = BY_HANDLE_FILE_INFORMATION::default();
    unsafe {
        FileSystem::GetFileInformationByHandleEx(handle, FileIdInfo, (&mut id as *mut FILE_ID_INFO).cast(),
            size_of::<FILE_ID_INFO>() as u32).ok()?;
        FileSystem::GetFileInformationByHandle(handle, &mut legacy).ok()?;
    }
    // Reject aliases/hardlinks and volumes that provide no reliable ID.
    if legacy.nNumberOfLinks != 1 || id.FileId.Identifier == [0; 16] { return None; }
    // Creation time is deliberately not an identity: NTFS filename
    // tunneling can change it when the same file object takes an old name.
    Some(ArtifactIdentity { volume: id.VolumeSerialNumber, file_id: id.FileId.Identifier,
        size: meta.len(), digest })
}

fn delete_handle(file: &std::fs::File) -> bool {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    unsafe { FileSystem::SetFileInformationByHandle(HANDLE(file.as_raw_handle()), FileDispositionInfo,
        (&info as *const FILE_DISPOSITION_INFO).cast(), size_of::<FILE_DISPOSITION_INFO>() as u32).is_ok() }
}

fn write_stage(path: &Path, bytes: &[u8]) -> std::io::Result<ArtifactIdentity> {
    use std::io::Write;
    // Create only; the exact new handle owns any subsequent error cleanup.
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true)
        .access_mode(GENERIC_WRITE.0 | DELETE.0).share_mode(FILE_SHARE_READ.0).open(path)?;
    let result = f.write_all(bytes).and_then(|_| f.sync_all()).and_then(|_| {
        file_identity(&f, sha256(bytes)).ok_or_else(|| std::io::Error::other(tr("Smooth cannot verify its own file")))
    });
    if result.is_err() { let _ = delete_handle(&f); }
    result
}

/// An open, verified, non-reparse regular file. For deletion, request DELETE
/// access in advance, then mark the actual matched file handle (not its path).
fn read_artifact(path: &Path, for_delete: bool) -> Option<(std::fs::File, ArtifactIdentity)> {
    use std::io::Read;
    let mut options = std::fs::OpenOptions::new();
    options.read(true).share_mode(FILE_SHARE_READ.0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0);
    if for_delete { options.access_mode(GENERIC_READ.0 | DELETE.0); }
    let mut f = options.open(path).ok()?;
    let meta = f.metadata().ok()?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || !(1..=LARGEST).contains(&meta.len()) { return None; }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    (&mut f).take(meta.len() + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 != meta.len() { return None; }
    let proof = file_identity(&f, sha256(&bytes))?;
    Some((f, proof))
}

fn artifact_matches(path: &Path, identity: &ArtifactIdentity) -> bool {
    read_artifact(path, false).is_some_and(|(_, proof)| proof == *identity)
}

fn delete_owned(path: &Path, identity: &ArtifactIdentity) -> bool {
    read_artifact(path, true).is_some_and(|(locked, proof)| proof == *identity && delete_handle(&locked))
}

fn running_exact(exe_identity:&ArtifactIdentity,record:&UpdateArtifacts,own:release::Version)->bool{
    (exe_identity==&record.previous&&release::Version::parse(&record.previous_version)==Some(own))
        ||(exe_identity==&record.candidate&&release::Version::parse(&record.candidate_version)==Some(own))
}
fn clean_owned(exe:&Path,ledger_file:&Path,record:&UpdateArtifacts,own:release::Version){
    if record.executable!=path_key(exe){return;}
    // Cheap precheck only, not authorization. Another transaction can move
    // the canonical file between this observation and the claim.
    let Some((_,before))=read_artifact(exe,false)else{return;};
    if !running_exact(&before,record,own){return;}
    let Some(_claim)=HandoverClaim::lock(record)else{return;};
    let Ok(Some((_ledger,recheck)))=read_recovery_record(ledger_file)else{return;};
    let Some((_running,current))=read_artifact(exe,false)else{return;};
    // The exact ledger and canonical image are locked and rechecked under
    // the same claim used for swapping/handover. Hold both read handles
    // through owned sibling deletion; a delayed cleanup cannot strand a swap.
    if !displaced::cleanup_allowed(true,&recheck==record,running_exact(&current,record,own)){return;}
    let _=delete_owned(&old(exe),&record.previous);
    let _=delete_owned(&new(exe),&record.candidate);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OwnedRoom { Ready, Waiting, Blocked }

/// A second update may arrive while the prior helper still watches this
/// image. Wait for its exact transaction, not arbitrary reserved filenames.
/// A live claim must not be disturbed by a ledger/image read lock: the
/// helper might need to roll back. After claiming, verify anew before any
/// deletion. The claim and all read handles end with this single attempt.
fn owned_room_step(exe: &Path, ledger_file: &Path, record: &UpdateArtifacts, own: release::Version) -> OwnedRoom {
    if record.executable != path_key(exe) || record.parent_pid == 0 || record.parent_created == 0
        || record.previous == record.candidate { return OwnedRoom::Blocked; }
    let (Some(previous_version), Some(candidate_version)) = (release::Version::parse(&record.previous_version), release::Version::parse(&record.candidate_version))
        else { return OwnedRoom::Blocked; };
    if previous_version >= candidate_version { return OwnedRoom::Blocked; }
    let Some(_claim) = HandoverClaim::lock(record) else {
        // Only a previously started handover to this version can be settling.
        // Waiting on the claim is advisory, never permission to delete.
        return if record.handover_started && candidate_version == own { OwnedRoom::Waiting } else { OwnedRoom::Blocked };
    };
    let Ok(Some((_ledger, recheck))) = read_recovery_record(ledger_file) else { return OwnedRoom::Blocked; };
    let Some((_running, current)) = read_artifact(exe, false) else { return OwnedRoom::Blocked; };
    if recheck != *record || !running_exact(&current, record, own)
        || (current == record.candidate && !record.handover_started) { return OwnedRoom::Blocked; }
    let (backup, stage) = (old(exe), new(exe));
    let owned_or_vacant = || (vacant(&backup) || artifact_matches(&backup, &record.previous))
        && (vacant(&stage) || artifact_matches(&stage, &record.candidate));
    // Do not wait for or delete unknown or unreadable objects. In particular,
    // byte-identical replacements are not owned file identities.
    if !owned_or_vacant() { return OwnedRoom::Blocked; }
    let _ = delete_owned(&backup, &record.previous);
    let _ = delete_owned(&stage, &record.candidate);
    if vacant(&backup) && vacant(&stage) { OwnedRoom::Ready }
    else if owned_or_vacant() { OwnedRoom::Waiting }
    else { OwnedRoom::Blocked }
}

/// A bounded monotonic budget, with no locks or read handles spanning pauses.
fn wait_owned_room(mut step: impl FnMut() -> OwnedRoom, budget: Duration, elapsed: impl Fn() -> Duration,
    mut pause: impl FnMut(Duration)) -> bool {
    loop {
        match step() {
            OwnedRoom::Ready => return true,
            OwnedRoom::Blocked => return false,
            OwnedRoom::Waiting => (),
        }
        let remaining = budget.saturating_sub(elapsed());
        if remaining.is_zero() { return false; }
        pause(remaining.min(Duration::from_millis(200)));
        if elapsed() >= budget { return false; }
    }
}

/// Refuse a reparse point and keep the verified staged executable locked
/// without share-write/delete throughout its version probe.
#[cfg(test)]
fn lock_verified_stage(path: &Path, r: &Release) -> Option<std::fs::File> {
    let (f, proof) = read_artifact(path, false)?;
    (proof.size == r.size && proof.digest == r.sum).then_some(f)
}

#[cfg(test)]
fn replace(exe: &Path, bytes: &[u8], r: &Release, trial: bool) -> Result<(), String> {
    replace_with(exe, bytes, r, trial, None)
}

fn replace_with(exe: &Path, bytes: &[u8], r: &Release, trial: bool, rollback: Option<&RollbackOffer>) -> Result<(), String> {
    if !normal_runtime(trial) || !smooth_platform::elevated_input::medium_process() || smooth_platform::elevated_input::broker_active() {
        return Err(tr("Restart Smooth normally to install an update.").into());
    }
    let own = release::Version::own();
    let allowed = match rollback {
        None => r.version > own,
        Some(offer) => manual::swap_allowed(exe, offer, r, bytes),
    };
    if !allowed || !release::native_executable(bytes) || !verified_bytes(bytes, r) {
        return Err(tr("What arrived is not what was published").into());
    }
    // An earlier try may have moved the running image out of its name and
    // failed to move either file back while a sharing lock was transiently
    // held. Do not clean staging or install anything until the exact original
    // is restored and its identity/version confirmed.
    repair_displaced_self(exe)?;
    let parent_created = guard::current_creation().ok_or_else(|| tr("Smooth cannot verify its running process").to_owned())?;
    let (new, old) = (new(exe), old(exe));
    let earlier=match read_recovery_record(&artifacts_file()).map_err(|_|recovery_error())?{
        Some((_,record))=>record,
        None=>UpdateArtifacts::default(),
    };
    let at = Instant::now();
    let room = (vacant(&new) && vacant(&old)) || wait_owned_room(|| {
        if smooth_platform::elevated_input::broker_active() { OwnedRoom::Blocked }
        else { owned_room_step(exe, &artifacts_file(), &earlier, release::Version::own()) }
    }, Duration::from_secs(30), || at.elapsed(), std::thread::sleep);
    if !normal_runtime(trial) || !smooth_platform::elevated_input::medium_process() || smooth_platform::elevated_input::broker_active() {
        return Err(tr("Restart Smooth normally to install an update.").into());
    }
    if !room || !vacant(&new) || !vacant(&old) {
        return Err(tr("An existing update staging or backup file was left untouched.").into());
    }
    let (_, previous) = read_artifact(exe, false).ok_or_else(|| tr("Smooth cannot verify its own file").to_owned())?;
    if rollback.is_some_and(|offer| !manual::match_source(offer, &previous)) {
        return Err(manual::unavailable());
    }
    let candidate = write_stage(&new, bytes).map_err(|e| format!("{} {e}", tr("Smooth cannot change its own file:")))?;
    let Some((lock, actual)) = read_artifact(&new, false) else {
        let _ = delete_owned(&new, &candidate);
        return Err(tr("What arrived is not what was published").into());
    };
    let starts = actual == candidate && actual.size == r.size && actual.digest == r.sum
        && says(&new).as_deref() == Some(&format!("{} {}", smooth_core::APP, r.version));
    // Same-machine PE32+ cannot distinguish a Windows 10 diagnostic
    // image from the standard x64 build. A forward update must prove its
    // compiled flavor too; the 1.8.3 rollback has a separate exact, pinned
    // digest and predates this read-only diagnostic marker.
    let flavor=starts&&(rollback.is_some()||release::FLAVOR.matches_receipt(says_platform(&new).as_deref()));
    drop(lock);
    if !starts||!flavor {
        let _=delete_owned(&new,&candidate);
        return Err(tr(if starts{"What arrived is not what was published"}else{"The new version does not start on this computer"}).into());
    }
    let record = UpdateArtifacts { executable: path_key(exe), previous_version: release::Version::own().to_string(),
        candidate_version: r.version.to_string(), parent_pid: std::process::id(), parent_created,
        handover_started: false, manual_rollback: rollback.is_some(), previous, candidate };
    // Serialize the short ownership commit and both renames, not download
    // or candidate version testing. Cleanup uses the exact same claim.
    let Some(swap_claim)=HandoverClaim::lock(&record)else{
        let _=delete_owned(&new,&record.candidate);
        return Err(tr("Another update transaction is busy. Retry in Settings.").into());
    };
    if let Err(e) = store::save(&artifacts_file(), &record) {
        let _ = delete_owned(&new, &record.candidate);
        return Err(format!("{} {e}", tr("Smooth cannot change its own file:")));
    }
    if !artifact_matches(exe, &record.previous) || !artifact_matches(&new, &record.candidate) {
        return Err(tr("What arrived is not what was published").into());
    }
    // Running Windows images may be renamed. Destinations must remain empty;
    // no overwrite or deletion of an unexpected file even in a race.
    move_owned(exe, &old, &record.previous).map_err(|e| format!("{} {e}", tr("Smooth cannot change its own file:")))?;
    if !artifact_matches(&old, &record.previous) {
        drop(swap_claim);
        repair_displaced_self(exe)?;
        return Err(tr("Smooth cannot verify its own file").into());
    }
    if let Err(e) = move_owned(&new, exe, &record.candidate) {
        // A temporary second failure must not strand the canonical name
        // indefinitely. Repair only this still-running transaction, then show
        // the actual failed update; the candidate is left in place.
        drop(swap_claim);
        repair_displaced_self(exe)?;
        return Err(format!("{} {e}", tr("Smooth cannot change its own file:")));
    }
    // The stage was unlocked for rename: validate the exact now-installed
    // image identity and digest again before any handover launch.
    let Some((installed_lock, installed)) = read_artifact(exe, false) else {
        let _ = restore_previous(exe, &old, &record);
        return Err(tr("What arrived is not what was published").into());
    };
    if installed != record.candidate {
        drop(installed_lock);
        let _ = restore_previous(exe, &old, &record);
        return Err(tr("What arrived is not what was published").into());
    }
    let Some((backup_lock, backup)) = read_artifact(&old, false) else {
        drop(installed_lock);
        let _ = restore_previous(exe, &old, &record);
        return Err(tr("Smooth cannot verify its own file").into());
    };
    if backup != record.previous {
        drop(backup_lock); drop(installed_lock);
        let _ = restore_previous(exe, &old, &record);
        return Err(tr("Smooth cannot verify its own file").into());
    }
    let mut c = Command::new(&old);
    c.args(["--handover", &std::process::id().to_string(), &parent_created.to_string(), &r.version.to_string()]);
    let child = c.creation_flags(CREATE_NEW_PROCESS_GROUP.0 | DETACHED_PROCESS.0).spawn();
    drop(backup_lock); drop(installed_lock);
    match child{
        Ok(child)=>{
            // The helper may already be running, but it obtains its one-shot
            // handover claim only after our completed swap releases it.
            drop(swap_claim);drop(child);Ok(())
        }
        Err(e)=>{
            let _=restore_previous(exe,&old,&record);
            drop(swap_claim);Err(e.to_string())
        }
    }
}

/// Stop only the child we own, and bound even the final wait.
fn stop_child(child: &mut Child) {
    let _ = child.kill();
    let at = Instant::now();
    while at.elapsed() < Duration::from_secs(1) {
        if child.try_wait().is_ok_and(|s| s.is_some()) { break; }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Drain the owned child pipe during its run. Never wait for output EOF
/// after the child exits: a descendant could retain an inherited pipe.
fn capture_bounded(mut child: Child, limit: usize, timeout: Duration) -> Option<Vec<u8>> {
    use std::io::Read;
    use windows::Win32::System::Pipes::PeekNamedPipe;
    let Some(mut pipe) = child.stdout.take() else { stop_child(&mut child); return None; };
    let at = Instant::now();
    let mut out = Vec::new();
    loop {
        let mut available = 0u32;
        let peek = unsafe { PeekNamedPipe(HANDLE(pipe.as_raw_handle()), None, 0, None, Some(&mut available), None) };
        if peek.is_ok() && available > 0 {
            if available as usize > limit.saturating_sub(out.len()) {
                stop_child(&mut child);
                return None;
            }
            let mut bytes = vec![0; available as usize];
            if pipe.read_exact(&mut bytes).is_err() { stop_child(&mut child); return None; }
            out.extend_from_slice(&bytes);
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                // Drain a single already-buffered tail without waiting for
                // any writer/descendant to close its last pipe handle.
                let mut tail = 0u32;
                if unsafe { PeekNamedPipe(HANDLE(pipe.as_raw_handle()), None, 0, None, Some(&mut tail), None) }.is_ok() && tail > 0 {
                    if tail as usize > limit.saturating_sub(out.len()) { return None; }
                    let mut bytes = vec![0; tail as usize];
                    pipe.read_exact(&mut bytes).ok()?;
                    out.extend_from_slice(&bytes);
                }
                return status.success().then_some(out);
            }
            Err(_) => { stop_child(&mut child); return None; }
            _ if at.elapsed() >= timeout => { stop_child(&mut child); return None; }
            _ => std::thread::sleep(Duration::from_millis(10)),
        }
    }
}

/// What the verified program answers to `--version`, within a bounded
/// deadline and byte count. No implicit external command or PATH search.
fn says(exe: &Path) -> Option<String> { probe(exe,"--version") }
fn says_platform(exe:&Path)->Option<String>{probe(exe,"--platform")}
fn probe(exe:&Path,arg:&str)->Option<String>{
    let p = Command::new(exe).arg(arg).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW.0).spawn().ok()?;
    capture_bounded(p, 4096, Duration::from_secs(20))
        .and_then(|out| String::from_utf8(out).ok()).map(|s| s.trim().to_owned())
}

/// Only a matching transaction can own this handover; the mutex serializes
/// claims, and its persisted one-shot marker prevents a later duplicate
/// invocation from rolling back an already-launched candidate.
struct HandoverClaim(HANDLE);
impl HandoverClaim {
    fn lock(record: &UpdateArtifacts) -> Option<Self> {
        let name = HSTRING::from(format!("Local\\SmoothUpdate-{}-{}", record.parent_pid, record.parent_created));
        let h = unsafe { CreateMutexW(None, false, &name).ok()? };
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            let _ = unsafe { CloseHandle(h) };
            None
        } else { Some(Self(h)) }
    }
    fn after_swap(record:&UpdateArtifacts)->Option<Self>{
        let until=Instant::now()+Duration::from_secs(5);
        loop{
            if let Some(claim)=Self::lock(record){return Some(claim);}
            if Instant::now()>=until{return None;}
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
impl Drop for HandoverClaim {
    fn drop(&mut self) { let _ = unsafe { CloseHandle(self.0) }; }
}
fn matches_handover(record: &UpdateArtifacts, exe: &Path, pid: u32, created: u64, version: &str) -> bool {
    !record.handover_started && pid != 0 && created != 0
        && record.parent_pid == pid && record.parent_created == created
        && record.executable == path_key(exe) && record.candidate_version == version
        && release::Version::parse(&record.previous_version) == Some(release::Version::own())
        && release::Version::parse(version).is_some_and(|v| {
            let own = release::Version::own();
            if record.manual_rollback {
                manual::canonical_install(exe)
                    && release::rollback::handover_allowed(own, v, &record.candidate)
            } else {
                v > own
            }
        })
}

fn recovery_error()->String {
    tr("Update interrupted. Smooth could not restore its verified previous executable. Keep the running copy open and retry in Settings.").into()
}
fn verify_restored_previous(exe:&Path,record:&UpdateArtifacts)->bool{
    let Some((lock,proof))=read_artifact(exe,false)else{return false;};
    // Keep the exact restored object locked while its bounded --version
    // probe runs. The candidate and every unrelated file are untouched.
    let okay=proof==record.previous
        && release::Version::parse(&record.previous_version)==Some(release::Version::own())
        && says(exe).as_deref()==Some(&format!("{} {}",smooth_core::APP,release::Version::own()));
    drop(lock);okay
}
/// Ownership evidence must never be renamed, backed up or defaulted just
/// because a read/parse failed. An ordinary store::load may do that. Read a
/// bounded regular non-reparse ledger and retain its actual handle when used
/// under the handover claim, denying writes/deletion until repair finishes.
fn read_recovery_record(path:&Path)->std::io::Result<Option<(std::fs::File,UpdateArtifacts)>>{
    use std::io::{Read,ErrorKind};
    const MAX_LEDGER:u64=256*1024;
    let mut f=match std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(path){
        Ok(file)=>file,
        Err(e) if e.kind()==ErrorKind::NotFound&&vacant(path)=>return Ok(None),
        Err(e)=>return Err(e),
    };
    let meta=f.metadata()?;
    if !meta.is_file()||meta.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT.0!=0||!(1..=MAX_LEDGER).contains(&meta.len()){
        return Err(std::io::Error::new(ErrorKind::InvalidData,"Invalid update ownership record"));
    }
    let mut raw=Vec::with_capacity(meta.len()as usize);
    (&mut f).take(MAX_LEDGER+1).read_to_end(&mut raw)?;
    if raw.len()as u64!=meta.len(){return Err(std::io::Error::new(ErrorKind::InvalidData,"Changed update ownership record"));}
    let record=smooth_core::owned_data::parse_snapshot(raw)?;
    Ok(Some((f,record)))
}

/// Only the still-running previous parent can recover its vacated executable
/// after an interrupted pair of renames. No recovery/guessing for a crashed
/// parent, legacy updater, unknown record, or an active claimed handover.
fn repair_displaced_self(exe:&Path)->Result<(),String>{
    if !normal_runtime(false)||!smooth_platform::elevated_input::medium_process()||smooth_platform::elevated_input::broker_active(){
        return Err(recovery_error());
    }
    let absent=vacant(exe);
    let file=artifacts_file();
    let initial=match read_recovery_record(&file).map_err(|_|recovery_error())?{
        Some((_,record))=>record,
        None=>return if absent{Err(recovery_error())}else{Ok(())},
    };
    let Some(created)=guard::current_creation()else{return Err(recovery_error());};
    let pid=std::process::id();
    if initial.parent_pid!=pid||initial.parent_created!=created{
        return if absent{Err(recovery_error())}else{Ok(())};
    }
    let matches=|record:&UpdateArtifacts|matches_handover(record,exe,pid,created,&record.candidate_version)
        && record.previous!=record.candidate;
    // A record from this exact still-running parent with a different path,
    // version or one-shot claim state is not an unrelated historical record.
    if !matches(&initial){return Err(recovery_error());}
    let Some(_claim)=HandoverClaim::lock(&initial)else{return Err(recovery_error());};
    let Some((_ledger,record))=read_recovery_record(&file).map_err(|_|recovery_error())?else{return Err(recovery_error());};
    if record!=initial||!matches(&record){return Err(recovery_error());}
    // The restore might already have returned the exact image before a
    // transient verification error. Retry its identity/version proof before
    // cleaning the owned stage or replacing anything on a new attempt.
    if !absent{
        return if vacant(&old(exe))&&verify_restored_previous(exe,&record){Ok(())}else{Err(recovery_error())};
    }
    let backup=old(exe);
    match displaced::repair(
        ||vacant(exe),true,
        ||move_owned(&backup,exe,&record.previous).is_ok(),
        ||verify_restored_previous(exe,&record),
        ||std::thread::sleep(Duration::from_millis(250)),
    ){
        displaced::Outcome::Restored=>Ok(()),
        // A competing destination that appeared must not be touched, even
        // if the backup/record is still ours.
        _=>Err(recovery_error()),
    }
}

/// The old program, started under its new name: wait for the running copy to end, start the new one,
/// and take its place again if it ends badly or never gets anywhere.
pub fn hand_over(pid: u32, parent_created: u64, version: &str, args: &[String]) {
    if !args.is_empty() || !normal_runtime(false) || !smooth_platform::elevated_input::medium_process()
        || pid == 0 || parent_created == 0 || release::Version::parse(version).is_none() { return; }
    let me = exe();
    // smooth.update-owned-old.exe -> smooth.exe
    let exe = me.with_extension("").with_extension("exe");
    if exe == me || me != old(&exe) { return; }
    let file = artifacts_file();
    let Ok(Some((_,initial)))=read_recovery_record(&file)else{return;};
    if !matches_handover(&initial, &exe, pid, parent_created, version)
        || !artifact_matches(&me, &initial.previous) { return; }
    // A freshly launched helper may run before its parent has released the
    // completed swap claim. Bounded wait, then re-read the one-shot record.
    let Some(_claim)=HandoverClaim::after_swap(&initial)else{return;};
    // Re-read after the exclusive claim. Never accept a superseded marker.
    let Ok(Some((ledger,mut record)))=read_recovery_record(&file)else{return;};
    if record != initial || !matches_handover(&record, &exe, pid, parent_created, version)
        || !artifact_matches(&me, &record.previous) { return; }
    // The one-shot claim remains held. Release the read-only file lock
    // before the atomic record replacement, rather than fighting our own handle.
    drop(ledger);
    record.handover_started = true;
    if store::save(&file, &record).is_err() { return; }
    if !guard::ended_exact(pid, Some(parent_created), Duration::from_secs(30)) {
        // Never forcibly terminate the old parent PID. Restore only the exact
        // proven files; an inaccessible process is not considered exited.
        rollback_files(&exe, &me, &record);
        return;
    }
    let start_verified = |identity: &ArtifactIdentity| {
        let (locked, actual) = read_artifact(&exe, false)?;
        if actual != *identity { return None; }
        let started = Command::new(&exe).args(args).creation_flags(CREATE_NEW_PROCESS_GROUP.0 | DETACHED_PROCESS.0).spawn().ok();
        drop(locked);
        started
    };
    if record.manual_rollback && manual::backup_and_hold(&exe, &record).is_err() {
        // A missing/unwritable profile or quarantine record cannot authorize
        // launching an older build. Newer settings were never overwritten.
        if restore_previous(&exe, &me, &record) { let _ = start_verified(&record.previous); }
        return;
    }
    let ok = start_verified(&record.candidate).is_some_and(|mut p| {
        let at = Instant::now();
        let mut seen = false;
        loop {
            match p.try_wait() {
                Ok(Some(status)) => break seen && status.success(),
                Ok(None) => {
                    // Only acknowledge a host owned by the still-running
                    // child, not a window appearing after PID reuse.
                    seen |= win::there_as(p.id());
                    if at.elapsed() >= Duration::from_secs(20) {
                        if seen { break true; }
                        stop_child(&mut p);
                        break false;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(_) => { stop_child(&mut p); break false; }
            }
        }
    });
    if ok { return; }
    if rollback_files(&exe, &me, &record) { let _ = start_verified(&record.previous); }
}

fn restore_previous(exe: &Path, old: &Path, record: &UpdateArtifacts) -> bool {
    let failed = new(exe);
    if !vacant(&failed) || !artifact_matches(exe, &record.candidate) || !artifact_matches(old, &record.previous)
        || move_owned(exe, &failed, &record.candidate).is_err() { return false; }
    if !artifact_matches(&failed, &record.candidate) || !artifact_matches(old, &record.previous)
        || move_owned(old, exe, &record.previous).is_err() {
        // The destination may now be occupied. Preserve both actual files
        // rather than replacing anything unexpected.
        if artifact_matches(&failed, &record.candidate) { let _ = move_owned(&failed, exe, &record.candidate); }
        return false;
    }
    artifact_matches(exe, &record.previous)
}

fn rollback_files(exe: &Path, old: &Path, record: &UpdateArtifacts) -> bool {
    if !restore_previous(exe, old, record) { return false; }
    let mut m: Memory = store::load(&memory_file());
    m.failed = record.candidate_version.clone();
    let _ = store::save(&memory_file(), &m);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn runtime_workers_reject_trial_and_diagnostic_updates_before_any_file_access() {
        assert_eq!(runtime_updates_allowed(false,false),!release::FLAVOR.review_only());
        assert!(!runtime_updates_allowed(true, false));
        assert!(!runtime_updates_allowed(false, true));
        assert!(!runtime_updates_allowed(true, true));
        assert_disabled_replace(true);
        // Test the real environment boundary in a child test harness, not by
        // modifying the parent environment or invoking the shell.
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "update::tests::diagnostic_update_child"])
            .env("SMOOTH_TEST", "1")
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW.0).spawn().unwrap();
        let out = capture_bounded(child, 4096, Duration::from_secs(10)).expect("diagnostic child");
        assert!(String::from_utf8_lossy(&out).contains("1 passed; 0 failed"), "exact child test must run");
    }
    #[test]
    #[ignore = "child of the isolated diagnostic updater fixture, never starts the shell"]
    fn diagnostic_update_child() {
        assert_eq!(std::env::var("SMOOTH_TEST").as_deref(), Ok("1"));
        assert_disabled_replace(false);
    }
    fn assert_disabled_replace(trial: bool) {
        // Even an apparently valid, newer candidate must not reach filesystem
        // or profile operations in a trial. The directory is never created.
        let exe = std::env::temp_dir().join(format!("smooth-disabled-update-{}", std::process::id())).join("smooth.exe");
        let bytes = b"synthetic verified bytes";
        let candidate = Release { version: release::Version(99, 99, 99), notes: vec![], url: String::new(),
            api: String::new(), size: bytes.len() as u64, sum: sha256(bytes), page: String::new() };
        // The exact early-return reason matters: a later missing-file error
        // would look like a false pass if we tested only is_err().
        assert_eq!(replace(&exe, bytes, &candidate, trial).unwrap_err(), tr("Restart Smooth normally to install an update."));
        assert!(!exe.parent().unwrap().exists());
    }
    #[test]
    fn names_of_the_files() {
        let exe = Path::new(r"C:\Some.folder\smooth.exe");
        assert_eq!(new(exe), Path::new(r"C:\Some.folder\smooth.update-owned-new.exe"));
        assert_eq!(old(exe).with_extension("").with_extension("exe"), exe);
    }
    #[test]
    fn recovery_ledger_errors_never_rename_or_default_ownership_evidence(){
        let suffix=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir=std::env::temp_dir().join(format!("smooth-ledger-fixture-{}-{suffix}",std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let ledger=dir.join("update-artifacts.json");let prior=ledger.with_extension("bad");
        assert!(read_recovery_record(&ledger).unwrap().is_none());
        std::fs::write(&prior,b"previous recovery copy").unwrap();
        for invalid in [b"not JSON".to_vec(),vec![b'x';256*1024+1]]{
            std::fs::write(&ledger,&invalid).unwrap();
            assert!(read_recovery_record(&ledger).is_err());
            assert_eq!(std::fs::read(&ledger).unwrap(),invalid);
            assert_eq!(std::fs::read(&prior).unwrap(),b"previous recovery copy");
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(),2);
        }
        let record=UpdateArtifacts::default();std::fs::write(&ledger,serde_json::to_vec(&record).unwrap()).unwrap();
        let (lock,actual)=read_recovery_record(&ledger).unwrap().unwrap();
        assert_eq!(actual,record);
        assert!(std::fs::OpenOptions::new().write(true).open(&ledger).is_err());
        drop(lock);
        // An advisory reader must release its handle before claiming; a
        // subsequent transaction can then open the same ledger for writing.
        assert!(std::fs::OpenOptions::new().write(true).open(&ledger).is_ok());
        std::fs::remove_file(&ledger).unwrap();std::fs::remove_file(&prior).unwrap();std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn displaced_owned_previous_recovers_after_transient_sharing_lock_without_executing(){
        let suffix=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir=std::env::temp_dir().join(format!("smooth-displaced-fixture-{}-{suffix}",std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let exe=dir.join("smooth.exe");let backup=old(&exe);let stage=new(&exe);
        std::fs::write(&exe,b"synthetic previous").unwrap();
        std::fs::write(&stage,b"synthetic next").unwrap();
        let previous=read_artifact(&exe,false).unwrap().1;
        let candidate=read_artifact(&stage,false).unwrap().1;
        move_owned(&exe,&backup,&previous).unwrap();
        // This really denies DELETE on the exact backup, but no process
        // or actual updater is launched and both files are synthetic.
        let mut held=Some(read_artifact(&backup,false).unwrap().0);
        let mut attempts=0;
        assert_eq!(displaced::repair(
            ||vacant(&exe),true,
            ||{attempts+=1;move_owned(&backup,&exe,&previous).is_ok()},
            ||artifact_matches(&exe,&previous),
            ||{drop(held.take());},
        ),displaced::Outcome::Restored);
        assert_eq!(attempts,2);
        assert!(artifact_matches(&exe,&previous));
        assert!(artifact_matches(&stage,&candidate));
        assert!(vacant(&backup));
        assert_eq!(std::fs::read(&exe).unwrap(),b"synthetic previous");
        assert_eq!(std::fs::read(&stage).unwrap(),b"synthetic next");
        std::fs::remove_file(&stage).unwrap();std::fs::remove_file(&exe).unwrap();std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn staging_file_is_create_only_and_digest_locked_without_executing_test_data() {
        let dir = std::env::temp_dir().join(format!("smooth-stage-fixture-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let victim = dir.join("original-data");
        let stage = new(&dir.join("smooth.exe"));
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
        let record = fixture_record(&exe, &backup, &exe);
        assert!(!restore_previous(&exe, &backup, &record));
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert_eq!(std::fs::read(&backup).unwrap(), b"previous");
        assert_eq!(std::fs::read(&failed).unwrap(), b"preserve this");
        std::fs::remove_file(&failed).unwrap();
        assert!(restore_previous(&exe, &backup, &record));
        assert_eq!(std::fs::read(&exe).unwrap(), b"previous");
        assert_eq!(std::fs::read(&failed).unwrap(), b"new");
        assert!(!backup.exists());
        std::fs::remove_file(&failed).unwrap();
        std::fs::remove_file(&exe).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    #[ignore = "requires two explicit, trusted release binaries; only disposable copies are renamed"]
    fn interrupted_swap_restores_real_binaries() {
        let read = |key| std::fs::read(std::env::var_os(key).expect("supply a verified build")).unwrap();
        let previous = read("SMOOTH_QA_PREVIOUS_FILE");
        let candidate = read("SMOOTH_QA_VERSION_FILE");
        assert_ne!(sha256(&previous), sha256(&candidate));
        let dir = std::env::temp_dir().join(format!("smooth-real-rollback-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let installed = dir.join("smooth.exe");
        let backup = old(&installed);
        let stage = new(&installed);
        let first = write_stage(&installed, &previous).unwrap();
        let second = write_stage(&stage, &candidate).unwrap();
        let record = fixture_record(&installed, &installed, &stage);
        let before = says(&installed).expect("previous version");
        let after = says(&stage).expect("new version");
        assert_ne!(before, after);
        move_owned(&installed, &backup, &first).unwrap();
        move_owned(&stage, &installed, &second).unwrap();
        // Simulate failed startup at the point where both renames have completed.
        assert!(restore_previous(&installed, &backup, &record));
        assert!(artifact_matches(&installed, &first));
        assert!(artifact_matches(&stage, &second));
        assert_eq!(says(&installed), Some(before));
        assert!(delete_owned(&installed, &first));
        assert!(delete_owned(&stage, &second));
        std::fs::remove_dir(dir).unwrap();
    }

    fn fixture_record(path: &Path, previous: &Path, candidate: &Path) -> UpdateArtifacts {
        UpdateArtifacts { executable: path_key(path), previous_version: "1.1.3".into(),
            candidate_version: release::Version::own().to_string(),
            parent_pid: std::process::id(), parent_created: guard::current_creation().unwrap().wrapping_add(1), handover_started: false,
            previous: read_artifact(previous, false).unwrap().1,
            candidate: read_artifact(candidate, false).unwrap().1, manual_rollback: false }
    }

    #[test]
    fn rename_is_no_replace_even_when_destination_appears_after_check() {
        let dir = std::env::temp_dir().join(format!("smooth-rename-fixture-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let from = dir.join("source");
        let to = dir.join("destination");
        std::fs::write(&from, b"ours").unwrap();
        assert!(vacant(&to));
        // Simulate another writer winning the race after the preflight.
        std::fs::write(&to, b"unrelated").unwrap();
        let proof = read_artifact(&from, false).unwrap().1;
        assert!(move_owned(&from, &to, &proof).is_err());
        assert_eq!(std::fs::read(&from).unwrap(), b"ours");
        assert_eq!(std::fs::read(&to).unwrap(), b"unrelated");
        std::fs::remove_file(&to).unwrap();
        move_owned(&from, &to, &proof).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"ours");
        assert!(vacant(&from));
        std::fs::remove_file(&to).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn owned_room_wait_is_bounded_and_stops_on_blocked_step() {
        use std::cell::Cell;
        let clock = Cell::new(Duration::ZERO);
        let calls = Cell::new(0);
        let pause = |d| clock.set(clock.get() + d);
        assert!(wait_owned_room(|| { calls.set(calls.get() + 1);
            if calls.get() == 3 { OwnedRoom::Ready } else { OwnedRoom::Waiting }
        }, Duration::from_secs(1), || clock.get(), pause));
        assert_eq!((calls.get(), clock.get()), (3, Duration::from_millis(400)));
        calls.set(0); clock.set(Duration::ZERO);
        assert!(!wait_owned_room(|| { calls.set(calls.get() + 1);
            if calls.get() == 2 { OwnedRoom::Blocked } else { OwnedRoom::Waiting }
        }, Duration::from_secs(1), || clock.get(), pause));
        assert_eq!((calls.get(), clock.get()), (2, Duration::from_millis(200)));
        calls.set(0); clock.set(Duration::ZERO);
        assert!(!wait_owned_room(|| { calls.set(calls.get() + 1); OwnedRoom::Waiting },
            Duration::from_millis(450), || clock.get(), pause));
        assert_eq!((calls.get(), clock.get()), (3, Duration::from_millis(450)));
        assert!(!wait_owned_room(|| OwnedRoom::Blocked, Duration::from_secs(1), || Duration::ZERO, |_| panic!("unknown must not wait")));
    }

    #[test]
    fn exact_owned_room_wait_releases_claim_and_read_handles_before_pause() {
        let suffix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("smooth-owned-room-{}-{suffix}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let exe = dir.join("smooth.exe"); let backup = old(&exe); let ledger = dir.join("ownership.json");
        let legacy = exe.with_extension("old.exe");
        std::fs::write(&exe, b"candidate").unwrap(); std::fs::write(&backup, b"previous").unwrap();
        std::fs::write(&legacy, b"unowned legacy").unwrap();
        let mut record = fixture_record(&exe, &backup, &exe);
        record.handover_started = true;
        record.parent_created = record.parent_created.wrapping_add(926);
        std::fs::write(&ledger, serde_json::to_vec(&record).unwrap()).unwrap();
        let claim = HandoverClaim::lock(&record).unwrap();
        // A live watch claim is never a license to remove the backup.
        assert_eq!(owned_room_step(&exe, &ledger, &record, release::Version::own()), OwnedRoom::Waiting);
        assert!(artifact_matches(&backup, &record.previous));
        drop(claim);
        // Allow reads but deny DELETE, like a transient sharing lock.
        let mut held = Some(std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0).open(&backup).unwrap());
        assert_eq!(owned_room_step(&exe, &ledger, &record, release::Version::own()), OwnedRoom::Waiting);
        let elapsed = std::cell::Cell::new(Duration::ZERO);
        assert!(wait_owned_room(|| owned_room_step(&exe, &ledger, &record, release::Version::own()), Duration::from_secs(1),
            || elapsed.get(), |d| {
                // No retained locks from the attempt across its pause.
                let _claim = HandoverClaim::lock(&record).expect("claim released");
                assert!(std::fs::OpenOptions::new().write(true).open(&ledger).is_ok());
                assert!(std::fs::OpenOptions::new().write(true).open(&exe).is_ok());
                assert!(held.take().is_some()); elapsed.set(elapsed.get() + d);
            }));
        assert_eq!(elapsed.get(), Duration::from_millis(200));
        assert!(vacant(&backup)); assert!(artifact_matches(&exe, &record.candidate));
        assert_eq!(std::fs::read(&legacy).unwrap(), b"unowned legacy");
        for file in [exe, legacy, ledger] { std::fs::remove_file(file).unwrap(); }
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn owned_room_rejects_replaced_sibling_and_superseded_record_without_mutation() {
        let suffix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("smooth-room-stale-{}-{suffix}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let exe = dir.join("smooth.exe"); let backup = old(&exe); let stage = new(&exe); let ledger = dir.join("ownership.json");
        let other = dir.join("other");
        std::fs::write(&exe, b"candidate").unwrap(); std::fs::write(&backup, b"previous").unwrap();
        let mut record = fixture_record(&exe, &backup, &exe);
        record.handover_started = true;
        record.parent_created = record.parent_created.wrapping_add(927);
        std::fs::write(&ledger, serde_json::to_vec(&record).unwrap()).unwrap();
        std::fs::write(&stage, b"unowned stage").unwrap();
        assert_eq!(owned_room_step(&exe, &ledger, &record, release::Version::own()), OwnedRoom::Blocked);
        assert!(artifact_matches(&backup, &record.previous));
        assert_eq!(std::fs::read(&stage).unwrap(), b"unowned stage");
        std::fs::remove_file(&stage).unwrap();
        let mut superseded = record.clone(); superseded.parent_created = superseded.parent_created.wrapping_add(1);
        std::fs::write(&ledger, serde_json::to_vec(&superseded).unwrap()).unwrap();
        assert_eq!(owned_room_step(&exe, &ledger, &record, release::Version::own()), OwnedRoom::Blocked);
        assert!(artifact_matches(&backup, &record.previous));
        std::fs::write(&ledger, serde_json::to_vec(&record).unwrap()).unwrap();
        std::fs::write(&other, b"previous").unwrap();
        let replacement = read_artifact(&other, false).unwrap().1;
        assert_ne!(replacement.file_id, record.previous.file_id);
        assert_eq!(replacement.digest, record.previous.digest);
        std::fs::remove_file(&backup).unwrap(); move_owned(&other, &backup, &replacement).unwrap();
        assert_eq!(owned_room_step(&exe, &ledger, &record, release::Version::own()), OwnedRoom::Blocked);
        assert!(artifact_matches(&backup, &replacement)); assert!(artifact_matches(&exe, &record.candidate));
        for file in [exe, backup, ledger] { std::fs::remove_file(file).unwrap(); }
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn legacy_updater_leftovers_do_not_block_next_owned_transaction() {
        let dir = std::env::temp_dir().join(format!("smooth-legacy-update-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let exe = dir.join("smooth.exe");
        let legacy_old = exe.with_extension("old.exe");
        let legacy_new = exe.with_extension("new.exe");
        std::fs::write(&exe, b"current").unwrap();
        std::fs::write(&legacy_old, b"legacy backup").unwrap();
        std::fs::write(&legacy_new, b"legacy stage").unwrap();
        clean_owned(&exe,&dir.join("ownership.json"),&UpdateArtifacts::default(),release::Version::own());
        assert!(vacant(&old(&exe)) && vacant(&new(&exe)));
        let candidate = write_stage(&new(&exe), b"next").unwrap();
        let original = read_artifact(&exe, false).unwrap().1;
        move_owned(&exe, &old(&exe), &original).unwrap();
        move_owned(&new(&exe), &exe, &candidate).unwrap();
        assert!(artifact_matches(&exe, &candidate) && artifact_matches(&old(&exe), &original), "synthetic expected candidate {:?}, actual {:?}; original {:?}, actual {:?}", candidate, read_artifact(&exe, false).map(|(_, p)| p), original, read_artifact(&old(&exe), false).map(|(_, p)| p));
        assert_eq!(std::fs::read(&legacy_old).unwrap(), b"legacy backup");
        assert_eq!(std::fs::read(&legacy_new).unwrap(), b"legacy stage");
        for file in [exe.clone(), old(&exe), legacy_old, legacy_new] {
            std::fs::remove_file(file).unwrap();
        }
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn handover_is_bound_to_transaction_and_claimed_once() {
        let exe = Path::new(r"C:\synthetic\smooth.exe");
        let pid = std::process::id();
        let created = guard::current_creation().unwrap();
        let v = release::Version(99, 99, 99).to_string();
        let mut record = UpdateArtifacts { executable: path_key(exe),
            previous_version: release::Version::own().to_string(), candidate_version: v.clone(),
            parent_pid: pid, parent_created: created, ..Default::default() };
        assert!(matches_handover(&record, exe, pid, created, &v));
        assert!(!matches_handover(&record, exe, pid.wrapping_add(1), created, &v));
        assert!(!matches_handover(&record, exe, pid, created+1, &v));
        assert!(!matches_handover(&record, exe, pid, created, "99.98.99"));
        let claim = HandoverClaim::lock(&record).unwrap();
        assert!(HandoverClaim::lock(&record).is_none());
        drop(claim);
        record.handover_started = true;
        let saved = serde_json::to_string(&record).unwrap();
        let restored: UpdateArtifacts = serde_json::from_str(&saved).unwrap();
        assert!(!matches_handover(&restored, exe, pid, created, &v));
    }

    #[test]
    fn cleanup_cannot_cross_swap_claim_or_reuse_old_current_observation(){
        let suffix=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir=std::env::temp_dir().join(format!("smooth-swap-cleanup-{}-{suffix}",std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let exe=dir.join("smooth.exe");let backup=old(&exe);let stage=new(&exe);let ledger=dir.join("ownership.json");
        std::fs::write(&exe,b"synthetic previous").unwrap();std::fs::write(&stage,b"synthetic candidate").unwrap();
        let previous=read_artifact(&exe,false).unwrap().1;let candidate=read_artifact(&stage,false).unwrap().1;
        let next=release::Version(99,99,99);
        let record=UpdateArtifacts{executable:path_key(&exe),previous_version:release::Version::own().to_string(),
            candidate_version:next.to_string(),parent_pid:std::process::id(),
            parent_created:guard::current_creation().unwrap().wrapping_add(4919),handover_started:false,manual_rollback:false,previous,candidate};
        let claim=HandoverClaim::lock(&record).unwrap();
        std::fs::write(&ledger,serde_json::to_vec(&record).unwrap()).unwrap();
        // Before and between moves the same transaction claim blocks
        // cleanup even if its earlier observation was the previous image.
        clean_owned(&exe,&ledger,&record,release::Version::own());
        assert!(artifact_matches(&stage,&record.candidate));
        move_owned(&exe,&backup,&record.previous).unwrap();
        assert!(HandoverClaim::lock(&record).is_none());
        clean_owned(&exe,&ledger,&record,release::Version::own());
        assert!(artifact_matches(&backup,&record.previous)&&artifact_matches(&stage,&record.candidate));
        move_owned(&stage,&exe,&record.candidate).unwrap();
        drop(claim);
        clean_owned(&exe,&ledger,&record,release::Version::own());
        assert!(artifact_matches(&backup,&record.previous));
        // Only the exact now-running version and saved unchanged record can
        // remove the owned backup after the claim is released.
        clean_owned(&exe,&ledger,&record,next);
        assert!(vacant(&backup));assert!(artifact_matches(&exe,&record.candidate));
        std::fs::remove_file(&ledger).unwrap();std::fs::remove_file(&exe).unwrap();std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn cleanup_matches_file_objects_not_names_or_even_identical_content() {
        let dir = std::env::temp_dir().join(format!("smooth-owned-fixture-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let exe = dir.join("smooth.exe");
        let backup = old(&exe);
        let stage = new(&exe);
        let other = dir.join("replacement");
        std::fs::write(&exe, b"candidate").unwrap();
        std::fs::write(&backup, b"previous").unwrap();
        std::fs::write(&other, b"previous").unwrap();
        std::fs::write(&stage, b"unknown stage").unwrap();
        let record = fixture_record(&exe, &backup, &exe);
        let ledger=dir.join("ownership.json");
        std::fs::write(&ledger,serde_json::to_vec(&record).unwrap()).unwrap();
        let replacement = read_artifact(&other, false).unwrap().1;
        assert_ne!(replacement.file_id, record.previous.file_id);
        assert_eq!(replacement.digest, record.previous.digest);
        // Exact owned backup not cleaned while current version is unknown.
        clean_owned(&exe,&ledger,&record,release::Version(99,99,99));
        assert!(backup.exists());
        std::fs::remove_file(&backup).unwrap();
        move_owned(&other, &backup, &replacement).unwrap();
        clean_owned(&exe,&ledger,&record,release::Version::own());
        assert_eq!(std::fs::read(&backup).unwrap(), b"previous");
        assert_eq!(std::fs::read(&stage).unwrap(), b"unknown stage");
        assert!(!delete_owned(&backup, &record.previous));
        assert!(move_owned(&backup, &other, &record.previous).is_err(), "must not move an unowned file");
        assert!(delete_owned(&backup, &replacement));
        assert!(vacant(&backup));
        std::fs::write(&backup, b"previous").unwrap();
        let record = fixture_record(&exe, &backup, &exe);
        std::fs::write(&ledger,serde_json::to_vec(&record).unwrap()).unwrap();
        let claim = HandoverClaim::lock(&record).unwrap();
        clean_owned(&exe,&ledger,&record,release::Version::own());
        assert!(backup.exists(), "the handover can still need its backup");
        drop(claim);
        clean_owned(&exe,&ledger,&record,release::Version::own());
        assert!(vacant(&backup));
        assert_eq!(std::fs::read(&stage).unwrap(), b"unknown stage");
        std::fs::remove_file(&ledger).unwrap();
        std::fs::remove_file(&stage).unwrap();
        std::fs::remove_file(&exe).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    fn test_child(script: &str) -> Child {
        let exe = PathBuf::from(std::env::var_os("SystemRoot").expect("Windows directory"))
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        Command::new(exe).args(["-NoProfile", "-NonInteractive", "-Command", script])
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW.0).spawn().unwrap()
    }

    #[test]
    fn owned_version_pipe_is_drained_during_execution_and_bounded() {
        let child = test_child("[Console]::Write('exact version')");
        assert_eq!(capture_bounded(child, 4096, Duration::from_secs(10)).as_deref(), Some(&b"exact version"[..]));
        let at = Instant::now();
        let child = test_child("[Console]::Write(('x' * 65536))");
        assert!(capture_bounded(child, 4096, Duration::from_secs(10)).is_none());
        assert!(at.elapsed() < Duration::from_secs(12));
        let at = Instant::now();
        let child = test_child("Start-Sleep -Seconds 15");
        assert!(capture_bounded(child, 4096, Duration::from_millis(250)).is_none());
        assert!(at.elapsed() < Duration::from_secs(3), "timeout plus bounded child stop");
    }

    #[test]
    #[ignore = "child of the disposable mapped-image fixture; never runs the shell"]
    fn hold_disposable_image() {
        assert_eq!(std::env::var("SMOOTH_QA_HOLD_IMAGE").as_deref(), Ok("1"));
        std::thread::sleep(Duration::from_secs(15));
    }

    #[test]
    fn exact_file_can_be_renamed_while_its_disposable_image_is_running() {
        let dir = std::env::temp_dir().join(format!("smooth-mapped-fixture-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let image = dir.join("smooth.exe");
        let backup = old(&image);
        // A copied Rust test harness runs only the ignored sleep test above,
        // not the actual shell, updater, guard, or user profile.
        std::fs::copy(std::env::current_exe().unwrap(), &image).unwrap();
        let proof = read_artifact(&image, false).unwrap().1;
        let mut child = Command::new(&image)
            .args(["--ignored", "--exact", "update::tests::hold_disposable_image"])
            .env("SMOOTH_QA_HOLD_IMAGE", "1")
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW.0).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let alive = child.try_wait().is_ok_and(|r| r.is_none());
        let moved = move_owned(&image, &backup, &proof);
        let still_alive = child.try_wait().is_ok_and(|r| r.is_none());
        stop_child(&mut child);
        assert!(alive && still_alive, "disposable process was alive throughout rename");
        moved.expect("same exact running image may be renamed");
        assert!(artifact_matches(&backup, &proof) && vacant(&image));
        // A terminated process can keep its image mapped briefly after exit.
        let until=Instant::now()+Duration::from_secs(2);
        while !delete_owned(&backup,&proof){
            assert!(Instant::now()<until && artifact_matches(&backup,&proof));
            std::thread::sleep(Duration::from_millis(25));
        }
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
