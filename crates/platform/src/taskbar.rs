//! Hiding the Windows taskbar, and always being able to bring it back.
//!
//! Before anything is hidden the original state is written to a file. As long as that file
//! exists the taskbar is ours to restore: on exit, by the guard process, or on the next start.
use crate::util::data_dir;
use std::collections::{HashMap, HashSet};
use std::cell::RefCell;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
use windows::Win32::System::Threading::{GetCurrentProcessId, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, CREATE_NO_WINDOW};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[path = "taskbar_strip_model.rs"]
mod strip_model;

fn note() -> PathBuf {
    data_dir().join("taskbar.txt")
}

/// Explorer's taskbars. The tray host of this app has the same class name and must not be touched.
pub fn explorer_bars() -> Vec<HWND> {
    let mut out = vec![];
    unsafe {
        let shell = shell_pid();
        for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
            let mut after = None;
            while let Ok(h) = FindWindowExW(None, after, class, None) {
                if explorer_owned(h, shell) {
                    out.push(h);
                }
                after = Some(h);
            }
        }
    }
    out
}

fn shell_pid() -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid)) };
    if explorer_process(pid) { pid } else { 0 }
}

fn explorer_process(pid: u32) -> bool {
    if pid == 0 { return false; }
    static EXE: OnceLock<Option<String>> = OnceLock::new();
    let exe = EXE.get_or_init(|| {
        let mut buf = [0; 260];
        let n = unsafe { GetSystemWindowsDirectoryW(Some(&mut buf)) } as usize;
        (0 < n && n < buf.len()).then(|| format!("{}\\explorer.exe", String::from_utf16_lossy(&buf[..n]).trim_end_matches('\\')))
    });
    exe.as_ref().is_some_and(|exe| crate::util::process_path(pid).is_some_and(|p| p.eq_ignore_ascii_case(exe)))
}

fn explorer_owned(h: HWND, shell: u32) -> bool {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
        pid != 0 && pid != GetCurrentProcessId() && (pid == shell || explorer_process(pid))
    }
}

/// A new Explorer can reuse a handle. Also record its owning PID for appbar registration.
pub fn primary_identity() -> Option<(isize, u32)> {
    let h = *explorer_bars().first()?;
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    (pid != 0).then_some((crate::util::id(h), pid))
}

fn data(h: HWND) -> APPBARDATA {
    APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: h, ..Default::default() }
}
fn set_state(state: u32) {
    if let Some(h) = explorer_bars().first() {
        let mut d = data(*h);
        d.lParam = LPARAM(state as isize);
        unsafe { SHAppBarMessage(ABM_SETSTATE, &mut d) };
    }
}

/// Whoever asks Explorer for something waits for its answer, and on some computers that takes very long. So a thread
/// of its own does the asking, one thing after the other, and the interface never stands still for it.
fn ask(what: impl FnOnce() + Send + 'static) {
    type Job = Box<dyn FnOnce() + Send>;
    static ASKER: OnceLock<Sender<Job>> = OnceLock::new();
    let asker = ASKER.get_or_init(|| {
        let (tx, rx) = channel::<Job>();
        crate::util::thread("taskbar", move || rx.into_iter().for_each(|job| job()));
        tx
    });
    let _ = asker.send(Box::new(what));
}
/// Wait until all that was asked so far is done, but not for longer than that.
pub fn finish(time: Duration) -> bool {
    let (tx, rx) = channel();
    ask(move || {
        let _ = tx.send(());
    });
    let since = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(5)) {
            Ok(()) => return true,
            Err(RecvTimeoutError::Timeout) if since.elapsed() < time => unsafe {
                // Explorer may be waiting for one of our windows itself. This lets them answer, and nothing else.
                let _ = PeekMessageW(&mut MSG::default(), None, 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE);
            },
            Err(_) => return false,
        }
    }
}

/// The recovery file survives a crash and is not permission to hide anything. Only the current
/// takeover, after the recovery state is saved, can post a hide. Revoking this synchronously
/// prevents window events from racing a pending restore (including a stalled Explorer).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase { Released, Pending, Ready }

struct Ownership {
    epoch: u64,
    phase: Phase,
}
impl Ownership {
    const fn new() -> Self { Self { epoch: 0, phase: Phase::Released } }
    fn request(&mut self) -> u64 {
        if self.phase == Phase::Released {
            self.epoch = self.epoch.wrapping_add(1);
            self.phase = Phase::Pending;
        }
        self.epoch
    }
    fn current(&self, epoch: u64) -> bool { self.epoch == epoch && self.phase != Phase::Released }
    fn ready(&mut self, epoch: u64) -> bool {
        if !self.current(epoch) { return false; }
        self.phase = Phase::Ready;
        true
    }
    fn release(&mut self) { self.phase = Phase::Released; }
}
static OWNERSHIP: Mutex<Ownership> = Mutex::new(Ownership::new());

fn ownership() -> std::sync::MutexGuard<'static, Ownership> {
    OWNERSHIP.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn covering() -> bool { ownership().phase == Phase::Ready }

pub fn replacing() -> bool { ownership().phase != Phase::Released }

pub fn hidden() -> bool {
    note().exists()
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct ExplorerBar { hwnd:isize, pid:u32, birth:u64 }

fn appbar_identity() -> Option<ExplorerBar> {
    let (h,pid)=primary_identity()?;
    // A surviving secondary bar is not evidence that the new primary is
    // ready to report its original AppBar state.
    (crate::wins::class(crate::util::hwnd(h))=="Shell_TrayWnd")
        .then(||process_birth(pid)).flatten().map(|birth|ExplorerBar{hwnd:h,pid,birth})
}

fn observe_state(
    mut identify: impl FnMut()->Option<ExplorerBar>,
    read: impl FnOnce()->u32,
) -> Option<(ExplorerBar,u32)> {
    let before=identify()?;
    let state=read();
    (identify()==Some(before)).then_some((before,state))
}

#[derive(Default)]
struct CoverWork { queued:Option<u64>, pending:Option<u64> }
impl CoverWork {
    fn request(&mut self,epoch:u64)->Option<u64> {
        self.pending=Some(epoch);
        if self.queued.is_none(){self.queued=Some(epoch);Some(epoch)}else{None}
    }
    fn start(&mut self,epoch:u64)->bool {
        // A queue position belongs to the epoch that originally requested
        // it. Never consume a successor created after a queued restore.
        if self.queued!=Some(epoch)||self.pending!=Some(epoch){return false;}
        self.pending=None;
        true
    }
    fn finish(&mut self,epoch:u64)->Option<u64>{
        if self.queued!=Some(epoch){return None;}
        self.queued=self.pending;
        self.queued
    }
    fn release(&mut self){ self.pending=None; }
}
static COVER_WORK:Mutex<CoverWork>=Mutex::new(CoverWork{queued:None,pending:None});

fn cover_work()->std::sync::MutexGuard<'static,CoverWork> {
    COVER_WORK.lock().unwrap_or_else(|e|e.into_inner())
}

fn schedule_cover(work:&mut CoverWork,epoch:u64){
    if let Some(ticket)=work.request(epoch){ask(move||reconcile_cover(ticket));}
}

fn queue_cover(epoch:u64) {
    let mut work=cover_work();
    // Reject a retry sampled before a release or a subsequent takeover.
    if ownership().current(epoch){schedule_cover(&mut work,epoch);}
}

fn reconcile_cover(epoch:u64) {
    // At most one queued and one latest follow-up, even if Explorer is slow
    // while the watch timer and multiple TaskbarCreated events race.
    let run=cover_work().start(epoch);
    if run{take_or_refresh(epoch);}
    let mut work=cover_work();
    if let Some(next)=work.finish(epoch){ask(move||reconcile_cover(next));}
}

fn take_or_refresh(epoch:u64) {
    if !ownership().current(epoch){return;}
    let Some((bar,state))=observe_state(appbar_identity,||unsafe{
        SHAppBarMessage(ABM_GETSTATE,&mut data(HWND::default())) as u32
    })else{return;};
    let marker=note();
    if !marker.exists() {
        // A missing marker after Ready means an external restore, not leave
        // to take the bar again. Don't replace the original if Explorer is
        // absent or changes during the state read.
        let can_record={
            let owner=ownership();
            owner.current(epoch)&&owner.phase==Phase::Pending
        };
        // Persistence may wait. No owner lock is held while writing, just
        // as no owner lock is held across an Explorer IPC. A released epoch
        // cannot post any hides afterward, and its queued restore follows us.
        if !can_record||smooth_core::store::write_atomic(&marker,state.to_string().as_bytes()).is_err(){return;}
    }
    if appbar_identity()!=Some(bar)||!ownership().ready(epoch){return;}
    cover();
    // A redundant SETSTATE makes Explorer rearrange bars and can briefly
    // expose a secondary bar. Reprove the exact original primary before
    // requesting the transition on that HWND, never on a new shell.
    if state & ABS_AUTOHIDE==0 && appbar_identity()==Some(bar)
        && ownership().current(epoch) && marker.exists(){
        let mut d=data(crate::util::hwnd(bar.hwnd));
        d.lParam=LPARAM(ABS_AUTOHIDE as isize);
        unsafe{SHAppBarMessage(ABM_SETSTATE,&mut d);}
        cover();
    }
}

pub fn hide() {
    // Serialize ownership transitions with their position on the worker.
    // No Explorer IPC runs under this lock.
    let mut work=cover_work();
    let epoch=ownership().request();
    schedule_cover(&mut work,epoch);
}

/// The early-start watch must retry the original capture while Explorer is
/// absent, but it doesn't run the synchronous AppBar query on a ready lease.
pub fn cover_or_retry() {
    let pending={
        let owner=ownership();
        (owner.phase==Phase::Pending).then_some(owner.epoch)
    };
    if let Some(epoch)=pending{queue_cover(epoch);}else{cover();}
}
/// Hide what Explorer has shown again.
pub fn cover() {
    if !covering() { return; }
    for h in explorer_bars() {
        cover_verified(h);
    }
}

/// The WinEvent thread can hide the exact bar Explorer just showed, without waiting for the
/// UI or dropping a secondary bar's notification during a burst on the primary display.
pub(crate) fn cover_shown(h: HWND) -> bool {
    if !covering() || !bar_class(h) || !explorer_owned(h, shell_pid()) { return false; }
    cover_verified(h);
    true
}

fn bar_class(h: HWND) -> bool {
    matches!(crate::wins::class(h).as_str(), "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
}

fn cover_verified(h: HWND) {
    cover_with(&OWNERSHIP, &note(), h, bar_class);
}

fn cover_with(owner: &Mutex<Ownership>, marker: &Path, h: HWND, target: impl FnOnce(HWND) -> bool) {
    // `smooth --restore` can be run by a separate process. It revokes our durable lease by
    // removing the note before its final ShowWindow, even if the old process is still running.
    if !marker.exists() || !target(h) { return; }
    // Hold only for the async request, never while talking to Explorer's AppBar API. A restore
    // revokes ownership before it queues its show, so every earlier hide stays ahead of it.
    let state = owner.lock().unwrap_or_else(|e| e.into_inner());
    if state.phase == Phase::Ready {
        hide_visible(h);
    }
}

fn hide_visible(h: HWND) {
    unsafe {
        if IsWindowVisible(h).as_bool() {
            let _ = ShowWindowAsync(h, SW_HIDE);
        }
    }
}
/// After Explorer restarted: its new taskbar knows nothing of the old one.
pub fn cover_again() {
    let epoch={
        let owner=ownership();
        if owner.phase==Phase::Released{return;}
        owner.epoch
    };
    cover();
    queue_cover(epoch);
}
/// Put everything back, without waiting for Explorer longer than that. The guard does what is not done by then.
pub fn give_back(time: Duration) {
    {
        let mut work=cover_work();
        ownership().release();
        work.release();
        // Enqueue restore before a later epoch can request its position.
        revoke_strip_authority();
        ask(restore_saved);
    }
    if !time.is_zero() {
        finish(time);
    }
}
/// Put everything back. Safe to call at any time, from any process, but it waits for Explorer.
pub fn restore() {
    {
        let mut work=cover_work();
        ownership().release();
        work.release();
        revoke_strip_authority();
    }
    restore_saved();
}

fn restore_saved() {
    let Ok(t) = std::fs::read_to_string(note()) else { return };
    let bars = explorer_bars();
    if bars.is_empty() {
        // Explorer is not running; it will start with a visible taskbar and the note stays for later.
        return;
    }
    let show = || {
        for h in &bars {
            unsafe {
                let _ = ShowWindowAsync(*h, SW_SHOWNA);
            }
        }
    };
    show();
    set_state(t.trim().parse().unwrap_or(ABS_ALWAYSONTOP));
    // Not before Explorer has answered. If it never does, there still is something for the guard to go by.
    let _ = std::fs::remove_file(note());
    // Another copy that is still running may have hidden it in the meantime.
    show();
}

/// A taskbar that hides itself can come back stuck in view, until the pointer passes over it.
/// Called once things have calmed down after `restore`.
pub fn settle() {
    let stuck = || unsafe {
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        explorer_bars().into_iter().any(|h| {
            let mut r = RECT::default();
            let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let ok = IsWindowVisible(h).as_bool() && GetWindowRect(h, &mut r).is_ok() && GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m).as_bool();
            let s = m.rcMonitor;
            let inside = (r.right.min(s.right) - r.left.max(s.left)).max(0) * (r.bottom.min(s.bottom) - r.top.max(s.top)).max(0);
            // In use, or meant to be there: not stuck.
            ok && inside * 2 > (r.right - r.left) * (r.bottom - r.top) && !PtInRect(&r, p).as_bool()
        })
    };
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data(HWND::default())) } as u32;
    if state & ABS_AUTOHIDE != 0 && !hidden() && stuck() {
        set_state(ABS_ALWAYSONTOP);
        set_state(state);
    }
}

/// Run the post-restore settle on the same serialized AppBar worker. A caller
/// holding a cross-process recovery slot can exit its own process on timeout,
/// rather than let a hung Explorer request outlive a replacement shell.
pub fn settle_bounded(time: Duration) -> bool {
    ask(settle);
    finish(time)
}

fn ready_epoch() -> Option<u64> {
    let owner = ownership();
    (owner.phase == Phase::Ready).then_some(owner.epoch)
}
const STRIP_WINDOW: PCWSTR = w!("SmoothZfrStripWindow");
const STRIP_REVISION: PCWSTR = w!("SmoothZfrStripRevision");
const STRIP_EPOCH: PCWSTR = w!("SmoothZfrStripEpoch");
const STRIP_REQUEST: PCWSTR = w!("SmoothZfrStripRequest");
static NEXT_STRIP: AtomicU64 = AtomicU64::new(0);
static STRIP_AUTHORITY: OnceLock<Mutex<HashMap<isize,u64>>> = OnceLock::new();
fn strip_authority() -> std::sync::MutexGuard<'static,HashMap<isize,u64>> {
    STRIP_AUTHORITY.get_or_init(||Mutex::new(HashMap::new())).lock().unwrap_or_else(|e|e.into_inner())
}
fn strip_window_owner(h:isize) -> Option<u32> {
    if h == 0 { return None; }
    unsafe {
        let h=crate::util::hwnd(h);
        let mut pid=0;
        (IsWindow(Some(h)).as_bool() && GetWindowThreadProcessId(h,Some(&mut pid))!=0
            && pid!=0 && crate::wins::class(h)=="SmoothShell").then_some(pid)
    }
}
fn owned_strip_window(h:isize)->bool { strip_window_owner(h)==Some(unsafe{GetCurrentProcessId()}) }
fn property_value(h:isize,name:PCWSTR)->Option<u64> {
    let v=unsafe{GetPropW(crate::util::hwnd(h),name)}.0 as usize as u64;
    (v!=0).then_some(v)
}
fn set_value(h:isize,name:PCWSTR,value:u64)->bool {
    value!=0 && value<=isize::MAX as u64 && unsafe{
        SetPropW(crate::util::hwnd(h),name,Some(HANDLE(value as usize as _))).is_ok()
    }
}
fn next_cookie()->Option<u64>{
    Some(NEXT_STRIP.fetch_update(SeqCst,SeqCst,|n|n.checked_add(1).filter(|v|*v<=isize::MAX as u64)).ok()?+1)
}
fn claim_window_identity(h:isize)->Option<u64>{
    if !owned_strip_window(h){return None;}
    if let Some(cookie)=property_value(h,STRIP_WINDOW){return Some(cookie);}
    let cookie=next_cookie()?;
    set_value(h,STRIP_WINDOW,cookie).then_some(cookie)
}
thread_local! {
    // All reads/writes happen on the single serialized AppBar worker.
    static REGISTERED_STRIPS:RefCell<HashMap<isize,strip_model::Registration>>=RefCell::new(HashMap::new());
    // An unconfirmed child may already be inside native SETPOS. Successful
    // ABM_REMOVE must not erase the denial for this same stable window.
    static BLOCKED_STRIPS:RefCell<HashSet<strip_model::BlockedRegistration>>=RefCell::new(HashSet::new());
}
fn registration_blocked(h:isize,window:u64,explorer:(isize,u32))->bool {
    BLOCKED_STRIPS.with_borrow(|b|b.contains(&strip_model::BlockedRegistration{hwnd:h,window,explorer}))
}
fn prune_registration_blocks(explorer:(isize,u32)){
    BLOCKED_STRIPS.with_borrow_mut(|b|b.retain(|key|
        key.explorer==explorer && owned_strip_window(key.hwnd)
            && property_value(key.hwnd,STRIP_WINDOW)==Some(key.window)));
}
fn registration(h:isize)->Option<strip_model::Registration>{
    REGISTERED_STRIPS.with_borrow(|r|r.get(&h).copied())
}
fn remember_registration(h:isize,window:u64,explorer:(isize,u32)){
    REGISTERED_STRIPS.with_borrow_mut(|r|{
        r.retain(|h,old|owned_strip_window(*h)&&property_value(*h,STRIP_WINDOW)==Some(old.window));
        r.insert(h,strip_model::Registration{window,explorer,blocked:false});
    });
}
fn block_registration(h:isize,window:u64,explorer:(isize,u32)){
    BLOCKED_STRIPS.with_borrow_mut(|b|{b.insert(strip_model::BlockedRegistration{hwnd:h,window,explorer});});
    REGISTERED_STRIPS.with_borrow_mut(|r|{
        if let Some(old)=r.get_mut(&h).filter(|old|old.same(window,explorer)){old.blocked=true;}
    });
}
fn forget_registration(h:isize,window:u64){
    REGISTERED_STRIPS.with_borrow_mut(|r|{
        if r.get(&h).is_some_and(|old|old.window==window){r.remove(&h);}
    });
}
fn claim_strip_revision(h:isize)->Option<u64> {
    if !owned_strip_window(h) {return None;}
    let revision=next_cookie()?;
    let mut lease=strip_authority();
    // Revoking the old permission comes before assigning the new cookie.
    let _=unsafe{RemovePropW(crate::util::hwnd(h),STRIP_REQUEST)};
    let _=unsafe{RemovePropW(crate::util::hwnd(h),STRIP_EPOCH)};
    if !set_value(h,STRIP_REVISION,revision) {
        lease.remove(&h);return None;
    }
    lease.insert(h,revision);
    Some(revision)
}
fn mark_strip_epoch(h:isize,ticket:strip_model::Ticket)->bool {
    let lease=strip_authority();
    lease.get(&h)==Some(&ticket.revision) && owned_strip_window(h)
        && property_value(h,STRIP_REVISION)==Some(ticket.revision)
        && ready_epoch()==Some(ticket.epoch) && hidden()
        && set_value(h,STRIP_EPOCH,ticket.epoch)
}
fn revoke_one_strip(h:isize,revision:u64) {
    let mut lease=strip_authority();
    if lease.get(&h)==Some(&revision) {lease.remove(&h);}
    if owned_strip_window(h) && property_value(h,STRIP_REVISION)==Some(revision) {
        // Keep only the non-authorizing identity for an exact live REMOVE.
        let _=unsafe{RemovePropW(crate::util::hwnd(h),STRIP_REQUEST)};
        let _=unsafe{RemovePropW(crate::util::hwnd(h),STRIP_EPOCH)};
    }
}
fn revoke_strip_authority() {
    let mut lease=strip_authority();
    for (h,revision) in lease.drain() {
        if owned_strip_window(h) && property_value(h,STRIP_REVISION)==Some(revision) {
            let _=unsafe{RemovePropW(crate::util::hwnd(h),STRIP_REQUEST)};
            let _=unsafe{RemovePropW(crate::util::hwnd(h),STRIP_EPOCH)};
        }
    }
}
use smooth_core::vertical_geometry::Side as StripSide;
// The helper can only apply the exact rectangle and edge published for this request.
// Encode signed coordinates losslessly, reserving zero for a missing property.
fn strip_proof(target:&strip_model::Target)->[(PCWSTR,u64);5]{
    let [l,t,r,b]=target.rect().map(|n|u64::from(n as u32)+1);
    let side=match target.side{StripSide::Left=>1,StripSide::Right=>2,StripSide::Top=>3,StripSide::Bottom=>4};
    [(w!("SmoothZfrStripSide"),side),(w!("SmoothZfrStripLeft"),l),(w!("SmoothZfrStripTop"),t),
     (w!("SmoothZfrStripRight"),r),(w!("SmoothZfrStripBottom"),b)]
}
fn begin_request(h:isize,window:u64,ticket:strip_model::Ticket,target:&strip_model::Target)->Option<u64>{
    let lease=strip_authority();
    if lease.get(&h)!=Some(&ticket.revision) || !owned_strip_window(h)
        || property_value(h,STRIP_WINDOW)!=Some(window)
        || property_value(h,STRIP_REVISION)!=Some(ticket.revision) || property_value(h,STRIP_EPOCH)!=Some(ticket.epoch)
        || ready_epoch()!=Some(ticket.epoch)||!hidden(){return None;}
    let nonce=next_cookie()?;
    if property_value(h,STRIP_REQUEST).is_some(){return None;}
    for (name,value) in strip_proof(target){if !set_value(h,name,value){return None;}}
    set_value(h,STRIP_REQUEST,nonce).then_some(nonce)
}
fn revoke_request(h:isize,window:u64,nonce:u64){
    if owned_strip_window(h)&&property_value(h,STRIP_WINDOW)==Some(window)&&property_value(h,STRIP_REQUEST)==Some(nonce){
        let _=unsafe{RemovePropW(crate::util::hwnd(h),STRIP_REQUEST)};
    }
}
fn process_birth(pid:u32)->Option<u64> {
    if pid==0{return None;}
    unsafe {
        let p=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,false,pid).ok()?;
        let (mut created,mut exit,mut kernel,mut user)=(FILETIME::default(),FILETIME::default(),FILETIME::default(),FILETIME::default());
        let r=GetProcessTimes(p,&mut created,&mut exit,&mut kernel,&mut user);
        let _=CloseHandle(p);
        r.ok()?;
        let value=(u64::from(created.dwHighDateTime)<<32)|u64::from(created.dwLowDateTime);
        (value!=0).then_some(value)
    }
}
fn actual_parent()->Option<u32> {
    unsafe {
        let snapshot=CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS,0).ok()?;
        let mut entry=PROCESSENTRY32W{dwSize:size_of::<PROCESSENTRY32W>() as u32,..Default::default()};
        let mut next=Process32FirstW(snapshot,&mut entry).is_ok();
        let mut parent=None;
        while next {
            if entry.th32ProcessID==GetCurrentProcessId() {parent=Some(entry.th32ParentProcessID);break;}
            next=Process32NextW(snapshot,&mut entry).is_ok();
        }
        let _=CloseHandle(snapshot);
        parent
    }
}
fn actual_monitor_matches(h:isize,target:&strip_model::Target)->bool {
    unsafe {
        let monitor=MonitorFromWindow(crate::util::hwnd(h),MONITOR_DEFAULTTONULL);
        if monitor.0 as isize!=target.monitor{return false;}
        let mut info=MONITORINFOEXW::default();
        info.monitorInfo.cbSize=size_of::<MONITORINFOEXW>() as u32;
        if !GetMonitorInfoW(monitor,&mut info as *mut _ as _).as_bool(){return false;}
        let r=info.monitorInfo.rcMonitor;
        target.same_monitor(&crate::util::text(&info.szDevice),[r.left,r.top,r.right,r.bottom])
    }
}
fn observe_strip(target: &strip_model::Target) -> strip_model::Observation {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if !unsafe { GetMonitorInfoW(HMONITOR(target.monitor as _), &mut info as *mut _ as _) }.as_bool() {
        return strip_model::Observation::Unknown;
    }
    let coords = |r: RECT| [r.left,r.top,r.right,r.bottom];
    target.observe(target.monitor,&crate::util::text(&info.szDevice), coords(info.monitorInfo.rcMonitor), coords(info.monitorInfo.rcWork))
}
fn retry_current(ticket: strip_model::Ticket, h:isize, active:&AtomicBool, revision:&AtomicU64) -> bool {
    let a=active.load(SeqCst);
    let r=revision.load(SeqCst);
    if !a || r!=ticket.revision { return false; }
    let epoch=ready_epoch();
    if epoch!=Some(ticket.epoch) || !hidden() { return false; }
    let explorer=primary_identity();
    ticket.current(a,r,epoch,explorer,hidden(),owned_strip_window(h)
        && property_value(h,STRIP_REVISION)==Some(ticket.revision))
}

/// Reserves a strip along the screen edge, so maximised windows do not go under the bar.
/// At most one coalesced recheck may be in the serialized worker queue at a time.
pub struct Strip {
    hwnd: isize,
    window: u64,
    active: Arc<AtomicBool>,
    revision: Arc<AtomicU64>,
    registered: Arc<AtomicBool>,
    pending: Arc<AtomicBool>,
    desired: Option<strip_model::Target>,
    budget: strip_model::Budget,
    submitted: Instant,
}
impl Strip {
    pub fn new(hwnd: isize, message: u32) -> Strip {
        let window=claim_window_identity(hwnd).unwrap_or(0);
        let active = Arc::new(AtomicBool::new(true));
        let current = active.clone();
        let registered=Arc::new(AtomicBool::new(false));
        let flag=registered.clone();
        ask(move || {
            if window==0 || !current.load(SeqCst) || !owned_strip_window(hwnd)
                || property_value(hwnd,STRIP_WINDOW)!=Some(window){return;}
            let Some(explorer)=primary_identity() else{return;};
            prune_registration_blocks(explorer);
            if registration_blocked(hwnd,window,explorer){return;}
            // A rapid off/on can retain an earlier *proven* registration on
            // this same live HWND; do not mistake a duplicate ABM_NEW failure
            // for loss of that registration. A new Explorer is different.
            if registration(hwnd).is_some_and(|r|r.same(window,explorer)) {
                flag.store(true,SeqCst);return;
            }
            let mut d=data(crate::util::hwnd(hwnd));
            d.uCallbackMessage=message;
            if unsafe{SHAppBarMessage(ABM_NEW,&mut d)}!=0 {
                remember_registration(hwnd,window,explorer);
                flag.store(true,SeqCst);
            }
        });
        Strip { hwnd, window, active, revision: Arc::new(AtomicU64::new(0)), registered,
            pending: Arc::new(AtomicBool::new(false)), desired: None,
            budget: Default::default(), submitted: Instant::now() }
    }
    pub fn set(&mut self, m: &crate::util::Monitor, top: bool, height: i32) {
        self.set_side(m,if top{StripSide::Top}else{StripSide::Bottom},height);
    }
    pub fn set_side(&mut self,m:&crate::util::Monitor,side:StripSide,depth:i32){
        if self.window==0{return;}
        let Some(target)=strip_model::Target::new(m.id,&m.name,m.x,m.y,m.w,m.h,side,depth) else{return;};
        if self.desired.as_ref() == Some(&target) { return; }
        let Some(rev)=claim_strip_revision(self.hwnd) else {
            // Do not allow an earlier request to apply a now-unproved strip.
            self.revision.store(0,SeqCst);
            self.desired=None;
            return;
        };
        self.desired = Some(target.clone());
        self.budget = Default::default();
        self.submitted = Instant::now();
        self.revision.store(rev,SeqCst);
        let (active, revision, registered, h, window) = (self.active.clone(),self.revision.clone(),self.registered.clone(),self.hwnd,self.window);
        ask(move || {
            let (Some(epoch),Some(explorer))=(ready_epoch(),primary_identity()) else{return;};
            let ticket=strip_model::Ticket{epoch,explorer,revision:rev};
            if registered.load(SeqCst) && retry_current(ticket,h,&active,&revision) && actual_monitor_matches(h,&target)
                && mark_strip_epoch(h,ticket) && retry_current(ticket,h,&active,&revision) {
                send_out(h,window,&target,ticket);
            }
        });
    }

    /// Probe only a real active strip and the current verified Explorer. An
    /// unknown work area or changed monitor cannot schedule a retry.
    /// Returned milliseconds request a single coalesced follow-up.
    pub fn recheck(&mut self, explorer: (isize,u32)) -> Option<u64> {
        use strip_model::{Decision, Ticket, Observation};
        if !self.registered.load(SeqCst) { return None; }
        let target = self.desired.as_ref()?;
        let epoch = ready_epoch()?;
        let ticket = Ticket { epoch, explorer, revision:self.revision.load(SeqCst) };
        if !retry_current(ticket,self.hwnd,&self.active,&self.revision) { return None; }
        match self.budget.observe(observe_strip(target),self.pending.load(SeqCst),self.submitted.elapsed()) {
            Decision::Idle => None,
            Decision::Wait(ms) => Some(ms),
            Decision::Retry => {
                if self.pending.swap(true,SeqCst) { return None; }
                self.submitted = Instant::now();
                let (h,window,target,active,revision,pending) = (self.hwnd,self.window,target.clone(),self.active.clone(),self.revision.clone(),self.pending.clone());
                ask(move || {
                    // A queued job is not consent to resize a later strip,
                    // a restarted Explorer, or a released takeover.
                    let live = || retry_current(ticket,h,&active,&revision);
                    if live() && observe_strip(&target) == Observation::Exposed && live() {
                        // Keep the existing timeout-isolated child. Do not
                        // call a potentially hung ABM_SETPOS on this worker.
                        if actual_monitor_matches(h,&target) && mark_strip_epoch(h,ticket) && live() {
                            send_out(h,window,&target,ticket);
                        }
                    }
                    pending.store(false,SeqCst);
                });
                Some(strip_model::CHECK_AFTER_REQUEST_MS)
            }
        }
    }
}
impl Drop for Strip {
    fn drop(&mut self) {
        self.active.store(false,SeqCst);
        let (h,window,revision,registered)=(self.hwnd,self.window,self.revision.load(SeqCst),self.registered.clone());
        revoke_one_strip(h,revision);
        ask(move || {
            if !owned_strip_window(h) || property_value(h,STRIP_WINDOW)!=Some(window) {
                forget_registration(h,window);return;
            }
            // Never remove a recycled foreign/live replacement window.
            // If a new revision already claimed this same window, the
            // previously confirmed registration is available for that one.
            if registered.load(SeqCst) && revision!=0
                && property_value(h,STRIP_REVISION)==Some(revision) && property_value(h,STRIP_EPOCH).is_none() {
                let Some(explorer)=primary_identity() else{forget_registration(h,window);return;};
                if registration(h).is_some_and(|r|r.same(window,explorer)) {
                    if unsafe{SHAppBarMessage(ABM_REMOVE,&mut data(crate::util::hwnd(h)))}!=0{
                        forget_registration(h,window);
                    }else{block_registration(h,window,explorer);}
                }
                if owned_strip_window(h) && property_value(h,STRIP_WINDOW)==Some(window) && property_value(h,STRIP_REVISION)==Some(revision) {
                    let _=unsafe{RemovePropW(crate::util::hwnd(h),STRIP_REVISION)};
                }
            }
        });
    }
}

/// How a second copy of the program is told to place a strip, see `place`.
pub const PLACE: &str = "--strip";

/// Windows gives the rectangle of a strip to the process that owns `Shell_TrayWnd`, in shared memory. But where our tray
/// host is in front that is ourselves, and to its own process it gives a mere address, which means nothing to Explorer when
/// the host passes it on. So another process has to ask.
fn send_out(h:isize,window:u64,target:&strip_model::Target,ticket:strip_model::Ticket) {
    if registration_blocked(h,window,ticket.explorer)
        || !registration(h).is_some_and(|r|r.same(window,ticket.explorer)&&!r.blocked){return;}
    let owner=unsafe{GetCurrentProcessId()};
    let Some(birth)=process_birth(owner) else{return;};
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(nonce)=begin_request(h,window,ticket,target) else{return;};
    let (x,y,w,height,reserved)=target.geometry();
    let args=[h as i64,owner as i64,birth as i64,ticket.epoch as i64,ticket.revision as i64,window as i64,nonce as i64,
        ticket.explorer.0 as i64,ticket.explorer.1 as i64,target.monitor as i64,
        x as i64,y as i64,w as i64,height as i64];
    let child=Command::new(exe).arg(PLACE).args(args.map(|n|n.to_string())).arg(strip_model::edge_code(target.side)).arg(reserved.to_string()).arg(&target.name)
        .creation_flags(CREATE_NO_WINDOW.0).spawn();
    let Ok(mut child)=child else{revoke_request(h,window,nonce);return;};
    let since=Instant::now();
    loop {
        let running=match child.try_wait(){
            Ok(Some(_))=>{revoke_request(h,window,nonce);return;},
            Ok(None)=>true,
            Err(_)=>false,
        };
        let authorized=ready_epoch()==Some(ticket.epoch) && hidden() && owned_strip_window(h)
            && property_value(h,STRIP_WINDOW)==Some(window)
            && property_value(h,STRIP_REVISION)==Some(ticket.revision)
            && property_value(h,STRIP_EPOCH)==Some(ticket.epoch)
            && property_value(h,STRIP_REQUEST)==Some(nonce);
        if !running||!authorized||since.elapsed()>Duration::from_secs(3){
            // Revoke this nonce before terminating; a later request cannot
            // authenticate a delayed/timed-out child with the same revision.
            revoke_request(h,window,nonce);
            let _=child.kill();
            let grace=Instant::now();
            let mut exited=false;
            while grace.elapsed()<Duration::from_millis(250){
                if matches!(child.try_wait(),Ok(Some(_))){exited=true;break;}
                std::thread::sleep(Duration::from_millis(10));
            }
            if !exited{block_registration(h,window,ticket.explorer);}
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
/// Internal timed child. The previous raw six-number form is no longer
/// authority: prove actual origin and the exact still-authorized strip.
pub fn place(args:&[String]) {
    let [h,p,birth,epoch,revision,window,request,ex,ep,m,x,y,w,height,top,reserved,name]=args else{return;};
    let parse = || -> Option<(isize,strip_model::ChildProof,strip_model::Target)> {
        let h=h.parse::<isize>().ok()?;
        let owner=p.parse::<u32>().ok()?;
        let birth=birth.parse::<u64>().ok()?;
        let ticket=strip_model::Ticket{epoch:epoch.parse().ok()?,revision:revision.parse().ok()?,
            explorer:(ex.parse().ok()?,ep.parse().ok()?)};
        let top=strip_model::parse_edge(top)?;
        let target=strip_model::Target::new(m.parse().ok()?,name,x.parse().ok()?,y.parse().ok()?,
            w.parse().ok()?,height.parse().ok()?,top,reserved.parse().ok()?)?;
        Some((h,strip_model::ChildProof{owner,birth,ticket,window:window.parse().ok()?,request:request.parse().ok()?},target))
    };
    let Some((h,proof,target))=parse() else{return;};
    let live=||{
        if !hidden() || property_value(h,STRIP_WINDOW)!=Some(proof.window)
            || property_value(h,STRIP_REVISION)!=Some(proof.ticket.revision)
            || property_value(h,STRIP_EPOCH)!=Some(proof.ticket.epoch) || property_value(h,STRIP_REQUEST)!=Some(proof.request) {return false;}
        if !strip_proof(&target).iter().all(|&(key,v)|property_value(h,key)==Some(v)){return false;}
        let parent=actual_parent();
        if parent!=Some(proof.owner) || strip_window_owner(h)!=parent {return false;}
        let same_image=crate::util::process_path(proof.owner).zip(crate::util::process_path(unsafe{GetCurrentProcessId()}))
            .is_some_and(|(a,b)|a.eq_ignore_ascii_case(&b));
        proof.accepts(parent,strip_window_owner(h),process_birth(proof.owner),same_image,
            property_value(h,STRIP_WINDOW),property_value(h,STRIP_REVISION),property_value(h,STRIP_EPOCH),property_value(h,STRIP_REQUEST),
            primary_identity(),hidden(),actual_monitor_matches(h,&target))
    };
    if !live(){return;}
    let [left,top,right,bottom]=target.rect();
    let mut d=data(crate::util::hwnd(h));
    d.uEdge=match target.side{StripSide::Top=>ABE_TOP,StripSide::Bottom=>ABE_BOTTOM,StripSide::Left=>ABE_LEFT,StripSide::Right=>ABE_RIGHT};
    d.rc=RECT{left,top,right,bottom};
    // No ABM_QUERYPOS: fixed reservation only, on this checked child.
    if live(){unsafe{SHAppBarMessage(ABM_SETPOS,&mut d)};}
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_state_requires_a_live_exact_primary_across_the_read(){
        let original=ExplorerBar{hwnd:31,pid:17,birth:10};
        assert_eq!(observe_state(||None,||panic!("no AppBar query before Explorer")),None);
        for next in [None,Some(ExplorerBar{birth:11,..original}),Some(ExplorerBar{hwnd:32,..original})]{
            let mut observed=[Some(original),next].into_iter();
            assert_eq!(observe_state(||observed.next().unwrap(),||ABS_AUTOHIDE),None);
        }
        assert_eq!(observe_state(||Some(original),||ABS_AUTOHIDE),Some((original,ABS_AUTOHIDE)));
        // Zero may be a valid original state, but never when no primary was found.
        assert_eq!(observe_state(||Some(original),||0),Some((original,0)));
    }

    #[test]
    fn cover_work_coalesces_bursts_but_retries_the_latest_takeover(){
        let mut work=CoverWork::default();
        assert_eq!(work.request(1),Some(1));
        assert_eq!(work.request(1),None);
        assert!(work.start(1));
        assert_eq!(work.request(1),None);
        assert_eq!(work.finish(1),Some(1));
        assert!(work.start(1));
        assert_eq!(work.finish(1),None);
        assert_eq!(work.request(2),Some(2));
    }

    #[test]
    fn queued_old_cover_cannot_overtake_restore_with_a_new_epoch(){
        let mut owner=Ownership::new();
        let mut work=CoverWork::default();
        let mut queue=std::collections::VecDeque::new();
        let first=owner.request();
        queue.push_back(work.request(first));
        owner.release();work.release();queue.push_back(None); // restore
        let second=owner.request();
        assert_ne!(first,second);
        assert_eq!(work.request(second),None);
        assert_eq!(queue.pop_front(),Some(Some(first)));
        assert!(!work.start(first),"old work must not touch the new epoch");
        queue.push_back(work.finish(first));
        assert_eq!(queue.pop_front(),Some(None),"restore must run first");
        assert_eq!(queue.pop_front(),Some(Some(second)));
        assert!(work.start(second));
        assert!(owner.ready(second));
        assert_eq!(work.finish(second),None);
        assert!(queue.is_empty());
    }

    #[test]
    fn release_while_reconciling_preserves_the_next_epochs_queue_position(){
        let mut owner=Ownership::new();
        let mut work=CoverWork::default();
        let first=owner.request();
        assert_eq!(work.request(first),Some(first));
        assert!(work.start(first));
        assert_eq!(work.request(first),None); // same-epoch follow-up
        owner.release();work.release(); // cancels follow-up; restore queued
        let second=owner.request();
        assert_eq!(work.request(second),None);
        // Old in-flight query cannot mark Ready for the new epoch.
        assert!(!owner.ready(first));
        // It must finish by scheduling a *new* job behind queued restore.
        assert_eq!(work.finish(first),Some(second));
        assert!(!work.start(first));
        assert_eq!(work.finish(first),None);
        assert!(work.start(second));
        assert_eq!(work.finish(second),None);
        // A final release with no successor cancels the queued retry.
        assert_eq!(work.request(second),Some(second));
        owner.release();work.release();
        assert!(!work.start(second));assert_eq!(work.finish(second),None);
    }

    #[test]
    fn delayed_takeover_cannot_rehide_after_returning_the_bar() {
        let mut owner = Ownership::new();
        let first = owner.request();
        assert!(owner.phase == Phase::Pending);
        assert_eq!(first, owner.request(), "duplicate requests are the same takeover");
        owner.release();
        assert!(!owner.ready(first), "the delayed state capture is obsolete");
        let second = owner.request();
        assert_ne!(first, second);
        assert!(!owner.ready(first), "an earlier request cannot activate a newer one");
        assert!(owner.ready(second));
        assert!(owner.phase == Phase::Ready);
        owner.release();
        assert!(!owner.ready(second));
    }

    // Manual/CI smoke fixture. Never use the input desktop, real Explorer HWNDs, profiles or
    // system AppBar settings. The target predicate and recovery marker belong entirely to QA.
    #[test]
    #[ignore = "needs permission to create a private Windows desktop"]
    fn native_cover_hides_two_fixture_bars_and_respects_external_restore() {
        use std::ffi::c_void;
        #[link(name = "user32")]
        unsafe extern "system" {
            fn CreateDesktopW(name: PCWSTR, device: PCWSTR, mode: *const c_void, flags: u32, access: u32, attributes: *const c_void) -> HANDLE;
            fn SetThreadDesktop(desktop: HANDLE) -> BOOL;
            fn CloseDesktop(desktop: HANDLE) -> BOOL;
        }
        static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let name = format!("Smooth-QA-{}-{}-{}", std::process::id(), crate::util::now(), SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        let marker = std::env::temp_dir().join(format!("{name}.txt"));
        let name = HSTRING::from(name);
        let desktop = unsafe { CreateDesktopW(PCWSTR(name.as_ptr()), PCWSTR::null(), std::ptr::null(), 0, 0x000f, std::ptr::null()) };
        assert!(!desktop.is_invalid(), "CreateDesktopW: {}", Error::from_thread());
        let handle = desktop.0 as usize;
        let temp = marker.clone();
        let tested = std::thread::spawn(move || unsafe {
            assert!(SetThreadDesktop(HANDLE(handle as *mut c_void)).as_bool(), "SetThreadDesktop: {}", Error::from_thread());
            let make = || CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("Static"), w!("Smooth taskbar visibility fixture"), WS_POPUP, 0, 0, 100, 30, None, None, None, None).unwrap();
            let (main, second, unrelated) = (make(), make(), make());
            let targets = |h| h == main || h == second;
            let owner = Mutex::new(Ownership::new());
            let epoch = owner.lock().unwrap().request();
            let expose = |h| { let _ = ShowWindow(h, SW_SHOWNA); };
            let shown = |h| IsWindowVisible(h).as_bool();
            let wait_hidden = |a, b| {
                let until = Instant::now() + Duration::from_secs(2);
                let mut msg = MSG::default();
                while (shown(a) || shown(b)) && Instant::now() < until {
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() { DispatchMessageW(&msg); }
                    std::thread::sleep(Duration::from_millis(1));
                }
                assert!(!shown(a) && !shown(b));
            };
            for h in [main, second, unrelated] { expose(h); }
            std::fs::write(&temp, b"0").unwrap();
            cover_with(&owner, &temp, main, targets);
            assert!(shown(main), "pending takeover does not hide an Explorer window");
            assert!(owner.lock().unwrap().ready(epoch));
            for _ in 0..16 {
                for h in [main, second, unrelated] {
                    expose(h);
                    cover_with(&owner, &temp, h, targets);
                }
                wait_hidden(main, second);
                assert!(shown(unrelated));
            }
            // An external recovery helper removes the marker; this in-process phase remains Ready.
            std::fs::remove_file(&temp).unwrap();
            for h in [main, second] {
                expose(h);
                cover_with(&owner, &temp, h, targets);
                assert!(shown(h), "removed recovery marker makes a stale owner harmless");
            }
            std::fs::write(&temp, b"0").unwrap();
            owner.lock().unwrap().release();
            for h in [main, second] {
                cover_with(&owner, &temp, h, targets);
                assert!(shown(h), "released owner cannot re-hide during restoration");
            }
            for h in [main, second, unrelated] { let _ = DestroyWindow(h); }
        }).join();
        let _ = std::fs::remove_file(marker);
        assert!(unsafe { CloseDesktop(desktop) }.as_bool(), "CloseDesktop: {}", Error::from_thread());
        tested.unwrap();
    }

    #[test]
    fn nobody_waits_for_an_explorer_that_does_not_answer() {
        let (tx, rx) = channel::<()>();
        let (done, order) = channel();
        let first = done.clone();
        ask(move || {
            let _ = rx.recv();
            let _ = first.send(1);
        });
        ask(move || {
            let _ = done.send(2);
        });
        assert!(!finish(Duration::from_millis(30)), "it is still busy, and we go on");
        drop(tx);
        assert!(finish(Duration::from_secs(5)));
        assert_eq!(order.iter().collect::<Vec<_>>(), [1, 2]);
    }
}
