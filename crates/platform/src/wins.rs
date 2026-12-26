//! Open windows: which there are, whose they are, and what can be done with them.
use crate::util::{file_stem, hwnd, id, process_path, reg_keys, reg_text, text};
use crate::Post;
use crate::window_cache::{Owner, WindowCache};
use smooth_core::layout::land;
use smooth_core::{rect, Rect};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::EnhancedStorage::*;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Shell::PropertiesSystem::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Win {
    pub hwnd: isize,
    pub title: String,
    /// The app's own id if it has one.
    pub aumid: String,
    pub exe: String,
    pub pid: u32,
    pub minimized: bool,
    pub extent: (i32, i32),
    pub monitor: isize,
}

/// Remembers who owns which window, so listing them is cheap. The cached
/// identity and geometry have the same HWND + current listed PID lifetime.
#[derive(Default)]
pub struct Lister {
    cache: RefCell<WindowCache>,
}

pub(crate) fn class(h: HWND) -> String {
    let mut b = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}
fn cloaked(h: HWND) -> bool {
    let mut v = 0u32;
    unsafe {
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut v as *mut _ as _, 4);
    }
    v != 0
}
pub fn title(h: isize) -> String {
    let mut b = [0u16; 512];
    let n = unsafe { GetWindowTextW(hwnd(h), &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

/// A transparent window that lets clicks through.
fn click_through(ex: WINDOW_EX_STYLE) -> bool {
    ex.contains(WS_EX_TRANSPARENT | WS_EX_LAYERED)
}
/// Overlays that never take focus or clicks do not count as full-screen apps.
fn overlay_style(ex: WINDOW_EX_STYLE) -> bool {
    click_through(ex) || ex.contains(WS_EX_NOACTIVATE)
}

/// Would the taskbar show it?
fn on_taskbar(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() {
            return false;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongW(h, GWL_EXSTYLE) as u32);
        if click_through(ex) {
            return false;
        }
        let forced = ex.contains(WS_EX_APPWINDOW);
        if !forced && (ex.contains(WS_EX_TOOLWINDOW) || ex.contains(WS_EX_NOACTIVATE) || GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid())) {
            return false;
        }
        // Apps may ask the taskbar to leave a window out.
        if !GetPropW(h, w!("ITaskList_Deleted")).is_invalid() || cloaked(h) {
            return false;
        }
        !matches!(class(h).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
    }
}

fn window_aumid(h: HWND) -> Option<String> {
    unsafe {
        let s: IPropertyStore = SHGetPropertyStoreForWindow(h).ok()?;
        let v = s.GetValue(&PKEY_AppUserModel_ID).ok()?;
        let t = v.to_string();
        (!t.is_empty()).then_some(t)
    }
}
fn process_aumid(pid: u32) -> Option<String> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut b, mut n) = ([0u16; 256], 256u32);
        let r = GetApplicationUserModelId(p, &mut n, Some(PWSTR(b.as_mut_ptr())));
        let _ = CloseHandle(p);
        r.is_ok().then(|| text(&b))
    }
}
fn listed_pid(h: HWND) -> u32 {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        // Store apps live inside a frame that belongs to someone else.
        if class(h) == "ApplicationFrameWindow" {
            if let Ok(c) = FindWindowExW(Some(h), None, w!("Windows.UI.Core.CoreWindow"), None) {
                GetWindowThreadProcessId(c, Some(&mut pid));
            }
        }
        pid
    }
}
fn owner_of(h: HWND, pid: u32) -> Option<Owner> {
    let owner = Owner { aumid: window_aumid(h).or_else(|| process_aumid(pid)).unwrap_or_default(), exe: process_path(pid).unwrap_or_default(), pid };
    // A newly queried HWND may have been replaced during the slower COM or
    // process metadata lookup; never cache identities assembled across owners.
    (pid != 0 && listed_pid(h) == pid).then_some(owner)
}
/// Recheck the catalog identity before using a taskbar tile that may still
/// contain a handle reused by another process. Hosted Store apps use the
/// same content PID rule as the original window enumeration.
pub fn matches_listed_pid(h:isize,expected:u32)->bool {
    expected!=0 && exists(h) && listed_pid(hwnd(h))==expected
}

impl Lister {
    /// Front to back.
    pub fn list(&self) -> Vec<Win> {
        unsafe extern "system" fn add(h: HWND, l: LPARAM) -> BOOL {
            unsafe { (*(l.0 as *mut Vec<HWND>)).push(h) };
            true.into()
        }
        let mut all: Vec<HWND> = Vec::with_capacity(256);
        unsafe {
            let _ = EnumWindows(Some(add), LPARAM(&mut all as *mut _ as isize));
        }
        let mut cache = self.cache.borrow_mut();
        let now = Instant::now();
        let out: Vec<Win> = all
            .into_iter()
            .filter(|h| on_taskbar(*h))
            .filter_map(|h| {
                let t = title(id(h));
                if t.is_empty() {
                    return None;
                }
                let pid = listed_pid(h);
                let entry = cache.observe(id(h), pid, now, || owner_of(h, pid))?;
                let monitor = unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST).0 as isize };
                let minimized = unsafe { IsIconic(h).as_bool() };
                if !minimized || entry.extent.is_none() {
                    let mut r = RECT::default();
                    unsafe {
                        if minimized {
                            let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
                            if GetWindowPlacement(h, &mut p).is_ok() {
                                r = p.rcNormalPosition;
                                if p.flags.0 & WPF_RESTORETOMAXIMIZED.0 != 0 {
                                    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
                                    if GetMonitorInfoW(HMONITOR(monitor as _), &mut info).as_bool() {
                                        r = info.rcWork;
                                    }
                                }
                            }
                        } else {
                            let _ = GetWindowRect(h, &mut r);
                        }
                    }
                    if r.right > r.left && r.bottom > r.top {
                        entry.extent = Some((r.right - r.left, r.bottom - r.top));
                    }
                }
                let extent = entry.extent.unwrap_or((16, 9));
                let o = &entry.owner;
                Some(Win { hwnd: id(h), title: t, aumid: o.aumid.clone(), exe: o.exe.clone(), pid: o.pid, minimized, extent, monitor })
            })
            .collect();
        let live: std::collections::HashSet<isize> = out.iter().map(|w| w.hwnd).collect();
        cache.retain(|h| live.contains(&h));
        out
    }
}

pub fn foreground() -> isize {
    unsafe { id(GetForegroundWindow()) }
}
/// The window itself, or the main one if it is a dialog of it.
pub fn root_owner(h: isize) -> isize {
    unsafe { id(GetAncestor(hwnd(h), GA_ROOTOWNER)) }
}
pub fn pid(h: HWND) -> u32 {
    let mut p = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut p)) };
    p
}
pub fn exists(h: isize) -> bool {
    unsafe { IsWindow(Some(hwnd(h))).as_bool() }
}
/// Outcome of one attempt to give a selected window the foreground.
/// A successful API call alone is not proof that an asynchronous restore or focus completed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activation {
    Focused,
    Pending,
    Unavailable,
}

fn visible_target(w: HWND) -> bool {
    unsafe { IsWindow(Some(w)).as_bool() && IsWindowVisible(w).as_bool() && !cloaked(w) }
}

/// A popup with its own taskbar entry is a separately selectable window, not
/// the root window's substitute, unless that root is disabled by a modal dialog.
fn owned_dialog(w: HWND, popup: HWND) -> bool {
    popup != w && visible_target(popup) && unsafe {
        GetAncestor(popup, GA_ROOTOWNER) == GetAncestor(w, GA_ROOTOWNER)
            && (!on_taskbar(popup) || WINDOW_STYLE(GetWindowLongW(w, GWL_STYLE) as u32).contains(WS_DISABLED))
    }
}

/// Prefer the selected window's visible owned popup (for example, a modal dialog).
/// A stale, hidden or cloaked last-active popup must not intercept the request.
fn activation_target(w: HWND) -> Option<HWND> {
    if !visible_target(w) {
        return None;
    }
    let popup = unsafe { GetLastActivePopup(w) };
    Some(if owned_dialog(w, popup) { popup } else { w })
}

fn observed_activation(eligible: bool, restored: bool, focused: bool) -> Activation {
    match (eligible, restored, focused) {
        (false, _, _) => Activation::Unavailable,
        (true, true, true) => Activation::Focused,
        _ => Activation::Pending,
    }
}

/// Read-only check: the chosen window or its visible dialog actually owns the foreground.
pub fn activation_status(h: isize) -> Activation {
    let w = hwnd(h);
    let Some(target) = activation_target(w) else { return Activation::Unavailable };
    unsafe {
        let front = GetForegroundWindow();
        // Accept an owned dialog of the selected root, but not an unrelated foreground app.
        let selected = front == w || front == target
            || (!front.is_invalid() && GetAncestor(front, GA_ROOTOWNER) == w && owned_dialog(w, front));
        observed_activation(true, !IsIconic(w).as_bool() && (!selected || visible_target(front) && !IsIconic(front).as_bool()), selected)
    }
}

fn compatibility_retry(initial: bool, status: Activation, accepted: bool, restore_requested: bool) -> bool {
    initial && status == Activation::Pending && (!accepted || !restore_requested)
}

/// One bounded explicit activation attempt. Initial commands may reuse the shell's existing
/// foreground hint and compatibility switch; timer retries only request the standard Win32
/// restore and foreground operations. No sleep, cross-thread input attachment or unbounded
/// message wait here, and no synthetic input once the explicit gesture has passed.
pub fn activate_attempt(h: isize, initial: bool) -> Activation {
    let status = activation_status(h);
    if status != Activation::Pending {
        return status;
    }
    let w = hwnd(h);
    unsafe {
        let restore_requested = !IsIconic(w).as_bool() || ShowWindowAsync(w, SW_RESTORE).as_bool();
        let Some(target) = activation_target(w) else { return Activation::Unavailable };
        let accepted = SetForegroundWindow(target).as_bool();
        let status = activation_status(h);
        if !compatibility_retry(initial, status, accepted, restore_requested) {
            return status;
        }
        // With explicit user intent only, retry permissions after a rejected foreground request.
        // The first call often succeeds on a real bar click; don't inject input unnecessarily.
        crate::util::earn_foreground();
        let Some(target) = activation_target(w) else { return Activation::Unavailable };
        let accepted = SetForegroundWindow(target).as_bool();
        let status = activation_status(h);
        if compatibility_retry(initial, status, accepted, restore_requested) {
            // Existing compatibility path, now also covering a denied non-minimized activation.
            // Never use it on timeout/background retries or when the target has disappeared.
            if let Some(target) = activation_target(w) {
                SwitchToThisWindow(target, true);
            }
        }
    }
    activation_status(h)
}

pub fn activate(h: isize) {
    // Keep the legacy behavior for incidental callers such as a drag-hover or focus return.
    // The broader compatibility fallback is reserved for an explicit window selection.
    unsafe {
        let w = hwnd(h);
        if IsIconic(w).as_bool() && !ShowWindowAsync(w, SW_RESTORE).as_bool() {
            crate::util::earn_foreground();
            SwitchToThisWindow(w, true);
        }
    }
    front(h);
}
/// Restore only the window whose real left-button OLE drag hover was verified
/// by the caller. Never synthesize input, borrow focus, or try elevated helpers.
pub fn drag_restore(h:isize,owner:u32)->bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState,VK_LBUTTON};
    let w=hwnd(h);
    if owner==0 || pid(w)!=owner || unsafe{GetAsyncKeyState(VK_LBUTTON.0 as i32)}>=0{return false;}
    let Some(target)=activation_target(w).filter(|t|pid(*t)==owner) else{return false;};
    unsafe {
        if IsIconic(w).as_bool(){let _=ShowWindowAsync(w,SW_RESTORE);}
        if pid(target)!=owner || GetAsyncKeyState(VK_LBUTTON.0 as i32)>=0{return false;}
        GetForegroundWindow()==target || SetForegroundWindow(target).as_bool()
    }
}
/// Give it the keyboard without restoring a minimized window just to return from a popup.
pub fn front(h: isize) {
    let w = hwnd(h);
    let Some(target) = activation_target(w) else { return };
    unsafe {
        if GetForegroundWindow() != target && !SetForegroundWindow(target).as_bool() {
            crate::util::earn_foreground();
            if let Some(target) = activation_target(w) {
                let _ = SetForegroundWindow(target);
            }
        }
    }
}

/// Let whoever wants to come to the front, as far as this is ours to give.
pub fn let_forward() {
    unsafe { let _ = AllowSetForegroundWindow(ASFW_ANY); }
}

/// A user explicitly clicked a launch action in the passive dock.
pub fn let_forward_from_click() {
    unsafe {
        // A pointer-only dock doesn't automatically become the foreground process.
        if AllowSetForegroundWindow(ASFW_ANY).is_err() {
            crate::util::earn_foreground();
            let _ = AllowSetForegroundWindow(ASFW_ANY);
        }
    }
}

#[cfg(test)]
#[test]
fn activation_requires_a_live_restored_foreground() {
    assert_eq!(observed_activation(false, true, true), Activation::Unavailable);
    assert_eq!(observed_activation(true, false, true), Activation::Pending);
    assert_eq!(observed_activation(true, true, false), Activation::Pending);
    assert_eq!(observed_activation(true, true, true), Activation::Focused);
    // A queued restore or activation may take time. Don't send synthetic input merely
    // because a successful request has not yet finished, or on timer retries.
    assert!(!compatibility_retry(true, Activation::Pending, true, true));
    assert!(compatibility_retry(true, Activation::Pending, false, true));
    assert!(compatibility_retry(true, Activation::Pending, true, false));
    assert!(!compatibility_retry(false, Activation::Pending, false, false));
    assert!(!compatibility_retry(true, Activation::Unavailable, false, false));
    assert!(!compatibility_retry(true, Activation::Focused, false, false));
    // A destroyed/missing handle is rejected before any request or input.
    assert_eq!(activation_status(0), Activation::Unavailable);
    assert_eq!(activate_attempt(0, true), Activation::Unavailable);
    assert_eq!(activate_attempt(0, false), Activation::Unavailable);
}

/// Where a window ends up when it is dropped somewhere.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Landing {
    pub monitor: isize,
    /// What will be seen of it, on the desktop.
    pub seen: Rect,
    /// Its real place, which includes the invisible edges that are there to be grabbed.
    place: Rect,
    maximized: bool,
}
fn from(r: RECT) -> Rect {
    rect(r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32)
}
/// Where window `h` goes when it is dropped at that point of the desktop. A maximised one stays
/// maximised and a full-screen one full-screen, so on the screen they are on they go nowhere.
/// Others keep their size.
pub fn landing(h: isize, x: i32, y: i32) -> Option<Landing> {
    unsafe {
        let w = hwnd(h);
        let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        GetWindowPlacement(w, &mut p).ok()?;
        let info = |m: HMONITOR| {
            let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            GetMonitorInfoW(m, &mut i).as_bool().then_some(i)
        };
        let dpi = |m: HMONITOR| {
            let (mut x, mut y) = (96, 96);
            let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y);
            x as f32
        };
        let (was, to) = (MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST));
        let (old, new) = (info(was)?, info(to)?);
        let hidden = IsIconic(w).as_bool();
        let maximized = IsZoomed(w).as_bool() || hidden && p.flags.contains(WPF_RESTORETOMAXIMIZED);
        if maximized && !hidden && was == to {
            return None;
        }
        let mut place = from(p.rcNormalPosition);
        let mut edges = [0.0; 4];
        if !hidden && !maximized {
            let mut r = RECT::default();
            GetWindowRect(w, &mut r).ok()?;
            place = from(r);
            if r == old.rcMonitor {
                let all = from(new.rcMonitor);
                return (was != to).then_some(Landing { monitor: id_of(to), seen: all, place: all, maximized });
            }
            let mut q = RECT::default();
            if DwmGetWindowAttribute(w, DWMWA_EXTENDED_FRAME_BOUNDS, &mut q as *mut _ as _, size_of::<RECT>() as u32).is_ok() {
                edges = [q.left - r.left, q.top - r.top, r.right - q.right, r.bottom - q.bottom].map(|e| e.max(0) as f32);
            }
        }
        let k = dpi(to) / dpi(was);
        let [l, t, r, b] = edges;
        let seen = land(((place.w - l - r) * k, (place.h - t - b) * k), (x as f32, y as f32), from(new.rcWork));
        let place = rect(seen.x - l * k, seen.y - t * k, seen.w + (l + r) * k, seen.h + (t + b) * k);
        Some(Landing { monitor: id_of(to), seen: if maximized { from(new.rcWork) } else { seen }, place, maximized })
    }
}
/// Move it there. `false` when Windows does not allow it, because the program
/// runs as administrator. A program that hangs moves when it is back.
pub fn move_to(h: isize, l: &Landing) -> bool {
    unsafe {
        let (w, r) = (hwnd(h), l.place);
        if IsIconic(w).as_bool() || IsZoomed(w).as_bool() {
            let p = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                flags: WPF_ASYNCWINDOWPLACEMENT,
                showCmd: SW_SHOWNOACTIVATE.0 as u32,
                rcNormalPosition: RECT { left: r.x as i32, top: r.y as i32, right: r.right() as i32, bottom: r.bottom() as i32 },
                ..Default::default()
            };
            if SetWindowPlacement(w, &p).is_err() {
                return false;
            }
        }
        // On a screen with another scale it changes its size by itself, so it is told twice.
        for _ in 0..2 {
            if SetWindowPos(w, None, r.x as i32, r.y as i32, r.w as i32, r.h as i32, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS).is_err() {
                return false;
            }
        }
        if l.maximized {
            let _ = ShowWindowAsync(w, SW_MAXIMIZE);
        }
        true
    }
}
fn id_of(m: HMONITOR) -> isize {
    m.0 as isize
}
pub fn minimize(h: isize) {
    unsafe {
        // A program that runs as administrator does not take this from us, but it does take the command of its own menu.
        if !ShowWindowAsync(hwnd(h), SW_MINIMIZE).as_bool() {
            let _ = PostMessageW(Some(hwnd(h)), WM_SYSCOMMAND, WPARAM(SC_MINIMIZE as usize), LPARAM(0));
        }
    }
}
pub fn close(h: isize) {
    unsafe {
        let _ = PostMessageW(Some(hwnd(h)), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0));
    }
}
pub fn hung(h: isize) -> bool {
    unsafe { IsHungAppWindow(hwnd(h)).as_bool() }
}
/// The process that draws the desktop.
pub fn is_shell(pid: u32) -> bool {
    let mut p = 0;
    unsafe { GetWindowThreadProcessId(GetShellWindow(), Some(&mut p)) };
    pid == 0 || pid == p
}
/// End a program, but never the desktop.
pub fn end_task(pid: u32) -> bool {
    !is_shell(pid) && end(pid)
}
pub fn end(pid: u32) -> bool {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_TERMINATE, false, pid) else { return false };
        let r = TerminateProcess(p, 1).is_ok();
        let _ = CloseHandle(p);
        r
    }
}
/// `None` means the token could not be inspected. Never ask for UAC on that assumption alone.
pub fn confirmed_elevated(pid: u32) -> Option<bool> {
    use windows::Win32::Security::*;
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut t = HANDLE::default();
        let mut e = TOKEN_ELEVATION::default();
        let mut n = 0;
        let ok = OpenProcessToken(p, TOKEN_QUERY, &mut t).is_ok() && GetTokenInformation(t, TokenElevation, Some(&mut e as *mut _ as _), size_of::<TOKEN_ELEVATION>() as u32, &mut n).is_ok();
        let _ = CloseHandle(t);
        let _ = CloseHandle(p);
        ok.then_some(e.TokenIsElevated != 0)
    }
}

pub fn elevated(pid: u32) -> bool { confirmed_elevated(pid).unwrap_or(true) }

/// The actual desktop is a window too. Show Desktop may move it *above* the
/// old app windows without minimizing them, particularly elevated full-screen
/// games. Keep those windows in the dock/switcher, but not in coverage tests.
pub struct DesktopStack {
    ranks: Option<HashMap<isize, usize>>,
    desktop: Option<usize>,
}

impl DesktopStack {
    fn from_order(all: &[isize], desktop: &[isize]) -> Self {
        let ranks: HashMap<_, _> = all.iter().enumerate().map(|(i, &w)| (w, i)).collect();
        let desktop = desktop.iter().filter_map(|h| ranks.get(h).copied()).min();
        Self { ranks: Some(ranks), desktop }
    }

    /// Fresh front-to-back rank, only if the window is in front of the desktop.
    /// On a failed enumeration, preserve the caller's cached order.
    pub fn rank(&self, h: isize) -> Option<usize> {
        let rank = match &self.ranks {
            Some(ranks) => *ranks.get(&h)?,
            None => 0,
        };
        self.desktop.is_none_or(|d| rank < d).then_some(rank)
    }

    /// Numeric rank for the optional, medium-only shell diagnostic.
    pub fn desktop_rank(&self) -> Option<usize> { self.desktop }
}

/// The shell's desktop host spans the virtual desktop. Some Windows versions
/// host its icon view in a WorkerW instead of Progman. Only accept an alternate
/// belonging to the actual shell and owning DefView (not any wallpaper WorkerW);
/// its stacking still matters after another window receives focus.
pub fn desktop_stack() -> DesktopStack {
    unsafe extern "system" fn add(h: HWND, l: LPARAM) -> BOOL {
        unsafe { (*(l.0 as *mut Vec<isize>)).push(id(h)) };
        true.into()
    }
    unsafe {
        let shell = GetShellWindow();
        let mut all = Vec::with_capacity(256);
        if EnumWindows(Some(add), LPARAM(&mut all as *mut _ as isize)).is_err() {
            return DesktopStack { ranks: None, desktop: None };
        }
        let mut desktop = Vec::with_capacity(2);
        let owner = pid(shell);
        if !shell.is_invalid() && owner != 0 {
            if IsWindowVisible(shell).as_bool() && !cloaked(shell) {
                desktop.push(id(shell));
            }
            for h in all.iter().copied().map(hwnd) {
                if h != shell && pid(h) == owner && class(h) == "WorkerW"
                    && IsWindowVisible(h).as_bool() && !cloaked(h)
                    && FindWindowExW(Some(h), None, w!("SHELLDLL_DefView"), None).is_ok()
                {
                    desktop.push(id(h));
                }
            }
        }
        DesktopStack::from_order(&all, &desktop)
    }
}

fn is_fullscreen_window(class: &str, style: WINDOW_STYLE, zoomed: bool, r: RECT, q: RECT) -> bool {
    if matches!(class, "Progman" | "WorkerW" | "Shell_TrayWnd" | "XamlExplorerHostIslandWindow" | "IslandWindow" | "Windows.UI.Core.CoreWindow" | "ForegroundStaging" | "MultitaskingViewFrame") {
        return false;
    }
    // Programs that draw their own title bar clear `WS_CAPTION`, or resize to `rcWork` without
    // `WS_MAXIMIZE`, and while the taskbar is hidden `rcWork` is the whole screen.
    // Being maximised alone says nothing: a browser that was maximised still is while it plays a video in full
    // screen, but it has taken its frame off.
    let resizable = style.contains(WS_THICKFRAME);
    let maximised = zoomed || style.contains(WS_MAXIMIZE);
    if maximised && (resizable || style.contains(WS_CAPTION)) || resizable && !style.contains(WS_POPUP) {
        return false;
    }
    r.left <= q.left && r.top <= q.top && r.right >= q.right && r.bottom >= q.bottom
}

/// The monitor a window covers completely, taskbar area included.
pub fn fullscreen(h: isize) -> Option<isize> {
    unsafe {
        let w = hwnd(h);
        if h == 0
            || w == GetShellWindow() || w == GetDesktopWindow()
            || !IsWindowVisible(w).as_bool() || IsIconic(w).as_bool()
            || cloaked(w)
            || matches!(class(w).as_str(), "#32769" | "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "XamlExplorerHostIslandWindow" | "ForegroundStaging" | "MultitaskingViewFrame")
        {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(w, Some(&mut pid));
        if pid == GetCurrentProcessId() {
            return None;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongW(w, GWL_EXSTYLE) as u32);
        if overlay_style(ex) {
            return None;
        }
        let mut r = RECT::default();
        GetWindowRect(w, &mut r).ok()?;
        let m = MonitorFromWindow(w, MONITOR_DEFAULTTONULL);
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(m, &mut i).as_bool() {
            return None;
        }
        let style = WINDOW_STYLE(GetWindowLongW(w, GWL_STYLE) as u32);
        is_fullscreen_window(&class(w), style, IsZoomed(w).as_bool(), r, i.rcMonitor).then_some(m.0 as isize)
    }
}
/// Auto-hide on some Explorer configurations leaves a thin physical activation strip.
fn covers_monitor(r: RECT, q: RECT, captioned: bool) -> bool {
    let margin = if captioned { 0 } else { 2 };
    r.left <= q.left + margin && r.top <= q.top + margin && r.right >= q.right - margin && r.bottom >= q.bottom - margin
}

#[cfg(test)]
#[test]
fn desktop_stack_excludes_covered_fullscreen_without_losing_window_identity() {
    // A high-integrity fullscreen app can stay visible and noniconic below
    // the raised desktop; an ordinary window above it may be on another monitor.
    let (secondary, game, desk, other) = (21, 22, 23, 24);
    let first = DesktopStack::from_order(&[game, secondary, other, desk], &[desk]);
    assert_eq!(first.rank(game), Some(0));
    let shown = DesktopStack::from_order(&[desk, game, secondary, other], &[desk]);
    assert_eq!(shown.rank(game), None);
    assert_eq!(shown.rank(secondary), None);
    let partial = DesktopStack::from_order(&[secondary, desk, game, other], &[desk]);
    assert_eq!(partial.rank(secondary), Some(0));
    assert_eq!(partial.rank(game), None);
    let restore = DesktopStack::from_order(&[secondary, game, desk, other], &[desk]);
    assert_eq!(restore.rank(game), Some(1));
    assert_eq!(restore.rank(9999), None);
    let alternate = DesktopStack::from_order(&[secondary, other, game, desk], &[desk, other]);
    assert_eq!(alternate.rank(game), None);
    assert_eq!(alternate.rank(secondary), Some(0));
    // A missing native desktop (fixture or Explorer restart) imposes no cutoff.
    let no_shell = DesktopStack::from_order(&[game, secondary], &[desk]);
    assert_eq!(no_shell.rank(game), Some(0));
}

#[cfg(test)]
#[test]
fn near_fullscreen_borderless_windows_keep_the_edge() {
    let monitor = RECT { left: -1920, top: 0, right: 0, bottom: 1080 };
    let almost = RECT { bottom: 1078, ..monitor };
    assert!(covers_monitor(monitor, monitor, true));
    assert!(covers_monitor(almost, monitor, false));
    assert!(!covers_monitor(almost, monitor, true));
    assert!(!covers_monitor(RECT { bottom: 1024, ..monitor }, monitor, false));
}

/// Does what is visible of a window reach into this part of a monitor (`left, top, right, bottom`)?
pub fn reaches(h: isize, monitor: isize, (l, t, r, b): (i32, i32, i32, i32)) -> bool {
    unsafe {
        let w = hwnd(h);
        // A window may have been minimized/hidden since the last catalog read.
        if !IsWindowVisible(w).as_bool() || IsIconic(w).as_bool() || cloaked(w) {
            return false;
        }
        // A maximised window hangs a little over the edges, into the next monitor.
        if IsZoomed(w).as_bool() && MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST).0 as isize != monitor {
            return false;
        }
        let mut q = RECT::default();
        // Without the invisible edges that are there to be grabbed.
        if DwmGetWindowAttribute(w, DWMWA_EXTENDED_FRAME_BOUNDS, &mut q as *mut _ as _, size_of::<RECT>() as u32).is_err() && GetWindowRect(w, &mut q).is_err() {
            return false;
        }
        q.left < r && q.right > l && q.top < b && q.bottom > t
    }
}
/// Windows itself says a full-screen game is running.
pub fn game_running() -> bool {
    unsafe { SHQueryUserNotificationState().is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN) }
}
/// Windows keeps a list of the games it has seen, for its Game Bar and Game Mode. It knows those that come from no shop
/// and those that fill the screen with an ordinary window. `exe` is a full path in small letters.
pub fn listed_game(exe: &str) -> bool {
    const LIST: &str = r"System\GameConfigStore\Children";
    /// A game started for the first time may join the list a moment later, so a no is asked about again.
    const AGAIN: Duration = Duration::from_secs(5);
    thread_local!(static LAST: RefCell<(String, bool, Option<Instant>)> = const { RefCell::new((String::new(), false, None)) });
    if exe.is_empty() {
        return false;
    }
    LAST.with_borrow_mut(|last| {
        if last.0 != exe || !last.1 && last.2.is_none_or(|t| t.elapsed() > AGAIN) {
            let yes = reg_keys(HKEY_CURRENT_USER, LIST).iter().any(|k| reg_text(HKEY_CURRENT_USER, &format!("{LIST}\\{k}"), "MatchedExeFullPath").is_some_and(|p| p.to_lowercase() == exe));
            *last = (exe.into(), yes, Some(Instant::now()));
        }
        last.1
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    /// Something appeared, disappeared, moved between desktops, was dropped somewhere or minimised.
    List,
    /// Another process took the foreground.
    Foreground,
    /// The window in front moved or changed size; only with `FOLLOW`.
    Moved,
}

/// Report `Change::Moved` as well.
pub static FOLLOW: AtomicBool = AtomicBool::new(false);
/// While a window is dragged it moves with every step of the mouse; this often is enough.
const MOVES: Duration = Duration::from_millis(50);

thread_local! {
    static POST: RefCell<Option<Post<Change>>> = const { RefCell::new(None) };
    static FOLLOWED: Cell<Option<HWINEVENTHOOK>> = const { Cell::new(None) };
    static MOVED: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Watch for what the shell hook does not report. Runs on its own thread; costs nothing while nothing happens.
pub fn watch(post: Post<Change>) {
    unsafe extern "system" fn hook(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
        if obj != OBJID_WINDOW.0 || child != 0 || h.is_invalid() {
            return;
        }
        if matches!(ev, EVENT_OBJECT_SHOW | EVENT_OBJECT_UNCLOAKED) && crate::taskbar::cover_shown(h) {
            return;
        }
        let what = match ev {
            EVENT_SYSTEM_FOREGROUND => {
                crate::shell_trace::foreground("foreground", h);
                follow(h);
                // Win+D can raise the desktop over an app with no minimize event.
                Change::List
            }
            EVENT_SYSTEM_MOVESIZEEND if !FOLLOW.load(Relaxed) => return,
            EVENT_SYSTEM_MOVESIZEEND => Change::Moved,
            EVENT_OBJECT_LOCATIONCHANGE => {
                let now = Instant::now();
                if unsafe { GetAncestor(h, GA_ROOT) } != h || MOVED.get().is_some_and(|t| now - t < MOVES) {
                    return;
                }
                MOVED.set(Some(now));
                Change::Moved
            }
            EVENT_OBJECT_SHOW => return,
            _ => Change::List,
        };
        POST.with_borrow(|p| {
            if let Some(p) = p {
                p(what)
            }
        });
    }
    /// Places are reported for everything that moves, the pointer included, so listen to one thread only.
    fn follow(h: HWND) {
        unsafe {
            if let Some(old) = FOLLOWED.take() {
                let _ = UnhookWinEvent(old);
            }
            if FOLLOW.load(Relaxed) {
                let thread = GetWindowThreadProcessId(h, None);
                if thread != 0 {
                    let e = EVENT_OBJECT_LOCATIONCHANGE;
                    FOLLOWED.set(Some(SetWinEventHook(e, e, None, Some(hook), 0, thread, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS)));
                }
            }
        }
    }
    crate::util::thread("windows", move || unsafe {
        POST.set(Some(post));
        for (a, b) in [
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND),
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW),
        ] {
            SetWinEventHook(a, b, None, Some(hook), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        }
        follow(GetForegroundWindow());
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
    });
}

/// A readable name for a program without one: its file description, else the file name.
pub fn describe(exe: &str) -> String {
    use windows::Win32::Storage::FileSystem::*;
    let read = || unsafe {
        let p = HSTRING::from(exe);
        let n = GetFileVersionInfoSizeW(&p, None);
        if n == 0 {
            return None;
        }
        let mut b = vec![0u8; n as usize];
        GetFileVersionInfoW(&p, None, n, b.as_mut_ptr() as _).ok()?;
        let (mut q, mut len) = (std::ptr::null_mut(), 0u32);
        if !VerQueryValueW(b.as_ptr() as _, w!(r"\VarFileInfo\Translation"), &mut q, &mut len).as_bool() || len < 4 {
            return None;
        }
        let t = std::slice::from_raw_parts(q as *const u16, 2);
        let key = HSTRING::from(format!(r"\StringFileInfo\{:04x}{:04x}\FileDescription", t[0], t[1]));
        if !VerQueryValueW(b.as_ptr() as _, &key, &mut q, &mut len).as_bool() || len < 2 {
            return None;
        }
        let s = text(std::slice::from_raw_parts(q as *const u16, len as usize));
        (!s.trim().is_empty()).then(|| s.trim().to_string())
    };
    read().unwrap_or_else(|| file_stem(exe))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_windows_never_saw_as_a_game_is_not_listed() {
        assert!(!listed_game(""));
        assert!(!listed_game(r"c:\windows\explorer.exe"));
    }
    #[test]
    #[ignore = "needs a computer that has played something"]
    fn games_windows_has_seen_are_listed() {
        let list = r"System\GameConfigStore\Children";
        let all: Vec<_> = reg_keys(HKEY_CURRENT_USER, list).iter().filter_map(|k| reg_text(HKEY_CURRENT_USER, &format!("{list}\\{k}"), "MatchedExeFullPath")).collect();
        assert!(!all.is_empty());
        for p in all {
            assert!(listed_game(&p.to_lowercase()), "{p}");
        }
    }
    #[test]
    fn borderless_maximised_windows_are_not_full_screen() {
        let screen = RECT { left: 0, top: 0, right: 2560, bottom: 1600 };
        let over = RECT { left: -7, top: -7, right: 2567, bottom: 1607 };
        assert!(is_fullscreen_window("Chrome_WidgetWin_1", WS_POPUP, false, screen, screen));
        assert!(is_fullscreen_window("UnityWndClass", WINDOW_STYLE(0), false, screen, screen));
        assert!(is_fullscreen_window("Chrome_WidgetWin_1", WS_MAXIMIZE | WS_SYSMENU, true, screen, screen), "a video in a browser that was maximised");
        assert!(!is_fullscreen_window("Chrome_WidgetWin_1", WS_CAPTION | WS_THICKFRAME | WS_MAXIMIZE, true, over, screen));
        assert!(!is_fullscreen_window("Chrome_WidgetWin_1", WS_POPUP | WS_THICKFRAME | WS_MAXIMIZE, true, screen, screen));
        assert!(!is_fullscreen_window("Chrome_WidgetWin_1", WS_THICKFRAME, false, screen, screen));
        assert!(!is_fullscreen_window("IslandWindow", WS_POPUP, false, screen, screen));
        assert!(!is_fullscreen_window("Windows.UI.Core.CoreWindow", WS_POPUP, false, screen, screen));
    }
    #[test]
    fn click_through_and_overlay_styles() {
        assert!(click_through(WS_EX_TRANSPARENT | WS_EX_LAYERED));
        assert!(click_through(WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_TOPMOST));
        assert!(!click_through(WS_EX_TRANSPARENT));
        assert!(!click_through(WS_EX_LAYERED));
        assert!(!click_through(WINDOW_EX_STYLE(0)));
        assert!(overlay_style(WS_EX_TRANSPARENT | WS_EX_LAYERED));
        assert!(overlay_style(WS_EX_NOACTIVATE));
        assert!(!overlay_style(WS_EX_TOOLWINDOW));
        assert!(!overlay_style(WS_EX_TOPMOST));
    }
}
