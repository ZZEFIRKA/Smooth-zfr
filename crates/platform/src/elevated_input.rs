//! One consented elevated keyboard helper, scoped to its verified medium Smooth parent.
//! No service, tasks, configurable executable, registration, input replay RPC or file RPC.
//! A fixed, local-only pipe and process tokens authenticate BOTH ends before the hook starts.
use crate::{keys, Post};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::SeqCst};
use std::sync::{Arc, mpsc::{sync_channel, SyncSender}};
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::{CompareStringOrdinal, CSTR_EQUAL};
use windows::Win32::Security::*;
use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Pipes::*;
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::{ShellExecuteExW, SHELLEXECUTEINFOW, SEE_MASK_NOCLOSEPROCESS, SEE_MASK_NOASYNC};
use windows::Win32::UI::WindowsAndMessaging::*;

#[path = "elevated_launch_gate.rs"]
mod launch_gate;

pub const HELPER: &str = "--elevated-input-helper";
const STEP: Duration = Duration::from_millis(12);
const CONNECT: Duration = Duration::from_secs(20);
const HEARTBEAT: Duration = Duration::from_millis(500);
const DEAD: Duration = Duration::from_secs(5);
const FOCUS_AGE: Duration = Duration::from_millis(900);
fn input_tick() -> u64 { unsafe { GetTickCount64() } }
/// Use the same Windows uptime clock in both processes. Reading a queued
/// frame, including after sleep, must never start a fresh focus deadline.
fn fresh_press(pressed: u64, now: u64) -> bool {
    now.checked_sub(pressed).is_some_and(|age| age <= FOCUS_AGE.as_millis() as u64)
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy { pub win: bool, pub alone: bool, pub clips: bool, pub notifications: bool, pub sound: bool, pub sound_g: bool }
impl Policy {
    fn bits(self) -> u8 { u8::from(self.win) | u8::from(self.alone) << 1 | u8::from(self.clips) << 2
            | u8::from(self.notifications) << 3 | u8::from(self.sound) << 4 | u8::from(self.sound_g) << 5 }
    fn from_bits(bits: u64) -> Option<Self> {
        (bits <= 63).then_some(Self { win: bits & 1 != 0, alone: bits & 2 != 0, clips: bits & 4 != 0,
            notifications: bits & 8 != 0, sound: bits & 16 != 0, sound_g: bits & 32 != 0 })
    }
    /// Match the discrete actions that the configured hook may replace.
    /// The protocol conveys no arbitrary keyboard input.
    pub fn allows(self, key: keys::Key) -> bool {
        use keys::Key::*;
        match key {
            Win => self.win,
            App(n, _) => self.win && !self.alone && n < 9,
            Quick | Tray | Search => self.win && !self.alone,
            Clips => self.clips,
            Notifications => self.win && !self.alone && self.notifications,
            Sound => self.win && (!self.alone || self.sound_g) && self.sound,
            _ => false,
        }
    }
    fn install(self) {
        keys::WIN_ALONE.store(self.alone, SeqCst);
        keys::CLIPS.store(self.clips, SeqCst);
        keys::NOTIFICATIONS.store(self.notifications, SeqCst);
        keys::SOUND_G.store(self.sound_g, SeqCst);
        keys::SOUND.store(self.sound, SeqCst);
        keys::WIN.store(self.win, SeqCst);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Foreground { hwnd: isize, pid: u32, thread: u32 }
impl Foreground {
    fn describe(hwnd: HWND) -> Option<Self> {
        let mut pid = 0;
        let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        (thread != 0 && pid != 0).then_some(Self { hwnd: crate::util::id(hwnd), pid, thread })
    }
    fn now() -> Option<Self> {
        let hwnd = unsafe { GetForegroundWindow() };
        let observed = Self::describe(hwnd)?;
        (unsafe { GetForegroundWindow() } == hwnd).then_some(observed)
    }
}

fn menu_place() -> Option<(Foreground, isize)> {
    let front = Foreground::now()?;
    let mut point = POINT::default();
    unsafe { GetCursorPos(&mut point).ok()?; }
    let monitor = crate::util::monitor_at(point.x, point.y);
    (monitor != 0 && Foreground::now() == Some(front)).then_some((front, monitor))
}

/// Physical source metadata accompanies only the existing fixed key event.
/// The medium UI rechecks it, rather than assigning a queued key to whichever
/// app happens to be foreground when the message finally arrives.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeyReceipt {
    key: keys::Key,
    origin: (Foreground, isize),
    pressed: u64,
}
impl KeyReceipt {
    fn arrived(key: keys::Key, front: Foreground, monitor: isize, pressed: u64) -> Self {
        Self { key, origin: (front, monitor), pressed }
    }
    fn matches(self, now: u64, place: Option<(Foreground, isize)>, handoff: Option<(Foreground, Foreground)>) -> bool {
        fresh_press(self.pressed, now)
            && place.is_some_and(|(front, monitor)| (!opens_menu(self.key) || monitor == self.origin.1)
                && (front == self.origin.0 || handoff == Some((front, self.origin.0))))
    }
    /// Only the original foreground, or the already-open exact Smooth panel
    /// that borrowed it, may handle this key. The latter preserves rapid taps
    /// when the first physical tap has just opened that panel.
    pub fn current(self, owned_handoff: Option<(isize, isize)>) -> Option<(keys::Key, isize)> {
        let place = menu_place();
        let handoff = owned_handoff.and_then(|(holder, from)| {
            let current = place?.0;
            if current.hwnd != holder || current.pid != std::process::id() || from != self.origin.0.hwnd {
                return None;
            }
            Some((current, Foreground::describe(crate::util::hwnd(from))?))
        });
        if !self.matches(input_tick(), place, handoff) { return None; }
        let latest = menu_place();
        self.matches(input_tick(), latest, handoff).then_some((self.key, self.origin.1))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event { Ready, Denied, Closing, Closed, AutoUnsent, Key(KeyReceipt) }

#[derive(Clone, Copy, Debug, PartialEq)]
enum Frame { Authorize, Ready, Policy(Policy), Heartbeat, Stop, Focus(isize), Key(keys::Key, Foreground, isize, u64) }
// The parent and helper run the same verified executable. Only the existing
// key operation carries origin metadata; all other frame tails must be zero.
const LEN: usize = 44;
const HEADER: [u8; 3] = [b'S', b'I', 3];
impl Frame {
    fn encode(self) -> Option<[u8; LEN]> {
        let mut out = [0u8; LEN];
        let (op, data) = match self {
            Self::Authorize => (1, 0),
            Self::Ready => (2, 0),
            Self::Policy(p) => (3, p.bits() as u64),
            Self::Heartbeat => (4, 0),
            Self::Stop => (5, 0),
            Self::Focus(h) if h > 0 => (6, h as u64),
            Self::Key(k, front, monitor, pressed) if front.hwnd != 0 && front.pid != 0 && front.thread != 0 && monitor != 0 => {
                out[12..20].copy_from_slice(&(front.hwnd as i64).to_le_bytes());
                out[20..24].copy_from_slice(&front.pid.to_le_bytes());
                out[24..28].copy_from_slice(&front.thread.to_le_bytes());
                out[28..36].copy_from_slice(&(monitor as i64).to_le_bytes());
                out[36..44].copy_from_slice(&pressed.to_le_bytes());
                (7, key_code(k)?)
            }
            _ => return None,
        };
        out[..3].copy_from_slice(&HEADER);
        out[3] = op;
        out[4..12].copy_from_slice(&data.to_le_bytes());
        Some(out)
    }
    fn decode(bytes: [u8; LEN]) -> Option<Self> {
        if bytes[..3] != HEADER { return None; }
        let n = u64::from_le_bytes(bytes[4..12].try_into().ok()?);
        if bytes[3] == 7 {
            let hwnd = isize::try_from(i64::from_le_bytes(bytes[12..20].try_into().ok()?)).ok()?;
            let pid = u32::from_le_bytes(bytes[20..24].try_into().ok()?);
            let thread = u32::from_le_bytes(bytes[24..28].try_into().ok()?);
            let monitor = isize::try_from(i64::from_le_bytes(bytes[28..36].try_into().ok()?)).ok()?;
            if hwnd == 0 || pid == 0 || thread == 0 || monitor == 0 { return None; }
            let pressed = u64::from_le_bytes(bytes[36..44].try_into().ok()?);
            return Some(Self::Key(code_key(n)?, Foreground { hwnd, pid, thread }, monitor, pressed));
        }
        if bytes[12..].iter().any(|b| *b != 0) { return None; }
        Some(match (bytes[3], n) {
            (1, 0) => Self::Authorize, (2, 0) => Self::Ready,
            (3, n) => Self::Policy(Policy::from_bits(n)?), (4, 0) => Self::Heartbeat,
            (5, 0) => Self::Stop, (6, n) if n != 0 && n <= isize::MAX as u64 => Self::Focus(n as isize),
            _ => return None,
        })
    }
}
fn key_code(k: keys::Key) -> Option<u64> {
    use keys::Key::*;
    Some(match k {
        Win => 1, Quick => 2, Tray => 3, Search => 4, Clips => 5, Notifications => 6, Sound => 7,
        App(n, new) if n < 9 => 16 + n as u64 + if new { 16 } else { 0 },
        _ => return None,
    })
}
fn code_key(n: u64) -> Option<keys::Key> {
    use keys::Key::*;
    Some(match n {
        1 => Win, 2 => Quick, 3 => Tray, 4 => Search, 5 => Clips, 6 => Notifications, 7 => Sound,
        16..=24 => App((n - 16) as usize, false), 32..=40 => App((n - 32) as usize, true),
        _ => return None,
    })
}

#[test]
fn local_system_tools_key_has_no_elevated_wire_representation(){
    let key=keys::Key::SystemTools(keys::SystemToolsEvent{hwnd:1,pid:2,at:3,monitor:4,revision:5});
    assert!(key_code(key).is_none());
    assert!(!Policy{win:true,..Policy::default()}.allows(key));
}

struct Handle(HANDLE);
impl Handle {
    fn new(h: HANDLE) -> Option<Self> { (!h.is_invalid()).then_some(Self(h)) }
    fn alive(&self) -> bool { unsafe { WaitForSingleObject(self.0, 0) == WAIT_TIMEOUT } }
}
impl Drop for Handle { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }
fn winerr(e: &windows::core::Error, win32: WIN32_ERROR) -> bool {
    e.code().0 as u32 == (0x8007_0000 | win32.0)
}

fn process(pid: u32) -> Option<Handle> {
    Handle::new(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, pid) }.ok()?)
}
fn token(p: HANDLE) -> Option<Handle> {
    let mut h = HANDLE::default();
    unsafe { OpenProcessToken(p, TOKEN_QUERY, &mut h).ok()?; }
    Handle::new(h)
}
/// Aligned storage, preserving the TOKEN_USER's SID pointer into this allocation.
struct User(Vec<usize>);
impl User {
    fn of(p: HANDLE) -> Option<Self> {
        let t = token(p)?;
        let mut n = 0;
        unsafe {
            let _ = GetTokenInformation(t.0, TokenUser, None, 0, &mut n);
            if n < size_of::<TOKEN_USER>() as u32 || n > 16_384 { return None; }
            let mut words = vec![0usize; (n as usize).div_ceil(size_of::<usize>())];
            GetTokenInformation(t.0, TokenUser, Some(words.as_mut_ptr().cast()), n, &mut n).ok()?;
            let user = Self(words);
            IsValidSid(user.sid()).as_bool().then_some(user)
        }
    }
    fn sid(&self) -> PSID { unsafe { (*self.0.as_ptr().cast::<TOKEN_USER>()).User.Sid } }
}
fn elevated(p: HANDLE) -> Option<bool> {
    let t = token(p)?;
    let mut e = TOKEN_ELEVATION::default();
    let mut n = 0;
    unsafe {
        GetTokenInformation(t.0, TokenElevation, Some((&mut e as *mut TOKEN_ELEVATION).cast()), size_of::<TOKEN_ELEVATION>() as u32, &mut n).ok()?;
    }
    Some(e.TokenIsElevated != 0)
}
fn integrity(p: HANDLE) -> Option<u32> {
    let t = token(p)?;
    let mut n = 0;
    unsafe {
        let _ = GetTokenInformation(t.0, TokenIntegrityLevel, None, 0, &mut n);
        if n < size_of::<TOKEN_MANDATORY_LABEL>() as u32 || n > 16_384 { return None; }
        let mut buf = vec![0usize; (n as usize).div_ceil(size_of::<usize>())];
        GetTokenInformation(t.0, TokenIntegrityLevel, Some(buf.as_mut_ptr().cast()), n, &mut n).ok()?;
        let sid = (*buf.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        if !IsValidSid(sid).as_bool() { return None; }
        let count = *GetSidSubAuthorityCount(sid);
        if count == 0 { return None; }
        Some(*GetSidSubAuthority(sid, count as u32 - 1))
    }
}
fn level_matches(p: HANDLE, high: bool) -> bool {
    elevated(p) == Some(high) && integrity(p).is_some_and(|rid| {
        if high { (0x3000..0x4000).contains(&rid) } else { (0x2000..0x3000).contains(&rid) }
    })
}
/// Native editor shortcuts and executable-update operations may only
/// originate in the normal medium-integrity UI, never the elevated helper.
pub fn medium_process() -> bool {
    level_matches(unsafe { GetCurrentProcess() }, false)
}

/// Optional local notification sound: only an actual medium-integrity
/// foreground in the same interactive session can authorize the cue.
pub(crate) fn medium_feedback_peer(pid:u32)->bool{
    if pid==0||!medium_process(){return false;}
    let Some(target)=session(pid) else{return false;};
    if session(unsafe{GetCurrentProcessId()})!=Some(target){return false;}
    let Ok(raw)= (unsafe{OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,false,pid)}) else{return false;};
    let Some(p)=Handle::new(raw) else{return false;};
    level_matches(p.0,false)
}

/// The normal UI can submit an explicitly requested native keyboard shortcut
/// only to a verified same-session, equal/lower-integrity foreground process.
/// Unknown or elevated targets require a real pointer focus handoff first.
pub fn medium_can_send_to(pid: u32) -> bool {
    if pid == 0 || !medium_process() { return false; }
    let me = unsafe { GetCurrentProcessId() };
    if pid == me { return true; }
    let target_session = session(pid);
    if target_session.is_none() || target_session != session(me) { return false; }
    let Ok(raw) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else { return false };
    let Some(p) = Handle::new(raw) else { return false };
    let ours = integrity(unsafe { GetCurrentProcess() });
    integrity(p.0).zip(ours).is_some_and(|(target, current)| target <= current)
}

fn image(p: HANDLE) -> Option<Vec<u16>> {
    let mut path = vec![0u16; 32_768];
    let mut n = path.len() as u32;
    unsafe { QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut n).ok()?; }
    if n == 0 || n as usize >= path.len() { return None; }
    path.truncate(n as usize);
    Some(path)
}
fn created(p: HANDLE) -> Option<u64> {
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { GetProcessTimes(p, &mut c, &mut e, &mut k, &mut u).ok()?; }
    Some((c.dwHighDateTime as u64) << 32 | c.dwLowDateTime as u64)
}
fn session(pid: u32) -> Option<u32> {
    let mut s = 0;
    unsafe { ProcessIdToSessionId(pid, &mut s).ok()?; }
    Some(s)
}
/// An unknown read is a transient permission/availability result, not a
/// permanent answer. The worker independently requires medium integrity.
fn own_medium_status() -> Option<bool> {
    let own = unsafe { GetCurrentProcess() };
    if elevated(own)? { return Some(false); }
    integrity(own).map(|rid| (0x2000..0x3000).contains(&rid))
}
pub fn ui_may_request() -> bool {
    static OWN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    launch_gate::authoritative(&OWN, own_medium_status) == Some(true)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct LaunchOrigin { hwnd: isize, birth: crate::wins::WindowBirth }
impl LaunchOrigin {
    fn capture(hwnd: isize) -> Option<Self> {
        if hwnd == 0 || crate::wins::foreground() != hwnd { return None; }
        let birth = crate::wins::WindowBirth::capture(hwnd)?;
        (crate::wins::foreground() == hwnd).then_some(Self { hwnd, birth })
    }
    fn current(self) -> bool {
        crate::wins::foreground() == self.hwnd && self.birth.live() && crate::wins::foreground() == self.hwnd
    }
    fn elevation(self) -> Option<bool> {
        if !self.current() { return None; }
        let pid = self.birth.pid();
        let own = unsafe { GetCurrentProcessId() };
        if session(pid).zip(session(own)).is_none_or(|(a, b)| a != b) { return None; }
        let p = process(pid)?;
        if !p.alive() || unsafe { GetProcessId(p.0) } != pid { return None; }
        let value = elevated(p.0)?;
        (p.alive() && self.current()).then_some(value)
    }
}

/// A blocked key is only a wake; its PID may narrow the current candidate
/// but never supplies identity, integrity, or a fresh foreground grant.
#[derive(Default)]
pub struct ForegroundProbe(launch_gate::Probe<LaunchOrigin>);
impl ForegroundProbe {
    pub fn observe(&mut self, hwnd: isize, blocked_pid: Option<u32>) -> Option<AutoLaunch> {
        let observed = Instant::now();
        if !self.0.due(observed) { return None; }
        let origin = LaunchOrigin::capture(hwnd)?;
        if blocked_pid.is_some_and(|pid| pid != origin.birth.pid()) || self.0.known_non_elevated(&origin) { return None; }
        let elevated = origin.elevation();
        self.0.observe(origin, elevated);
        (elevated == Some(true) && launch_gate::fresh(observed, Instant::now())).then_some(AutoLaunch { origin, observed })
    }
}

/// Private fields prevent constructing a receipt from a supplied PID or
/// extending its lease after enqueuing the existing Windows consent request.
pub struct AutoLaunch { origin: LaunchOrigin, observed: Instant }
impl AutoLaunch {
    fn current(&self) -> bool {
        launch_gate::fresh(self.observed, Instant::now()) && self.origin.elevation() == Some(true)
            && launch_gate::fresh(self.observed, Instant::now())
    }
}

fn peer_matches(peer: &Handle, pid: u32, high: bool) -> bool {
    // Use process HANDLE, not a caller-selected executable path or a process-name heuristic.
    let own = unsafe { GetCurrentProcess() };
    let own_pid = unsafe { GetCurrentProcessId() };
    if pid == 0 || pid == own_pid || !peer.alive() || unsafe { GetProcessId(peer.0) } != pid { return false; }
    if session(pid).zip(session(own_pid)).is_none_or(|(a,b)| a != b) || !level_matches(peer.0, high) { return false; }
    let (Some(me), Some(them)) = (User::of(own), User::of(peer.0)) else { return false };
    if unsafe { EqualSid(me.sid(), them.sid()) }.is_err() { return false; }
    let (Some(a), Some(b)) = (image(own), image(peer.0)) else { return false };
    unsafe { CompareStringOrdinal(&a, &b, true) == CSTR_EQUAL }
}

fn valid_nonce(n: &str) -> bool { n.len() == 32 && n.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) }
fn nonce() -> Option<String> {
    let mut b = [0u8; 16];
    let r = unsafe { BCryptGenRandom(None, &mut b, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    (r.0 >= 0).then(|| b.iter().map(|v| format!("{v:02x}")).collect())
}
fn pipe_name(pid: u32, nonce: &str) -> Vec<u16> {
    format!(r"\\.\pipe\Smooth-zfr-input-{pid}-{nonce}").encode_utf16().chain([0]).collect()
}

fn server(name: &[u16]) -> Option<Handle> {
    // A non-inheritable, one-instance DACL explicitly limited to this user and SYSTEM.
    // The unguessable pipe is not authentication on its own: both ends also verify kernel PIDs.
    unsafe {
        let user = User::of(GetCurrentProcess())?;
        let mut system = [0usize; 16];
        let mut n = size_of_val(&system) as u32;
        let system_sid = PSID(system.as_mut_ptr().cast());
        CreateWellKnownSid(WinLocalSystemSid, None, Some(system_sid), &mut n).ok()?;
        let mut buf = [0usize; 64];
        let acl = buf.as_mut_ptr().cast::<ACL>();
        InitializeAcl(acl, size_of_val(&buf) as u32, ACL_REVISION).ok()?;
        let access = FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0;
        AddAccessAllowedAce(acl, ACL_REVISION, access, user.sid()).ok()?;
        AddAccessAllowedAce(acl, ACL_REVISION, access, system_sid).ok()?;
        let mut sd = SECURITY_DESCRIPTOR::default();
        let sd_ptr = PSECURITY_DESCRIPTOR((&mut sd as *mut SECURITY_DESCRIPTOR).cast());
        InitializeSecurityDescriptor(sd_ptr, 1).ok()?;
        SetSecurityDescriptorDacl(sd_ptr, true, Some(acl), false).ok()?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd_ptr.0,
            bInheritHandle: false.into(),
        };
        Handle::new(CreateNamedPipeW(PCWSTR(name.as_ptr()),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1, 1024, 1024, 1000, Some(&sa)))
    }
}
fn connect_client(name: &[u16], parent: &Handle, parent_pid: u32) -> Option<Handle> {
    let deadline = Instant::now() + CONNECT;
    while parent.alive() && Instant::now() < deadline {
        // NEVER let a malicious pipe server impersonate the elevated client before
        // GetNamedPipeServerProcessId verifies who created the pipe.
        let opened = unsafe { CreateFileW(PCWSTR(name.as_ptr()), GENERIC_READ.0 | GENERIC_WRITE.0,
            FILE_SHARE_MODE(0), None, OPEN_EXISTING, SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS, None) };
        if let Ok(h) = opened {
            let pipe = Handle::new(h)?;
            let mut pid = 0;
            unsafe {
                GetNamedPipeServerProcessId(pipe.0, &mut pid).ok()?;
                if pid != parent_pid || !peer_matches(parent, pid, false) { return None; }
                SetNamedPipeHandleState(pipe.0, Some(&(PIPE_NOWAIT | PIPE_READMODE_MESSAGE)), None, None).ok()?;
            }
            return Some(pipe);
        }
        std::thread::sleep(STEP);
    }
    None
}
fn accept(pipe: &Handle, stopped: &AtomicBool, child: &Handle, expected: u32) -> bool {
    let end = Instant::now() + CONNECT;
    while !stopped.load(SeqCst) && child.alive() && Instant::now() < end {
        let r = unsafe { ConnectNamedPipe(pipe.0, None) };
        if r.is_ok() || r.as_ref().is_err_and(|e| winerr(e, ERROR_PIPE_CONNECTED)) {
            let mut pid = 0;
            if unsafe { GetNamedPipeClientProcessId(pipe.0, &mut pid) }.is_ok() {
                return pid == expected && peer_matches(child, pid, true);
            }
        } else if r.as_ref().is_err_and(|e| !winerr(e, ERROR_PIPE_LISTENING)) { return false; }
        std::thread::sleep(STEP);
    }
    false
}

fn write(pipe: &Handle, frame: Frame) -> bool {
    let Some(bytes) = frame.encode() else { return false };
    let mut n = 0;
    unsafe { WriteFile(pipe.0, Some(&bytes), Some(&mut n), None) }.is_ok() && n as usize == LEN
}
/// Message mode means short/oversize/invalid frames close the channel rather than
/// being spliced together. Nonblocking reads and writes keep both workers bounded.
fn read(pipe: &Handle) -> Result<Option<Frame>, ()> {
    let mut bytes = [0u8; LEN];
    let mut n = 0;
    match unsafe { ReadFile(pipe.0, Some(&mut bytes), Some(&mut n), None) } {
        Ok(()) if n as usize == LEN => Frame::decode(bytes).map(Some).ok_or(()),
        Err(e) if winerr(&e, ERROR_NO_DATA) => Ok(None),
        _ => Err(()),
    }
}
fn handshake(pipe: &Handle, alive: impl Fn() -> bool, expected: Frame) -> bool {
    let deadline = Instant::now() + CONNECT;
    while alive() && Instant::now() < deadline {
        match read(pipe) {
            Ok(Some(f)) => return f == expected,
            Ok(None) => std::thread::sleep(STEP),
            Err(()) => return false,
        }
    }
    false
}

#[derive(Clone, Copy)]
struct PendingFocus { hwnd: isize, at: Instant, key: keys::Key }
impl PendingFocus {
    fn allowed(self, now: Instant, policy: Policy) -> bool {
        self.hwnd > 0 && now.saturating_duration_since(self.at) <= FOCUS_AGE
            && opens_menu(self.key) && policy.allows(self.key)
    }
}

struct Shared {
    stopped: AtomicBool,
    ready: AtomicBool,
    policy: AtomicU8,
    focus: SyncSender<PendingFocus>,
    auto_launch: launch_gate::Launch,
}
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// Remains true until the verified elevated helper process has actually exited.
pub fn broker_active() -> bool { ACTIVE.load(SeqCst) }
struct Active;
impl Drop for Active { fn drop(&mut self) { ACTIVE.store(false, SeqCst); } }

pub struct Broker { shared: Arc<Shared> }
impl Broker {
    /// Request elevation only when the medium UI explicitly chooses to. The one worker
    /// may wait on the normal UAC dialog, but the UI never waits and never prompts in a loop.
    pub fn request(auto: Option<AutoLaunch>, post: Post<Event>) -> Option<Self> {
        if ACTIVE.swap(true, SeqCst) { return None; }
        let active = Active;
        let (focus, rx) = sync_channel(8);
        let shared = Arc::new(Shared { stopped: AtomicBool::new(false), ready: AtomicBool::new(false),
            policy: AtomicU8::new(0), focus, auto_launch: launch_gate::Launch::default() });
        let s = shared.clone();
        let worker = std::thread::Builder::new().name("elevated input broker".into()).spawn(move || {
            let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
            let terminal = parent_worker(&s, auto, &rx, &post);
            s.ready.store(false, SeqCst);
            if com { unsafe { CoUninitialize(); } }
            drop(active);
            // Even an explicit opt-out must tell the UI when it can resume its medium hook.
            post(if terminal != Event::AutoUnsent && s.stopped.load(SeqCst) { Event::Closed } else { terminal });
        });
        worker.ok()?;
        Some(Self { shared })
    }
    /// Revoke an automatic prompt which has not crossed the native-call boundary.
    /// Manual Settings requests and already running helpers are not changed.
    pub fn cancel_unsubmitted_auto(&self) { self.shared.auto_launch.revoke(); }
    pub fn policy(&self, policy: Policy) { self.shared.policy.store(policy.bits(), SeqCst); }
    /// No external HWND is ever focused by the helper. This is merely a request; the
    /// elevated endpoint requires recent physical menu-key evidence and verifies the HWND.
    pub fn focus_own(&self, hwnd: isize, key: keys::Key) {
        let at = Instant::now();
        let request = PendingFocus { hwnd, at, key };
        if self.shared.ready.load(SeqCst) && !self.shared.stopped.load(SeqCst)
            && Policy::from_bits(self.shared.policy.load(SeqCst) as u64).is_some_and(|p| request.allowed(at, p)) {
            let _ = self.shared.focus.try_send(request);
        }
    }
}
impl Drop for Broker {
    fn drop(&mut self) {
        self.cancel_unsubmitted_auto();
        self.shared.stopped.store(true, SeqCst);
    }
}

fn runas(parent_pid: u32, parent_created: u64, nonce: &str, s: &Shared, auto: Option<&AutoLaunch>) -> Result<(Handle, Handle), Event> {
    let Some(mut exe) = image(unsafe { GetCurrentProcess() }) else { return Err(Event::Closed) };
    exe.push(0);
    // Keep the actual executable open without share-write or share-delete during the
    // UAC prompt/launch. This closes the common concurrent same-path replacement race.
    // No caller-selected executable and no path write are permitted.
    let Some(image_lock) = (unsafe { CreateFileW(PCWSTR(exe.as_ptr()), GENERIC_READ.0, FILE_SHARE_READ,
        None, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, None) }).ok().and_then(Handle::new) else { return Err(Event::Closed) };
    let args: Vec<u16> = format!("{HELPER} {parent_pid} {parent_created} {nonce}").encode_utf16().chain([0]).collect();
    let mut i = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"), lpFile: PCWSTR(exe.as_ptr()), lpParameters: PCWSTR(args.as_ptr()),
        nShow: SW_HIDE.0, ..Default::default()
    };
    if let Some(receipt) = auto {
        // The image/arguments are ready. Check the original foreground and
        // live token after that work, not only when the UI queued the request.
        if !s.auto_launch.pending() || !receipt.current() || !s.auto_launch.submit() {
            return Err(Event::AutoUnsent);
        }
    }
    if let Err(e) = unsafe { ShellExecuteExW(&mut i) } {
        return Err(if winerr(&e, ERROR_CANCELLED) { Event::Denied } else { Event::Closed });
    }
    Handle::new(i.hProcess).map(|child| (child, image_lock)).ok_or(Event::Closed)
}
fn parent_worker(s: &Shared, auto: Option<AutoLaunch>, rx: &std::sync::mpsc::Receiver<PendingFocus>, post: &Post<Event>) -> Event {
    let pid = unsafe { GetCurrentProcessId() };
    let medium = own_medium_status();
    if auto.is_some() && (!s.auto_launch.pending() || medium.is_none() || s.stopped.load(SeqCst)) {
        return Event::AutoUnsent;
    }
    if medium != Some(true) || s.stopped.load(SeqCst) { return Event::Closed; }
    let Some(nonce) = nonce() else { return Event::Closed };
    let Some(pipe) = server(&pipe_name(pid, &nonce)) else { return Event::Closed };
    let Some(parent_created) = created(unsafe { GetCurrentProcess() }) else { return Event::Closed };
    let (child, image_lock) = match runas(pid, parent_created, &nonce, s, auto.as_ref()) { Ok(p) => p, Err(e) => return e };
    let outcome = parent_session(&pipe, &child, image_lock, s, rx, post);
    // Close the channel first, then confirm the actual elevated process has exited (its
    // keyboard hook is uninstalled by Windows at process termination). Never tell the
    // medium GUI it can own Win again while that hook may still run.
    s.ready.store(false, SeqCst);
    drop(pipe);
    if unsafe { WaitForSingleObject(child.0, (DEAD + Duration::from_secs(3)).as_millis() as u32) } != WAIT_OBJECT_0 {
        post(Event::Closing);
        // A hung elevated process is NOT safe to replace. Wait on this worker only;
        // never force termination, resurrect a second high hook or block the UI.
        while unsafe { WaitForSingleObject(child.0, 1000) } != WAIT_OBJECT_0 {
            std::thread::sleep(STEP);
        }
    }
    outcome
}
fn parent_session(pipe: &Handle, child: &Handle, image_lock: Handle, s: &Shared,
    rx: &std::sync::mpsc::Receiver<PendingFocus>, post: &Post<Event>) -> Event {
    let child_pid = unsafe { GetProcessId(child.0) };
    let alive = || !s.stopped.load(SeqCst) && child.alive();
    if !accept(&pipe, &s.stopped, &child, child_pid) || !write(&pipe, Frame::Authorize)
        || !handshake(&pipe, alive, Frame::Ready) { return Event::Closed; }
    // A running authenticated helper now has its image loaded; don't obstruct normal updates.
    drop(image_lock);
    s.ready.store(true, SeqCst);
    post(Event::Ready);
    let (mut sent, mut heard) = (Instant::now(), Instant::now());
    let mut previous = 0xff;
    while alive() && heard.elapsed() < DEAD {
        // Read a bounded burst, never starve outgoing policy changes/stop.
        for _ in 0..32 {
            match read(&pipe) {
                Ok(Some(Frame::Key(k, front, monitor, pressed))) => {
                    heard = Instant::now();
                    // A policy may be revoked while an authenticated frame is
                    // in flight. Its physical deadline and current policy must
                    // still hold; the UI rechecks again before dispatch.
                    if fresh_press(pressed, input_tick())
                        && Policy::from_bits(s.policy.load(SeqCst) as u64).is_some_and(|p| p.allows(k)) {
                        post(Event::Key(KeyReceipt::arrived(k, front, monitor, pressed)));
                    }
                }
                Ok(Some(Frame::Heartbeat)) => heard = Instant::now(),
                Ok(None) => break,
                _ => return Event::Closed,
            }
        }
        let policy = s.policy.load(SeqCst);
        if policy != previous {
            if !write(&pipe, Frame::Policy(Policy::from_bits(policy as u64).unwrap_or_default())) { break; }
            previous = policy;
            sent = Instant::now();
        } else if sent.elapsed() >= HEARTBEAT {
            if !write(&pipe, Frame::Heartbeat) { break; }
            sent = Instant::now();
        }
        while let Ok(request) = rx.try_recv() {
            if !alive() { return Event::Closed; }
            if Policy::from_bits(s.policy.load(SeqCst) as u64).is_some_and(|p| request.allowed(Instant::now(), p))
                && !write(&pipe, Frame::Focus(request.hwnd)) { return Event::Closed; }
        }
        std::thread::sleep(STEP);
    }
    // Best effort only. Disconnect, parent/worker death or lost heartbeat also shuts down.
    let _ = write(&pipe, Frame::Stop);
    Event::Closed
}

#[derive(Clone, Copy)]
struct Physical { key: keys::Key, pressed: u64, foreground: Foreground, monitor: isize }
fn opens_menu(k: keys::Key) -> bool { matches!(k, keys::Key::Win | keys::Key::Search | keys::Key::Clips | keys::Key::Quick | keys::Key::Tray | keys::Key::Notifications | keys::Key::Sound) }
#[derive(Default)]
struct FocusGrant(Option<Physical>);
impl FocusGrant {
    fn observe(&mut self, physical: Physical, policy: Policy) {
        self.0 = (opens_menu(physical.key) && policy.allows(physical.key)).then_some(physical);
    }
    /// A revoked capability may not leave an unused focus grant behind.
    /// Preserve bare-Win grants when only the combinations/game policy changes.
    fn revoke_disallowed(&mut self, policy: Policy) {
        if self.0.is_some_and(|p| !policy.allows(p.key)) { self.0 = None; }
    }
    fn claim(&mut self, now: u64, current: Option<Foreground>, own_foreground: bool, target_valid: bool) -> bool {
        self.0.take().is_some_and(|request|
            fresh_press(request.pressed, now) && target_valid
                && current.is_some_and(|front| front == request.foreground || own_foreground))
    }
}
fn input_window(parent_pid: u32, target: HWND) -> bool {
    unsafe {
        if target.is_invalid() || !IsWindow(Some(target)).as_bool() || !IsWindowVisible(target).as_bool()
            || GetAncestor(target, GA_ROOT) != target { return false; }
        let mut actual = 0;
        GetWindowThreadProcessId(target, Some(&mut actual));
        if actual != parent_pid { return false; }
        let mut class = [0u16; 64];
        let n = GetClassNameW(target, &mut class);
        if n <= 0 || class[..n as usize] != "SmoothShell".encode_utf16().collect::<Vec<_>>() { return false; }
        let style = WINDOW_EX_STYLE(GetWindowLongW(target, GWL_EXSTYLE) as u32);
        style.contains(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) && !style.contains(WS_EX_TRANSPARENT)
    }
}
fn focus_parent(parent: &Handle, parent_pid: u32, grant: &mut FocusGrant, h: isize) {
    let hwnd = crate::util::hwnd(h);
    let front = Foreground::now();
    let own = front.is_some_and(|f| f.pid == parent_pid && input_window(parent_pid, crate::util::hwnd(f.hwnd)));
    use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONULL};
    let physical = grant.0;
    let valid = || parent.alive() && input_window(parent_pid, hwnd) && physical.is_some_and(|p|
        (unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) }).0 as isize == p.monitor
            && fresh_press(p.pressed, input_tick()));
    if grant.claim(input_tick(), front, own, valid()) {
        // Recheck the *holder* as well as the target after any Win32 queries.
        // Another app becoming foreground retires this one-shot handoff.
        let current = || valid() && Foreground::now() == front && physical.is_some_and(|p| fresh_press(p.pressed, input_tick()));
        if current() {
            unsafe { let _ = AllowSetForegroundWindow(parent_pid); }
            if current() { unsafe { let _ = SetForegroundWindow(hwnd); } }
        }
    }
}

/// CLI entry point: args AFTER the exact helper switch, never arbitrary file or command.
pub fn helper(args: &[String]) {
    let [parent, parent_created, nonce] = args else { return };
    let Ok(pid) = parent.parse::<u32>() else { return; };
    let Ok(expected_created) = parent_created.parse::<u64>() else { return; };
    if !valid_nonce(nonce) || parent != &pid.to_string() || parent_created != &expected_created.to_string() || pid == 0 || expected_created == 0 ||
        !level_matches(unsafe { GetCurrentProcess() }, true) { return; }
    let Some(parent) = process(pid) else { return };
    if created(parent.0) != Some(expected_created) || !peer_matches(&parent, pid, false) { return; }
    let Some(pipe) = connect_client(&pipe_name(pid, nonce), &parent, pid) else { return };
    // The server sends this only after verifying the PID of the UAC-launched process.
    if !handshake(&pipe, || parent.alive(), Frame::Authorize) { return; }
    let (tx, rx) = sync_channel::<Physical>(32);
    let post = Arc::new(move |key| {
        if key_code(key).is_some() {
            if let Some((foreground, monitor)) = menu_place() {
                let _ = tx.try_send(Physical { key, pressed: input_tick(), foreground, monitor });
            }
        }
    });
    if !keys::start_elevated(post) {
        keys::stop();
        return;
    }
    // Even on malformed messages or broken pipes, release the hook and every flag.
    struct Stop;
    impl Drop for Stop {
        fn drop(&mut self) { Policy::default().install(); keys::stop(); }
    }
    let _stop = Stop;
    if !write(&pipe, Frame::Ready) { return; }
    let (mut heard, mut sent) = (Instant::now(), Instant::now());
    let mut grant = FocusGrant::default();
    let mut policy = Policy::default();
    while parent.alive() && heard.elapsed() < DEAD {
        for _ in 0..32 {
            match read(&pipe) {
                Ok(Some(Frame::Policy(next))) => {
                    grant.revoke_disallowed(next);
                    policy = next;
                    policy.install();
                    heard = Instant::now();
                }
                Ok(Some(Frame::Heartbeat)) => heard = Instant::now(),
                Ok(Some(Frame::Focus(h))) => { focus_parent(&parent, pid, &mut grant, h); heard = Instant::now(); }
                Ok(Some(Frame::Stop)) | Err(()) => return,
                Ok(None) => break,
                _ => return,
            }
        }
        for _ in 0..32 {
            let Ok(physical) = rx.try_recv() else { break };
            if !parent.alive() { return; }
            if !fresh_press(physical.pressed, input_tick()) || !policy.allows(physical.key)
                || Foreground::now() != Some(physical.foreground) { continue; }
            // The elevated keyboard hook is physical-only. Give the authenticated medium
            // parent its normal foreground opportunity before relaying the discrete action.
            unsafe { let _ = AllowSetForegroundWindow(pid); }
            if Foreground::now() != Some(physical.foreground) || !fresh_press(physical.pressed, input_tick()) { continue; }
            grant.observe(physical, policy);
            if !write(&pipe, Frame::Key(physical.key, physical.foreground, physical.monitor, physical.pressed)) { return; }
        }
        if sent.elapsed() >= HEARTBEAT {
            if !write(&pipe, Frame::Heartbeat) { return; }
            sent = Instant::now();
        }
        std::thread::sleep(STEP);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_protocol_is_canonical_and_rejects_unknown_operations() {
        for f in [Frame::Authorize, Frame::Ready, Frame::Stop, Frame::Heartbeat,
            Frame::Policy(Policy { win: true, clips: true, alone: false, notifications: true, sound: true, sound_g:false }),
            Frame::Focus(0x1234), Frame::Key(keys::Key::Win, foreground(42, 10), 2, 1000), Frame::Key(keys::Key::App(8,true), foreground(42, 10), 2, 1000),
            Frame::Key(keys::Key::Notifications, foreground(42, 10), 2, 1000),Frame::Key(keys::Key::Sound, foreground(42, 10), 2, 1000)] {
            assert_eq!(Frame::decode(f.encode().unwrap()), Some(f));
        }
        assert!(Frame::Focus(0).encode().is_none());
        assert!(Frame::Key(keys::Key::App(9,false), foreground(42, 10), 2, 1000).encode().is_none());
        assert!(Frame::Key(keys::Key::VolumeUp, foreground(42, 10), 2, 1000).encode().is_none());
        assert!(Frame::Key(keys::Key::WinBlocked(9), foreground(42, 10), 2, 1000).encode().is_none());
        assert!(Frame::Key(keys::Key::CtrlEsc(1,2), foreground(42, 10), 2, 1000).encode().is_none());
        assert!(!(Policy {win:true,..Default::default()}).allows(keys::Key::CtrlEsc(1,2)));
        let mut bad = Frame::Heartbeat.encode().unwrap();
        bad[0] = 0;
        assert!(Frame::decode(bad).is_none());
        let mut bad = Frame::Heartbeat.encode().unwrap();
        bad[3] = 0xff;
        assert!(Frame::decode(bad).is_none());
        let mut bad = Frame::Policy(Policy::default()).encode().unwrap();
        bad[4] = 64;
        assert!(Frame::decode(bad).is_none());
        let mut reserved = Frame::Key(keys::Key::Win, foreground(42, 10), 2, 1000).encode().unwrap();reserved[4]=8;
        assert!(Frame::decode(reserved).is_none());
        let mut originless = Frame::Key(keys::Key::Win, foreground(42, 10), 2, 1000).encode().unwrap();
        originless[20..24].fill(0);
        assert!(Frame::decode(originless).is_none());
        let mut forged_tail = Frame::Stop.encode().unwrap();
        forged_tail[24] = 1;
        assert!(Frame::decode(forged_tail).is_none());
        let mut bad = Frame::Key(keys::Key::Win, foreground(42, 10), 2, 1000).encode().unwrap(); bad[4] = 0xff;
        assert!(Frame::decode(bad).is_none());
    }
    fn foreground(hwnd: isize, pid: u32) -> Foreground {
        Foreground { hwnd, pid, thread: 7 }
    }

    #[test]
    fn arrival_never_extends_the_physical_deadline() {
        let front = foreground(42, 10);
        let receipt = KeyReceipt::arrived(keys::Key::Win, front, 2, 1000);
        assert!(receipt.matches(1900, Some((front, 2)), None));
        // Worker and UI can both receive a stale frame while the same
        // foreground and monitor remain, including after system resume.
        for now in [999, 1901, 2500, 100_000, u64::MAX] {
            assert!(!receipt.matches(now, Some((front, 2)), None));
        }
        let mut grant = FocusGrant::default();
        let physical = Physical { key: keys::Key::Win, pressed: 1000, foreground: front, monitor: 2 };
        let policy = Policy { win: true, ..Default::default() };
        grant.observe(physical, policy);
        assert!(!grant.claim(1901, Some(front), false, true), "privileged focus cannot extend the original press");
        grant.observe(physical, policy);
        assert!(grant.claim(1900, Some(front), false, true));
    }

    #[test]
    fn queued_menu_cannot_follow_a_different_foreground_or_monitor() {
        let at = 1000u64;
        let front = foreground(42, 10);
        let receipt = KeyReceipt { key: keys::Key::Sound, origin: (front, 2), pressed: at };
        assert!(receipt.matches(at + STEP.as_millis() as u64, Some((front, 2)), None));
        assert!(!receipt.matches(at, Some((front, 1)), None));
        assert!(!receipt.matches(at, Some((foreground(42, 12), 2)), None));
        assert!(!receipt.matches(at, Some((Foreground { thread: 8, ..front }, 2)), None));
        assert!(!receipt.matches(at, None, None));
        assert!(!receipt.matches(at + FOCUS_AGE.as_millis() as u64 + STEP.as_millis() as u64, Some((front, 2)), None));
        assert!(!receipt.matches(at - STEP.as_millis() as u64, Some((front, 2)), None));
        let holder = foreground(99, 11);
        assert!(receipt.matches(at + STEP.as_millis() as u64, Some((holder, 2)), Some((holder, front))));
        assert!(!receipt.matches(at + STEP.as_millis() as u64, Some((holder, 2)), Some((holder, foreground(42, 12)))));
        assert!(!receipt.matches(at + STEP.as_millis() as u64, Some((holder, 1)), Some((holder, front))));
        let app = KeyReceipt { key: keys::Key::App(0,false), ..receipt };
        assert!(app.matches(at + STEP.as_millis() as u64, Some((front, 1)), None), "app ordinals always use the main dock");
    }

    #[test]
    fn focus_is_one_shot_recent_and_cannot_follow_unrelated_activation() {
        let at = 1000u64;
        let physical = Physical { key: keys::Key::Win, pressed: at, foreground: foreground(42, 10), monitor: 2 };
        let policy = Policy { win: true, clips: true, alone: false, notifications: true, sound: true, sound_g:false };
        let mut grant = FocusGrant::default();
        assert!(!grant.claim(at, Some(foreground(42, 10)), false, true));
        grant.observe(physical, policy);
        assert!(grant.claim(at, Some(foreground(42, 10)), false, true));
        assert!(!grant.claim(at, Some(foreground(42, 10)), false, true));
        grant.observe(physical, policy);
        assert!(!grant.claim(at + FOCUS_AGE.as_millis() as u64 + STEP.as_millis() as u64, Some(foreground(42, 10)), false, true));
        grant.observe(physical, policy);
        assert!(!grant.claim(at, Some(foreground(43, 11)), false, true));
        grant.observe(physical, policy);
        assert!(!grant.claim(at, Some(foreground(42, 11)), false, true)); // reused HWND cannot steal focus
        grant.observe(physical, policy);
        assert!(!grant.claim(at, Some(foreground(42, 10)), false, false));
        grant.observe(Physical { key: keys::Key::App(0,false), ..physical }, policy);
        assert!(!grant.claim(at, Some(foreground(42, 10)), false, true));
        grant.observe(physical, policy);
        assert!(grant.claim(at, Some(foreground(43, 11)), true, true));
    }
    #[test]
    fn revoked_menu_grant_cannot_be_reused_after_reenable() {
        let at = 1000u64;
        let all = Policy { win: true, clips: true, alone: false, notifications: true, sound: true, sound_g:false };
        let win_only = Policy { clips: false, ..all };
        let clips_only = Policy { win: false, ..all };
        let game = Policy { alone: true, clips: false, ..all };
        let physical = |key| Physical { key, pressed: at, foreground: foreground(42, 10), monitor: 2 };
        let mut grant = FocusGrant::default();
        for (key, revoked) in [(keys::Key::Clips, win_only), (keys::Key::Win, clips_only),
            (keys::Key::Quick, game), (keys::Key::Search, game), (keys::Key::Tray,game),
            (keys::Key::Notifications,Policy{notifications:false,..all}), (keys::Key::Sound,Policy{sound:false,..all}),
            (keys::Key::Notifications,game),(keys::Key::Sound,game)] {
            grant.observe(physical(key), all);
            grant.revoke_disallowed(revoked);
            grant.revoke_disallowed(all);
            assert!(!grant.claim(at, Some(foreground(42, 10)), false, true), "{key:?}");
            grant.observe(physical(key), revoked); // buffered event arrived after policy
            assert!(!grant.claim(at, Some(foreground(42, 10)), false, true));
        }
        // The physical bare-Win request survives an unrelated clipboard opt-out
        // or entering game/alone mode; verified fullscreen focus still works.
        grant.observe(physical(keys::Key::Win), all);
        grant.revoke_disallowed(game);
        assert!(grant.claim(at, Some(foreground(42, 10)), false, true));
        grant.observe(physical(keys::Key::Clips), all);
        grant.revoke_disallowed(clips_only);
        assert!(grant.claim(at, Some(foreground(42, 10)), false, true));
    }
    #[test]
    fn pending_focus_retains_its_exact_menu_capability_and_deadline() {
        let at = Instant::now();
        let all = Policy { win: true, alone: false, clips: true, notifications: true, sound: true, sound_g:false };
        let clips = PendingFocus { hwnd: 23, at, key: keys::Key::Clips };
        let win = PendingFocus { key: keys::Key::Win, ..clips };
        assert!(clips.allowed(at, all));
        assert!(!clips.allowed(at, Policy { clips: false, ..all }));
        assert!(win.allowed(at, Policy { clips: false, ..all }));
        assert!(!win.allowed(at, Policy { win: false, ..all }));
        assert!(win.allowed(at, Policy { alone: true, ..all }));
        assert!(!PendingFocus { key: keys::Key::Search, ..win }.allowed(at, Policy { alone: true, ..all }));
        assert!(!PendingFocus { key: keys::Key::App(0, false), ..win }.allowed(at, all));
        assert!(!PendingFocus { hwnd: 0, ..win }.allowed(at, all));
        assert!(!win.allowed(at + FOCUS_AGE + STEP, all));
    }
    #[test]
    fn nonce_is_random_and_name_contains_only_fixed_local_fields() {
        let a = nonce().unwrap(); let b = nonce().unwrap();
        assert!(valid_nonce(&a)); assert!(valid_nonce(&b)); assert_ne!(a,b);
        for n in ["", "abc", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"] {
            assert!(!valid_nonce(n));
        }
        let name = pipe_name(12,&a);
        assert_eq!(name.last(), Some(&0));
        assert!(String::from_utf16(&name[..name.len()-1]).unwrap().starts_with(r"\\.\pipe\Smooth-zfr-input-12-"));
    }

    #[test]
    fn local_fixture_pipe_has_one_instance_real_peer_pids_and_message_boundaries() {
        // Private, disposable kernel pipe on the ordinary process; never launch UAC,
        // install an input hook, manipulate foreground or access the user's app config.
        let pid = unsafe { GetCurrentProcessId() };
        let name = pipe_name(pid, &nonce().unwrap());
        let server_pipe = server(&name).expect("private ACL pipe");
        assert!(server(&name).is_none(), "first-instance flag must reject a second server");
        assert!(created(unsafe { GetCurrentProcess() }).is_some_and(|v| v > 0));
        let client = Handle::new(unsafe { CreateFileW(PCWSTR(name.as_ptr()),
            GENERIC_READ.0 | GENERIC_WRITE.0, FILE_SHARE_MODE(0), None, OPEN_EXISTING,
            SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS, None) }.expect("local client")).unwrap();
        unsafe {
            let r = ConnectNamedPipe(server_pipe.0, None);
            assert!(r.is_ok() || r.as_ref().is_err_and(|e| winerr(e, ERROR_PIPE_CONNECTED)));
            SetNamedPipeHandleState(client.0, Some(&(PIPE_NOWAIT | PIPE_READMODE_MESSAGE)), None, None).unwrap();
            let (mut client_pid, mut server_pid) = (0,0);
            GetNamedPipeClientProcessId(server_pipe.0, &mut client_pid).unwrap();
            GetNamedPipeServerProcessId(client.0, &mut server_pid).unwrap();
            assert_eq!(client_pid, pid);
            assert_eq!(server_pid, pid);
        }
        assert!(!peer_matches(&process(pid).unwrap(), pid, false), "own PID is never a peer");
        assert_eq!(read(&server_pipe), Ok(None), "empty nonblocking pipe");
        assert!(write(&client, Frame::Heartbeat));
        assert_eq!(read(&server_pipe), Ok(Some(Frame::Heartbeat)));
        let key = Frame::Key(keys::Key::Win, foreground(42, 10), 2, 1000);
        assert!(write(&client, key));
        assert_eq!(read(&server_pipe), Ok(Some(key)), "fixed physical metadata stays in one message");
        assert!(write(&server_pipe, Frame::Policy(Policy::default())));
        assert_eq!(read(&client), Ok(Some(Frame::Policy(Policy::default()))));
        // Malformed messages aren't accepted or buffered into the next message.
        let mut n = 0;
        unsafe { WriteFile(client.0, Some(&[1,2]), Some(&mut n), None).unwrap(); }
        assert_eq!(n,2);
        assert!(read(&server_pipe).is_err());
        drop(client);
        assert!(read(&server_pipe).is_err());
    }
}
