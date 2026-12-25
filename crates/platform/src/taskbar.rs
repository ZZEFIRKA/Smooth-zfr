//! Hiding the Windows taskbar, and always being able to bring it back.
//!
//! Before anything is hidden the original state is written to a file. As long as that file
//! exists the taskbar is ours to restore: on exit, by the guard process, or on the next start.
use crate::util::data_dir;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
use windows::Win32::System::Threading::{GetCurrentProcessId, CREATE_NO_WINDOW};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Match Explorer's reversible Show Desktop command, without injecting a keyboard shortcut
/// or keeping our own list of windows to minimize/restore. Serialize quick repeated clicks
/// on a separate worker so that a delayed native toggle cannot overtake the next one.
pub fn toggle_desktop() {
    use std::sync::mpsc::{sync_channel, SyncSender};
    static TOGGLE: OnceLock<SyncSender<()>> = OnceLock::new();
    let tx = TOGGLE.get_or_init(|| {
        let (tx, rx) = sync_channel(4);
        crate::util::thread("show desktop", move || unsafe {
            use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_LOCAL_SERVER, CLSCTX_INPROC_SERVER};
            while rx.recv().is_ok() {
                let result = CoCreateInstance::<_, IShellDispatch4>(&Shell, None, CLSCTX_LOCAL_SERVER | CLSCTX_INPROC_SERVER)
                    .and_then(|shell| shell.ToggleDesktop());
                crate::shell_trace::note("desktop.toggle", [i64::from(result.is_ok()), 0, 0, 0, 0]);
            }
        });
        tx
    });
    if tx.try_send(()).is_err() {
        crate::shell_trace::note("desktop.toggle", [0, 1, 0, 0, 0]);
    }
}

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
pub fn hide() {
    let epoch = ownership().request();
    ask(move || {
        if !ownership().current(epoch) { return; }
        let state = (!hidden()).then(|| unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data(HWND::default())) } as u32);
        if state.is_some_and(|s| smooth_core::store::write_atomic(&note(), s.to_string().as_bytes()).is_err()) {
            return;
        }
        if !ownership().ready(epoch) { return; }
        // Out of sight first: that needs no answer.
        cover();
        if state.is_some() && ownership().current(epoch) {
            set_state(ABS_AUTOHIDE);
            cover();
        }
    });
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
    let epoch = match &*ownership() { state if state.phase == Phase::Ready => state.epoch, _ => return };
    cover();
    ask(move || {
        if ownership().current(epoch) && hidden() {
            set_state(ABS_AUTOHIDE);
            cover();
        }
    });
}
/// Put everything back, without waiting for Explorer longer than that. The guard does what is not done by then.
pub fn give_back(time: Duration) {
    ownership().release();
    ask(restore_saved);
    if !time.is_zero() {
        finish(time);
    }
}
/// Put everything back. Safe to call at any time, from any process, but it waits for Explorer.
pub fn restore() {
    ownership().release();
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

/// Reserves a strip along the screen edge, so maximised windows do not go under the bar.
pub struct Strip {
    hwnd: isize,
}
impl Strip {
    pub fn new(hwnd: isize, message: u32) -> Strip {
        ask(move || {
            let mut d = data(crate::util::hwnd(hwnd));
            d.uCallbackMessage = message;
            unsafe { SHAppBarMessage(ABM_NEW, &mut d) };
        });
        Strip { hwnd }
    }
    pub fn set(&self, m: &crate::util::Monitor, top: bool, height: i32) {
        let (from, to) = if top { (m.y, m.y + height) } else { (m.y + m.h - height, m.y + m.h) };
        let edge = if top { ABE_TOP } else { ABE_BOTTOM };
        let strip = [self.hwnd as i64, edge as i64, m.x as i64, from as i64, (m.x + m.w) as i64, to as i64];
        ask(move || send_out(strip));
    }
}
impl Drop for Strip {
    fn drop(&mut self) {
        let h = self.hwnd;
        ask(move || {
            unsafe { SHAppBarMessage(ABM_REMOVE, &mut data(crate::util::hwnd(h))) };
        });
    }
}

/// How a second copy of the program is told to place a strip, see `place`.
pub const PLACE: &str = "--strip";

/// Windows gives the rectangle of a strip to the process that owns `Shell_TrayWnd`, in shared memory. But where our tray
/// host is in front that is ourselves, and to its own process it gives a mere address, which means nothing to Explorer when
/// the host passes it on. So another process has to ask.
fn send_out(strip: [i64; 6]) {
    let Ok(exe) = std::env::current_exe() else { return };
    let Ok(mut child) = Command::new(exe).arg(PLACE).args(strip.map(|n| n.to_string())).creation_flags(CREATE_NO_WINDOW.0).spawn() else { return };
    // If Explorer hangs, so does whoever asks it, and the next request must not wait for that.
    let since = Instant::now();
    while matches!(child.try_wait(), Ok(None)) {
        if since.elapsed() > Duration::from_secs(3) {
            let _ = child.kill();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
/// The other process: window, edge, left, top, right, bottom. The window must have its `Strip` already.
pub fn place(args: &[String]) {
    let n: Vec<i64> = args.iter().filter_map(|a| a.parse().ok()).collect();
    let [h, edge, left, top, right, bottom] = n[..] else { return };
    let mut d = data(crate::util::hwnd(h as isize));
    d.uEdge = edge as u32;
    d.rc = RECT { left: left as i32, top: top as i32, right: right as i32, bottom: bottom as i32 };
    // No ABM_QUERYPOS: the bar's place is fixed, only the reservation matters.
    unsafe { SHAppBarMessage(ABM_SETPOS, &mut d) };
}

#[cfg(test)]
mod tests {
    use super::*;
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
