//! Open windows: which there are, whose they are, and what can be done with them.
use crate::util::{file_stem, game_registry_text, hwnd, id, process_path, reg_keys_bounded, text};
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

#[path="wins_tray_focus.rs"]
mod tray_focus;
pub use tray_focus::{TrayWindow,TrayReturn,WindowBirth,sole_tray_window,messenger_attention,preview_process_birth};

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

/// An input-transparent layered overlay is neither a task nor a fullscreen app.
fn click_through(ex: WINDOW_EX_STYLE) -> bool {
    ex.contains(WS_EX_TRANSPARENT | WS_EX_LAYERED)
}
fn overlay_style(ex: WINDOW_EX_STYLE) -> bool {
    // A clickable, layered tool can be foreground and cover the whole
    // monitor without being a task. Do not hide Smooth or yield its keys
    // for that overlay. A genuine application explicitly opting in via
    // APPWINDOW retains the old fullscreen geometry test; the existing
    // click-through and no-activate exclusions still apply.
    let non_task_tool=ex.contains(WS_EX_TOOLWINDOW | WS_EX_LAYERED) && !ex.contains(WS_EX_APPWINDOW);
    click_through(ex) || ex.contains(WS_EX_NOACTIVATE) || non_task_tool
}

/// Would the taskbar show it?
fn on_taskbar(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() {
            return false;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongW(h, GWL_EXSTYLE) as u32);
        if click_through(ex) { return false; }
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
pub(crate) fn process_aumid(pid: u32) -> Option<String> {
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

/// Profile pins require the current per-window property, never the process
/// AUMID fallback used for ordinary applications or a cached HWND identity.
pub fn exact_window_identity(h: isize, expected_pid: u32) -> Option<(String, String)> {
    if !matches_listed_pid(h, expected_pid) { return None; }
    let identity = (window_aumid(hwnd(h))?, process_path(expected_pid)?);
    matches_listed_pid(h, expected_pid).then_some(identity)
}

/// Only a freshly observed noncached current owner can mint a preview
/// receipt. The caller also proves unchanged process/thread lifetimes both
/// before and after this slower read; a title or a cached owner is not proof.
pub fn preview_owner_matches(h:isize,expected:u32,aumid:&str,exe:&str)->bool{
    let w=hwnd(h);
    matches_listed_pid(h,expected)&&on_taskbar(w)
        &&owner_of(w,expected).is_some_and(|o|o.matches_preview(expected,aumid,exe))
        &&matches_listed_pid(h,expected)&&on_taskbar(w)
}

impl Lister {
    /// Shell create/destroy/replace is a real lifetime boundary even when
    /// the next enumeration happens to reuse the same numeric listed PID.
    pub fn retire_owner(&self,h:isize){self.cache.borrow_mut().forget(h);}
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
/// A real external native window move/size is the only reason to yield
/// an auto-hidden edge. Mouse-down alone also describes OLE, selection,
/// and our own drags, none of which should disable the wake strip.
fn move_size_proven(in_loop:bool, foreground:(u32,u32), moved:(u32,u32), own:u32, top_level:bool, stable:bool)->bool {
    in_loop&&foreground.0!=0&&foreground.1!=0&&foreground.0!=own
        && foreground==moved&&top_level&&stable
}
pub fn external_move_size()->bool {
    unsafe{
        let front=GetForegroundWindow();
        let mut front_pid=0;
        let thread=GetWindowThreadProcessId(front,Some(&mut front_pid));
        if thread==0||front_pid==0||front_pid==GetCurrentProcessId(){return false;}
        let root=GetAncestor(front,GA_ROOTOWNER);
        if root.is_invalid(){return false;}
        let mut info=GUITHREADINFO{cbSize:std::mem::size_of::<GUITHREADINFO>() as u32,..Default::default()};
        if GetGUIThreadInfo(thread,&mut info).is_err()||!info.flags.contains(GUI_INMOVESIZE){return false;}
        let moved=info.hwndMoveSize;
        let mut moved_pid=0;
        let moved_thread=GetWindowThreadProcessId(moved,Some(&mut moved_pid));
        let top_level=!moved.is_invalid()&&IsWindow(Some(moved)).as_bool()&&GetAncestor(moved,GA_ROOT)==moved
            &&GetAncestor(moved,GA_ROOTOWNER)==root;
        if !top_level||(front_pid,thread)!=(moved_pid,moved_thread){return false;}
        // Positive proof is sampled again after identity checks: a delayed
        // move-end or an unrelated foreground is not authority to hide.
        let mut again=GUITHREADINFO{cbSize:std::mem::size_of::<GUITHREADINFO>() as u32,..Default::default()};
        if GetGUIThreadInfo(thread,&mut again).is_err()||again.hwndMoveSize!=moved||!again.flags.contains(GUI_INMOVESIZE){return false;}
        let mut current_pid=0;
        let mut current_moved_pid=0;
        let stable=GetForegroundWindow()==front&&GetWindowThreadProcessId(front,Some(&mut current_pid))==thread
            &&current_pid==front_pid&&GetAncestor(front,GA_ROOTOWNER)==root
            &&GetWindowThreadProcessId(moved,Some(&mut current_moved_pid))==moved_thread&&current_moved_pid==moved_pid
            &&GetAncestor(moved,GA_ROOT)==moved&&GetAncestor(moved,GA_ROOTOWNER)==root&&GetForegroundWindow()==front;
        move_size_proven(true,(front_pid,thread),(moved_pid,moved_thread),GetCurrentProcessId(),top_level,stable)
    }
}
#[test]
fn external_native_move_requires_current_live_foreground_thread(){
    let owner=(7,8);
    assert!(move_size_proven(true,owner,owner,1,true,true));
    assert!(!move_size_proven(false,owner,owner,1,true,true)); // OLE or ordinary pointer
    assert!(!move_size_proven(true,owner,owner,7,true,true)); // our own window
    assert!(!move_size_proven(true,owner,(7,9),1,true,true)); // unrelated same-process thread
    assert!(!move_size_proven(true,owner,(0,0),1,true,true)); // invalid HWND
    assert!(!move_size_proven(true,owner,owner,1,false,true)); // child/subcontrol
    assert!(!move_size_proven(true,owner,owner,1,true,false)); // changed foreground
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
/// Preview-origin OLE restores reprove the immutable caller receipt before
/// each native mutation, not just before resolving the current raw HWND.
pub fn preview_drag_restore(h:isize,owner:u32,mut current:impl FnMut()->bool)->bool{
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState,VK_LBUTTON};
    let w=hwnd(h);
    let held=||unsafe{GetAsyncKeyState(VK_LBUTTON.0 as i32)}<0;
    if owner==0||!held()||!current()||pid(w)!=owner{return false;}
    let Some(target)=activation_target(w).filter(|t|pid(*t)==owner)else{return false;};
    let Some(birth)=WindowBirth::capture(id(target)).filter(|b|b.pid()==owner)else{return false;};
    unsafe{
        if IsIconic(w).as_bool(){
            if !held()||!current()||!birth.live()||activation_target(w)!=Some(target){return false;}
            let _=ShowWindowAsync(w,SW_RESTORE);
        }
        if !held()||!current()||!birth.live()||activation_target(w)!=Some(target){return false;}
        GetForegroundWindow()==target||SetForegroundWindow(target).as_bool()
    }
}
/// After a preview move, only the same proved window and its exact current
/// visible modal may be focused. Never re-resolve another HWND to gain focus.
pub fn preview_front(h:isize,owner:u32,mut current:impl FnMut()->bool){
    let w=hwnd(h);
    if owner==0||!current()||pid(w)!=owner{return;}
    let Some(target)=activation_target(w).filter(|t|pid(*t)==owner)else{return;};
    let Some(birth)=WindowBirth::capture(id(target)).filter(|b|b.pid()==owner)else{return;};
    unsafe{if current()&&birth.live()&&activation_target(w)==Some(target)&&GetForegroundWindow()!=target{
        let _=SetForegroundWindow(target);
    }}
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
    move_to_guarded(h,l,||true).unwrap_or(false)
}
/// None means the original receipt was revoked; Some(false) is a native
/// denial. Windows offers no atomic HWND-lifetime mutation; recheck every
/// actual native write, and never retry with an independently acquired HWND.
pub fn move_to_guarded(h:isize,l:&Landing,mut current:impl FnMut()->bool)->Option<bool>{
    if !current(){return None;}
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
            if !current(){return None;}
            if SetWindowPlacement(w, &p).is_err() {
                return Some(false);
            }
        }
        // On a screen with another scale it changes its size by itself, so it is told twice.
        for _ in 0..2 {
            if !current(){return None;}
            if SetWindowPos(w, None, r.x as i32, r.y as i32, r.w as i32, r.h as i32, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS).is_err() {
                return Some(false);
            }
        }
        if l.maximized {
            if !current(){return None;}
            let _ = ShowWindowAsync(w, SW_MAXIMIZE);
        }
        Some(true)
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

fn is_framed_or_maximized(style: WINDOW_STYLE, zoomed: bool) -> bool {
    let sizable = style.contains(WS_THICKFRAME);
    (zoomed || style.contains(WS_MAXIMIZE)) && (sizable || style.contains(WS_CAPTION))
        || sizable && !style.contains(WS_POPUP)
}

/// Revalidate the monitor of the same handle immediately before scoped actions.
pub fn on_monitor(h: isize, monitor: isize) -> bool {
    h != 0 && monitor != 0 && unsafe { MonitorFromWindow(hwnd(h), MONITOR_DEFAULTTONULL).0 as isize == monitor }
}

/// The monitor a window covers completely, taskbar area included.
pub fn fullscreen(h: isize) -> Option<isize> {
    unsafe {
        let w = hwnd(h);
        if h == 0
            || w == GetShellWindow() || w == GetDesktopWindow()
            || !IsWindowVisible(w).as_bool() || IsIconic(w).as_bool()
            || cloaked(w)
            || matches!(class(w).as_str(), "#32769" | "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "XamlExplorerHostIslandWindow" | "ForegroundStaging" | "MultitaskingViewFrame" | "IslandWindow" | "Windows.UI.Core.CoreWindow")
        {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(w, Some(&mut pid));
        if pid == GetCurrentProcessId() || overlay_style(WINDOW_EX_STYLE(GetWindowLongW(w, GWL_EXSTYLE) as u32)) {
            return None;
        }
        let mut r = RECT::default();
        GetWindowRect(w, &mut r).ok()?;
        let m = MonitorFromWindow(w, MONITOR_DEFAULTTONULL);
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(m, &mut i).as_bool() {
            return None;
        }
        // A maximised window with a caption is not full screen even when it overlaps the edges.
        let style = WINDOW_STYLE(GetWindowLongW(w, GWL_STYLE) as u32);
        if is_framed_or_maximized(style, IsZoomed(w).as_bool()) {
            return None;
        }
        covers_monitor(r, i.rcMonitor, style.contains(WS_CAPTION)).then_some(m.0 as isize)
    }
}
/// Auto-hide on some Explorer configurations leaves a thin physical activation strip.
fn covers_monitor(r: RECT, q: RECT, captioned: bool) -> bool {
    let margin = if captioned { 0 } else { 2 };
    r.left <= q.left + margin && r.top <= q.top + margin && r.right >= q.right - margin && r.bottom >= q.bottom - margin
}

#[cfg(test)]
#[test]
fn fullscreen_and_taskbar_ignore_click_through_overlays() {
    assert!(click_through(WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_TOPMOST));
    assert!(!click_through(WS_EX_LAYERED));
    assert!(!click_through(WS_EX_TRANSPARENT));
    assert!(overlay_style(WS_EX_NOACTIVATE));
    assert!(!overlay_style(WS_EX_TOPMOST | WS_EX_APPWINDOW));
}

#[cfg(test)]
#[test]
fn fullscreen_layered_tools_are_not_tasks_but_explicit_layered_apps_still_count() {
    let tool=WS_EX_LAYERED|WS_EX_TOOLWINDOW;
    assert!(!click_through(tool)); // clickable foreground overlay
    assert!(overlay_style(tool));
    assert!(overlay_style(tool|WS_EX_TOPMOST));
    assert!(!overlay_style(tool|WS_EX_APPWINDOW));
    assert!(!overlay_style(WS_EX_LAYERED|WS_EX_APPWINDOW));
    // Neither layered rendering nor tool style alone proves an overlay.
    assert!(!overlay_style(WS_EX_LAYERED));
    assert!(!overlay_style(WS_EX_TOOLWINDOW));
    assert!(!overlay_style(WINDOW_EX_STYLE(0)));
    // The preexisting transparent/no-activate policy is not weakened.
    assert!(overlay_style(tool|WS_EX_APPWINDOW|WS_EX_TRANSPARENT));
    assert!(overlay_style(tool|WS_EX_APPWINDOW|WS_EX_NOACTIVATE));
    let area=RECT{left:-1920,top:0,right:0,bottom:1080};
    assert!(covers_monitor(area,area,false));
    assert!(!is_framed_or_maximized(WS_POPUP,false));
    // Ordinary and explicit layered borderless apps still reach the
    // preexisting exact monitor geometry check; no blanket game exemption.
    for ex in [WINDOW_EX_STYLE(0),WS_EX_APPWINDOW,WS_EX_LAYERED|WS_EX_APPWINDOW,tool|WS_EX_APPWINDOW]{
        assert!(!overlay_style(ex)&&covers_monitor(area,area,false));
    }
}

#[cfg(test)]
#[test]
fn native_hidden_layered_tool_and_explicit_app_have_distinct_fullscreen_intent() {
    // Synthetic HWNDs only, never shown/activated or placed on a real
    // monitor. Exercise the exact Win32 style read without touching user
    // windows, Explorer, taskbar ownership, or keyboard hooks.
    struct Fixture(HWND);
    impl Drop for Fixture {
        fn drop(&mut self){unsafe{let _=DestroyWindow(self.0);}}
    }
    let tool=WS_EX_LAYERED|WS_EX_TOOLWINDOW;
    for (style,expected) in [(tool,true),(tool|WS_EX_APPWINDOW,false),(WS_EX_LAYERED|WS_EX_APPWINDOW,false)] {
        let fixture=Fixture(unsafe{CreateWindowExW(style,w!("Static"),w!("Smooth fullscreen style fixture"),
            WS_POPUP,0,0,1,1,None,None,None,None).unwrap()});
        let observed=WINDOW_EX_STYLE(unsafe{GetWindowLongW(fixture.0,GWL_EXSTYLE)} as u32);
        assert!(observed.contains(style));
        assert!(!unsafe{IsWindowVisible(fixture.0)}.as_bool());
        assert_eq!(overlay_style(observed),expected);
    }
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
fn frameless_maximized_desktop_windows_are_not_fullscreen() {
    assert!(!is_framed_or_maximized(WS_POPUP, false));
    assert!(!is_framed_or_maximized(WS_SYSMENU | WS_MAXIMIZE, true), "fullscreen browser video");
    assert!(is_framed_or_maximized(WS_POPUP | WS_THICKFRAME, true));
    assert!(is_framed_or_maximized(WS_CAPTION | WS_MAXIMIZE, false));
    assert!(is_framed_or_maximized(WS_THICKFRAME, false));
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
    // Refresh a single bounded catalog for all foreground apps (not one read per alternate client).
    const AGAIN: Duration = Duration::from_secs(15);
    thread_local!(static GAMES: RefCell<Option<(Instant, std::collections::HashSet<String>)>> = const { RefCell::new(None) });
    if exe.is_empty() { return false; }
    GAMES.with_borrow_mut(|cache| {
        if cache.as_ref().is_none_or(|(t, _)| t.elapsed() > AGAIN) {
            let paths = reg_keys_bounded(HKEY_CURRENT_USER, LIST, 1024).into_iter()
                .filter_map(|k| game_registry_text(HKEY_CURRENT_USER, &format!(r"{LIST}\{k}"), "MatchedExeFullPath"))
                .map(|p| p.to_lowercase()).collect();
            *cache = Some((Instant::now(), paths));
        }
        cache.as_ref().is_some_and(|(_, paths)| paths.contains(exe))
    })
}

/// What Explorer puts its own surfaces in: the bubbles for volume and brightness, but also Alt+Tab and Task View.
const ISLAND: &str = "XamlExplorerHostIslandWindow";
/// Small enough for a bubble. The others cover the screen, or most of it.
fn bubble_size(r: RECT, screen: RECT) -> bool {
    let size = |r: RECT| (r.right - r.left, r.bottom - r.top);
    let ((w, h), (sw, sh)) = (size(r), size(screen));
    w > 0 && h > 0 && w * 3 < sw && h * 6 < sh
}
fn is_bubble(h: HWND) -> bool {
    unsafe {
        let mut r = RECT::default();
        let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetWindowRect(h, &mut r).is_ok() && GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m).as_bool() && bubble_size(r, m.rcMonitor)
    }
}
/// Hide it, if it is still what it was. Explorer shows it again by itself the next time, whether we are there or not.
pub fn hide_bubble(h: isize) {
    let h = hwnd(h);
    unsafe {
        if IsWindowVisible(h).as_bool() && class(h) == ISLAND && is_bubble(h) {
            // Not waiting: if Explorer hangs, the bar must not hang with it.
            let _ = ShowWindowAsync(h, SW_HIDE);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    Bubble(isize),
    /// Something appeared, disappeared, moved between desktops or was minimised.
    List,
    /// The window in front moved or changed size; only with `FOLLOW`.
    Moved,
    /// A native move/size event only asks the UI to sample current state.
    MoveSize(bool),
}

/// Report `Change::Moved` as well.
pub static FOLLOW: AtomicBool = AtomicBool::new(false);
/// Enable the additional native move-size wake only for auto-hide.
pub static WATCH_MOVE_SIZE: AtomicBool = AtomicBool::new(false);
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
            EVENT_SYSTEM_MOVESIZESTART | EVENT_SYSTEM_MOVESIZEEND if WATCH_MOVE_SIZE.load(Relaxed) => Change::MoveSize(ev==EVENT_SYSTEM_MOVESIZESTART),
            EVENT_SYSTEM_MOVESIZESTART => return,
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
            EVENT_OBJECT_SHOW if class(h)==ISLAND && is_bubble(h)=>Change::Bubble(id(h)),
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
            (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND),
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
