//! Notification-area icons. Programs send them to whatever window is called `Shell_TrayWnd`;
//! this one stands in front of Explorer's, keeps a copy, and passes every message on.
use crate::image::{self, Pixels};
use crate::util::{hwnd, id, text};
use crate::Post;
use std::cell::RefCell;
use std::sync::{Mutex, atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering::{Relaxed, AcqRel, Acquire, Release}}};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[path = "tray_callback.rs"]
mod callback;
#[path = "tray_popup.rs"]
mod popup;
pub use callback::{PopupOwner, ClickOutcome, Delivery, Failure, ForegroundGrant};
pub use popup::sample as popup_sample;

#[derive(Clone, Debug, PartialEq)]
pub struct Icon {
    pub hwnd: isize,
    pub uid: u32,
    guid: u128,
    pub tip: String,
    pub image: Option<std::sync::Arc<Pixels>>,
    pub hidden: bool,
    callback: u32,
    version: u32,
    registration: Option<PopupOwner>,
}

/// The registered notification message and negotiated wire format are part
/// of a click target, even when its visible icon/HWND/UID never change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallbackIdentity {
    pub message: u32,
    pub version: u32,
}

impl Icon {
    pub fn callback_identity(&self) -> CallbackIdentity {
        CallbackIdentity { message: self.callback, version: self.version }
    }
    fn wire(&self) -> callback::Wire {
        callback::Wire { window: self.hwnd, uid: self.uid, guid: self.guid, callback: self.callback, version: self.version }
    }
    /// Immutable snapshot serial (zero means no proven native registration).
    /// At dispatch, also require a live registration/owner proof.
    pub fn registration_id(&self) -> u64 { self.registration.map_or(0, |p| p.registration_id()) }
    /// Native GUIDs survive window recreation; process path and UID are a fallback only.
    pub fn group_identity(&self, process_path: Option<&str>) -> smooth_core::tray_keys::Identity {
        smooth_core::tray_keys::Identity::new(self.guid, process_path, &self.tip, self.uid)
    }
    /// Volume, network, battery and notifications, which Windows itself puts there.
    pub fn of_windows(&self) -> bool {
        (0x7820_AE73..=0x7820_AE76).contains(&(self.guid as u32))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Icons(Vec<Icon>),
    /// An old-style balloon: icon owner, title, text.
    Balloon {
        hwnd: isize,
        title: String,
        body: String,
    },
}

/// One request to add, change or remove an icon, as it travels between processes.
#[derive(Debug, PartialEq)]
struct Request {
    what: u32,
    hwnd: isize,
    uid: u32,
    flags: u32,
    callback: u32,
    hicon: isize,
    tip: String,
    state: u32,
    mask: u32,
    info: String,
    version: u32,
    title: String,
    guid: u128,
}
fn parse(b: &[u8]) -> Option<Request> {
    let u = |at: usize| b.get(at..at + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()));
    let s = |at: usize, n: usize| b.get(at..at + n * 2).map(|x| text(&x.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>())).unwrap_or_default();
    if u(0)? != 0x3475_3423 {
        return None;
    }
    const N: usize = 8;
    Some(Request {
        what: u(4)?,
        // Handles travel as 32 bits and are sign-extended.
        hwnd: u(N + 4)? as i32 as isize,
        uid: u(N + 8)?,
        flags: u(N + 12)?,
        callback: u(N + 16)?,
        hicon: u(N + 20)? as i32 as isize,
        tip: s(N + 24, 128),
        state: u(N + 280).unwrap_or(0),
        mask: u(N + 284).unwrap_or(0),
        info: s(N + 288, 256),
        version: u(N + 800).unwrap_or(0),
        title: s(N + 804, 64),
        guid: b.get(N + 936..N + 952).map_or(0, |x| u128::from_le_bytes(x.try_into().unwrap())),
    })
}

const ADD: u32 = 0;
const MODIFY: u32 = 1;
const DELETE: u32 = 2;
const SETVERSION: u32 = 4;

fn by_guid(r: &Request) -> bool { r.flags & NIF_GUID.0 != 0 && r.guid != 0 }
fn request_index(list: &[Icon], r: &Request) -> Option<Option<usize>> {
    if by_guid(r) { return Some(list.iter().position(|i| i.guid == r.guid)); }
    let mut matching = list.iter().enumerate().filter(|(_, i)| i.hwnd == r.hwnd && i.uid == r.uid);
    let at = matching.next().map(|(n, _)| n);
    // A non-GUID message cannot pick between two icons sharing HWND and UID.
    if matching.next().is_some() { return None; }
    Some(at)
}
/// Apply a request. Returns whether the list changed, or `None` if there was no such icon.
fn apply(list: &mut Vec<Icon>, r: &Request, image: impl Fn(isize) -> Option<Pixels>) -> Option<bool> {
    let at = request_index(list, r)?;
    match r.what {
        DELETE => at.map(|i| {
            list.remove(i);
            true
        }),
        SETVERSION => at.map(|i| {
            // The UI's callback payload changes with the negotiated version.
            // Publish a new snapshot even though the artwork is unchanged.
            let changed = list[i].version != r.version;
            list[i].version = r.version;
            changed
        }),
        ADD | MODIFY => {
            // A late, self-contained update can recover an ADD sent to Explorer during startup.
            let complete = NIF_MESSAGE.0 | NIF_ICON.0;
            if r.what == MODIFY && at.is_none() && (r.hwnd==0 || r.flags & complete != complete || r.callback==0 || r.hicon==0) {
                return None;
            }
            let i = at.unwrap_or_else(|| {
                list.push(Icon { hwnd: r.hwnd, uid: r.uid, guid: if by_guid(r) { r.guid } else { 0 }, tip: String::new(), image: None, hidden: false, callback: 0, version: 0, registration: None });
                list.len() - 1
            });
            let before = list[i].clone();
            let o = &mut list[i];
            // A fresh ADD has not yet negotiated a wire version. It cannot
            // inherit a callback from a prior registration without NIF_MESSAGE.
            if r.what == ADD { o.callback = 0; o.version = 0; }
            // A program that names its icon by GUID may leave its window out of later requests.
            // Keep the one we know, or the icon is taken for dead and removed.
            if r.hwnd != 0 {
                (o.hwnd, o.uid) = (r.hwnd, r.uid);
            }
            if r.flags & NIF_MESSAGE.0 != 0 {
                o.callback = r.callback;
            }
            if r.flags & NIF_TIP.0 != 0 {
                o.tip = r.tip.clone();
            }
            if r.flags & NIF_ICON.0 != 0 {
                if let Some(p) = image(r.hicon) {
                    if o.image.as_deref() != Some(&p) {
                        o.image = Some(p.into());
                    }
                }
            }
            if r.flags & NIF_STATE.0 != 0 && r.mask & NIS_HIDDEN.0 != 0 {
                o.hidden = r.state & NIS_HIDDEN.0 != 0;
            }
            Some(before != list[i] || at.is_none())
        }
        _ => Some(false),
    }
}

struct Host {
    icons: Vec<Icon>,
    post: Post<Event>,
}
thread_local!(static HOST: RefCell<Option<Host>> = const { RefCell::new(None) });
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static STARTING_OR_LIVE: AtomicBool = AtomicBool::new(false);
static REGISTRATIONS: Mutex<Vec<PopupOwner>> = Mutex::new(Vec::new());
static NEXT_REGISTRATION: AtomicU64 = AtomicU64::new(1);

fn next_registration() -> Option<u64> {
    NEXT_REGISTRATION.fetch_update(Relaxed, Relaxed, |n| n.checked_add(1)).ok()
}
fn publish_registrations(icons: &[Icon]) {
    if let Ok(mut live) = REGISTRATIONS.lock() {
        *live = icons.iter().filter_map(|i| i.registration.filter(|p| p.wire == i.wire())).collect();
    }
}
fn retire_registration(old: PopupOwner) {
    if let Ok(mut live) = REGISTRATIONS.lock() { live.retain(|p| *p != old); }
}
fn current_registration(owner: PopupOwner) -> bool {
    WINDOW.load(Acquire) != 0 && REGISTRATIONS.lock().is_ok_and(|live| callback::unique_current(&live, owner))
}
/// The registration was received by the existing tray host, not minted by a
/// cached HWND or a UI index. The Win32 WM_COPYDATA protocol does not furnish
/// an authenticated sender capability; this is only an explicit click on a
/// currently received notification registration, never an elevation relay.
pub fn popup_owner(i: &Icon) -> Option<PopupOwner> {
    let owner = i.registration?;
    if !i.wire().valid() || owner.wire != i.wire() || !current_registration(owner) { return None; }
    if popup::native_owner(i.hwnd) != Some(owner.native) { return None; }
    current_registration(owner).then_some(owner)
}
pub fn registration(i: &Icon) -> Option<u64> { popup_owner(i).map(|p| p.registration_id()) }

/// Revoke an old changed registration before potentially expensive icon/owner
/// reads, then publish the exact observed replacement before any UI event.
fn observed_request(icons: &mut Vec<Icon>, r: &Request, image: impl Fn(isize) -> Option<Pixels>,
    native_owner: impl FnOnce(isize) -> Option<callback::NativeOwner>, next: impl FnOnce() -> Option<u64>,
    retire: impl FnOnce(PopupOwner)) -> Option<(bool, bool)> {
    let previous = request_index(icons, r)?.and_then(|n| icons[n].registration);
    let reannounced = matches!(r.what, ADD | MODIFY) && r.flags & NIF_MESSAGE.0 != 0;
    let potentially_changed = previous.is_some_and(|p| match r.what {
        ADD | DELETE => true,
        SETVERSION => r.version != p.wire.version,
        MODIFY => (reannounced && r.callback != p.wire.callback)
            || (r.hwnd != 0 && (r.hwnd, r.uid) != (p.wire.window, p.wire.uid)),
        _ => false,
    });
    if potentially_changed { retire(previous.unwrap()); }
    let mut changed = apply(icons, r, image)?;
    if matches!(r.what, ADD | MODIFY | SETVERSION) {
        if let Some(n) = request_index(icons, r).flatten() {
            let i = &mut icons[n];
            let wire = i.wire();
            if potentially_changed || reannounced || previous.is_none() || previous.is_some_and(|p| p.wire != wire) {
                // An unchanged explicit NIF_MESSAGE does not withdraw the
                // previous exact lease and then revive its serial. Recheck
                // the observed owner, retaining only an identical live proof.
                // An actual changed wire was retired above before image reads.
                // Inherit only the same *observed* live owner for GUID-only
                // changes, or a request that explicitly supplies the window AND
                // callback. A tooltip update cannot recover an unproved owner.
                let explicit = reannounced && r.hwnd != 0 && r.hwnd == i.hwnd;
                let native = if wire.valid() && (explicit || previous.is_some()) {
                    native_owner(i.hwnd)
                } else { None };
                let replacement = callback::observe(previous, wire, native, explicit, r.what == ADD, next);
                changed |= i.registration != replacement;
                i.registration = replacement;
            }
        }
    }
    Some((changed, potentially_changed))
}
fn apply_received(host: &mut Host, r: &Request) -> Option<bool> {
    let (changed, retired) = observed_request(&mut host.icons, r, |i| image::from_hicon(HICON(i as _)),
        |h| popup::native_owner(h).filter(|n| n.pid != std::process::id()), next_registration, retire_registration)?;
    if changed || retired { publish_registrations(&host.icons); }
    Some(changed)
}

fn explorer() -> Option<HWND> {
    crate::taskbar::explorer_bars().into_iter().next()
}
fn forward(m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let Some(h) = explorer() else { return LRESULT(0) };
    let mut out = 0usize;
    unsafe {
        SendMessageTimeoutW(h, m, w, l, SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG, 1500, Some(&mut out));
    }
    LRESULT(out as isize)
}

/// Keep the ITaskbarList bridge on our receiver only. Explorer and its
/// taskband must both still be live and owned by the verified shell process.
unsafe fn lend_tasks(our: HWND) {
    const NAME: PCWSTR = w!("TaskbandHWND");
    unsafe {
        let target = crate::taskbar::primary_identity().and_then(|(bar, pid)| {
            let taskband = GetPropW(hwnd(bar), NAME);
            if taskband.is_invalid() { return None; }
            let mut owner = 0;
            GetWindowThreadProcessId(HWND(taskband.0), Some(&mut owner));
            (owner == pid && owner != 0).then_some(taskband)
        }).unwrap_or_default();
        if GetPropW(our, NAME) == target { return; }
        let _ = if target.is_invalid() { RemovePropW(our, NAME).map(|_| ()) } else { SetPropW(our, NAME, Some(target)) };
    }
}

const RAISE: usize = 1;

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_COPYDATA => {
                let Some(c) = (l.0 as *const COPYDATASTRUCT).as_ref() else { return forward(m, w, l) };
                if c.dwData != 1 || c.lpData.is_null() {
                    return forward(m, w, l);
                }
                let bytes = std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize);
                let Some(r) = parse(bytes) else { return forward(m, w, l) };
                let mut ok = None;
                let mut events = vec![];
                HOST.with_borrow_mut(|host| {
                    let Some(host) = host else { return };
                    match apply_received(host, &r) {
                        Some(changed) => {
                            ok = Some(LRESULT(1));
                            if changed {
                                events.push((host.post.clone(), Event::Icons(host.icons.clone())));
                            }
                        }
                        None => ok = Some(LRESULT(0)),
                    }
                    if r.what <= MODIFY && r.flags & NIF_INFO.0 != 0 && !r.info.is_empty() {
                        events.push((host.post.clone(), Event::Balloon { hwnd: r.hwnd, title: r.title.clone(), body: r.info.clone() }));
                    }
                });
                for (p, e) in events {
                    p(e);
                }
                // Forward exactly once as before, but do not keep an old local
                // callback live while a changed registration waits on Explorer.
                // A reentrant native request must not publish the older snapshot
                // after this forwarding call returns.
                let through = forward(m, w, l);
                ok.unwrap_or(through)
            }
            WM_TIMER => {
                lend_tasks(h);
                // Explorer raises its own window now and then; whoever is in front gets the icons.
                if FindWindowW(w!("Shell_TrayWnd"), None).is_ok_and(|f| f != h) {
                    let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
                let dead = HOST.with_borrow_mut(|host| {
                    let host = host.as_mut()?;
                    let n = host.icons.len();
                    host.icons.retain(|i| IsWindow(Some(hwnd(i.hwnd))).as_bool());
                    (n != host.icons.len()).then(|| {
                        publish_registrations(&host.icons);
                        (host.post.clone(), host.icons.clone())
                    })
                });
                if let Some((p, i)) = dead {
                    p(Event::Icons(i));
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(h);
                LRESULT(0)
            }
            WM_DESTROY => {
                publish_registrations(&[]);
                let _ = RemovePropW(h, w!("TaskbandHWND"));
                PostQuitMessage(0);
                LRESULT(0)
            }
            // Everything else that programs ask of the taskbar goes to the real one.
            _ if m >= WM_USER => forward(m, w, l),
            _ => DefWindowProcW(h, m, w, l),
        }
    }
}

// Only one host can publish this registration table, including during
// asynchronous startup/teardown. If spawning fails the captured guard drops.
struct HostGuard;
impl Drop for HostGuard {
    fn drop(&mut self) {
        publish_registrations(&[]);
        WINDOW.store(0, Release);
        STARTING_OR_LIVE.store(false, Release);
    }
}
/// Start collecting icons. Programs are asked to send theirs again.
pub fn start(post: Post<Event>) {
    if STARTING_OR_LIVE.compare_exchange(false, true, AcqRel, Acquire).is_err() { return; }
    let guard = HostGuard;
    crate::util::thread("tray", move || unsafe {
        let _guard = guard;
        let Ok(hi) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi.into(), lpszClassName: w!("Shell_TrayWnd"), ..Default::default() };
        RegisterClassW(&wc);
        publish_registrations(&[]);
        HOST.set(Some(Host { icons: vec![], post }));
        let Ok(h) = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("Shell_TrayWnd"), None, WS_POPUP, 0, 0, 0, 0, None, None, Some(hi.into()), None) else { return };
        // Programs look for the notification area inside.
        let _ = CreateWindowExW(Default::default(), w!("Static"), None, WS_CHILD, 0, 0, 0, 0, Some(h), None, Some(hi.into()), None);
        // Programs running as administrator are allowed to talk to us, and so are the ones below.
        let _ = ChangeWindowMessageFilterEx(h, WM_COPYDATA, MSGFLT_ALLOW, None);
        lend_tasks(h);
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        WINDOW.store(id(h), Release);
        SetTimer(Some(h), RAISE, 2000, None);
        let _ = SendNotifyMessageW(HWND_BROADCAST, RegisterWindowMessageW(w!("TaskbarCreated")), WPARAM(0), LPARAM(0));
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
        let _ = UnregisterClassW(w!("Shell_TrayWnd"), Some(hi.into()));
    });
}
pub fn stop() {
    let h = WINDOW.load(Acquire);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(Some(hwnd(h)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        for _ in 0..100 {
            if WINDOW.load(Acquire) == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Click {
    Left,
    /// The second click; the first was already sent.
    Double,
    Right,
    Middle,
}

/// The cached legacy badge must still refer to the same *full* executable
/// path, not just another file with the same basename. Both values come from
/// QueryFullProcessImageName; compare without expanding or following aliases.
fn same_wireless_path(cached: &str, live: &str) -> bool {
    cached.to_ascii_lowercase().ends_with(r"\wirelessbattery.exe") && live.eq_ignore_ascii_case(cached)
}

/// The tray catalogue's executable cache is keyed by HWND; a recycled handle
/// must not turn a stale WirelessBattery badge into a click on another app.
pub fn wireless_callback_matches(i: &Icon, expected_pid: u32, cached: &str) -> bool {
    expected_pid != 0 && owner_pid(i) == expected_pid
        && crate::util::process_path(expected_pid).is_some_and(|live| same_wireless_path(cached, &live))
        && owner_pid(i) == expected_pid
}

fn callback_messages(c: Click, version: u32) -> &'static [u32] {
    match c {
        Click::Left if version >= 3 => &[WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT],
        Click::Left => &[WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP],
        Click::Double => &[WM_MOUSEMOVE, WM_LBUTTONDBLCLK, WM_LBUTTONUP],
        Click::Right if version >= 3 => &[WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU],
        Click::Right => &[WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP],
        Click::Middle => &[WM_MOUSEMOVE, WM_MBUTTONDOWN, WM_MBUTTONUP],
    }
}
/// Notify the current exact registered owner of an explicit tray click.
/// Native acceptance means queued, not opened; a failed foreground grant
/// does not itself justify replay, and a partial callback is never replayed.
pub fn click(i: &Icon, c: Click, x: i32, y: i32, observed: Option<&PopupOwner>,
    headset: Option<(u32, &str)>) -> ClickOutcome {
    let denied = |delivery| ClickOutcome { delivery, foreground: ForegroundGrant::NotAttempted };
    let wire = i.wire();
    if wire.payload(WM_MOUSEMOVE, x, y).is_none() { return denied(Delivery::Invalid); }
    let Some(owner) = popup_owner(i) else { return denied(Delivery::Stale) };
    if observed.is_some_and(|p| *p != owner) { return denied(Delivery::Stale); }
    let current = || {
        if headset.is_some_and(|(pid, path)| pid != owner.pid() || !wireless_callback_matches(i, pid, path)) {
            return false;
        }
        popup_owner(i) == Some(owner)
    };
    if !current() { return denied(Delivery::Stale); }
    let foreground = if unsafe { AllowSetForegroundWindow(owner.pid()) }.is_ok() {
        ForegroundGrant::Granted
    } else { ForegroundGrant::Failed };
    let msgs = callback_messages(c, wire.version);
    let delivery = callback::deliver(msgs, |msg| {
        let (w, l) = wire.payload(msg, x, y).ok_or(Failure::Failed)?;
        if !current() { return Err(Failure::Stale); }
        // The last error is only meaningful for this native send. The native
        // UIPI access-denied result is not a request for elevated IPC.
        unsafe {
            SetLastError(WIN32_ERROR(0));
            SendNotifyMessageW(hwnd(wire.window), wire.callback, WPARAM(w), LPARAM(l))
                .map_err(|e| if e.code().0 as u32 == 0x8007_0005 { Failure::AccessDenied } else { Failure::Failed })
        }
    });
    ClickOutcome { delivery, foreground }
}
pub fn owner_pid(i: &Icon) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd(i.hwnd), Some(&mut pid)) };
    pid
}
pub fn double_click_time() -> std::time::Duration {
    std::time::Duration::from_millis(unsafe { GetDoubleClickTime() } as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wire(what: u32, uid: u32, flags: u32, tip: &str) -> Vec<u8> {
        let mut b = vec![0u8; 8 + 956];
        let mut put = |at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(0, 0x3475_3423);
        put(4, what);
        put(8 + 4, 0xFFFF_FF00);
        put(8 + 8, uid);
        put(8 + 12, flags);
        put(8 + 16, 1234);
        for (i, u) in tip.encode_utf16().enumerate() {
            b[8 + 24 + i * 2..][..2].copy_from_slice(&u.to_le_bytes());
        }
        b
    }
    #[test]
    fn life_of_an_icon() {
        let mut l = vec![];
        let go = |l: &mut Vec<Icon>, b: Vec<u8>| apply(l, &parse(&b).unwrap(), |_| None);
        assert_eq!(go(&mut l, wire(MODIFY, 7, 5, "x")), None, "changing an unknown icon fails");
        assert_eq!(go(&mut l, wire(ADD, 7, 5, "Zażółć")), Some(true));
        assert_eq!((l[0].tip.as_str(), l[0].hwnd, l[0].callback), ("Zażółć", -256, 1234));
        assert_eq!(go(&mut l, wire(MODIFY, 7, 4, "Zażółć")), Some(false), "same tip, nothing to redraw");
        assert_eq!(go(&mut l, wire(DELETE, 7, 0, "")), Some(true));
        assert!(l.is_empty());
    }
    #[test]
    fn wireless_badge_path_must_match_the_actual_full_executable() {
        let cached = r"C:\Devices\WirelessBattery.exe";
        assert!(same_wireless_path(cached, r"c:\devices\wirelessbattery.exe"));
        assert!(!same_wireless_path(cached, r"C:\Other\WirelessBattery.exe"));
        assert!(!same_wireless_path(cached, r"C:\Devices\other.exe"));
        assert!(!same_wireless_path(r"C:\Devices\other.exe", r"C:\Devices\other.exe"));
        assert!(!same_wireless_path("WirelessBattery.exe", "WirelessBattery.exe"));
        assert!(!same_wireless_path(cached, ""));
    }
    #[test]
    fn callback_and_wire_version_changes_publish_even_when_artwork_is_unchanged() {
        let mut icons = vec![];
        let apply_wire = |icons: &mut Vec<Icon>, bytes: Vec<u8>| apply(icons, &parse(&bytes).unwrap(), |_| None);
        assert_eq!(apply_wire(&mut icons, wire(ADD, 7, NIF_MESSAGE.0, "")), Some(true));
        let old = icons[0].clone();
        assert_eq!(old.callback_identity(), CallbackIdentity { message: 1234, version: 0 });
        let mut set = wire(SETVERSION, 7, 0, "");
        set[808..812].copy_from_slice(&4u32.to_le_bytes());
        assert_eq!(apply_wire(&mut icons, set.clone()), Some(true));
        let modern = icons[0].clone();
        assert_eq!(modern.callback_identity(), CallbackIdentity { message: 1234, version: 4 });
        assert_ne!(modern.callback_identity(), old.callback_identity());
        assert_eq!((modern.hwnd, modern.uid, modern.guid), (old.hwnd, old.uid, old.guid));
        assert_eq!(apply_wire(&mut icons, set), Some(false), "same version is not churn");
        let mut change = wire(MODIFY, 7, NIF_MESSAGE.0, "");
        change[24..28].copy_from_slice(&9876u32.to_le_bytes());
        assert_eq!(apply_wire(&mut icons, change.clone()), Some(true));
        assert_eq!(icons[0].callback_identity(), CallbackIdentity { message: 9876, version: 4 });
        assert_eq!((icons[0].hwnd, icons[0].uid, icons[0].guid), (old.hwnd, old.uid, old.guid));
        assert_eq!(apply_wire(&mut icons, change), Some(false), "same callback is not churn");
    }
    #[test]
    fn recover_complete_update_only() {
        let mut icons=vec![];
        let mut req=parse(&wire(MODIFY,7,7,"App")).unwrap();
        req.hicon=1;
        assert_eq!(apply(&mut icons,&req,|_|None),Some(true));
        assert_eq!(icons.len(),1);
    }
    /// As Proton VPN does it: the window comes with the icon and is left out afterwards.
    #[test]
    fn an_icon_named_by_guid_keeps_its_window() {
        let named = |what: u32, window: u32, state: u32| {
            let mut b = wire(what, 0, NIF_GUID.0 | NIF_STATE.0, "");
            let mut put = |at: usize, v: u32| b[8 + at..][..4].copy_from_slice(&v.to_le_bytes());
            put(4, window);
            put(280, state);
            put(284, NIS_HIDDEN.0);
            put(936, 0x5048_7227);
            b
        };
        let mut l = vec![];
        let go = |l: &mut Vec<Icon>, b: Vec<u8>| apply(l, &parse(&b).unwrap(), |_| None);
        assert_eq!(go(&mut l, named(ADD, 67296, NIS_HIDDEN.0)), Some(true));
        assert_eq!(go(&mut l, named(MODIFY, 0, 0)), Some(true), "it comes out of hiding");
        assert_eq!((l.len(), l[0].hwnd, l[0].hidden), (1, 67296, false));
    }
    #[test]
    fn native_guid_icons_with_the_same_uid_keep_distinct_group_keys() {
        let native = |guid: u128| {
            let mut bytes = wire(ADD, 7, NIF_GUID.0 | NIF_TIP.0, "the same app");
            bytes[8 + 936..8 + 952].copy_from_slice(&guid.to_le_bytes());
            parse(&bytes).unwrap()
        };
        let mut l = vec![];
        assert_eq!(apply(&mut l, &native(0x123), |_| None), Some(true));
        assert_eq!(apply(&mut l, &native(0x456), |_| None), Some(true));
        assert_eq!(l.len(), 2);
        // Neither a tooltip nor plain HWND/UID is enough to choose between these icons.
        let keys = smooth_core::tray_keys::Keys::new(l.iter().map(|i| i.group_identity(Some("C:/Apps/Example.exe"))));
        assert_ne!(keys.get(0).unwrap(), keys.get(1).unwrap());
        assert_eq!(keys.resolve("C:/Apps/Example.exe:7"), "C:/Apps/Example.exe:7");
        assert_eq!(apply(&mut l, &parse(&wire(MODIFY, 7, NIF_TIP.0, "ambiguous")).unwrap(), |_| None), None);
        assert!(l.iter().all(|i| i.tip == "the same app"));
    }
    #[test]
    fn observed_registration_is_retired_and_never_resurrected_by_a_tip() {
        let mut icons = vec![];
        let owner = callback::NativeOwner { pid: 3, thread: 4, process_created: 5, thread_created: 6 };
        let request = |what, flags| parse(&wire(what, 7, flags, "VPN")).unwrap();
        let change = |icons: &mut Vec<Icon>, r: Request, n, native, expected| {
            observed_request(icons, &r, |_| None, |_| native, || Some(n), |retired| {
                assert_eq!(Some(retired.registration_id()), expected);
            })
        };
        assert_eq!(change(&mut icons, request(ADD, NIF_MESSAGE.0), 1, Some(owner), None), Some((true, false)));
        assert_eq!(icons[0].registration_id(), 1);
        assert_eq!(change(&mut icons, request(MODIFY, NIF_TIP.0), 2, None, None), Some((true, false)));
        assert_eq!(icons[0].registration_id(), 1, "artwork/tooltip cannot create a new owner");
        // Some clients reannounce identical callback bits with every status
        // change. An unchanged live proof is not revoked, nor reissued (ABA).
        assert_eq!(observed_request(&mut icons, &request(MODIFY, NIF_MESSAGE.0), |_| None, |_| Some(owner),
            || panic!("unchanged registration must not spend a serial"), |_| panic!("unchanged lease must not be retired")), Some((false, false)));
        assert_eq!(icons[0].registration_id(), 1);
        let mut set = request(SETVERSION, 0);
        set.version = 4;
        assert_eq!(change(&mut icons, set, 2, Some(owner), Some(1)), Some((true, true)));
        assert_eq!(icons[0].registration_id(), 2);
        assert_eq!(change(&mut icons, request(DELETE, 0), 3, None, Some(2)), Some((true, true)));
        assert!(icons.is_empty());
        assert_eq!(change(&mut icons, request(MODIFY, NIF_TIP.0), 3, Some(owner), None), None);
        assert_eq!(change(&mut icons, request(ADD, NIF_MESSAGE.0), 3, Some(owner), None), Some((true, false)));
        assert_eq!(icons[0].registration_id(), 3);
        assert_eq!(icons[0].callback_identity().version, 0, "new ADD negotiates anew");
        // Even a full reannouncement with a changed owner needs a fresh proof.
        let new_owner = callback::NativeOwner { thread_created: 19, ..owner };
        // The raw callback is unchanged; old live proof now fails native
        // owner recheck, and publish replaces (never revives) its serial.
        assert_eq!(change(&mut icons, request(MODIFY, NIF_MESSAGE.0), 4, Some(new_owner), None), Some((true, false)));
        assert_eq!(icons[0].registration_id(), 4);
        let mut callback_changed = request(MODIFY, NIF_MESSAGE.0);
        callback_changed.callback = 0x601;
        assert_eq!(change(&mut icons, callback_changed, 5, Some(new_owner), Some(4)), Some((true, true)));
        assert_eq!(icons[0].registration_id(), 5);
        let mut callback_reverted = request(MODIFY, NIF_MESSAGE.0);
        callback_reverted.callback = 1234;
        assert_eq!(change(&mut icons, callback_reverted, 6, Some(new_owner), Some(5)), Some((true, true)));
        assert_eq!(icons[0].registration_id(), 6, "a reverted callback does not revive its old serial");
    }
    #[test]
    fn exact_existing_mouse_sequence_is_preserved_once() {
        assert_eq!(callback_messages(Click::Left, 0), &[WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP]);
        assert_eq!(callback_messages(Click::Left, 4), &[WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT]);
        assert_eq!(callback_messages(Click::Double, 4), &[WM_MOUSEMOVE, WM_LBUTTONDBLCLK, WM_LBUTTONUP]);
        assert_eq!(callback_messages(Click::Right, 4), &[WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU]);
        assert_eq!(callback_messages(Click::Middle, 3), &[WM_MOUSEMOVE, WM_MBUTTONDOWN, WM_MBUTTONUP]);
    }
    #[test]
    fn rubbish_is_refused() {
        assert_eq!(parse(&[]), None);
        assert_eq!(parse(&[1; 40]), None);
        assert!(parse(&wire(ADD, 1, 0, "a")[..40]).is_some_and(|r| r.tip.is_empty()));
    }
}
