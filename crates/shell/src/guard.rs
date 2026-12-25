//! A second, tiny process that waits for the first one to end. However that happens, the
//! Windows taskbar comes back.
use smooth_core::guard_policy::{self as policy, Owner, ParentEnd, ParentIdentity, Recovery, Slot, Token};
use smooth_platform::{taskbar, util};
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::time::{Duration, Instant};
use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::{CompareStringOrdinal, CSTR_EQUAL};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::*;

pub const PANIC: u32 = policy::PANIC;
const RESTORE_WAIT: Duration = Duration::from_secs(2);
const SETTLE_WAIT: Duration = Duration::from_secs(1);
const SETTLE_PAUSE: Duration = Duration::from_millis(750);
pub const START_WAIT: Duration = policy::START_WAIT;
const RETRY_WAIT: Duration = Duration::from_secs(1);
const RECOVERY_BUDGET: Duration = Duration::from_secs(600);
const RESTART_BUDGET: Duration = Duration::from_secs(5);
const DONE: i32 = 0;
const RETRY: i32 = 1;
const BUSY: i32 = 2;
const UNKNOWN: i32 = 3;

fn lease_file() -> std::path::PathBuf { util::data_dir().join("guard-owner.txt") }

pub fn current_token() -> Option<Token> {
    let mut text = String::new();
    std::fs::File::open(lease_file()).ok()?.take(64).read_to_string(&mut text).ok()?;
    Token::parse(&text)
}
pub fn lease_matches(pid: u32, created: u64) -> bool {
    Token::new(pid, created).is_some_and(|token| policy::generation_matches(token, current_token()))
}
fn spawn(how: &str, token: Token) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    // Its own process group, so closing a console does not take it along.
    Command::new(exe).args([how, &token.pid.to_string(), &token.created.to_string()])
        .creation_flags(CREATE_NEW_PROCESS_GROUP.0 | DETACHED_PROCESS.0).spawn().is_ok()
}
/// Register the exact current generation before App takes over any native bar.
/// Do not run a replacement shell if even initial recovery setup failed.
pub fn start() -> bool {
    let Some(token) = current_creation().and_then(|created| Token::new(std::process::id(), created)) else { return false };
    if smooth_core::store::write_atomic(&lease_file(), token.encode().as_bytes()).is_err() { return false; }
    let Some(event) = create_ready_event(token) else { return false; };
    let armed = spawn("--guard", token)
        && unsafe { WaitForSingleObject(event, policy::READY_WAIT.as_millis() as u32) } == WAIT_OBJECT_0;
    unsafe { let _ = CloseHandle(event); }
    armed
}
/// The guard is started by a process that ends at once. That way it belongs to nobody, and
/// "End process tree" in Task Manager does not reach it.
pub fn detach(pid: u32, created: u64) {
    if let Some(token) = Token::new(pid, created).filter(|t| policy::generation_matches(*t, current_token())) {
        let _ = spawn("--watch", token);
    }
}

/// A retained process handle verifies the same image/session, without reopening a reused PID.
fn image(p: HANDLE) -> Option<Vec<u16>> {
    let mut buf = vec![0u16; 32_768];
    let mut n = buf.len() as u32;
    unsafe { QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).ok()?; }
    if n == 0 || n as usize >= buf.len() { return None; }
    buf.truncate(n as usize);
    Some(buf)
}
fn session(pid: u32) -> Option<u32> {
    let mut id = 0;
    unsafe { ProcessIdToSessionId(pid, &mut id).ok()?; }
    Some(id)
}
fn same_image_session(p: HANDLE, pid: u32) -> bool {
    let own = unsafe { GetCurrentProcess() };
    let own_pid = unsafe { GetCurrentProcessId() };
    if unsafe { GetProcessId(p) } != pid || pid == own_pid
        || session(pid).zip(session(own_pid)).is_none_or(|(a, b)| a != b) { return false; }
    let (Some(a), Some(b)) = (image(p), image(own)) else { return false; };
    unsafe { CompareStringOrdinal(&a, &b, true) == CSTR_EQUAL }
}
fn observe_parent(token: Token) -> ParentEnd {
    let Token { pid, created: expected } = token;
    unsafe {
        let p = match OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(p) => p,
            Err(e) if absent_process_error(&e) => return ParentEnd::Gone,
            Err(_) => return ParentEnd::Unverified,
        };
        let observed = creation(p);
        let identity = policy::parent_identity(expected, observed,
            observed == Some(expected) && same_image_session(p, pid));
        let result = match identity {
            ParentIdentity::Gone => ParentEnd::Gone,
            ParentIdentity::Unverified => ParentEnd::Unverified,
            ParentIdentity::Verified => {
                let started = Instant::now();
                match WaitForSingleObject(p, 0) {
                    WAIT_OBJECT_0 => ParentEnd::Gone,
                    WAIT_TIMEOUT if policy::generation_matches(token, current_token()) && signal_ready(token) => {
                        // The parent can only take over once this real watcher has
                        // retained and verified its exact process handle.
                        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
                        if WaitForSingleObject(p, INFINITE) != WAIT_OBJECT_0 { ParentEnd::Unverified } else {
                            let mut code = 0;
                            let code = GetExitCodeProcess(p, &mut code).is_ok().then_some(code);
                            ParentEnd::Exited { code, observed_for: started.elapsed() }
                        }
                    }
                    _ => ParentEnd::Unverified,
                }
            }
        };
        let _ = CloseHandle(p);
        result
    }
}

fn attempt_recovery(token: Token, settle: bool) -> i32 {
    let Ok(exe) = std::env::current_exe() else { return UNKNOWN };
    let mut command = Command::new(exe);
    command.args(["--guard-recover", &token.pid.to_string(), &token.created.to_string()]);
    if settle { command.arg("settle"); }
    let Ok(mut child) = command.creation_flags(CREATE_NO_WINDOW.0).spawn() else { return RETRY };
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.code().unwrap_or(RETRY),
            Ok(None) if started.elapsed() < policy::WORKER_WAIT => std::thread::sleep(Duration::from_millis(50)),
            // Only our own newly spawned, bounded recovery worker may be ended.
            // Never look up or terminate a process by an arbitrary PID.
            _ => {
                if child.kill().is_err() && !matches!(child.try_wait(), Ok(Some(_))) { return UNKNOWN; }
                let until = Instant::now() + policy::WORKER_KILL_GRACE;
                loop {
                    match child.try_wait() {
                        Ok(Some(_)) => return RETRY,
                        Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
                        _ => return UNKNOWN,
                    }
                }
            }
        }
    }
}

/// The watcher never restores against an existing replacement shell. Each recovery attempt
/// independently claims the instance slot, so the check-to-restore race is closed as well.
pub fn watch(pid: u32, created: u64) {
    let Some(token) = Token::new(pid, created).filter(|t| policy::generation_matches(*t, current_token())) else { return };
    let end = observe_parent(token);
    if end == ParentEnd::Unverified || !policy::generation_matches(token, current_token()) { return; }
    let owner = owner_status();
    if owner != Owner::Absent { return; }
    let started = Instant::now();
    // A long-lived crash should restart promptly. Normal exits with an absent
    // Explorer may leave a saved marker for a later bounded recovery attempt.
    let budget = if policy::should_restart(end, owner) { RESTART_BUDGET } else { RECOVERY_BUDGET };
    let mut settle = matches!(end, ParentEnd::Exited { .. });
    loop {
        let owner = owner_status();
        if owner != Owner::Absent || !policy::generation_matches(token, current_token()) { return; }
        let saved = taskbar::hidden();
        if !policy::may_recover(end, owner, saved, settle) || started.elapsed() >= budget { break; }
        if !saved || !taskbar::explorer_bars().is_empty() {
            match attempt_recovery(token, settle) {
                DONE => { settle = false; if !taskbar::hidden() { break; } }
                BUSY | UNKNOWN => return,
                _ => {}
            }
        }
        std::thread::sleep(RETRY_WAIT);
    }
    if policy::generation_matches(token, current_token()) && policy::should_restart(end, owner_status()) {
        // If another copy wins the slot between this check and launch, it
        // quietly leaves instead of invoking the existing copy's Show call.
        let _ = spawn("--guard-restart", token);
    }
}

/// Bounded disposable worker. Holds the SAME instance slot as every normal copy
/// (also compatible with older versions that use mutex existence, not ownership).
/// If Explorer stalls, exit this process with the handle still alive, so the
/// worker cannot queue a later restore after a replacement claims the slot.
/// Already posted Windows messages may still drain in Explorer.
pub fn recover(pid: u32, created: u64, settle: bool) -> i32 {
    let Some(token) = Token::new(pid, created) else { return UNKNOWN };
    let lease = match claim_slot(&name()) {
        Claim::Acquired(lease) => lease,
        Claim::Busy => return BUSY,
        Claim::Unknown => return UNKNOWN,
    };
    // Race-free generation verification AFTER reserving the same slot. A new
    // owner cannot publish another generation until this worker finishes.
    if !policy::generation_matches(token, current_token()) { return UNKNOWN; }
    match policy::recovery(Slot::Acquired, taskbar::hidden(), settle) {
        Recovery::None => return DONE,
        Recovery::Restore => {
            taskbar::give_back(Duration::ZERO);
            if !taskbar::finish(RESTORE_WAIT) { std::process::exit(RETRY); }
            if taskbar::hidden() { return RETRY; }
        }
        Recovery::Settle => {}
    }
    std::thread::sleep(SETTLE_PAUSE);
    if !taskbar::settle_bounded(SETTLE_WAIT) { std::process::exit(RETRY); }
    drop(lease);
    DONE
}

/// Each data folder has its own instance.
fn instance_id() -> u64 {
    util::data_dir().to_string_lossy().to_lowercase().bytes()
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}
fn name() -> HSTRING { HSTRING::from(format!("Local\\SmoothShell-{:016x}", instance_id())) }
fn ready_name(token: Token) -> HSTRING {
    HSTRING::from(format!("Local\\SmoothGuardReady-{:016x}-{}-{}", instance_id(), token.pid, token.created))
}
fn create_ready_event(token: Token) -> Option<HANDLE> {
    unsafe {
        let event = CreateEventW(None, true, false, &ready_name(token)).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(event);
            None
        } else { Some(event) }
    }
}
fn signal_ready(token: Token) -> bool {
    unsafe {
        let Ok(event) = OpenEventW(EVENT_MODIFY_STATE, false, &ready_name(token)) else { return false };
        let signaled = SetEvent(event).is_ok();
        let _ = CloseHandle(event);
        signaled
    }
}
struct InstanceSlot(HANDLE);
impl Drop for InstanceSlot {
    fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } }
}
enum Claim { Acquired(InstanceSlot), Busy, Unknown }
fn claim_slot(name: &HSTRING) -> Claim {
    unsafe {
        let Ok(m) = CreateMutexW(None, false, name) else { return Claim::Unknown };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(m);
            Claim::Busy
        } else { Claim::Acquired(InstanceSlot(m)) }
    }
}
fn owner_status() -> Owner {
    unsafe {
        match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &name()) {
            Ok(m) => { let _ = CloseHandle(m); Owner::Present }
            Err(e) if e.code().0 as u32 == (0x8007_0000 | ERROR_FILE_NOT_FOUND.0) => Owner::Absent,
            Err(_) => Owner::Unknown,
        }
    }
}
/// True only when no previous shell or recovery worker owns this data folder.
pub fn alone() -> bool {
    match claim_slot(&name()) {
        Claim::Acquired(lease) => { std::mem::forget(lease); true }
        _ => false,
    }
}

#[test]
fn private_instance_slot_is_atomic_and_compatible_with_old_existence_check() {
    let id = format!("Local\\SmoothGuardFixture-{}-{}", std::process::id(), current_creation().unwrap());
    let name = HSTRING::from(id);
    let Claim::Acquired(first) = claim_slot(&name) else { panic!("fresh private slot") };
    assert!(matches!(claim_slot(&name), Claim::Busy));
    assert!(unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &name) }
        .map(|h| unsafe { CloseHandle(h) }).is_ok());
    drop(first);
    let Claim::Acquired(second) = claim_slot(&name) else { panic!("slot released") };
    assert!(matches!(claim_slot(&name), Claim::Busy));
    drop(second);
}

#[test]
fn private_generation_event_is_unique_and_signaled_only_for_exact_token() {
    let token = Token::new(std::process::id(), current_creation().unwrap()).unwrap();
    let event = create_ready_event(token).expect("fresh private readiness event");
    assert!(create_ready_event(token).is_none());
    let other = Token::new(token.pid, token.created ^ 1).unwrap();
    assert!(!signal_ready(other));
    assert_eq!(unsafe { WaitForSingleObject(event, 0) }, WAIT_TIMEOUT);
    assert!(signal_ready(token));
    assert_eq!(unsafe { WaitForSingleObject(event, 0) }, WAIT_OBJECT_0);
    unsafe { let _ = CloseHandle(event); }
}

/// The caller's exact creation timestamp guards against PID reuse during
/// handover; it is not a substitute for a verified process handle.
pub fn current_creation() -> Option<u64> {
    creation(unsafe { GetCurrentProcess() })
}
fn creation(p: HANDLE) -> Option<u64> {
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { GetProcessTimes(p, &mut c, &mut e, &mut k, &mut u).ok()?; }
    Some((c.dwHighDateTime as u64) << 32 | c.dwLowDateTime as u64)
}
fn absent_process_error(e: &windows::core::Error) -> bool {
    e.code().0 as u32 == (0x8007_0000 | ERROR_INVALID_PARAMETER.0)
}
/// Wait for a process to end, but not for longer than that. Access denied or
/// another query failure is NOT proof the original process no longer exists.
pub fn ended(pid: u32, time: Duration) -> bool {
    ended_exact(pid, None, time)
}
pub fn ended_exact(pid: u32, expected_creation: Option<u64>, time: Duration) -> bool {
    if pid == 0 { return false; }
    unsafe {
        let access = PROCESS_SYNCHRONIZE | if expected_creation.is_some() { PROCESS_QUERY_LIMITED_INFORMATION } else { Default::default() };
        let p = match OpenProcess(access, false, pid) {
            Ok(handle) => handle,
            Err(e) => return absent_process_error(&e),
        };
        let gone = if let Some(expected) = expected_creation {
            match creation(p) {
                Some(actual) if actual != expected => true, // PID reused: original exited.
                Some(_) => WaitForSingleObject(p, time.as_millis().min(u32::MAX as u128 - 1) as u32) == WAIT_OBJECT_0,
                None => false,
            }
        } else {
            WaitForSingleObject(p, time.as_millis().min(u32::MAX as u128 - 1) as u32) == WAIT_OBJECT_0
        };
        let _ = CloseHandle(p);
        gone
    }
}

#[test]
fn access_denied_is_not_process_exit() {
    let no_pid = windows::core::Error::from_hresult(windows::core::HRESULT(0x80070057u32 as i32));
    let denied = windows::core::Error::from_hresult(windows::core::HRESULT(0x80070005u32 as i32));
    assert!(absent_process_error(&no_pid));
    assert!(!absent_process_error(&denied));
    assert!(!ended(0, Duration::ZERO));
    assert!(!ended_exact(std::process::id(), current_creation(), Duration::ZERO));
}
