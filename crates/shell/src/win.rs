//! Windows and their messages. A window procedure only writes down what happened; the program
//! reads it later, so nothing is ever called back in the middle of something else.
use smooth_platform::util::{hwnd, id};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use smooth_core::{Rect,shift_click::{self,Chord as MouseChord}};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::*;
use windows::Win32::System::RemoteDesktop::*;
use windows::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
use windows::Win32::UI::Input::{GetCurrentInputMessageSource,INPUT_MESSAGE_SOURCE,IMDT_MOUSE,IMO_HARDWARE};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Input::Ime::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[path = "pointer_touch.rs"]
mod pointer_touch;
pub use pointer_touch::{keyboard,request_touch_keyboard_hide,Touch,configure_touch,retire_touch,touch_enabled,touch_live,touch_completed};
pub use smooth_core::touch_route::Ticket as TouchTicket;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ime {
    /// Text being composed inline, with the caret offset in characters.
    Preedit(String, usize),
    /// Final composed text to insert into the active field.
    Commit(String),
    /// The input method finished or cancelled composition.
    End,
}

/// What happened, in the order it happened. The first number is the window, points are its pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum Ev {
    Move(isize, i32, i32),
    Leave(isize),
    Press(isize, Button, i32, i32, Option<NativeTrayDown>, MouseChord, Option<ScrollDown>),
    Release(isize, Button, i32, i32, Option<NativeTrayUp>, MouseChord),
    /// The mouse was taken away in the middle of a drag.
    Lost,
    Wheel(isize, i32, i32, i32, bool),
    Touch(isize, Touch, TouchTicket, i32, i32),
    Keyboard(isize,u64,Option<(i32, i32, i32, i32)>),
    Key(u16),
    Char(char),
    Ime(isize,Ime),
    Active(isize, bool),
    /// The system hid or minimized one of our overlay windows.
    OverlayVisibility(isize),
    /// An actual SetWindowPos hide/destruction can omit WM_SHOWWINDOW.
    /// Retire optional exact view receipts without normal reveal housekeeping.
    OverlayRetired(isize),
    /// A real click intended to open an app temporarily requested foreground activation.
    /// Preserve the actual external foreground before Windows changes it.
    ClickActivation(isize, isize, ClickIntent, Option<crate::app::tray_popup::TrayBorrow>),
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
    /// The exact owned appbar window reported a work-area change.
    Strip(isize),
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
    static TRAY_DOWN: Cell<Option<NativeTrayDown>> = const {Cell::new(None)};
    static TRAY_SERIAL: Cell<u64> = const {Cell::new(0)};
}

/// A copy of the page's hit geometry, without callbacks or model borrows in WndProc.
/// Later spots are on top, and even a passive spot blocks any underneath.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClickPolicy {
    Passive,
    Left,
    App,
    NativeTray,
    NativeTrayLeft,
}
impl ClickPolicy {
    fn intent(self, button:Button)->Option<ClickIntent> {
        match (self,button) {
            (Self::Left|Self::App,Button::Left)|(Self::App,Button::Middle)=>Some(ClickIntent::App),
            (Self::NativeTray|Self::NativeTrayLeft,Button::Left)|(Self::NativeTray,Button::Right)=>Some(ClickIntent::Tray),
            _=>None,
        }
    }
}
#[derive(Clone, Debug)]
pub(crate) struct ClickSpot {
    pub native_tray:Option<crate::app::tray_popup::RenderedTray>,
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
/// Actual rendered rail including the thumb's scroll position when the
/// native press arrived, not a later current list or new filtered collection.
#[derive(Clone,Debug,PartialEq)]
pub(crate) enum RenderedRail{
    Body{rail:crate::scrollbar::Rail,offset:f32},
    Music{rail:crate::scrollbar::MusicRail,offset:usize,scope:crate::ui::MusicScrollScope,extent:Option<crate::ui::MusicScrollExtent>},
}
impl RenderedRail{
    pub(crate) fn track(&self)->Rect{match self{Self::Body{rail,..}=>rail.track,Self::Music{rail,..}=>rail.rail.track}}
}
#[derive(Clone,Debug,PartialEq)]
pub(crate) struct ScrollDown{
    input:isize,epoch:u64,panel:Rect,scale:f32,surface:u64,pub rail:RenderedRail,
}
impl ScrollDown{
    pub(crate) fn matches_frame(&self,input:isize,epoch:u64,panel:Rect,scale:f32,surface:u64)->bool{
        self.input==input&&self.epoch==epoch&&self.panel==panel&&self.scale==scale&&self.surface==surface&&surface!=0
    }
}
/// An obsolete rail down (or an ordinary down whose point became a rail)
/// must be consumed, not reinterpreted as a new control.
pub(crate) enum ScrollPress<'a>{Ordinary,Stale,Bound(&'a ScrollDown)}
pub(crate) fn scroll_press<'a>(down:Option<&'a ScrollDown>,current:Option<&ScrollDown>)->ScrollPress<'a>{
    match (down,current){
        (None,None)=>ScrollPress::Ordinary,
        (Some(old),Some(now)) if old==now=>ScrollPress::Bound(old),
        _=>ScrollPress::Stale,
    }
}
#[derive(Clone, Debug)]
pub(crate) struct ClickPage {
    pub chrome: Vec<ClickSpot>,
    pub body: Option<ClickBody>,
    /// Independent passive pointer rails; never a foreground loan or OLE
    /// target and never a lower app's action.
    pub rails:Vec<RenderedRail>,
    pub scroll_epoch:u64,
    pub stash: Option<(Rect,crate::drop_policy::Policy)>,
}
impl ClickPage {
    fn drop_at(&self,x:f32,y:f32)->crate::drop_policy::Policy {
        use crate::drop_policy::Policy;
        if self.rail_at(x,y).is_some(){return Policy::Reject;}
        if let Some((r,p))=self.stash.filter(|(r,_)|r.contains(x,y)) {let _=r;return p;}
        let (spots,x,y)=match self.body.as_ref().filter(|b|b.area.contains(x,y)) {
            Some(b)=>(&b.spots,x-b.area.x,y-b.area.y+b.scroll),None=>(&self.chrome,x,y),
        };
        spots.iter().rev().find(|s|s.rect.contains(x,y)).map_or(Policy::Reject,|s|s.drop)
    }
    #[cfg(test)]
    fn allows(&self,x:f32,y:f32,button:Button)->bool { self.intent(x,y,button).is_some() }
    fn spot_at(&self,x:f32,y:f32)->Option<&ClickSpot>{
        let (spots, x, y) = match self.body.as_ref().filter(|b| b.area.contains(x, y)) {
            Some(b) => (&b.spots, x - b.area.x, y - b.area.y + b.scroll),
            None => (&self.chrome, x, y),
        };
        spots.iter().rev().find(|s| s.rect.contains(x, y))
    }
    fn rail_at(&self,x:f32,y:f32)->Option<&RenderedRail>{
        if self.scroll_epoch==0||self.spot_at(x,y).is_some(){return None;}
        self.rails.iter().find(|r|r.track().contains(x,y))
    }
    fn intent(&self,x:f32,y:f32,button:Button)->Option<ClickIntent>{
        if self.rail_at(x,y).is_some(){return None;}self.spot_at(x,y)?.policy.intent(button)
    }
}
#[derive(Clone, Debug)]
pub(crate) struct ClickLayer {
    pub rect: Rect,
    /// The same extra edge hit strip as Overlay::hit for a resting island.
    pub edge: Option<(Rect,bool)>,
    pub page: ClickPage,
}
impl ClickLayer {
    fn point(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        if self.rect.contains(x, y) {
            Some((x - self.rect.x, y - self.rect.y))
        } else {
            let (edge,vertical)=self.edge?;
            edge.contains(x,y).then(||smooth_core::vertical_geometry::edge_local(self.rect,x,y,vertical))
        }
    }
}
#[derive(Clone, Debug)]
pub(crate) struct ClickMap {
    pub scale: f32,
    /// Exactly the same first-to-last hit order as Overlay::hit.
    pub layers: Vec<ClickLayer>,
    /// The same physical corner bounds as the input region, if visible.
    pub desktop: Option<Rect>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClickIntent { App, Desktop, Tray }
impl ClickMap {
    fn drop_at(&self,x:i32,y:i32)->crate::drop_policy::Policy {
        use crate::drop_policy::Policy;
        if !self.scale.is_finite() || self.scale<=0.0 {return Policy::Reject;}
        let (x,y)=(x as f32/self.scale,y as f32/self.scale);
        // Off-screen/transparent edge strips used for pointer clicks are not
        // visible drop zones. A blank top panel still masks everything below.
        self.layers.iter().find(|l|l.rect.contains(x,y)).map_or(Policy::Reject,|l|l.page.drop_at(x-l.rect.x,y-l.rect.y))
    }
    fn scroll_down(&self,input:isize,epoch:u64,x:i32,y:i32)->Option<ScrollDown>{
        if self.scale<=0.||!self.scale.is_finite()||input==0||epoch==u64::MAX{return None;}
        let(x,y)=(x as f32/self.scale,y as f32/self.scale);
        let(layer,(x,y))=self.layers.iter().find_map(|layer|layer.point(x,y).map(|p|(layer,p)))?;
        let rail=layer.page.rail_at(x,y)?.clone();
        Some(ScrollDown{input,epoch,panel:layer.rect,scale:self.scale,surface:layer.page.scroll_epoch,rail})
    }
    #[cfg(test)]
    fn rail_at(&self,x:i32,y:i32)->bool{self.scroll_down(1,1,x,y).is_some()}
    fn intent(&self, x: i32, y: i32, button: Button) -> Option<ClickIntent> {
        if self.scale <= 0.0 || !self.scale.is_finite() { return None; }
        let (dx, dy) = (x as f32 / self.scale, y as f32 / self.scale);
        // The first actual layer masks all underneath, including passive
        // spots and blank portions. Only a native tray spot yields Tray.
        if let Some(intent) = self.layers.iter().find_map(|layer| layer.point(dx, dy).map(|(x, y)| layer.page.intent(x, y, button))) {
            return intent;
        }
        (button == Button::Left && self.desktop.is_some_and(|r| r.contains(x as f32, y as f32)))
            .then_some(ClickIntent::Desktop)
    }
    fn native_tray(&self,x:i32,y:i32,button:Button)->Option<crate::app::tray_popup::RenderedTray>{
        if !self.scale.is_finite()||self.scale<=0.0{return None;}
        let (x,y)=(x as f32/self.scale,y as f32/self.scale);
        let (layer,(x,y))=self.layers.iter().find_map(|l|l.point(x,y).map(|p|(l,p)))?;
        let spot=layer.page.spot_at(x,y)?;
        (spot.policy.intent(button)==Some(ClickIntent::Tray)).then_some(spot.native_tray).flatten()
    }
    #[cfg(test)]
    fn allows(&self, x: i32, y: i32, button: Button) -> bool { self.intent(x, y, button).is_some() }
}
thread_local! {
    static DISPLAY_EPOCH: std::cell::Cell<u64>=const {std::cell::Cell::new(0)};
    static DISPLAY_PROVED: std::cell::Cell<u64>=const {std::cell::Cell::new(0)};
}
pub(crate) fn display_epoch()->u64 {DISPLAY_EPOCH.get()}
pub(crate) fn display_inputs_current()->bool {let epoch=display_epoch();epoch!=u64::MAX&&DISPLAY_PROVED.get()==epoch}
pub(crate) fn prove_display_epoch(epoch:u64)->bool {
    if epoch==u64::MAX || display_epoch()!=epoch{return false;}
    DISPLAY_PROVED.set(epoch);true
}
fn retire_display_maps() {
    DISPLAY_EPOCH.set(display_epoch().saturating_add(1));
    CLICK_MAPS.with_borrow_mut(|maps|maps.clear());
    CLICK_PENDING.set(None);TRAY_DOWN.set(None);DROP_ACCESS.set((false,false));
}
#[cfg(test)]
#[test]
fn display_input_epoch_requires_current_proof_after_every_retirement() {
    let first=display_epoch();assert!(prove_display_epoch(first));
    retire_display_maps();assert!(!display_inputs_current());assert!(!prove_display_epoch(first));
    let second=display_epoch();retire_display_maps();
    assert!(!prove_display_epoch(second));assert!(prove_display_epoch(display_epoch()));
    assert!(display_inputs_current());
}
pub(crate) fn publish_click_map(input: isize, map: ClickMap) {
    if display_inputs_current(){CLICK_MAPS.with_borrow_mut(|maps| { maps.insert(input, map); });}
}
/// Called synchronously by IDropTarget before requesting any dragged content.
pub(crate) fn set_drop_access(stash_enabled:bool,hover_enabled:bool) {
    let live=display_inputs_current();DROP_ACCESS.set((live&&stash_enabled,live&&hover_enabled));
}
pub(crate) fn drag_interaction_enabled()->bool {let (stash,hover)=DROP_ACCESS.get();stash||hover}
pub(crate) fn drop_at(input:isize,x:i32,y:i32)->crate::drop_policy::Policy {
    let (stash,hover)=DROP_ACCESS.get();
    CLICK_MAPS.with_borrow(|maps|maps.get(&input).map_or(crate::drop_policy::Policy::Reject,|map|map.drop_at(x,y))).allowed(stash,hover)
}
pub(crate) fn scrollbar_down(input:isize,x:i32,y:i32)->Option<ScrollDown>{
    if !display_inputs_current(){return None;}
    CLICK_MAPS.with_borrow(|maps|maps.get(&input)?.scroll_down(input,display_epoch(),x,y))
}
fn click_intent(input: isize, x: i32, y: i32, button: Button) -> Option<ClickIntent> {
    let intent=CLICK_MAPS.with_borrow(|maps| maps.get(&input).and_then(|map| map.intent(x, y, button)))?;
    // Shift+right is our local tray-app menu, not a native callback.
    if intent==ClickIntent::Tray && button==Button::Right && held(VK_SHIFT){return None;}
    Some(intent)
}
pub(crate) fn forget_click_map(h: isize) {
    CLICK_MAPS.with_borrow_mut(|maps| { maps.remove(&h); });
    if CLICK_PENDING.get().is_some_and(|(input, _)| input == h) { CLICK_PENDING.set(None); }
    if TRAY_DOWN.get().is_some_and(|p|p.input==h){TRAY_DOWN.set(None);}
}

/// Explicit pointer interaction with an app's icon/launch target can actually take
/// foreground control from an elevated app (where SendInput is refused) or a
/// fullscreen app. All passive widget, hover, ordinary click and context-menu
/// behavior is left unchanged.
fn desktop_needs_foreground(own_medium: bool, target_can_receive: bool) -> bool {
    own_medium && !target_can_receive
}

fn wants_click_foreground(front: HWND, intent: ClickIntent) -> bool {
    if front.is_invalid() { return false; }
    let pid = smooth_platform::wins::pid(front);
    if pid == 0 || pid == unsafe { GetCurrentProcessId() } { return false; }
    match intent {
        ClickIntent::App => smooth_platform::wins::elevated(pid) || smooth_platform::wins::fullscreen(id(front)).is_some(),
        ClickIntent::Tray=>tray_foreground_policy(smooth_platform::wins::confirmed_elevated(pid),smooth_platform::wins::fullscreen(id(front)).is_some()),
        // Do NOT activate before an ordinary desktop toggle, especially the
        // second click on Progman: that can destroy native restoration state.
        // Borrow only for a real click whose current target cannot accept
        // our normal medium shortcut. No elevated helper input is requested.
        ClickIntent::Desktop => desktop_needs_foreground(
            smooth_platform::elevated_input::medium_process(),
            smooth_platform::elevated_input::medium_can_send_to(pid)),
    }
}
pub(crate) fn last_input_stamp()->Option<u32> {
    let mut i=LASTINPUTINFO{cbSize:size_of::<LASTINPUTINFO>() as u32,dwTime:0};
    unsafe {GetLastInputInfo(&mut i).as_bool().then_some(i.dwTime)}
}
fn tray_foreground_policy(elevated:Option<bool>,fullscreen:bool)->bool {elevated==Some(true)||fullscreen}

/// The OS-classified hardware mouse message (Windows includes trusted UIAccess
/// in this class). Unknown/sent/injected/system messages or a later last-input
/// observation have no new foreground/fallback privilege.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) struct NativeTrayDown {pub serial:u64,pub input:isize,pub button:Button,pub rendered:crate::app::tray_popup::RenderedTray,pub stamp:u32}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) struct NativeTrayUp {pub down:NativeTrayDown,pub stamp:u32,pub foreground:isize}
fn current_hardware_stamp(hardware:bool,message:u32,last:Option<u32>)->Option<u32>{(hardware&&last==Some(message)).then_some(message)}
fn hardware_mouse_stamp()->Option<u32> {
    use windows::Win32::UI::Input::{GetCurrentInputMessageSource,INPUT_MESSAGE_SOURCE,IMDT_MOUSE,IMO_HARDWARE};
    let mut source=INPUT_MESSAGE_SOURCE::default();
    unsafe{GetCurrentInputMessageSource(&mut source).ok()?;}
    let message=unsafe{GetMessageTime()} as u32;
    current_hardware_stamp(source.deviceType==IMDT_MOUSE&&source.originId==IMO_HARDWARE,message,last_input_stamp())
}
fn tray_message_target(input:isize,x:i32,y:i32,button:Button)->Option<crate::app::tray_popup::RenderedTray>{
    if click_intent(input,x,y,button)!=Some(ClickIntent::Tray){return None;}
    CLICK_MAPS.with_borrow(|maps|maps.get(&input)?.native_tray(x,y,button))
}
fn tray_down(input:isize,button:Button,x:i32,y:i32)->Option<NativeTrayDown>{
    TRAY_DOWN.set(None);
    let rendered=tray_message_target(input,x,y,button)?;
    let stamp=hardware_mouse_stamp()?;
    let serial=TRAY_SERIAL.get().checked_add(1)?;TRAY_SERIAL.set(serial);
    let p=NativeTrayDown{serial,input,button,rendered,stamp};TRAY_DOWN.set(Some(p));Some(p)
}
fn matching_tray_up(down:NativeTrayDown,input:isize,button:Button,rendered:Option<crate::app::tray_popup::RenderedTray>,stamp:Option<u32>,foreground:isize)->Option<NativeTrayUp>{
    let stamp=stamp?;
    (down.input==input&&down.button==button&&rendered==Some(down.rendered)&&foreground!=0&&stamp.wrapping_sub(down.stamp)<=10_000).then_some(NativeTrayUp{down,stamp,foreground})
}
fn tray_up(input:isize,button:Button,x:i32,y:i32)->Option<NativeTrayUp>{
    let down=TRAY_DOWN.take()?;
    matching_tray_up(down,input,button,tray_message_target(input,x,y,button),hardware_mouse_stamp(),id(unsafe{GetForegroundWindow()}))
}

fn activation_button(message: u32) -> Option<Button> {
    // Generic WM_MOUSEACTIVATE cannot lend focus to any right-click.
    // Native tray right-clicks use the separately proved actual
    // WM_RBUTTONDOWN below, never the unproved pre-activation message.
    match message {
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => Some(Button::Left),
        WM_MBUTTONDOWN => Some(Button::Middle),
        _ => None,
    }
}
unsafe fn click_foreground_if_requested(h: HWND, button: Button, x: i32, y: i32, native:Option<NativeTrayDown>) {
    let me = id(h);
    let requested = CLICK_PENDING.take() == Some((me, button));
    let Some(intent) = click_intent(me, x, y, button) else { return };
    unsafe {
        let previous = GetForegroundWindow();
        if intent==ClickIntent::Tray {
            // Never borrow from a naked WM_MOUSEACTIVATE or posted down. Only
            // this exact hardware-classified, current rendered down can lend focus.
            let Some(down)=native.filter(|p|p.input==me&&p.button==button&&last_input_stamp()==Some(p.stamp))else{return;};
            if !GetCapture().is_invalid()||!wants_click_foreground(previous,intent){return;}
            let Some(proof)=smooth_platform::wins::TrayReturn::capture(id(previous))else{return;};
            if GetForegroundWindow()!=previous||last_input_stamp()!=Some(down.stamp){return;}
            push(Ev::ClickActivation(me,id(previous),intent,Some(crate::app::tray_popup::TrayBorrow::new(proof,down))));
            let _=SetForegroundWindow(h);
            return;
        }
        if !requested {
            // WS_EX_NOACTIVATE is retained for passive content. Some pointer paths
            // can omit WM_MOUSEACTIVATE entirely, so also recognize the real
            // button-down itself, without manufacturing a mouse/keyboard event.
            if !GetCapture().is_invalid() || !wants_click_foreground(previous, intent) { return; }
            push(Ev::ClickActivation(me,id(previous),intent,None));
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
    fn spot(r: Rect, policy: ClickPolicy) -> ClickSpot { ClickSpot { native_tray:None, rect: r, policy, drop:crate::drop_policy::Policy::Reject } }
    fn page(spots: Vec<ClickSpot>) -> ClickPage { ClickPage { chrome: spots, body: None, rails:vec![],scroll_epoch:1,stash:None } }
    #[test]
    fn tray_os_input_matches_exact_message_stamp_and_native_down_identity(){
        use crate::app::tray_popup::RenderedTray;
        assert_eq!(current_hardware_stamp(true,500,Some(500)),Some(500));
        for (hw,last) in [(false,Some(500)),(true,Some(501)),(true,None)]{assert_eq!(current_hardware_stamp(hw,500,last),None);}
        assert!(!tray_foreground_policy(None,false));assert!(!tray_foreground_policy(Some(false),false));
        assert!(tray_foreground_policy(Some(true),false));assert!(tray_foreground_policy(None,true));
        let proof=RenderedTray::fixture(8);
        let down=NativeTrayDown{serial:9,input:10,button:Button::Left,rendered:proof,stamp:500};
        assert_eq!(matching_tray_up(down,10,Button::Left,Some(proof),Some(520),11).unwrap().down,down);
        // Pre-activation rejects right; the actual current hardware-classified
        // right gesture with its native rendered registration remains valid.
        assert_eq!(activation_button(WM_RBUTTONDOWN),None);
        assert_eq!(ClickPolicy::NativeTray.intent(Button::Right),Some(ClickIntent::Tray));
        let right=NativeTrayDown{button:Button::Right,..down};
        assert_eq!(matching_tray_up(right,10,Button::Right,Some(proof),Some(520),11).unwrap().down,right);
        assert!(matching_tray_up(right,10,Button::Right,Some(proof),None,11).is_none());
        for (h,b,p,t,f) in [(11,Button::Left,Some(proof),Some(520),11),(10,Button::Right,Some(proof),Some(520),11),
            (10,Button::Left,Some(RenderedTray::fixture(9)),Some(520),11),(10,Button::Left,None,Some(520),11),
            (10,Button::Left,Some(proof),None,11),(10,Button::Left,Some(proof),Some(499),11),
            (10,Button::Left,Some(proof),Some(20_000),11),(10,Button::Left,Some(proof),Some(520),0)] {
            assert!(matching_tray_up(down,h,b,p,t,f).is_none());
        }
    }
    #[test]
    fn only_native_tray_spots_request_tray_foreground_on_left_and_right() {
        use ClickPolicy::*;
        assert_eq!(NativeTray.intent(Button::Left),Some(ClickIntent::Tray));
        assert_eq!(NativeTray.intent(Button::Right),Some(ClickIntent::Tray));
        assert_eq!(NativeTray.intent(Button::Middle),None);
        assert_eq!(NativeTrayLeft.intent(Button::Left),Some(ClickIntent::Tray));
        assert_eq!(NativeTrayLeft.intent(Button::Right),None);
        assert_eq!(Passive.intent(Button::Left),None);
        assert_eq!(App.intent(Button::Right),None);
        let r=rect(0.,0.,30.,30.);
        let map=ClickMap {scale:1.,layers:vec![ClickLayer { rect:r,edge:None,page:page(vec![spot(r,NativeTray),spot(r,Passive)]) }],desktop:None};
        assert_eq!(map.intent(10,10,Button::Left),None);
        assert_eq!(map.intent(10,10,Button::Right),None);
        let native=crate::app::tray_popup::RenderedTray::fixture(8);
        let mut map=ClickMap {scale:1.,layers:vec![ClickLayer { rect:r,edge:None,page:page(vec![ClickSpot {native_tray:Some(native),rect:r,policy:NativeTray,drop:crate::drop_policy::Policy::Reject}])}],desktop:None};
        assert_eq!(map.native_tray(10,10,Button::Left),Some(native));
        assert_eq!(map.native_tray(10,10,Button::Right),Some(native));
        assert_eq!(map.native_tray(10,10,Button::Middle),None);
        map.layers[0].page.chrome.push(spot(r,Passive));
        assert_eq!(map.native_tray(10,10,Button::Left),None);
    }
    #[test]
    fn drop_geometry_accepts_only_explicit_zone_and_masks_lower_layers() {
        use crate::drop_policy::Policy;
        let mut lower=page(vec![ClickSpot{native_tray:None,rect:rect(0.,0.,100.,100.),policy:ClickPolicy::App,drop:Policy::Hover}]);
        lower.stash=Some((rect(0.,0.,20.,20.),Policy::Pill));
        let upper=ClickPage{chrome:vec![],body:Some(ClickBody{area:rect(5.,5.,30.,30.),scroll:40.,spots:vec![ClickSpot{native_tray:None,rect:rect(0.,40.,10.,30.),policy:ClickPolicy::App,drop:Policy::Hover}]}),rails:vec![],scroll_epoch:1,stash:None};
        let map=ClickMap{scale:2.,layers:vec![ClickLayer{rect:rect(10.,10.,40.,40.),edge:None,page:upper},ClickLayer{rect:rect(0.,0.,100.,100.),edge:Some((rect(0.,100.,100.,10.),false)),page:lower}],desktop:Some(rect(500.,500.,12.,20.))};
        assert_eq!(map.drop_at(10,10),Policy::Pill);
        assert_eq!(map.drop_at(30,30),Policy::Hover,"scrolled actual app spot");
        assert_eq!(map.drop_at(60,30),Policy::Reject,"top empty body masks underlying app");
        assert_eq!(map.drop_at(150,150),Policy::Hover);
        assert_eq!(map.drop_at(10,205),Policy::Reject,"invisible edge strip does not accept payload");
        assert_eq!(map.drop_at(500,500),Policy::Reject,"desktop corner is never a drop zone");
        assert_eq!(map.intent(500,500,Button::Left),Some(ClickIntent::Desktop),"same corner remains a real desktop click");
    }
    #[test]
    fn disabling_stash_immediately_blocks_old_painted_drop_map() {
        use crate::drop_policy::Policy;
        let input=123456;
        let mut p=page(vec![ClickSpot{native_tray:None,rect:rect(0.,0.,100.,100.),policy:ClickPolicy::App,drop:Policy::Hover}]);
        p.stash=Some((rect(0.,0.,20.,20.),Policy::Pill));
        publish_click_map(input,ClickMap{scale:1.,layers:vec![ClickLayer{rect:rect(0.,0.,100.,100.),edge:None,page:p}],desktop:None});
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
    fn passive_scroll_rail_uses_actual_top_layer_and_fractional_dpi_without_foreground_or_drop(){
        for scale in [1.0,1.25,1.5,2.0]{
            let lower=ClickLayer{rect:rect(0.,0.,200.,200.),edge:None,page:page(vec![spot(rect(0.,0.,200.,200.),ClickPolicy::App)])};
            let mut list=page(vec![spot(rect(0.,10.,30.,70.),ClickPolicy::App)]);
            list.rails=vec![RenderedRail::Body{rail:crate::scrollbar::Rail::new(rect(30.,10.,6.,70.),70.,210.).unwrap(),offset:0.}];
            let top=ClickLayer{rect:rect(40.,50.,50.,100.),edge:None,page:list};
            let mut map=ClickMap{scale,layers:vec![top,lower],desktop:None};
            let physical=|x:f32,y:f32|((x*scale).round()as i32,(y*scale).round()as i32);
            let(x,y)=physical(73.,80.);
            assert!(map.rail_at(x,y));
            let original=map.scroll_down(1,1,x,y).unwrap();
            assert!(matches!(scroll_press(Some(&original),Some(&original)),ScrollPress::Bound(_)));
            assert!(original.matches_frame(1,1,map.layers[0].rect,scale,1));
            assert!(!original.matches_frame(2,1,map.layers[0].rect,scale,1));
            assert!(matches!(scroll_press(None,Some(&original)),ScrollPress::Stale));
            // An unchanged rail has a different thumb after a new list
            // scroll. The old press cannot grip it as if freshly clicked.
            let RenderedRail::Body{rail, ..}=original.rail.clone()else{unreachable!()};
            map.layers[0].page.rails[0]=RenderedRail::Body{rail,offset:12.};
            let moved=map.scroll_down(1,1,x,y).unwrap();
            assert!(matches!(scroll_press(Some(&original),Some(&moved)),ScrollPress::Stale));
            map.layers[0].page.rails[0]=original.rail.clone();map.layers[0].page.scroll_epoch=2;
            let newer=map.scroll_down(1,1,x,y).unwrap();
            assert!(matches!(scroll_press(Some(&original),Some(&newer)),ScrollPress::Stale));
            map.layers[0].page.scroll_epoch=1;
            assert_eq!(map.intent(x,y,Button::Left),None);
            assert_eq!(map.intent(x,y,Button::Right),None);
            assert_eq!(map.drop_at(x,y),crate::drop_policy::Policy::Reject);
            let(rx,ry)=physical(60.,80.);assert!(!map.rail_at(rx,ry));assert!(map.allows(rx,ry,Button::Left));
            let(ftx,fty)=physical(73.,145.);assert!(!map.rail_at(ftx,fty));
            // An actually overlaid pane masks even an otherwise valid rail.
            map.layers.insert(0,ClickLayer{rect:rect(70.,70.,10.,40.),edge:None,page:page(vec![])});
            assert!(!map.rail_at(x,y));assert!(!map.allows(x,y,Button::Left));
            assert!(matches!(scroll_press(Some(&original),map.scroll_down(1,1,x,y).as_ref()),ScrollPress::Stale));
            // The very same pixel now holds a different ordinary action.
            map.layers[0].page.chrome.push(spot(rect(0.,0.,10.,40.),ClickPolicy::App));
            assert!(map.allows(x,y,Button::Left));
            assert!(matches!(scroll_press(Some(&original),map.scroll_down(1,1,x,y).as_ref()),ScrollPress::Stale));
            assert!(matches!(scroll_press(None,None),ScrollPress::Ordinary));
        }
    }
    #[test]
    fn top_layer_and_body_scroll_occlude_other_actions_even_on_blank_space() {
        let below = ClickLayer { rect: rect(0., 0., 100., 100.), edge: None,
            page: page(vec![spot(rect(0., 0., 100., 100.), ClickPolicy::App)]) };
        let above = ClickLayer { rect: rect(10., 10., 50., 50.), edge: None,
            page: ClickPage {
                chrome: vec![spot(rect(0., 0., 50., 50.), ClickPolicy::Passive)],
                stash:None,rails:vec![],scroll_epoch:1,
                body: Some(ClickBody { area: rect(5., 10., 40., 20.), scroll: 30.,
                    spots: vec![
                        spot(rect(0., 30., 40., 10.), ClickPolicy::Left),
                        spot(rect(20., 30., 20., 10.), ClickPolicy::Passive),
                    ] }),
            } };
        let map = ClickMap { scale: 2., layers: vec![above, below], desktop: None };
        assert!(map.allows(40, 44, Button::Left), "scrolled body spot");
        assert!(!map.allows(78, 44, Button::Left), "later passive spot");
        assert!(!map.allows(40, 76, Button::Left), "blank body cannot hit chrome or backing app");
        assert!(!map.allows(40, 100, Button::Left), "top passive chrome covers lower app");
        assert!(map.allows(160, 160, Button::Left), "uncovered lower app");
        assert!(!map.allows(220, 220, Button::Left));
    }
    #[test]
    fn desktop_corner_is_a_distinct_left_click_after_visible_layers() {
        let mut map = ClickMap { scale: 1.25, layers: vec![], desktop: Some(rect(1912., 1011., 8., 69.)) };
        assert_eq!(map.intent(1912, 1011, Button::Left), Some(ClickIntent::Desktop));
        assert_eq!(map.intent(1919, 1079, Button::Left), Some(ClickIntent::Desktop));
        assert_eq!(map.intent(1911, 1079, Button::Left), None);
        assert_eq!(map.intent(1919, 1079, Button::Right), None);
        assert_eq!(map.intent(1919, 1079, Button::Middle), None);
        map.layers.push(ClickLayer { rect: rect(1500., 800., 36., 64.), edge: None, page: page(vec![]) });
        assert_eq!(map.intent(1919, 1079, Button::Left), None, "passive floating content occludes the corner");
        map.layers.clear();
        map.desktop = None;
        assert_eq!(map.intent(1919, 1079, Button::Left), None, "hidden/covered/menu cannot borrow");
        // Ordinary app and desktop foreground can receive the native shortcut
        // without activating Smooth, preserving the second reversible toggle.
        assert!(!desktop_needs_foreground(true, true));
        assert!(desktop_needs_foreground(true, false));
        assert!(!desktop_needs_foreground(false, false));
    }

    #[test]
    fn native_vertical_edge_keeps_the_exact_upright_app_tray_and_blank_rows(){
        let native=crate::app::tray_popup::RenderedTray::fixture(8);
        for (x,edge_x,left) in [(50.,0.,true),(850.,874.,false)]{
            let r=rect(x,120.,48.,140.);
            let edge=rect(edge_x,120.,if left{74.}else{90.},140.);
            for scale in [1.,1.25,1.5,2.]{
                let map=ClickMap {scale,layers:vec![ClickLayer {rect:r,edge:Some((edge,true)),page:page(vec![
                    spot(rect(18.,0.,16.,32.),ClickPolicy::App),
                    ClickSpot {native_tray:Some(native),rect:rect(18.,56.,16.,32.),policy:ClickPolicy::NativeTray,
                        drop:crate::drop_policy::Policy::Reject},
                ])}],desktop:None};
                let px=|v:f32|(v*scale).round()as i32;
                let screen_edge=if left{5.}else{960.};
                assert_eq!(map.intent(px(screen_edge),px(132.),Button::Left),Some(ClickIntent::App));
                assert_eq!(map.native_tray(px(screen_edge),px(194.),Button::Right),Some(native));
                assert_eq!(map.intent(px(screen_edge),px(230.),Button::Left),None);
                assert_eq!(map.intent(px(screen_edge),px(263.),Button::Left),None);
            }
        }
    }

    #[test]
    fn island_edge_hits_only_its_real_horizontal_action() {
        let map = ClickMap { scale: 1.5, layers: vec![ClickLayer {
            rect: rect(20., 60., 50., 20.), edge: Some((rect(20., 70., 50., 30.),false)),
            page: page(vec![spot(rect(0., 0., 20., 20.), ClickPolicy::App)])
        }], desktop: None };
        assert!(map.allows(40, 140, Button::Left));
        assert!(!map.allows(90, 140, Button::Left));
        assert!(!map.allows(110, 140, Button::Left));
    }
}

pub const WAKE: u32 = WM_APP + 1;
/// Callback of the reserved strips.
pub const STRIP: u32 = WM_APP + 2;

pub fn push(e: Ev) {
    if matches!(&e,Ev::OverlayVisibility(..)|Ev::OverlayRetired(..)|Ev::Keyboard(..)
        |Ev::Visible(..)|Ev::Display|Ev::Resumed|Ev::Ending|Ev::Call(Call::Quit)){
        crate::metric_location::retire_native();
    }
    // The WndProc can retire a hover before its queued App event is drained.
    if matches!(&e,Ev::OverlayVisibility(..)|Ev::OverlayRetired(..)|Ev::Keyboard(..)|Ev::Leave(..)
        |Ev::Visible(..)|Ev::Display|Ev::Resumed|Ev::Ending|Ev::Call(Call::Quit)){
        smooth_platform::media::retire_pill_hover();
    }
    // UI events can be consumed after a slow brightness worker's next
    // member SET. Retire only the exact affected batch before enqueueing.
    match &e{
        Ev::OverlayVisibility(window)|Ev::OverlayRetired(window)=>smooth_platform::power::GroupView::retire_window(*window),
        Ev::Visible(..)|Ev::Display|Ev::Resumed|Ev::Ending=>smooth_platform::power::GroupView::retire_all(),
        _=>{},
    }
    // Revoke optional physical sound receipts as soon as the real session
    // or display message arrives, before the queued App reconciliation.
    if matches!(&e,Ev::Visible(..)|Ev::Display|Ev::Resumed|Ev::Ending){
        smooth_platform::audio::configure_volume_feedback(false);
    }
    QUEUE.with_borrow_mut(|q| {
        if let Ev::OverlayRetired(h)=&e {
            if q.iter().any(|old|matches!(old,Ev::OverlayRetired(other)|Ev::OverlayVisibility(other) if other==h)){return;}
        }
        if let Ev::OverlayVisibility(h)=&e {
            if let Some(old)=q.iter_mut().find(|old|matches!(old,Ev::OverlayRetired(other) if other==h)){
                *old=Ev::OverlayVisibility(*h);return;
            }
        }
        if let Ev::Strip(h) = &e {
            if q.iter().any(|pending| matches!(pending,Ev::Strip(old) if old==h)) { return; }
        }
        if matches!((&e,q.back()),(Ev::Move(a,..),Some(Ev::Move(b,..))) if a==b)
            ||matches!((&e,q.back()),(Ev::Touch(a,Touch::Move,t,..),Some(Ev::Touch(b,Touch::Move,u,..))) if a==b&&t==u) {
            q.pop_back();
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
fn hibernate_revocation_waiting(q:&VecDeque<Ev>,input:isize,show:isize,
    geometry:impl Fn(u64,Option<(i32,i32,i32,i32)>)->bool)->bool{
    q.iter().any(|e|match e{
        Ev::OverlayVisibility(h)|Ev::OverlayRetired(h)=>*h==input||*h==show,
        Ev::Keyboard(h,token,bounds)=>*h==input&&geometry(*token,*bounds),
        Ev::Visible(false)|Ev::Display|Ev::Resumed|Ev::Ending=>true,
        _=>false,
    })
}
/// WndProc can observe a hide or keyboard geometry change after queuing a
/// shortcut. The actual owner receipt must not be used before its retirement.
pub(crate) fn hibernate_invalidation_pending(input:isize,show:isize,
    geometry:impl Fn(u64,Option<(i32,i32,i32,i32)>)->bool)->bool{
    QUEUE.with_borrow(|q|hibernate_revocation_waiting(q,input,show,geometry))
}
pub(crate) fn metric_invalidation_pending(input:isize,show:isize)->bool{
    QUEUE.with_borrow(|q|hibernate_revocation_waiting(q,input,show,|_,_|true)
        || q.iter().any(|e|matches!(e,Ev::Call(Call::Quit))))
}
pub(crate) fn media_pill_invalidation_pending(input:isize,show:isize)->bool{
    QUEUE.with_borrow(|q|hibernate_revocation_waiting(q,input,show,|_,_|true)
        ||q.iter().any(|e|matches!(e,Ev::Call(Call::Quit))||matches!(e,Ev::Leave(h) if *h==input)))
}
#[test]
fn queued_hide_cannot_rearm_an_old_hibernate_action_on_reshow(){
    let queued=VecDeque::from([Ev::Key(13),Ev::OverlayVisibility(4)]);
    assert!(matches!(queued.front(),Some(Ev::Key(13))));
    let no_key=|_,_|false;
    assert!(hibernate_revocation_waiting(&queued,4,8,no_key));
    assert!(hibernate_revocation_waiting(&queued,7,4,no_key));
    assert!(!hibernate_revocation_waiting(&queued,7,8,no_key));
    let alternate=VecDeque::from([Ev::Key(13),Ev::OverlayRetired(4)]);
    assert!(hibernate_revocation_waiting(&alternate,7,4,no_key));
    assert!(!hibernate_revocation_waiting(&alternate,7,8,no_key));
    assert!(hibernate_revocation_waiting(&VecDeque::from([Ev::Display]),7,8,no_key));
    assert!(!hibernate_revocation_waiting(&VecDeque::from([Ev::Visible(true)]),7,8,no_key));
}
#[test]
fn only_changed_geometry_of_accepted_owner_keyboard_retires_queued_hibernate(){
    let geometry=|token,bounds|token==27&&bounds!=Some((0,300,800,600));
    let changed=VecDeque::from([Ev::Key(13),Ev::Keyboard(7,27,Some((0,260,800,600)))]);
    assert!(hibernate_revocation_waiting(&changed,7,8,geometry));
    assert!(!hibernate_revocation_waiting(&changed,9,10,geometry));
    let duplicate=VecDeque::from([Ev::Key(13),Ev::Keyboard(7,27,Some((0,300,800,600)))]);
    assert!(!hibernate_revocation_waiting(&duplicate,7,8,geometry));
    let stale=VecDeque::from([Ev::Key(13),Ev::Keyboard(7,26,None)]);
    assert!(!hibernate_revocation_waiting(&stale,7,8,geometry));
    let hiding=VecDeque::from([Ev::Key(13),Ev::Keyboard(7,27,None)]);
    assert!(hibernate_revocation_waiting(&hiding,7,8,geometry));
}
pub fn next() -> Option<Ev> {
    let e = QUEUE.with_borrow_mut(|q| q.pop_front());
    if e.is_none() {
        CALLED.set(false);
    }
    e
}
/// A game can hide the hardware cursor even while Smooth receives mouse moves.
/// Never change another input queue's show count, capture or clipping rectangle.
pub fn hidden_pointer() -> Option<POINT> {
    let mut info=CURSORINFO{cbSize:size_of::<CURSORINFO>() as u32,..Default::default()};
    unsafe{GetCursorInfo(&mut info).ok()?;}
    (info.flags.0==0).then_some(info.ptScreenPos)
}
pub fn pointer_over(input:isize,p:POINT)->bool {
    unsafe{id(WindowFromPoint(p))==input}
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
        // Some SetWindowPos hides do not produce WM_SHOWWINDOW. Destruction
        // must also retire the exact HWND before reuse on this UI thread.
        let hiding=matches!(m,WM_WINDOWPOSCHANGING|WM_WINDOWPOSCHANGED)
            &&(l.0 as *const WINDOWPOS).as_ref().is_some_and(|position|position.flags.contains(SWP_HIDEWINDOW));
        if matches!(m,WM_DESTROY|WM_NCDESTROY)||m==WM_WINDOWPOSCHANGED&&hiding{
            push(Ev::OverlayRetired(me));
        }else if hiding{
            smooth_platform::power::GroupView::retire_window(me);
        }
        let (x, y) = ((l.0 & 0xffff) as i16 as i32, (l.0 >> 16 & 0xffff) as i16 as i32);
        let [shell, explorer, call] = IDS.get();
        if let Some(result) = pointer_touch::dispatch(h, m, w, POINT { x, y }) {return result;}
        if pointer_touch::promoted_touch(h,m){return LRESULT(0);}
        if m==WM_NCDESTROY{pointer_touch::forget_window(h);}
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
                let modifier=mouse_chord(w);
                // Bind the actual topmost published rail in this native
                // message before any delayed App event or repaint.
                let scroll=scrollbar_down(me,x,y);
                let native=if scroll.is_some(){TRAY_DOWN.set(None);CLICK_PENDING.set(None);None}
                    else{tray_down(me,Button::Left,x,y)};
                if scroll.is_none(){click_foreground_if_requested(h,Button::Left,x,y,native);}
                push(Ev::Press(me,Button::Left,x,y,native,modifier,scroll));
            }
            WM_RBUTTONDOWN => {
                let native=tray_down(me,Button::Right,x,y);
                click_foreground_if_requested(h,Button::Right,x,y,native);
                push(Ev::Press(me,Button::Right,x,y,native,MouseChord::Ordinary,None));
            }
            WM_MBUTTONDOWN => {
                TRAY_DOWN.set(None);
                click_foreground_if_requested(h,Button::Middle,x,y,None);
                push(Ev::Press(me,Button::Middle,x,y,None,MouseChord::Ordinary,None));
            }
            WM_LBUTTONUP=>{let modifier=mouse_chord(w);push(Ev::Release(me,Button::Left,x,y,tray_up(me,Button::Left,x,y),modifier));},
            WM_RBUTTONUP=>push(Ev::Release(me,Button::Right,x,y,tray_up(me,Button::Right,x,y),MouseChord::Ordinary)),
            WM_MBUTTONUP=>{TRAY_DOWN.set(None);push(Ev::Release(me,Button::Middle,x,y,None,MouseChord::Ordinary));},
            WM_CAPTURECHANGED=>{TRAY_DOWN.set(None);push(Ev::Lost);},
            WM_MOUSEWHEEL => {
                let mut p = POINT { x, y };
                let _ = ScreenToClient(h, &mut p);
                let delta = (w.0 >> 16) as i16 as i32;
                push(Ev::Wheel(me,delta,p.x,p.y,touch_enabled()&&pointer_touch::touchpad()));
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
                    if GetCapture().is_invalid() && GetCursorPos(&mut at).is_ok() && ScreenToClient(h, &mut at).as_bool() {
                        let previous = GetForegroundWindow();
                        if let Some(intent)=click_intent(me, at.x, at.y, button).filter(|intent|*intent!=ClickIntent::Tray&&wants_click_foreground(previous,*intent)) {
                            // Explicit click, not hover: let Windows activate this input HWND
                            // itself and remember the real foreground for a cancelled gesture.
                            CLICK_PENDING.set(Some((me,button)));
                            push(Ev::ClickActivation(me,id(previous),intent,None));
                            return LRESULT(MA_ACTIVATE as isize);
                        }
                    }
                }
                return LRESULT(MA_NOACTIVATE as isize);
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                if w.0 as u16 != VK_PROCESSKEY.0 {push(Ev::Key(w.0 as u16));}
                // Alt+F4 must reach nobody, F10 must not open a menu.
                if m == WM_KEYDOWN {
                    return LRESULT(0);
                }
            }
            WM_SYSCOMMAND | WM_CLOSE => return LRESULT(0),
            WM_IME_SETCONTEXT => {
                // We draw the composition string inline; keep only the candidate list window.
                let flags = l.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize);
                return DefWindowProcW(h, m, w, LPARAM(flags));
            }
            WM_IME_STARTCOMPOSITION => {}
            WM_IME_COMPOSITION => {
                let flags = l.0 as u32;
                let c = ImmGetContext(h);
                if !c.is_invalid() {
                    if flags & GCS_RESULTSTR.0 != 0 {
                        if let Some(s) = ime_string(c, GCS_RESULTSTR) {
                            push(Ev::Ime(me,Ime::Commit(s)));
                        }
                    }
                    if flags & GCS_COMPSTR.0 != 0 {
                        if let Some(s) = ime_string(c, GCS_COMPSTR) {
                            let cur = ime_cursor(c, &s);
                            push(Ev::Ime(me,Ime::Preedit(s, cur)));
                        }
                    } else if flags == 0 {
                        push(Ev::Ime(me,Ime::Preedit(String::new(), 0)));
                    }
                    let _ = ImmReleaseContext(h, c);
                }
            }
            WM_IME_ENDCOMPOSITION => push(Ev::Ime(me,Ime::End)),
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
            WM_SHOWWINDOW if w.0 == 0 => {
                push(Ev::OverlayVisibility(me));
                return DefWindowProcW(h, m, w, l);
            }
            WM_SIZE if w.0 == SIZE_MINIMIZED as usize => {
                push(Ev::OverlayVisibility(me));
                return DefWindowProcW(h, m, w, l);
            }
            WM_ACTIVATE => {
                push(Ev::Active(me, w.0 & 0xffff != WA_INACTIVE as usize));
                // This is what gives the window the keyboard.
                return DefWindowProcW(h, m, w, l);
            }
            WM_CLIPBOARDUPDATE => push(Ev::Clipboard),
            WM_SETTINGCHANGE => push(Ev::Settings(w.0 as u32)),
            WM_DISPLAYCHANGE | WM_DPICHANGED => {retire_display_maps();push(Ev::Display);},
            WM_POWERBROADCAST => match w.0 as u32 {
                PBT_APMRESUMEAUTOMATIC => {retire_display_maps();push(Ev::Resumed);},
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
            // ABN_POSCHANGED is not a foreground activation: recheck the owned strip.
            STRIP if w.0 == 1 => push(Ev::Strip(me)),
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
            // A full-monitor composition surface is not a fullscreen app.
            let _ = SetPropW(h, w!("NonRudeHWND"), Some(HANDLE(1 as _)));
            let on = BOOL(1);
            use windows::Win32::Graphics::Dwm::*;
            // The desktop-window host backdrop attribute starts at Win11
            // build 22000; older/unknown builds retain wallpaper/solid glass.
            if smooth_platform::util::live_glass_supported() {
                let _ = DwmSetWindowAttribute(h, DWMWA_USE_HOSTBACKDROPBRUSH, &on as *const _ as _, 4);
            }
            // Exclude the glass from Peek's visual previews, independently of Show Desktop.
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
/// Explorer can change show/minimize state without changing our logical Side.
/// Repair only our own overlay HWND, without activating or changing its region.
/// Never uncloak a window hidden by the desktop/session manager.
pub(crate) fn reconcile_visibility(h: isize, wanted: bool) {
    unsafe {
        let w = hwnd(h);
        if !IsWindow(Some(w)).as_bool() || smooth_platform::wins::pid(w) != GetCurrentProcessId() {
            return;
        }
        let mut name = [0u16; 32];
        let n = GetClassNameW(w, &mut name).max(0) as usize;
        if !name[..n].iter().copied().eq("SmoothShell".encode_utf16()) {
            return;
        }
        let shown = IsWindowVisible(w).as_bool();
        let iconic = IsIconic(w).as_bool();
        let top = WINDOW_EX_STYLE(GetWindowLongW(w, GWL_EXSTYLE) as u32).contains(WS_EX_TOPMOST);
        if wanted && (!shown || iconic || !top) {
            let mut cloak = 0u32;
            use windows::Win32::Graphics::Dwm::*;
            if DwmGetWindowAttribute(w, DWMWA_CLOAKED, &mut cloak as *mut _ as _, 4).is_ok() && cloak != 0 {
                return;
            }
            if !shown || iconic {
                let _ = ShowWindow(w, SW_SHOWNOACTIVATE);
            }
            raise(h);
        } else if !wanted && shown {
            let _ = ShowWindow(w, SW_HIDE);
        }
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
pub fn capture_owner()->isize{unsafe{id(GetCapture())}}
/// The caller began a synchronous touch tap with no capture. Only that
/// exact input may release its temporary native mouse capture.
pub fn release_touch_capture(origin:isize){
    if smooth_core::touch_route::owns_tap_capture(origin,capture_owner()){capture(None);}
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
/// Capture the documented mouse-message modifiers before any click-triggered
/// foreground change. Do not query another process or install an input hook.
/// Windows classifies hardware AND trusted UIAccess injection together;
/// ordinary injected, unavailable, system and touch/pen sources do not arm
/// the optional mouse shortcut. This is not a hardware attestation.
fn mouse_chord(w:WPARAM)->MouseChord{
    if !shift_click::requested(w.0,false){return MouseChord::Ordinary;}
    let alt_or_win=[VK_MENU,VK_LWIN,VK_RWIN].into_iter().any(held);
    if alt_or_win{return MouseChord::Ordinary;}
    let mut source=INPUT_MESSAGE_SOURCE::default();
    let hardware_class=unsafe{GetCurrentInputMessageSource(&mut source)}.is_ok()
        &&source.deviceType==IMDT_MOUSE&&source.originId==IMO_HARDWARE;
    shift_click::chord(w.0,alt_or_win,hardware_class)
}
unsafe fn ime_string(c: HIMC, kind: IME_COMPOSITION_STRING) -> Option<String> {
    unsafe {
        let bytes = ImmGetCompositionStringW(c, kind, None, 0);
        if !(0..=1_048_576).contains(&bytes) || bytes%2!=0 {
            return None;
        }
        if bytes == 0 {
            return Some(String::new());
        }
        let mut buf = vec![0u16; bytes as usize / 2];
        let got = ImmGetCompositionStringW(c, kind, Some(buf.as_mut_ptr() as *mut _), bytes as u32);
        if got < 0 || got>bytes || got%2!=0 {
            return None;
        }
        buf.truncate(got as usize / 2);
        Some(String::from_utf16_lossy(&buf))
    }
}
fn utf16_to_char_offset(s: &str, utf16_pos: usize) -> usize {
    let mut units = 0;
    for (i, ch) in s.chars().enumerate() {
        if units >= utf16_pos {
            return i;
        }
        units += ch.len_utf16();
    }
    s.chars().count()
}
unsafe fn ime_cursor(c: HIMC, text: &str) -> usize {
    let pos = unsafe { ImmGetCompositionStringW(c, GCS_CURSORPOS, None, 0) };
    if pos <= 0 {
        0
    } else {
        utf16_to_char_offset(text, pos as usize)
    }
}
/// Tell the input method where the caret is, so its candidate window opens next to it.
pub fn caret(h: isize, x: i32, y: i32, height: i32) {
    unsafe {
        let c = ImmGetContext(hwnd(h));
        if !c.is_invalid() {
            let p = POINT { x, y };
            let _ = ImmSetCompositionWindow(c, &COMPOSITIONFORM { dwStyle: CFS_POINT, ptCurrentPos: p, rcArea: Default::default() });
            let _ = ImmSetCandidateWindow(c, &CANDIDATEFORM { dwIndex: 0, dwStyle: CFS_EXCLUDE, ptCurrentPos: p, rcArea: RECT { left: x, top: y, right: x + 1, bottom: y + height + 3 } });
            let _ = ImmReleaseContext(hwnd(h), c);
        }
    }
}
/// Cancel any active input-method composition on this window.
pub fn cancel_ime(h: isize) {
    unsafe {
        let c = ImmGetContext(hwnd(h));
        if !c.is_invalid() {
            let _ = ImmNotifyIME(c, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
            let _ = ImmReleaseContext(hwnd(h), c);
        }
    }
}

/// Whether this exact process has come far enough to be spoken to.
pub fn there_as(pid: u32) -> bool {
    unsafe { FindWindowW(HOST, &home()).is_ok_and(|h| pid != 0 && smooth_platform::wins::pid(h) == pid) }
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

#[cfg(test)]
mod independent_showdesktop_qa {
    use super::*;
    use std::ffi::c_void;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn CreateDesktopW(name: PCWSTR, device: PCWSTR, mode: *const c_void, flags: u32, access: u32, attributes: *const c_void) -> HANDLE;
        fn SetThreadDesktop(desktop: HANDLE) -> BOOL;
        fn CloseDesktop(desktop: HANDLE) -> BOOL;
    }

    #[test]
    #[ignore = "isolated private desktop native window behavior"]
    fn actual_pair_restore_is_nonactivating_and_preserves_click_region() {
        let name = HSTRING::from(format!("Smooth-Independent-QA-{}-{}", std::process::id(), smooth_platform::util::now()));
        let original_foreground = unsafe { GetForegroundWindow() }.0 as usize;
        let desktop = unsafe { CreateDesktopW(PCWSTR(name.as_ptr()), PCWSTR::null(), std::ptr::null(), 0, 0x000f, std::ptr::null()) };
        assert!(!desktop.is_invalid(), "create private desktop: {}", Error::from_thread());
        let ptr = desktop.0 as usize;
        let checked = std::thread::spawn(move || unsafe {
            assert!(SetThreadDesktop(HANDLE(ptr as *mut c_void)).as_bool(), "thread desktop selection: {}", Error::from_thread());
            register().unwrap();
            let pairs = [pair(-640, 32, 640, 480).unwrap(), pair(0, -40, 800, 600).unwrap()];
            let other = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("Static"), w!("Independent QA unrelated"), WS_POPUP, 200, 170, 100, 50, None, None, None, None).unwrap();
            let show = |w: isize| { let _ = ShowWindow(hwnd(w), SW_SHOWNOACTIVATE); };
            let visible_noniconic = |w: isize| IsWindowVisible(hwnd(w)).as_bool() && !IsIconic(hwnd(w)).as_bool();
            let get_rect = |w: isize| {
                let mut r = RECT::default();
                GetWindowRect(hwnd(w), &mut r).unwrap();
                (r.left,r.top,r.right,r.bottom)
            };
            let style = |w: isize| GetWindowLongW(hwnd(w), GWL_EXSTYLE) as u32;
            let point = |w: isize, x, y| {
                let r = CreateRectRgn(0,0,0,0);
                let _ = GetWindowRgn(hwnd(w), r);
                let contains = PtInRegion(r, x, y).as_bool();
                let _ = DeleteObject(r.into());
                contains
            };
            let sizes = [(640,480),(800,600)];
            let rects = [(-640,32,0,512),(0,-40,800,560)];
            for (n,&(paint,input)) in pairs.iter().enumerate() {
                let (w,h) = sizes[n];
                // The method under test must never lose the already published region.
                region(input, &[(w-6,h-36,w,h,0)]);
                show(paint);
                show(input);
                assert!(visible_noniconic(paint) && visible_noniconic(input));
                assert_eq!(get_rect(paint), rects[n]);
                assert_eq!(get_rect(input), rects[n]);
                assert!(point(input,w-1,h-1));
                assert!(!point(input,w-7,h-1));
                assert!(!point(input,20,20));
            }
            let expected_styles=pairs.map(|(a,b)| (style(a),style(b)));
            let local_active=GetActiveWindow();
            let local_focus=GetFocus();
            let _ = ShowWindow(other, SW_SHOWMINNOACTIVE);
            assert!(IsIconic(other).as_bool());
            for iteration in 0..4 {
                // Simulate actual Explorer visibility loss without touching Explorer/input desktop.
                for &(paint,input) in &pairs {
                    let _ = ShowWindow(hwnd(paint), if iteration % 2 == 0 { SW_SHOWMINNOACTIVE } else { SW_HIDE });
                    let _ = ShowWindow(hwnd(input), if iteration % 2 == 0 { SW_HIDE } else { SW_SHOWMINNOACTIVE });
                    assert!(!visible_noniconic(paint) && !visible_noniconic(input));
                }
                for &(paint,input) in &pairs {
                    reconcile_visibility(paint,true);
                    reconcile_visibility(input,true);
                }
                for (n,&(paint,input)) in pairs.iter().enumerate() {
                    assert!(visible_noniconic(paint) && visible_noniconic(input));
                    assert_eq!(get_rect(paint), rects[n], "paint placement {n}");
                    assert_eq!(get_rect(input), rects[n], "input placement {n}");
                    assert_eq!((style(paint),style(input)),expected_styles[n]);
                    assert_ne!(style(paint) & WS_EX_TRANSPARENT.0,0);
                    assert_eq!(style(input) & WS_EX_TRANSPARENT.0,0);
                    assert_ne!(style(input) & WS_EX_NOACTIVATE.0,0);
                    assert_ne!(style(input) & WS_EX_TOPMOST.0,0);
                    let (w,h)=sizes[n];
                    assert!(point(input,w-1,h-1));
                    assert!(!point(input,w-7,h-1));
                    assert!(!point(input,20,20));
                }
                assert!(IsIconic(other).as_bool(),"unrelated minimized app restored");
                assert_eq!(GetActiveWindow(),local_active,"repair activated a private fixture HWND");
                assert_eq!(GetFocus(),local_focus,"repair assigned keyboard focus");
            }
            for &(paint,input) in &pairs {
                SetWindowPos(hwnd(paint),Some(HWND_NOTOPMOST),0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE).unwrap();
                assert_eq!(style(paint)&WS_EX_TOPMOST.0,0);
                reconcile_visibility(paint,true);
                assert_ne!(style(paint)&WS_EX_TOPMOST.0,0);
                reconcile_visibility(paint,false);
                assert!(!IsWindowVisible(hwnd(paint)).as_bool());
                assert!(visible_noniconic(input),"input intentionally remains for auto-hide wake");
                reconcile_visibility(input,false);
                assert!(!IsWindowVisible(hwnd(input)).as_bool());
                reconcile_visibility(paint,true);
                assert!(visible_noniconic(paint));
                assert!(!IsWindowVisible(hwnd(input)).as_bool(),"paint-only repair must not wake game-hidden input");
                reconcile_visibility(input,true);
                assert!(visible_noniconic(input));
            }
            reconcile_visibility(id(other),true);
            assert!(IsIconic(other).as_bool(),"same PID wrong-class window must not be repaired");
            let _=ShowWindow(other,SW_SHOWNOACTIVATE);
            reconcile_visibility(id(other),false);
            assert!(IsWindowVisible(other).as_bool(),"same PID wrong-class window must not be hidden");
            for (paint,input) in pairs { destroy(input); destroy(paint); }
            let _ = DestroyWindow(other);
        }).join();
        assert!(unsafe { CloseDesktop(desktop) }.as_bool(), "close private desktop");
        checked.unwrap();
        println!("two physical pairs: alternating hidden/iconic restored with exact rect/style/region, unrelated app untouched; input foreground stable={}", original_foreground == unsafe { GetForegroundWindow() }.0 as usize);
    }
}

#[test]
fn utf16_cursor_handles_cjk_and_surrogates() {
        assert_eq!(utf16_to_char_offset("hai'hao", 3), 3);
        assert_eq!(utf16_to_char_offset("明天下午", 2), 2);
        assert_eq!(utf16_to_char_offset("a😀b", 3), 2);
        assert_eq!(utf16_to_char_offset("a😀b", 4), 3);
        assert_eq!(utf16_to_char_offset("a😀b", 99), 3);
    }
