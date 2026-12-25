//! Windows and their messages. A window procedure only writes down what happened; the program
//! reads it later, so nothing is ever called back in the middle of something else.
use smooth_platform::util::{hwnd, id};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use smooth_core::Rect;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::*;
use windows::Win32::System::RemoteDesktop::*;
use windows::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

/// What happened, in the order it happened. The first number is the window, points are its pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum Ev {
    Move(isize, i32, i32),
    Leave(isize),
    Press(isize, Button, i32, i32),
    Release(isize, Button, i32, i32),
    /// The mouse was taken away in the middle of a drag.
    Lost,
    Wheel(isize, i32, i32, i32),
    Key(u16),
    Char(char),
    Active(isize, bool),
    /// A real click intended to open an app temporarily requested foreground activation.
    /// Preserve the actual external foreground before Windows changes it.
    ClickActivation(isize, isize),
    /// The shell hook: code and window.
    Shell(u32, isize),
    Clipboard,
    Settings(u32),
    Display,
    /// Woke up from sleep.
    Resumed,
    /// The screen went on or off, or the session was locked or unlocked.
    Visible(bool),
    Power,
    Explorer,
    /// The session ends; keep what must be kept.
    Ending,
    /// Another instance was started with this request.
    Call(Call),
    /// Files or text dragged over a window; `None` when it leaves.
    Drag(crate::drop_policy::Origin, Option<(i32, i32)>, crate::drop_policy::Policy, bool),
    Drop(crate::drop_policy::Origin, crate::drop_policy::Payload),
    /// A screen reader or another tool wants something from the place with this number.
    Ask(isize, usize, crate::uia::Ask),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    Show = 1,
    Quit = 2,
}

thread_local! {
    static QUEUE: RefCell<VecDeque<Ev>> = const { RefCell::new(VecDeque::new()) };
    static TEXT_CURSOR: Cell<bool> = const { Cell::new(false) };
    static HIGH: Cell<u16> = const { Cell::new(0) };
    static CALLED: Cell<bool> = const { Cell::new(false) };
    static WATCHED: Cell<isize> = const { Cell::new(0) };
    static IDS: Cell<[u32; 3]> = const { Cell::new([0; 3]) };
    static CLICK_MAPS: RefCell<HashMap<isize, ClickMap>> = RefCell::new(HashMap::new());
    // Runtime consent gate is changed synchronously when settings/visibility change, before repaint.
    static DROP_ACCESS: Cell<(bool,bool)> = const {Cell::new((false,false))};
    static CLICK_PENDING: Cell<Option<(isize, Button)>> = const { Cell::new(None) };
}

/// A copy of the page's hit geometry, without callbacks or model borrows in WndProc.
/// Later spots are on top, and even a passive spot blocks any underneath.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClickPolicy {
    Passive,
    Left,
    App,
}
impl ClickPolicy {
    fn allows(self, button: Button) -> bool {
        matches!((self, button), (Self::Left | Self::App, Button::Left) | (Self::App, Button::Middle))
    }
}
#[derive(Clone, Debug)]
pub(crate) struct ClickSpot {
    pub rect: Rect,
    pub policy: ClickPolicy,
    pub drop: crate::drop_policy::Policy,
}
#[derive(Clone, Debug)]
pub(crate) struct ClickBody {
    pub area: Rect,
    pub scroll: f32,
    pub spots: Vec<ClickSpot>,
}
#[derive(Clone, Debug)]
pub(crate) struct ClickPage {
    pub chrome: Vec<ClickSpot>,
    pub body: Option<ClickBody>,
    pub stash: Option<(Rect,crate::drop_policy::Policy)>,
}
impl ClickPage {
    fn drop_at(&self,x:f32,y:f32)->crate::drop_policy::Policy {
        use crate::drop_policy::Policy;
        if let Some((r,p))=self.stash.filter(|(r,_)|r.contains(x,y)) {let _=r;return p;}
        let (spots,x,y)=match self.body.as_ref().filter(|b|b.area.contains(x,y)) {
            Some(b)=>(&b.spots,x-b.area.x,y-b.area.y+b.scroll),None=>(&self.chrome,x,y),
        };
        spots.iter().rev().find(|s|s.rect.contains(x,y)).map_or(Policy::Reject,|s|s.drop)
    }
    fn allows(&self, x: f32, y: f32, button: Button) -> bool {
        let (spots, x, y) = match self.body.as_ref().filter(|b| b.area.contains(x, y)) {
            Some(b) => (&b.spots, x - b.area.x, y - b.area.y + b.scroll),
            None => (&self.chrome, x, y),
        };
        spots.iter().rev().find(|s| s.rect.contains(x, y)).is_some_and(|s| s.policy.allows(button))
    }
}
#[derive(Clone, Debug)]
pub(crate) struct ClickLayer {
    pub rect: Rect,
    /// The same extra edge hit strip as Overlay::hit for a resting island.
    pub edge: Option<Rect>,
    pub page: ClickPage,
}
impl ClickLayer {
    fn point(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        if self.rect.contains(x, y) {
            Some((x - self.rect.x, y - self.rect.y))
        } else if self.edge.is_some_and(|r| r.contains(x, y)) {
            Some((x - self.rect.x, self.rect.h / 2.0))
        } else {
            None
        }
    }
}
#[derive(Clone, Debug)]
pub(crate) struct ClickMap {
    pub scale: f32,
    /// Exactly the same first-to-last hit order as Overlay::hit.
    pub layers: Vec<ClickLayer>,
}
impl ClickMap {
    fn drop_at(&self,x:i32,y:i32)->crate::drop_policy::Policy {
        use crate::drop_policy::Policy;
        if !self.scale.is_finite() || self.scale<=0.0 {return Policy::Reject;}
        let (x,y)=(x as f32/self.scale,y as f32/self.scale);
        // Off-screen/transparent edge strips used for pointer clicks are not
        // visible drop zones. A blank top panel still masks everything below.
        self.layers.iter().find(|l|l.rect.contains(x,y)).map_or(Policy::Reject,|l|l.page.drop_at(x-l.rect.x,y-l.rect.y))
    }
    fn allows(&self, x: i32, y: i32, button: Button) -> bool {
        if self.scale <= 0.0 || !self.scale.is_finite() { return false; }
        let (x, y) = (x as f32 / self.scale, y as f32 / self.scale);
        self.layers.iter().find_map(|layer| layer.point(x, y).map(|(x, y)| layer.page.allows(x, y, button))).unwrap_or(false)
    }
}
pub(crate) fn publish_click_map(input: isize, map: ClickMap) {
    CLICK_MAPS.with_borrow_mut(|maps| { maps.insert(input, map); });
}
/// Called synchronously by IDropTarget before requesting any dragged content.
pub(crate) fn set_drop_access(stash_enabled:bool,hover_enabled:bool) {DROP_ACCESS.set((stash_enabled,hover_enabled));}
pub(crate) fn drag_interaction_enabled()->bool {let (stash,hover)=DROP_ACCESS.get();stash||hover}
pub(crate) fn drop_at(input:isize,x:i32,y:i32)->crate::drop_policy::Policy {
    let (stash,hover)=DROP_ACCESS.get();
    CLICK_MAPS.with_borrow(|maps|maps.get(&input).map_or(crate::drop_policy::Policy::Reject,|map|map.drop_at(x,y))).allowed(stash,hover)
}
fn click_allowed(input: isize, x: i32, y: i32, button: Button) -> bool {
    CLICK_MAPS.with_borrow(|maps| maps.get(&input).is_some_and(|map| map.allows(x, y, button)))
}
fn forget_click_map(h: isize) {
    CLICK_MAPS.with_borrow_mut(|maps| { maps.remove(&h); });
    if CLICK_PENDING.get().is_some_and(|(input, _)| input == h) { CLICK_PENDING.set(None); }
}

/// Explicit pointer interaction with an app's icon/launch target can actually take
/// foreground control from an elevated app (where SendInput is refused) or a
/// fullscreen app. All passive widget, hover, ordinary click and context-menu
/// behavior is left unchanged.
fn wants_click_foreground(front: HWND) -> bool {
    if front.is_invalid() { return false; }
    unsafe {
        let pid = smooth_platform::wins::pid(front);
        pid != 0 && pid != GetCurrentProcessId()
            && (smooth_platform::wins::elevated(pid) || smooth_platform::wins::fullscreen(id(front)).is_some())
    }
}
fn activation_button(message: u32) -> Option<Button> {
    match message {
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => Some(Button::Left),
        WM_MBUTTONDOWN => Some(Button::Middle),
        _ => None,
    }
}
unsafe fn click_foreground_if_requested(h: HWND, button: Button, x: i32, y: i32) {
    let me = id(h);
    let requested = CLICK_PENDING.take() == Some((me, button));
    if !click_allowed(me, x, y, button) { return; }
    unsafe {
        let previous = GetForegroundWindow();
        if !requested {
            // WS_EX_NOACTIVATE is retained for passive content. Some pointer paths
            // can omit WM_MOUSEACTIVATE entirely, so also recognize the real
            // button-down itself, without manufacturing a mouse/keyboard event.
            if !GetCapture().is_invalid() || !wants_click_foreground(previous) { return; }
            push(Ev::ClickActivation(me, id(previous)));
        }
        // MA_ACTIVATE normally does this through the real pointer gesture. If Windows
        // hasn't switched yet, retry on that very button-down, not by injecting input.
        if previous != h { let _ = SetForegroundWindow(h); }
    }
}

#[cfg(test)]
mod click_activation_tests {
    use super::*;
    use smooth_core::rect;
    fn spot(r: Rect, policy: ClickPolicy) -> ClickSpot { ClickSpot { rect: r, policy, drop:crate::drop_policy::Policy::Reject } }
    fn page(spots: Vec<ClickSpot>) -> ClickPage { ClickPage { chrome: spots, body: None, stash:None } }
    #[test]
    fn drop_geometry_accepts_only_explicit_zone_and_masks_lower_layers() {
        use crate::drop_policy::Policy;
        let mut lower=page(vec![ClickSpot{rect:rect(0.,0.,100.,100.),policy:ClickPolicy::App,drop:Policy::Hover}]);
        lower.stash=Some((rect(0.,0.,20.,20.),Policy::Pill));
        let upper=ClickPage{chrome:vec![],body:Some(ClickBody{area:rect(5.,5.,30.,30.),scroll:40.,spots:vec![ClickSpot{rect:rect(0.,40.,10.,30.),policy:ClickPolicy::App,drop:Policy::Hover}]}),stash:None};
        let map=ClickMap{scale:2.,layers:vec![ClickLayer{rect:rect(10.,10.,40.,40.),edge:None,page:upper},ClickLayer{rect:rect(0.,0.,100.,100.),edge:Some(rect(0.,100.,100.,10.)),page:lower}]};
        assert_eq!(map.drop_at(10,10),Policy::Pill);
        assert_eq!(map.drop_at(30,30),Policy::Hover,"scrolled actual app spot");
        assert_eq!(map.drop_at(60,30),Policy::Reject,"top empty body masks underlying app");
        assert_eq!(map.drop_at(150,150),Policy::Hover);
        assert_eq!(map.drop_at(10,205),Policy::Reject,"invisible edge strip does not accept payload");
        assert_eq!(map.drop_at(500,500),Policy::Reject);
    }
    #[test]
    fn disabling_stash_immediately_blocks_old_painted_drop_map() {
        use crate::drop_policy::Policy;
        let input=123456;
        let mut p=page(vec![ClickSpot{rect:rect(0.,0.,100.,100.),policy:ClickPolicy::App,drop:Policy::Hover}]);
        p.stash=Some((rect(0.,0.,20.,20.),Policy::Pill));
        publish_click_map(input,ClickMap{scale:1.,layers:vec![ClickLayer{rect:rect(0.,0.,100.,100.),edge:None,page:p}]});
        set_drop_access(true,true);assert_eq!(drop_at(input,10,10),Policy::Pill);
        set_drop_access(false,true);assert_eq!(drop_at(input,10,10),Policy::Reject);assert_eq!(drop_at(input,60,60),Policy::Hover);
        set_drop_access(false,false);assert_eq!(drop_at(input,60,60),Policy::Reject);
        assert!(!drag_interaction_enabled());forget_click_map(input);
    }
    #[test]
    fn left_app_and_launch_clicks_activate_but_passive_and_middle_close_do_not() {
        let p = page(vec![
            spot(rect(0., 0., 20., 20.), ClickPolicy::App),
            spot(rect(20., 0., 20., 20.), ClickPolicy::Left),
            spot(rect(40., 0., 20., 20.), ClickPolicy::Passive),
        ]);
        assert!(p.allows(10., 10., Button::Left));
        assert!(p.allows(10., 10., Button::Middle));
        assert!(p.allows(30., 10., Button::Left));
        assert!(!p.allows(30., 10., Button::Middle));
        assert!(!p.allows(50., 10., Button::Left));
        assert!(!p.allows(10., 10., Button::Right));
        assert_eq!(activation_button(WM_RBUTTONDOWN), None);
        assert_eq!(activation_button(WM_MOUSEWHEEL), None);
    }
    #[test]
    fn top_layer_and_body_scroll_occlude_other_actions_even_on_blank_space() {
        let below = ClickLayer { rect: rect(0., 0., 100., 100.), edge: None,
            page: page(vec![spot(rect(0., 0., 100., 100.), ClickPolicy::App)]) };
        let above = ClickLayer { rect: rect(10., 10., 50., 50.), edge: None,
            page: ClickPage {
                chrome: vec![spot(rect(0., 0., 50., 50.), ClickPolicy::Passive)],
                stash:None,
                body: Some(ClickBody { area: rect(5., 10., 40., 20.), scroll: 30.,
                    spots: vec![
                        spot(rect(0., 30., 40., 10.), ClickPolicy::Left),
                        spot(rect(20., 30., 20., 10.), ClickPolicy::Passive),
                    ] }),
            } };
        let map = ClickMap { scale: 2., layers: vec![above, below] };
        assert!(map.allows(40, 44, Button::Left), "scrolled body spot");
        assert!(!map.allows(78, 44, Button::Left), "later passive spot");
        assert!(!map.allows(40, 76, Button::Left), "blank body cannot hit chrome or backing app");
        assert!(!map.allows(40, 100, Button::Left), "top passive chrome covers lower app");
        assert!(map.allows(160, 160, Button::Left), "uncovered lower app");
        assert!(!map.allows(220, 220, Button::Left));
    }
    #[test]
    fn island_edge_hits_only_its_real_horizontal_action() {
        let map = ClickMap { scale: 1.5, layers: vec![ClickLayer {
            rect: rect(20., 60., 50., 20.), edge: Some(rect(20., 70., 50., 30.)),
            page: page(vec![spot(rect(0., 0., 20., 20.), ClickPolicy::App)])
        }] };
        assert!(map.allows(40, 140, Button::Left));
        assert!(!map.allows(90, 140, Button::Left));
        assert!(!map.allows(110, 140, Button::Left));
    }
}

pub const WAKE: u32 = WM_APP + 1;
/// Callback of the reserved strips.
pub const STRIP: u32 = WM_APP + 2;

pub fn push(e: Ev) {
    QUEUE.with_borrow_mut(|q| {
        if let (Ev::Move(a, ..), Some(Ev::Move(b, ..))) = (&e, q.back()) {
            if a == b {
                q.pop_back();
            }
        }
        q.push_back(e);
    });
    // Many messages are sent, not posted, and `GetMessageW` handles those without returning. A
    // posted one makes it return, so that the event is not left until something else happens.
    if !CALLED.replace(true) {
        unsafe {
            let _ = PostThreadMessageW(GetCurrentThreadId(), WM_NULL, WPARAM(0), LPARAM(0));
        }
    }
}
pub fn next() -> Option<Ev> {
    let e = QUEUE.with_borrow_mut(|q| q.pop_front());
    if e.is_none() {
        CALLED.set(false);
    }
    e
}
/// The pointer over text: a text cursor.
pub fn text_cursor(on: bool) {
    if TEXT_CURSOR.replace(on) != on {
        unsafe {
            if let Ok(c) = LoadCursorW(None, if on { IDC_IBEAM } else { IDC_ARROW }) {
                SetCursor(Some(c));
            }
        }
    }
}

fn call_message() -> u32 {
    unsafe { RegisterWindowMessageW(w!("SmoothShellCall")) }
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let me = id(h);
        let (x, y) = ((l.0 & 0xffff) as i16 as i32, (l.0 >> 16 & 0xffff) as i16 as i32);
        let [shell, explorer, call] = IDS.get();
        match m {
            WM_MOUSEMOVE => {
                if WATCHED.replace(me) != me {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut t);
                }
                push(Ev::Move(me, x, y));
            }
            // WM_MOUSELEAVE
            0x02A3 => {
                WATCHED.set(0);
                push(Ev::Leave(me));
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                click_foreground_if_requested(h, Button::Left, x, y);
                push(Ev::Press(me, Button::Left, x, y));
            }
            WM_RBUTTONDOWN => {
                CLICK_PENDING.set(None);
                push(Ev::Press(me, Button::Right, x, y));
            }
            WM_MBUTTONDOWN => {
                click_foreground_if_requested(h, Button::Middle, x, y);
                push(Ev::Press(me, Button::Middle, x, y));
            }
            WM_LBUTTONUP => push(Ev::Release(me, Button::Left, x, y)),
            WM_RBUTTONUP => push(Ev::Release(me, Button::Right, x, y)),
            WM_MBUTTONUP => push(Ev::Release(me, Button::Middle, x, y)),
            WM_CAPTURECHANGED => push(Ev::Lost),
            WM_MOUSEWHEEL => {
                let mut p = POINT { x, y };
                let _ = ScreenToClient(h, &mut p);
                push(Ev::Wheel(me, (w.0 >> 16) as i16 as i32, p.x, p.y));
            }
            WM_SETCURSOR => {
                if let Ok(c) = LoadCursorW(None, if TEXT_CURSOR.get() { IDC_IBEAM } else { IDC_ARROW }) {
                    SetCursor(Some(c));
                }
                return LRESULT(1);
            }
            WM_MOUSEACTIVATE => {
                CLICK_PENDING.set(None);
                if let Some(button) = activation_button(((l.0 >> 16) & 0xffff) as u32) {
                    let mut at = POINT::default();
                    if GetCapture().is_invalid() && GetCursorPos(&mut at).is_ok() && ScreenToClient(h, &mut at).as_bool() && click_allowed(me, at.x, at.y, button) {
                        let previous = GetForegroundWindow();
                        if wants_click_foreground(previous) {
                            // Explicit click, not hover: let Windows activate this input HWND
                            // itself and remember the real foreground for a cancelled gesture.
                            CLICK_PENDING.set(Some((me, button)));
                            push(Ev::ClickActivation(me, id(previous)));
                            return LRESULT(MA_ACTIVATE as isize);
                        }
                    }
                }
                return LRESULT(MA_NOACTIVATE as isize);
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                push(Ev::Key(w.0 as u16));
                // Alt+F4 must reach nobody, F10 must not open a menu.
                if m == WM_KEYDOWN {
                    return LRESULT(0);
                }
            }
            WM_SYSCOMMAND | WM_CLOSE => return LRESULT(0),
            WM_CHAR => {
                let u = w.0 as u16;
                if (0xD800..0xDC00).contains(&u) {
                    HIGH.set(u);
                } else {
                    let pair = [HIGH.take(), u];
                    let s = if (0xDC00..0xE000).contains(&u) { &pair[..] } else { &pair[1..] };
                    if let Some(Ok(c)) = char::decode_utf16(s.iter().copied()).next() {
                        push(Ev::Char(c));
                    }
                }
            }
            WM_ACTIVATE => {
                push(Ev::Active(me, w.0 & 0xffff != WA_INACTIVE as usize));
                // This is what gives the window the keyboard.
                return DefWindowProcW(h, m, w, l);
            }
            WM_CLIPBOARDUPDATE => push(Ev::Clipboard),
            WM_SETTINGCHANGE => push(Ev::Settings(w.0 as u32)),
            WM_DISPLAYCHANGE | WM_DPICHANGED => push(Ev::Display),
            WM_POWERBROADCAST => match w.0 as u32 {
                PBT_APMRESUMEAUTOMATIC => push(Ev::Resumed),
                PBT_POWERSETTINGCHANGE => {
                    let s = &*(l.0 as *const POWERBROADCAST_SETTING);
                    if s.PowerSetting == windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE {
                        push(Ev::Visible(s.Data[0] != 0));
                    }
                }
                _ => push(Ev::Power),
            },
            WM_WTSSESSION_CHANGE => match w.0 as u32 {
                WTS_SESSION_LOCK => push(Ev::Visible(false)),
                WTS_SESSION_UNLOCK => push(Ev::Visible(true)),
                _ => {}
            },
            WM_QUERYENDSESSION => {
                push(Ev::Ending);
                return LRESULT(1);
            }
            WM_ENDSESSION if w.0 != 0 => smooth_platform::taskbar::give_back(std::time::Duration::from_secs(2)),
            WM_GETOBJECT => {
                if let Some(r) = crate::uia::answer(h, w, l) {
                    return r;
                }
                return DefWindowProcW(h, m, w, l);
            }
            // ABN_FULLSCREENAPP and friends: look at the windows again.
            STRIP => push(Ev::Shell(4, 0)),
            _ if m == shell && shell != 0 => push(Ev::Shell(w.0 as u32, l.0)),
            _ if m == explorer && explorer != 0 => push(Ev::Explorer),
            _ if m == call && call != 0 => push(Ev::Call(if w.0 == Call::Quit as usize { Call::Quit } else { Call::Show })),
            _ => return DefWindowProcW(h, m, w, l),
        }
        LRESULT(0)
    }
}

pub const CLASS: PCWSTR = w!("SmoothShell");
const HOST: PCWSTR = w!("SmoothShellHost");

pub fn register() -> Result<()> {
    unsafe {
        let hi = GetModuleHandleW(None)?;
        IDS.set([RegisterWindowMessageW(w!("SHELLHOOK")), RegisterWindowMessageW(w!("TaskbarCreated")), call_message()]);
        for name in [CLASS, HOST] {
            let wc = WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(proc), hInstance: hi.into(), lpszClassName: name, hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() };
            if RegisterClassW(&wc) == 0 {
                return Err(Error::from_thread());
            }
        }
        Ok(())
    }
}

/// Instances with different data are different programs.
fn home() -> HSTRING {
    smooth_platform::util::data_dir().as_os_str().into()
}
/// The window that hears about the system. Never shown.
pub fn host() -> Result<isize> {
    unsafe {
        let hi = GetModuleHandleW(None)?;
        let h = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, HOST, &home(), WS_POPUP, 0, 0, 0, 0, None, None, Some(hi.into()), None)?;
        let _ = RegisterShellHookWindow(h);
        let _ = RegisterPowerSettingNotification(h.into(), &windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE);
        let _ = WTSRegisterSessionNotification(h, NOTIFY_FOR_THIS_SESSION);
        // Another instance may run without our rights, or with more.
        let _ = ChangeWindowMessageFilterEx(h, call_message(), MSGFLT_ALLOW, None);
        smooth_platform::clipboard::watch(id(h));
        Ok(id(h))
    }
}

/// A pair of windows covering one screen: one that shows things and lets every click through,
/// and one that is invisible and takes the clicks, but only where something is shown.
pub fn pair(x: i32, y: i32, w: i32, h: i32) -> Result<(isize, isize)> {
    unsafe {
        let hi = GetModuleHandleW(None)?;
        let common = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
        let show = CreateWindowExW(common | WS_EX_TRANSPARENT | WS_EX_LAYERED, CLASS, w!(""), WS_POPUP, x, y, w, h, None, None, Some(hi.into()), None)?;
        let _ = SetLayeredWindowAttributes(show, COLORREF(0), 255, LWA_ALPHA);
        let input = CreateWindowExW(common, CLASS, &HSTRING::from(smooth_core::APP), WS_POPUP, x, y, w, h, None, None, Some(hi.into()), None).inspect_err(|_| destroy(id(show)))?;
        SetWindowRgn(input, Some(CreateRectRgn(0, 0, 0, 0)), false);
        for h in [show, input] {
            let on = BOOL(1);
            use windows::Win32::Graphics::Dwm::*;
            let _ = DwmSetWindowAttribute(h, DWMWA_USE_HOSTBACKDROPBRUSH, &on as *const _ as _, 4);
            // Neither shows up in Win+Tab, and "show desktop" leaves them alone.
            let _ = DwmSetWindowAttribute(h, DWMWA_EXCLUDED_FROM_PEEK, &on as *const _ as _, 4);
        }
        Ok((id(show), id(input)))
    }
}
/// Let the window take clicks in these rounded boxes (`left, top, right, bottom, radius`) only.
pub fn region(input: isize, boxes: &[(i32, i32, i32, i32, i32)]) {
    unsafe {
        let all = CreateRectRgn(0, 0, 0, 0);
        for (l, t, r, b, q) in boxes {
            let one = CreateRoundRectRgn(*l, *t, *r + 1, *b + 1, *q * 2, *q * 2);
            CombineRgn(Some(all), Some(all), Some(one), RGN_OR);
            let _ = DeleteObject(one.into());
        }
        SetWindowRgn(hwnd(input), Some(all), false);
    }
}
pub fn visible(h: isize, on: bool) {
    unsafe {
        let _ = ShowWindow(hwnd(h), if on { SW_SHOWNOACTIVATE } else { SW_HIDE });
    }
}
pub fn raise(h: isize) {
    unsafe {
        let _ = SetWindowPos(hwnd(h), Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    }
}
pub fn destroy(h: isize) {
    forget_click_map(h);
    unsafe {
        let _ = DestroyWindow(hwnd(h));
    }
}
/// Make the thread that owns a window look at the list of events.
pub fn nudge(h: isize) {
    unsafe {
        let _ = PostMessageW(Some(hwnd(h)), WM_NULL, WPARAM(0), LPARAM(0));
    }
}
/// Does one of our windows hold the mouse?
pub fn captured() -> bool {
    unsafe { !GetCapture().is_invalid() }
}
pub fn capture(h: Option<isize>) {
    unsafe {
        match h {
            Some(h) => {
                SetCapture(hwnd(h));
            }
            None => {
                let _ = ReleaseCapture();
            }
        }
    }
}
/// Take the keyboard.
pub fn focus(h: isize) {
    if !focus_now(h) {
        smooth_platform::util::earn_foreground();
        focus_now(h);
    }
}

/// Do not synthesize input simply to carry an explicit dock click over to the requested app.
pub fn focus_now(h: isize) -> bool {
    unsafe {
        let _ = SetForegroundWindow(hwnd(h));
        if GetForegroundWindow() == hwnd(h) {
            let _ = SetFocus(Some(hwnd(h)));
            true
        } else {
            false
        }
    }
}
/// Current mouse buttons, without consuming the process-wide low bit of GetAsyncKeyState.
pub fn mouse_buttons() -> u8 {
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
        .into_iter()
        .enumerate()
        .fold(0, |bits, (i, k)| bits | if unsafe { GetAsyncKeyState(k.0 as i32) } < 0 { 1 << i } else { 0 })
}
pub fn held(k: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(k.0 as i32) < 0 }
}
/// Tell the input method where the caret is, so its window opens next to it.
pub fn caret(h: isize, x: i32, y: i32, height: i32) {
    use windows::Win32::UI::Input::Ime::*;
    unsafe {
        let c = ImmGetContext(hwnd(h));
        if !c.is_invalid() {
            let p = POINT { x, y };
            let _ = ImmSetCompositionWindow(c, &COMPOSITIONFORM { dwStyle: CFS_POINT, ptCurrentPos: p, rcArea: Default::default() });
            let _ = ImmSetCandidateWindow(c, &CANDIDATEFORM { dwIndex: 0, dwStyle: CFS_EXCLUDE, ptCurrentPos: p, rcArea: RECT { left: x, top: y, right: x + 1, bottom: y + height } });
            let _ = ImmReleaseContext(hwnd(h), c);
        }
    }
}

/// Whether an instance is running and has come far enough to be spoken to.
pub fn there() -> bool {
    unsafe { FindWindowW(HOST, &home()).is_ok() }
}
/// Send a request to the instance that is already running.
pub fn call(c: Call) -> Option<u32> {
    unsafe {
        let h = FindWindowW(HOST, &home()).ok()?;
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        PostMessageW(Some(h), call_message(), WPARAM(c as usize), LPARAM(0)).ok().map(|_| pid)
    }
}
