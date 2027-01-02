//! The mouse and the keyboard.
use crate::acts::At;
use crate::app::{App, Tick};
use crate::overlay::{Cargo, Panel, Side, Slot};
use crate::state::*;
use crate::surface::{PageKey,PageNavigation,Place,Poke};
use crate::ui::Role;
use crate::uia::Ask;
use crate::views::topic;
use crate::win::{self, Button, Ev};

#[path = "touch_input.rs"]
mod touch_input;
pub(crate) use touch_input::TouchState;
use smooth_core::config::{Island, IslandAnchor};
use smooth_core::edit::{Move, TextBox};
use smooth_core::i18n::tr;
use smooth_core::layout::{drop_index, move_item};
use smooth_core::status_order::Item as StatusItem;
use smooth_core::shift_click::{Chord as MouseChord,Press as ShiftPress,Proof as ShiftProof,Decision as ShiftDecision};
use smooth_core::display_profiles::{StatusTarget,LocalAnchorTarget};
use smooth_core::{rect, Rect};
use smooth_platform::{audio, clipboard, keys, util, wins};
use std::time::{Duration, Instant};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// What the held mouse button is doing. Screens are given by their input window.
pub enum Grab {
    BookGrip(u8,f32,f32,[f32;4]),
    None,
    /// Pressed on a place; it counts when released on the same one.
    Press {
        win: isize,
        slot: Slot,
        place: Place,
        label: String,
        search: Option<crate::search_identity::PressKey>,
        tray:Option<win::NativeTrayDown>,
        local_headset_menu:bool,
        button: Button,
        x: f32,
        y: f32,
        drag: Option<String>,
        /// The actual layout gesture available at mouse-down. A later
        /// popup replacement cannot disguise a tray drag as a Start drag.
        layout_origin:Option<f32>,
        status: Option<StatusItem>,
        take: Option<u64>,
        shift_click:ShiftPress,
    },
    /// The slider and its box, and whether it is one of the thick ones.
    Slide(Slide, Rect, bool),
    /// The absolute Spotify control is tied to the actual live rendered
    /// source and input window for the entire held gesture.
    SpotifyVolume { win: isize, slot: Slot, rect: Rect, pace: crate::spotify_volume::Drag },
    Text(Field, Slot, Option<WifiPrompt>),
    /// A captured independent body or Spotify-column gutter, never a
    /// content action or a player/network command.
    Scrollbar { win:isize, slot:Slot, what:What, key:crate::views::Key, frame:ScrollFrame, drag:ScrollDrag },
    /// Drag the centre of Settings, keeping the point originally under the pointer.
    Settings(f32, f32),
    /// An app being moved along the bar, with the original relative order
    /// and effective pins so a new lock can retire only its drag preview.
    App(String, isize, Vec<String>, Vec<String>),
    Pin(String),
    /// The invisible Show Desktop target takes a normal click, not a drag.
    DesktopPress { win: isize, x: f32, y: f32, foreground: isize },
    /// The region above a panel or its blank margins are a panel drag handle.
    IslandPress { win: isize, island: Island, x: f32, y: f32 },
    Island(Island, f32),
    LocalIsland(LocalAnchorDrag),
    TrayIcon { key: String, from: Option<u16> },
    Status(StatusDrag),
    /// A window hanging on the pointer by its picture.
    Window,
}

impl Grab {
    pub(crate) fn read_back_audio_slide(&self, worker: &std::sync::mpsc::Sender<audio::Cmd>) {
        if let Self::Slide(slide, ..) = self {
            read_back_audio_slide(slide, worker);
        }
    }
}

/// The held pointer belongs to the exact composed monitor/surface, not
/// the next panel or its scaled geometry at the same slot number.
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct ScrollFrame{input:isize,show:isize,monitor:isize,epoch:u64,surface:u64,rect:Rect,scale:f32}
impl ScrollFrame{
    fn new(screen:&crate::overlay::Overlay,surface:&crate::surface::Surface)->Self{
        Self{input:screen.input,show:screen.show,monitor:screen.m.id,epoch:win::display_epoch(),surface:surface.scroll_epoch,rect:surface.rect,scale:screen.scale}
    }
}
#[derive(Clone,Debug)]
pub enum ScrollDrag{
    Body{rail:crate::scrollbar::Rail,grip:f32},
    Music{rail:crate::scrollbar::MusicRail,grip:f32,scope:crate::ui::MusicScrollScope,
        initial:usize,extent:Option<crate::ui::MusicScrollExtent>},
}
impl ScrollDrag{
    /// This is the exact App press-route construction also exercised by
    /// the real offscreen Surface fixture. The native map is a separate
    /// passive receipt; never reinterpret an unmatched current row.
    pub(crate) fn at(page:&crate::surface::Page,st:&State,x:f32,y:f32,native_rail:&win::RenderedRail)->Option<Self>{
        let rendered=page.rendered_scroll_rail_at(x,y)?;
        if &rendered!=native_rail{return None;}
        let drag=match rendered{
            win::RenderedRail::Body{rail,offset}=>Self::Body{rail,grip:rail.grip(x,y,offset)?},
            win::RenderedRail::Music{rail,offset,scope,extent}=>{
                if st.music_offset[rail.col].min(rail.total-rail.cap)!=offset
                    ||extent.as_ref().is_some_and(|p|!p.initial_current(st)){return None;}
                Self::Music{rail,grip:rail.rail.grip(x,y,offset as f32)?,scope,initial:offset,extent}
            }
        };
        drag.matches_paint(page,st).then_some(drag)
    }
    pub(crate) fn matches_paint(&self,page:&crate::surface::Page,st:&State)->bool{
        match self{
            Self::Body{rail,..}=>page.body_rail()==Some(*rail),
            Self::Music{rail,scope,extent,..}=>!st.external_media()&&page.music_rail(rail.col)==Some(*rail)
                &&page.out.music_scroll_scope.as_ref()==Some(scope)&&scope.matches(st)
                &&(rail.col!=1||page.out.music_collection_extent.as_ref()==extent.as_ref())
                &&extent.as_ref().is_none_or(|p|p.still_current(st))
                &&crate::views::home::music_row_count(st,rail.col)==rail.total,
        }
    }
}
fn music_near_tail(offset:usize,total:usize,cap:usize)->bool{
    cap>0&&total.saturating_sub(offset.saturating_add(cap))<=2
}
fn music_rail_demands_page(offset:usize,initial:usize,total:usize,cap:usize,y:f32,bottom:f32)->bool{
    music_near_tail(offset,total,cap)&&
        (offset>initial||offset==total.saturating_sub(cap)&&y.is_finite()&&bottom.is_finite()&&y>=bottom-1.)
}
#[test]
fn explicit_paging_demand_accepts_downward_tail_not_stationary_or_upward_list_motion(){
    assert!(music_near_tail(0,0,6));assert!(music_near_tail(0,2,6));
    assert!(!music_near_tail(5,50,6));assert!(music_near_tail(42,50,6));
    assert!(!music_near_tail(99,50,0));
    assert!(music_rail_demands_page(42,20,50,6,40.,100.));
    assert!(!music_rail_demands_page(42,43,50,6,70.,100.));
    assert!(!music_rail_demands_page(42,42,50,6,95.,100.));
    assert!(music_rail_demands_page(44,44,50,6,104.,100.));
    assert!(!music_rail_demands_page(44,44,50,6,90.,100.));
}
fn input_capture_current(owner:isize,event_input:isize,native_capture:isize)->bool{
    owner!=0&&event_input==owner&&native_capture==owner
}
fn app_drag_release_current(owner:isize,event_input:isize,native_capture:isize,button:Button)->bool{
    button==Button::Left&&input_capture_current(owner,event_input,native_capture)
}
#[test]
fn scrollbar_requires_the_exact_native_capture_not_a_foreign_or_missing_owner(){
    assert!(input_capture_current(17,17,17));
    for (a,b,c) in [(0,0,0),(17,18,17),(17,17,0),(17,17,18)]{
        assert!(!input_capture_current(a,b,c));
    }
}
#[test]
fn dock_preview_commit_requires_origin_left_release_and_preserves_arrived_tasks_on_cancel(){
    use smooth_core::tasks;
    let before=vec!["a".into(),"b".into(),"c".into()];
    let prior=vec!["a".into(),"b".into()];
    let held=Grab::App("a".into(),17,before.clone(),prior.clone());
    assert!(!held.ignores_app_drag_button(Button::Left));
    for button in [Button::Right,Button::Middle]{
        assert!(held.ignores_app_drag_button(button));
        assert!(!Grab::None.ignores_app_drag_button(button));
        assert!(!app_drag_release_current(17,17,17,button));
    }
    assert!(app_drag_release_current(17,17,17,Button::Left));
    assert!(held.capture_may_release(17));
    assert!(!held.capture_may_release(18));
    assert!(!held.capture_may_release(0));
    for (owner,input,capture) in [(0,0,0),(17,18,17),(17,17,18),(17,17,0)]{
        assert!(!app_drag_release_current(owner,input,capture,Button::Left));
    }

    // A window arrived and a was unpinned while the preview was held.
    // Cancellation must restore only its surviving order, not the old pins
    // or an obsolete enumeration. The running unpinned app stays visible.
    let mut order=vec!["c".into(),"a".into(),"b".into(),"new".into()];
    let pins=vec!["b".into()];
    let windows=vec![(4,"new".into()),(3,"c".into()),(2,"b".into()),(1,"a".into())];
    let mut live=tasks::arrange(&mut order,&pins,&windows,&[]);
    let changed=(pins!=prior).then_some(pins.as_slice());
    tasks::cancel_drag_preview(&mut order,&mut live,&before,changed);
    assert_eq!(order,["b","a","c","new"]);
    assert_eq!(live.iter().map(|t|(t.id.as_str(),t.pinned,t.windows[0])).collect::<Vec<_>>(),
        [("b",true,2),("a",false,1),("c",false,3),("new",false,4)]);
}
const STATUS_SLOT:Slot=Slot::Bar(Island::Status);

#[derive(PartialEq)]
struct StatusFrame {
    monitor:isize,
    island:Rect,
    scale:f32,
    vertical:bool,
    rows:Vec<(StatusItem,Rect)>,
}
impl StatusFrame {
    fn before(&self,source:&StatusItem,x:f32,y:f32)->Option<Option<&StatusItem>>{
        if !x.is_finite()||!y.is_finite()||!self.island.contains(x,y){return None;}
        let at=if self.vertical{y}else{x};
        Some(self.rows.iter().find(|(key,r)|key!=source&&axis_center(*r,self.vertical)>at).map(|(key,_)|key))
    }
}

fn join_voice_rect(old:&mut Rect,next:Rect)->bool{
    const EPS:f32=0.1;
    if (old.w-30.).abs()>EPS||(next.w-30.).abs()>EPS||(old.y-next.y).abs()>EPS
        ||(old.h-next.h).abs()>EPS||(old.right()-next.x).abs()>EPS{return false;}
    *old=rect(old.x,old.y,old.w+next.w,old.h);true
}
#[test]
fn grouped_voice_only_joins_its_two_adjacent_nonoverlapping_icons(){
    let mut r=rect(10.,4.,30.,34.);
    assert!(!join_voice_rect(&mut r,rect(39.,4.,30.,34.)));
    assert!(!join_voice_rect(&mut r,rect(40.,5.,30.,34.)));
    assert!(join_voice_rect(&mut r,rect(40.,4.,30.,34.)));
    assert_eq!(r,rect(10.,4.,60.,34.));
    assert!(!join_voice_rect(&mut r,rect(70.,4.,30.,34.)));
}
/// The physical input window, exact rendered rows and saved order are a
/// lease for one drop. It cannot be inherited by a replacement composition.
pub struct StatusDrag {
    win:isize,
    key:StatusItem,
    button_mask:u8,
    frame:StatusFrame,
    target:StatusTarget,
}

/// A held local anchor uses the original physical/logical monitor geometry,
/// not a replacement overlay, and may commit only within its own strip.
#[derive(PartialEq)]
struct LocalAnchorFrame {
    monitor:util::Monitor, input:isize, show:isize, scale:f32, w:f32, h:f32,
    side:smooth_core::vertical_geometry::Side,depth:f32,
}
pub struct LocalAnchorDrag {
    target:LocalAnchorTarget, frame:LocalAnchorFrame, button_mask:u8, grip:f32,
}
fn logical_left_mask()->u8{
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics,SM_SWAPBUTTON};
    if unsafe{GetSystemMetrics(SM_SWAPBUTTON)}!=0{2}else{1}
}
fn axis_center(r:Rect,vertical:bool)->f32{if vertical{r.cy()}else{r.cx()}}
fn axis_start(r:Rect,vertical:bool)->f32{if vertical{r.y}else{r.x}}
fn axis_end(r:Rect,vertical:bool)->f32{if vertical{r.bottom()}else{r.right()}}
fn nonoverlapping_axis(rows:&[(StatusItem,Rect)],vertical:bool)->bool{
    rows.windows(2).all(|w|axis_end(w[0].1,vertical)<=axis_start(w[1].1,vertical)+0.01)
}
fn local_anchor_drop_zone_axis(strip:Rect,w:f32,h:f32,x:f32,y:f32,vertical:bool)->bool{
    if vertical{local_anchor_drop_zone(rect(strip.y,strip.x,strip.h,strip.w),w,y,x)}
    else{local_anchor_drop_zone(strip,h,x,y)}
}
fn local_anchor_drop_zone(strip:Rect,height:f32,x:f32,y:f32)->bool{
    if ![strip.x,strip.y,strip.w,strip.h,height,x,y].into_iter().all(f32::is_finite)||strip.w<=0.||strip.h<=0.||height<=0.{return false;}
    let top=(strip.y-12.).max(0.);let bottom=(strip.bottom()+12.).min(height);
    bottom>top&&rect(strip.x,top,strip.w,bottom-top).contains(x,y)
}

/// Retain keyboard focus after an explicitly requested move, but never
/// reinterpret the old neighbor's accessibility invocation as another move.
pub(crate) struct StatusFocus {
    win:isize, monitor:isize, item:StatusItem, direction:smooth_core::status_order::Direction,
    target:StatusTarget,
}
impl StatusFocus {
    pub(crate) fn new(win:isize,monitor:isize,step:&smooth_core::status_order::Step,target:StatusTarget)->Self{
        Self{win,monitor,item:step.item().clone(),direction:step.direction(),target}
    }
}

/// Retain the logical focus after a successful keyboard merge/undo, never
/// a recycled positional slot or a newly foregrounded unrelated window.
pub(crate) struct PanelMergeFocus {
    win:isize,monitor:isize,revision:u64,target:Act,
}
impl PanelMergeFocus {
    pub(crate) fn new(win:isize,monitor:isize,revision:u64,target:Act)->Self{
        Self{win,monitor,revision,target}
    }
}

/// Pointer travel that turns a click into a drag.
const APP_DRAG: f32 = 5.0;
const ISLAND_DRAG: f32 = 7.0;
const TAKE_DRAG: f32 = 6.0;
/// A click on a preview may be a hurried one.
const WINDOW_DRAG: f32 = 14.0;
/// How far one ordinary mouse-wheel notch scrolls.
const NOTCH:f32=92.0;

/// The original resting Pill/Status wheel controls master volume. A native
/// tray cell drawn there is not a master-volume control (upstream 6b59086b).
/// This is only an ignore route, never an authorization for a tray callback.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
enum MasterWheel{Other,Adjust,IgnoreTray}
fn resting_master_route(what:Option<&What>,slot:Slot,spot:Option<&crate::ui::Spot>)->MasterWheel{
    if !matches!(what,Some(What::Island(Island::Pill|Island::Status))){return MasterWheel::Other;}
    if matches!(slot,Slot::Bar(_))&&spot.is_some_and(|s|matches!(s.act,Act::Tray(_))){
        // Even a still-painted cell with missing/retired native registration
        // must not reinterpret a user's tray-wheel as global master audio.
        MasterWheel::IgnoreTray
    }else{MasterWheel::Adjust}
}
impl MasterWheel{
    /// None preserves ordinary list/app/calendar routing. Some(0) consumes a
    /// tray wheel without touching the old master-wheel fractional receipt.
    fn steps(self,turned:&mut i32,delta:i32)->Option<i32>{
        match self{
            Self::Other=>None,
            Self::IgnoreTray=>Some(0),
            Self::Adjust=>{*turned+=delta;let steps=*turned/60;if steps!=0{*turned-=steps*60;}Some(steps)},
        }
    }
}

// These are the existing layout gesture thresholds, not a blanket mouse
// disable. In particular a file/clipboard drag, Start pin, actual window
// preview, slider, text edit or context click remains untouched.
fn layout_press_threshold(slot:Slot,button:Button,drag:bool,status:bool,take:bool,tray_pop:bool,island_available:bool)->Option<f32>{
    if button!=Button::Left||take{return None;}
    match slot{
        Slot::Bar(Island::Status) if status=>Some(APP_DRAG),
        Slot::Pop if tray_pop&&drag=>Some(APP_DRAG),
        Slot::Bar(Island::Status|Island::Apps|Island::TrayGroup(_)) if drag=>Some(APP_DRAG),
        Slot::Bar(_) if !drag&&island_available=>Some(ISLAND_DRAG),
        _=>None,
    }
}
impl Grab {
    fn ignores_app_drag_button(&self,button:Button)->bool{
        button!=Button::Left&&matches!(self,Grab::App(..))
    }
    fn capture_may_release(&self,capture:isize)->bool{
        match self{
            Grab::App(_,owner,..)=>input_capture_current(*owner,*owner,capture),
            _=>true,
        }
    }
    /// Cancel the old grip without clearing capture that another input owns.
    pub(crate) fn release_capture(&self){
        if self.capture_may_release(win::capture_owner()){win::capture(None);}
    }
    fn layout_active(&self)->bool{
        matches!(self,Self::App(..)|Self::IslandPress{..}|Self::Island(..)|Self::LocalIsland(_)|Self::TrayIcon{..}|Self::Status(_))
    }
    fn layout_press(&self,tray_pop:bool,island_available:bool)->Option<(f32,f32,f32)>{
        let Self::Press{slot,button,x,y,drag,status,take,layout_origin,..}=self else{return None;};
        let current=layout_press_threshold(*slot,*button,drag.is_some(),status.is_some(),take.is_some(),tray_pop,island_available);
        let threshold=match (*layout_origin,current){(Some(a),Some(b))=>Some(a.min(b)),(a,b)=>a.or(b)};
        threshold.map(|d|(*x,*y,d))
    }
    fn locked_cancel_at(&self,locked:bool,x:f32,y:f32,tray_pop:bool,island_available:bool)->bool{
        locked&&(self.layout_active()||self.layout_press(tray_pop,island_available).is_some_and(|(px,py,d)|(x-px).hypot(y-py)>d))
    }
}

#[derive(Clone,Copy,Debug,PartialEq)]
struct CalendarWheelScope {
    input:isize,
    show:isize,
    monitor:isize,
    attached:bool,
    area:crate::ui::CalendarWheelArea,
}

#[derive(Default)]
pub(crate) struct CalendarWheel {
    scope:Option<CalendarWheelScope>,
    remainder:i32,
    last:Option<Instant>,
}
impl CalendarWheel {
    pub(crate) fn reset(&mut self){*self=Self::default();}
    fn step(&mut self,scope:CalendarWheelScope,delta:i32,now:Instant)->Option<smooth_core::date::Date>{
        if self.scope!=Some(scope)||self.last.and_then(|t|now.checked_duration_since(t)).is_none_or(|age|age>Duration::from_millis(500)){
            self.reset();
        }
        self.scope=Some(scope);self.last=Some(now);
        // Honor fine wheel steps, but never let a malformed giant delta or
        // a volume/other-panel remainder become a calendar date jump.
        let total=self.remainder+delta.clamp(-1440,1440);
        let steps=-(total/120);
        self.remainder=total%120;
        let day=scope.area.day;
        if steps==0||!(1..=9999).contains(&day.y)||!(1..=12).contains(&day.m)||!(1..=day.month_len()).contains(&day.d){return None;}
        let next=if scope.area.month{day.add_months(steps)}else{day.add(i64::from(steps)*7)};
        if next==day||!(1..=9999).contains(&next.y){return None;}
        // A newly composed grid with the expected next date may retain the
        // unused fraction. A different rect, mode, owner or stale frame
        // still retires it; no other interaction inherits the remainder.
        self.scope=Some(CalendarWheelScope{area:crate::ui::CalendarWheelArea{day:next,..scope.area},..scope});
        Some(next)
    }
}

#[test]
fn home_calendar_wheel_keeps_fine_steps_local_and_bounded(){
    use smooth_core::date::Date;
    let now=Instant::now();let day=Date::new(2026,12,25);
    let scope=CalendarWheelScope{input:1,show:2,monitor:3,attached:false,area:crate::ui::CalendarWheelArea{rect:rect(0.,0.,100.,96.),day,month:false}};
    let mut wheel=CalendarWheel::default();
    for i in 0..3{assert_eq!(wheel.step(scope,30,now+Duration::from_millis(i)),None);}
    assert_eq!(wheel.step(scope,30,now+Duration::from_millis(4)),Some(day.add(-7)));
    assert_eq!(wheel.step(scope,-60,now+Duration::from_millis(5)),None);
    let other=CalendarWheelScope{monitor:4,..scope};
    assert_eq!(wheel.step(other,-60,now+Duration::from_millis(6)),None);
    assert_eq!(wheel.step(other,-60,now+Duration::from_millis(507)),None); // expired remainder
    assert_eq!(wheel.step(other,-60,now+Duration::from_millis(510)),Some(day.add(7)));
    assert_eq!(wheel.step(scope,60,now+Duration::from_millis(511)),None);
    let attached=CalendarWheelScope{attached:true,..scope};
    assert_eq!(wheel.step(attached,60,now+Duration::from_millis(512)),None);
    let month=CalendarWheelScope{area:crate::ui::CalendarWheelArea{day:Date::new(2024,1,31),month:true,..scope.area},..scope};
    assert_eq!(wheel.step(month,-120,now+Duration::from_millis(520)),Some(Date::new(2024,2,29)));
    let limit=CalendarWheelScope{area:crate::ui::CalendarWheelArea{day:Date::new(9999,12,31),..scope.area},..scope};
    assert!(wheel.step(limit,i32::MIN,now+Duration::from_millis(525)).is_none());
    wheel.reset();assert_eq!(wheel.step(scope,60,now+Duration::from_millis(530)),None);
    wheel.reset();assert_eq!(wheel.step(scope,150,now+Duration::from_millis(531)),Some(day.add(-7)));
    let next=CalendarWheelScope{area:crate::ui::CalendarWheelArea{day:day.add(-7),..scope.area},..scope};
    assert_eq!(wheel.step(next,90,now+Duration::from_millis(532)),Some(day.add(-14)));
}

fn blocked_keyboard_raw_input(blocked:bool,event:&Ev)->bool {
    blocked&&matches!(event,Ev::Key(_)|Ev::Char(_)|Ev::Ime(..))
}
#[cfg(test)]
#[test]
fn obscured_keyboard_suspends_raw_editor_input_but_keeps_native_lifecycle(){
    for event in [Ev::Key(VK_RETURN.0),Ev::Char('x'),Ev::Ime(12,win::Ime::Commit("fixture".into())),
        Ev::Ime(12,win::Ime::End)]{
        assert!(blocked_keyboard_raw_input(true,&event));
        assert!(!blocked_keyboard_raw_input(false,&event));
    }
    assert!(!blocked_keyboard_raw_input(true,&Ev::Keyboard(12,7,None)));
    assert!(!blocked_keyboard_raw_input(true,&Ev::Move(12,5,8)));
}

fn preview_master_volume(
    sound: &mut audio::Sound,
    worker: &std::sync::mpsc::Sender<audio::Cmd>,
    value: f32,
) -> bool {
    let Some((level, muted)) = audio::master_volume_target(value) else { return false };
    if worker.send(audio::Cmd::Volume(level)).is_err() { return false; }
    (sound.volume, sound.muted) = (level, muted);
    true
}

fn read_back_audio_slide(slide: &Slide, worker: &std::sync::mpsc::Sender<audio::Cmd>) {
    // The worker may have already posted the actual volume while the
    // gesture still owned its displayed preview. An unchanged native
    // observation must be published again, not a second gain adjustment.
    let cmd = match slide {
        Slide::Volume => audio::Cmd::VolumeReadback,
        Slide::Mic => audio::Cmd::MicReadback,
        Slide::App(exe) => audio::Cmd::SessionReadback(exe.clone()),
        _ => return,
    };
    let _ = worker.send(cmd);
}

impl App {
    fn index(&self, win: isize) -> Option<usize> {
        self.screens.iter().position(|s| s.input == win)
    }

    pub fn input(&mut self, e: Ev) {
        // Native display notification synchronously froze the hit maps. An
        // earlier queued pointer/key release must not operate the old scene.
        if !win::display_inputs_current() || self.st.display_profiles.pending(){return;}
        let blocked=self.shown.menu.as_ref().or(self.shown.panel.as_ref())
            .and_then(|p|self.screen(p.monitor)).is_some_and(|s|s.touch_workspace_blocked())
            ||matches!(&e,Ev::Ime(h,_) if self.index(*h).is_some_and(|n|self.screens[n].touch_workspace_blocked()));
        // A logical keyboard lease retained to await Hiding is not an
        // editor or command target. No typing, Enter/save or IME commit.
        if blocked_keyboard_raw_input(blocked,&e)||
            blocked_keyboard_raw_input(true,&e)&&self.touch_keyboard_awaiting_editor(match &e{Ev::Ime(h,_)=>Some(*h),_=>None}){return;}
        // Ignore an old destroyed HWND/capture's queued events. Real new
        // input must win over a delayed Settings viewport restoration.
        let fresh_input=match &e {
            Ev::Press(h,..)|Ev::Wheel(h,..)=>self.index(*h).is_some(),
            Ev::Touch(h,win::Touch::Down,t,..)=>self.touch_policy()&&(win::touch_live(*t)||win::touch_completed(*t))&&matches!(self.grab,Grab::None)&&!win::captured()&&self.index(*h).is_some(),
            Ev::Key(_)|Ev::Char(_)|Ev::Ime(..)=>self.index(wins::foreground()).is_some(),
            _=>false,
        };
        if fresh_input{
            if !matches!(&e,Ev::Key(k) if VIRTUAL_KEY(*k)==VK_RETURN||VIRTUAL_KEY(*k)==VK_SPACE){self.status_focus_next=None;self.panel_merge_focus_next=None;}
            self.cancel_pending_tray_toggle();
            self.abandon_settings_resume_on_input();
            // A new physical click on the same live tray can be its second
            // click; press() proves it. Every other new input retires the loan.
            if !matches!(&e,Ev::Press(..)){self.cancel_tray_loan();self.cancel_spotify_volume_drag();}
        }
        match e {
            Ev::Move(h, x, y) => {
                if self.touch.in_progress(){self.cancel_touch_input();}
                self.moved(h, x, y);
            }
            Ev::Leave(h) => {
                if self.waiting(Tick::GamePointer){self.update_game_pointer();}
                // Automatic checks only pretend to have a pointer, so Windows says it is not here.
                if matches!(self.grab, Grab::None) && !self.run.hands_off {
                    if let Some(n) = self.index(h) {
                        self.point(n, None);
                    }
                }
            }
            Ev::Press(h,b,x,y,native,modifier,scroll)=>{
                if self.touch.in_progress(){self.cancel_touch_input();}
                self.press(h,b,x,y,native,modifier,scroll);
            },
            Ev::Release(h,b,x,y,native,modifier)=>self.release(h,b,x,y,native,modifier),
            // Letting go ourselves also reports this, perhaps after the next press.
            Ev::Lost if !win::captured() => self.let_go(),
            Ev::Wheel(h, d, x, y, fine) => {
                if self.touch.in_progress(){self.cancel_touch_input();}
                self.wheel(h,d,x,y,fine&&self.touch_policy());
            }
            Ev::Touch(h,kind,ticket,x,y)=>self.touch_input(h,kind,ticket,(x,y)),
            Ev::Keyboard(h,token,bounds)=>self.touch_keyboard_event(h,token,bounds),
            Ev::Key(k) => {
                if self.touch.in_progress(){self.cancel_touch_input();}
                self.key_down(k);
            }
            Ev::Char(c) => self.typed(c),
            Ev::Ime(h,ime) => {if wins::foreground()==h && self.index(h).is_some(){self.ime(ime);}},
            _ => {}
        }
    }

    // The mouse.

    /// The pointer moved on screen `n`; if the bar is away, see whether it is being called.
    fn at_the_edge(&mut self, n: usize) {
        // What is full screen has the edge to itself: a video has buttons there, and in a game the
        // pointer goes anywhere without being seen.
        if self.screens[n].side==Side::Here{return;}
        if self.observe_native_move_size(){self.aside();}
        if self.native_move_size()||self.screens[n].side==Side::Here || self.waiting(Tick::Reveal) || self.covered.contains(&self.screens[n].m.id) {
            return;
        }
        let screen=&self.screens[n];
        let point=screen.point(self.last.0-screen.m.x,self.last.1-screen.m.y);
        let along=crate::layout::side(&self.st,screen.m.id).along(point);
        self.screens[n].touched(&self.st, self.motion, along);
        self.after(Tick::Reveal, 30);
    }
    fn moved(&mut self, h: isize, x: i32, y: i32) {
        let Some(n) = self.index(h) else { return };
        self.last = (self.screens[n].m.x + x, self.screens[n].m.y + y);
        if !self.run.hands_off && (self.waiting(Tick::GamePointer) || win::hidden_pointer().is_some()){self.update_game_pointer();}
        if matches!(self.grab, Grab::Window) {
            return self.haul();
        }
        self.at_the_edge(n);
        let (x, y) = self.screens[n].point(x, y);
        if let Grab::Press{x:px,y:py,shift_click,..}=&mut self.grab{
            if (x-*px).hypot(y-*py)>APP_DRAG{shift_click.moved();}
        }
        if self.grab.locked_cancel_at(self.st.cfg.bar.locked,x,y,self.panel()==Some(&What::Quick(Quick::Tray)),self.shown.panel.is_none()||self.soft){
            // A blocked drag must not become a launch merely because the
            // pointer later comes back over the original app/widget.
            self.cancel_locked_layout_drag();return;
        }
        match &self.grab {
            Grab::None => {
                self.point(n, Some((x, y)));
                self.point_clip();
            }
            Grab::Press { slot, place, x: px, y: py, take: Some(id), button: Button::Left, .. } => {
                if (x - px).hypot(y - py) > TAKE_DRAG {
                    let (id, slot, place, scale) = (*id, *slot, *place, self.screens[n].scale);
                    self.grab = Grab::None;
                    self.squeeze(n, slot, false);
                    self.feel(n, slot, place, None);
                    self.point(n, None);
                    self.take_out(id, scale);
                }
            }
            Grab::Press { win, slot, place, x: px, y: py, status:Some(key), button:Button::Left, .. }
                if *slot==STATUS_SLOT && *win==h && (x-px).hypot(y-py)>APP_DRAG => {
                let (key,place,down)=(key.clone(),*place,(*px,*py));
                self.start_status_drag(n,h,key,place,down);
            }
            Grab::Press { win,slot, place, x: px, y: py, drag, button,status, .. } => {
                let far = (x - px).hypot(y - py);
                if *button != Button::Left {
                    return;
                }
                match (slot, drag.clone()) {
                    (Slot::Pop, Some(key)) if far > APP_DRAG && matches!(self.panel(), Some(What::Quick(Quick::Tray))) => {
                        let place = *place;
                        self.feel(n, Slot::Pop, place, None);
                        self.hide_tip();
                        self.grab = Grab::TrayIcon { key, from: None };
                        self.paint_tray_drag();
                    }
                    (Slot::Bar(Island::Status), Some(key)) if status.is_none()&&*win==h&&far>APP_DRAG => {
                        let place=*place;
                        self.squeeze(n,Slot::Bar(Island::Status),false);
                        self.feel(n,Slot::Bar(Island::Status),place,None);
                        self.hide_tip();
                        self.grab=Grab::TrayIcon{key,from:None};
                        self.paint_tray_drag();
                    }
                    (Slot::Bar(Island::TrayGroup(id)), Some(key)) if far > APP_DRAG => {
                        let (id, place) = (*id, *place);
                        self.squeeze(n,Slot::Bar(Island::TrayGroup(id)),false);
                        self.feel(n, Slot::Bar(Island::TrayGroup(id)), place, None);
                        self.hide_tip();
                        self.grab = Grab::TrayIcon { key, from: Some(id) };
                        self.paint_tray_drag();
                    }
                    (Slot::Pop, Some(id)) if far > APP_DRAG && self.panel() == Some(&What::Start) => {
                        let p = *place;
                        self.feel(n, Slot::Pop, p, None);
                        self.hide_tip();
                        self.grab = Grab::Pin(id);
                    }
                    (Slot::Bar(Island::Apps), Some(key)) if *win==h&&far > APP_DRAG => {
                        // Bind the receipt to the original pressed input, not a queued
                        // move from another HWND or a capture already lost.
                        if !input_capture_current(*win,h,win::capture_owner()){self.let_go();return;}
                        let place = *place;
                        self.hide_tip();
                        self.feel(n, Slot::Bar(Island::Apps), place, None);
                        self.grab = Grab::App(key,h,self.st.order.clone(),self.st.effective_pins());
                        self.drag_app(n, x,y);
                    }
                    (Slot::Bar(i), None) if *win==h&&far > ISLAND_DRAG && (self.shown.panel.is_none() || self.soft) => {
                        let (i, place, down) = (*i, *place, (*px,*py));
                        self.squeeze(n, Slot::Bar(i), false);
                        self.feel(n, Slot::Bar(i), place, None);
                        self.start_island_drag(n, i, down, x,y);
                    }
                    (Slot::Pop, None) if far > WINDOW_DRAG && matches!(self.panel(), Some(What::Windows(_))) => {
                        let (place, px, py) = (*place, *px, *py);
                        let Some((Act::Window(win), r)) = self.screens[n].spot(Slot::Pop, place).map(|(s, r)| (s.act.clone(), r)) else { return };
                        let home = self.screens[n].nest(&self.st).unwrap_or_default();
                        self.feel(n, Slot::Pop, place, None);
                        self.close(false);
                        self.point(n, None);
                        // An earlier press does not count.
                        util::pressed(VK_ESCAPE);
                        self.grab = Grab::Window;
                        self.shown.cargo = Some(Cargo { win, at: self.last, grip: ((px - r.x) / r.w, (py - r.y) / r.h), home, to: None });
                        self.haul();
                    }
                    _ => {}
                }
            }
            Grab::BookGrip(k,px,py,start)=>{
                if self.panel()==Some(&What::Notebook){
                    let dx=if *k==2{*px-x}else{x-*px};
                    let dy=if self.st.cfg.bar.edge==smooth_core::config::Edge::Bottom{*py-y}else{y-*py};
                    self.st.book.resize(*k,dx,dy,*start);
                    self.dirty|=topic::VIEW;
                }
            }
            Grab::Scrollbar { win,slot,what,key,frame,drag } => {
                let (win,slot,what,key,frame,drag)=(*win,*slot,what.clone(),key.clone(),*frame,drag.clone());
                if !input_capture_current(win,h,util::id(unsafe{GetCapture()}))
                    ||!self.drag_scrollbar(n,slot,&what,&key,frame,&drag,y){self.cancel_scrollbar_drag();}
            }
            Grab::SpotifyVolume { win, .. } => {
                if *win == h && util::id(unsafe { GetCapture() }) == h {
                    self.sample_spotify_volume_drag(x);
                } else {
                    self.cancel_spotify_volume_drag();
                }
            }
            Grab::Slide(s, r, thick) => {
                let (s, r, thick) = (s.clone(), *r, *thick);
                if matches!(s,Slide::Seek(_))&&!self.st.seek_preview_current(){self.cancel_native_seek();return;}
                self.slide(&s, r, thick, x);
            }
            Grab::Text(f,slot,prompt) => {
                let (f,slot)=(*f,*slot);
                if (f==Field::WifiPassword && !prompt.as_ref().is_some_and(|p|self.st.wifi_prompt_current(p)))
                    || !self.custom_field_interaction_current(n,slot,f) {
                    win::capture(None);self.let_go();
                }else{self.place_caret(n,slot,f,x,y,true);}
            }
            Grab::Pin(id) => {
                if let Some(s) = self.screens[n].surface(Slot::Pop) {
                    self.st.pin_drag = s.page.body_at(x - s.rect.x, y - s.rect.y).map(|(x, y)| (id.clone(), x, y));
                    self.dirty |= topic::SEARCH;
                }
                self.point(n, Some((x, y)));
            }
            Grab::Settings(dx, dy) => {
                let s = &self.screens[n];
                self.st.settings_at = Some((s.m.id, (x - dx) / s.ctx.w, (y - dy) / s.ctx.h));
                self.dirty |= topic::VIEW;
            }
            Grab::App(..) => self.drag_app(n, x,y),
            Grab::IslandPress { win, island, x: px, y: py } if *win == h && (x - px).hypot(y - py) > ISLAND_DRAG => {
                let (island, down) = (*island, (*px,*py));
                self.start_island_drag(n, island, down, x,y);
            }
            Grab::Island(i, grip) => {
                let (i, grip) = (*i, *grip);
                self.drag_island(n, i, if crate::layout::vertical(&self.st,self.screens[n].ctx){y-grip}else{x-grip});
            }
            Grab::LocalIsland(drag)=>{
                let (island,grip)=(drag.target.island(),drag.grip);
                if drag.frame.input==h&&self.local_anchor_drag_current(drag){self.drag_island(n,island,if crate::layout::vertical(&self.st,self.screens[n].ctx){y-grip}else{x-grip});}
                else{self.cancel_status_drag();}
            }
            Grab::Status(drag) => {
                if h==drag.win && self.status_drag_current(drag) {self.paint_tray_drag();}
                else {self.cancel_status_drag();}
            }
            Grab::TrayIcon { .. } => {
                // Keep the source pane open to allow both tray reorder and dropping to the bar.
                self.cancel(Tick::Outside);
                self.paint_tray_drag();
            }
            Grab::DesktopPress { x: down_x, y: down_y, .. } if (x - down_x).hypot(y - down_y) > ISLAND_DRAG => {
                // A drag that comes back to the corner must not toggle the desktop.
                self.grab = Grab::None;
                win::capture(None);
            }
            Grab::DesktopPress { .. } | Grab::IslandPress { .. } | Grab::Window => {}
        }
    }

    /// The window on the pointer follows it, and where it would go is marked.
    pub fn haul(&mut self) {
        let Some(mut c) = self.shown.cargo else { return };
        // The keyboard belongs to another program, so nobody tells us about its keys.
        self.later(Tick::Haul, 60);
        if util::pressed(VK_ESCAPE) || !wins::exists(c.win) {
            win::capture(None);
            return self.let_go();
        }
        c.at = self.last;
        let (x, y) = c.at;
        let glass = |s: &crate::overlay::Overlay| {
            let (x, y) = s.point(x - s.m.x, y - s.m.y);
            s.hit(&self.st, x, y).is_some()
        };
        let back = c.home.contains(x as f32, y as f32) || self.screens.iter().any(glass);
        c.to = if back { None } else { wins::landing(c.win, x, y) };
        self.shown.cargo = Some(c);
        if self.dirty == 0 {
            // Nothing else has changed, so there is no need to look at everything.
            self.aside();
            for s in &mut self.screens {
                if s.haul(&self.st, self.motion, Some(&c), 0).is_err() {
                    self.dirty |= topic::VIEW;
                }
            }
        }
    }
    fn drop_window(&mut self) {
        self.dirty |= topic::VIEW;
        let Some((win, to)) = self.shown.cargo.take().and_then(|c| Some((c.win, c.to?))) else { return };
        if wins::move_to(win, &to) {
            if !self.run.hands_off {
                wins::front(win);
            }
            self.after(Tick::Windows, 200);
        } else {
            self.say(tr("This window stays where it is"), tr("It runs as administrator, so Windows does not let others move it."));
        }
    }

    /// The pointer is at a point of screen `n`, or has left it.
    pub fn point(&mut self, n: usize, at: Option<(f32, f32)>) {
        let win = self.screens[n].input;
        let hit = at.and_then(|(x, y)| self.screens[n].hit(&self.st, x, y)).map(|(s, p)| (win, s, p));
        self.pointer = at.map(|(x, y)| (win, x, y));
        let over_apps = matches!(hit, Some((_, Slot::Bar(Island::Apps), _)));
        let hover=if self.st.cfg.bar.discord_enabled && self.st.cfg.bar.discord_mode==1 && over_apps &&
            hit.is_some_and(|(_,slot,p)|p.and_then(|place|self.screens[n].spot(slot,place)).is_some_and(|(s,_)|match &s.act{
                Act::App(id)=>self.st.discord.is_some_and(|v|self.st.tasks.iter().any(|t|t.id==*id && t.windows.contains(&v.hwnd))),
                Act::Discord(..)=>true,_=>false
            })){Some(self.screens[n].m.id)}else{None};
        if hover!=self.st.discord_hover {self.st.discord_hover=hover;self.dirty|=topic::APPS;}
        if hit == self.hover {
            if let (true, Some((x, _))) = (over_apps, at) {
                self.screens[n].lens_to(x);
            }
            return;
        }
        let was = std::mem::replace(&mut self.hover, hit);
        // Another surface than before: that one loses its highlight.
        if let Some((w, slot, _)) = was.filter(|w| hit.is_none_or(|h| (h.0, h.1) != (w.0, w.1))) {
            if let Some(k) = self.index(w) {
                let _ = self.screens[k].with(&self.st, self.motion, slot, |cx, s| s.page.hover(cx, None));
                if let Slot::Bar(i) = slot {
                    self.screens[k].lift(&self.st, i, false, self.motion);
                }
                if slot == Slot::Bar(Island::Apps) {
                    self.screens[k].magnify(None, self.motion);
                }
            }
        }
        if let Some((_, slot, place)) = hit {
            let _ = self.screens[n].with(&self.st, self.motion, slot, |cx, s| s.page.hover(cx, place));
            if let (Slot::Bar(i), true) = (slot, was.is_none_or(|w| (w.0, w.1) != (win, slot))) {
                self.screens[n].lift(&self.st, i, true, self.motion);
            }
            if over_apps && !matches!(was, Some((w, Slot::Bar(Island::Apps), _)) if w == win) {
                self.screens[n].magnify(at.map(|a| a.0), self.motion);
            }
        }
        let spot = hit.and_then(|(_, s, p)| self.screens[n].spot(s, p?)).map(|(s, _)| s.clone());
        win::text_cursor(spot.as_ref().is_some_and(|s| s.role == Role::Field));
        // Hover is visual feedback only; Alt+Tab/arrow/digit selection is independent of it.
        self.previews(hit, spot.map(|s| (s.act, s.tip)));
    }

    /// Re-evaluate only a passive app hover preview, never a click/keyboard
    /// chooser, media/shot popup, context menu, Alt+Tab or active OLE gesture.
    pub(crate) fn reconcile_hover_previews(&mut self,changed:bool){
        use smooth_core::config::HoverPreviews;
        if !changed&&self.st.cfg.bar.hover_previews==HoverPreviews::Always{return;}
        if self.shown.menu.is_some()||self.drag_hover.is_active()||!matches!(self.grab,Grab::None){return;}
        let retire=self.soft&&self.shown.panel.as_ref().is_some_and(|p|matches!(&p.what,What::Windows(id) if !self.st.hover_previewed(id,p.monitor)));
        if retire{self.cancel(Tick::Unhover);self.close(false);}
        if changed{
            let hit=self.hover.filter(|(_,slot,_)|matches!(slot,Slot::Bar(_)));
            let spot=hit.and_then(|(w,s,p)|self.index(w).and_then(|n|self.screens[n].spot(s,p?)))
                .filter(|(s,_)|matches!(s.act,Act::App(_))).map(|(s,_)|(s.act.clone(),s.tip.clone()));
            if spot.is_some(){
                // Do not touch an unrelated popup or its unhover timer on a
                // setting change. Cancel only the now-stale app Tip wake.
                self.cancel(Tick::Tip);
                if self.shown.panel.is_none(){self.previews(hit,spot);}
            }
        }
    }
    /// Tooltips, and pictures of an app's windows when pointing at it.
    fn previews(&mut self, hit: Option<(isize, Slot, Option<Place>)>, spot: Option<(Act, Option<String>)>) {
        self.hide_tip();
        // Whoever has just called the bar is still looking for something, not pointing at it.
        let calling = self.revealed.is_some() && self.screens.iter().any(|s| self.depth(s).is_some_and(|d| d <= 3));
        let rest = if calling { 450 } else { 285 };
        let windows = match (&spot, hit) {
            (Some((Act::App(id), _)), Some((w, Slot::Bar(_), _))) => self.index(w)
                .filter(|&n| self.st.hover_previewed(id,self.screens[n].m.id)).map(|_| id.clone()),
            _ => None,
        };
        if self.soft {
            let over_it = matches!(hit, Some((_, s, _)) if s == Slot::Pop || s == Slot::Menu || matches!(s, Slot::Bar(i) if self.shown.panel.as_ref().is_some_and(|p| crate::overlay::grows_from(&self.st,&p.what) == Some(i))));
            match (&windows, self.panel()) {
                (Some(a),Some(What::AppVolume(b,_))) if a==b=>self.cancel(Tick::Unhover),
                (Some(a), Some(What::Windows(b))) if a == b => self.cancel(Tick::Unhover),
                // From one app to the next without waiting.
                (Some(_), Some(What::Windows(_))) => {
                    self.cancel(Tick::Unhover);
                    self.after(Tick::Tip, 0);
                }
                // Several/Off may make the next app ineligible even while
                // still on the same bar. Retire only the old passive picture
                // instead of retaining another app's preview under its icon.
                (None,Some(What::Windows(_))) if self.st.cfg.bar.hover_previews!=smooth_core::config::HoverPreviews::Always
                    &&matches!(spot,Some((Act::App(_),_)))=>self.after(Tick::Unhover,260),
                _ if over_it => self.cancel(Tick::Unhover),
                _ => self.after(Tick::Unhover, 260),
            }
            if windows.is_none() && spot.as_ref().is_some_and(|s| s.1.is_some()) {
                self.after(Tick::Tip, rest);
            }
        } else if self.shown.panel.is_none() && matches!(spot, Some((Act::Open(What::Shot), _))) {
            // Long enough for a pointer that only passes by.
            self.after(Tick::Tip, 140);
        } else if windows.is_some() && self.shown.panel.is_none() {
            self.after(Tick::Tip, self.st.cfg.bar.preview_ms + if calling { 25 } else { 0 });
        } else if windows.is_none() && spot.is_some_and(|s| s.1.is_some()) {
            self.after(Tick::Tip, rest);
        }
    }
    fn hide_tip(&mut self) {
        self.cancel(Tick::Tip);
        if self.shown.tip.take().is_some() {
            self.dirty |= topic::VIEW;
        }
    }
    /// The pointer has rested on something long enough.
    pub fn show_tip(&mut self) {
        let Some((win, slot, Some(place))) = self.hover else { return };
        let Some(n) = self.index(win) else { return };
        if !matches!(self.grab, Grab::None) || self.shown.menu.is_some() {
            return;
        }
        let Some((s, r)) = self.screens[n].spot(slot, place).map(|(s, r)| (s.clone(), r)) else { return };
        let mon = self.screens[n].m.id;
        if let (Act::App(id), Slot::Bar(island)) = (&s.act, slot) {
            // Recheck the new option and actual composed app membership at
            // delayed delivery. Old default behavior remains unchanged.
            let current=self.st.cfg.bar.hover_previews==smooth_core::config::HoverPreviews::Always
                ||self.local_anchor_inputs_current()&&self.screens[n].profile_inputs_ready()&&self.screens[n].side.shows(island)&&self.st.bar_shows(mon,island)
                    &&self.pointer.is_some_and(|(w,x,y)|w==win&&self.screens[n].hit(&self.st,x,y)==Some((slot,Some(place))));
            if !current{return;}
            if self.st.hover_previewed(id,mon) {
                if self.soft || self.shown.panel.is_none() {
                    self.open_soft(What::Windows(id.clone()), mon, r);
                }
                return;
            }
        }
        if matches!(s.act, Act::Open(What::Shot)) && self.shown.panel.is_none() {
            return self.open_soft(What::Shot, mon, r);
        }
        if let Some(t) = s.tip.filter(|t| !t.is_empty()) {
            if self.soft {
                self.close(false);
            }
            self.shown.tip = Some(Panel { what: What::Tip(t), monitor: mon, from: r });
            self.dirty |= topic::VIEW;
        }
    }

    fn shift_click_proof(&self,n:usize,slot:Slot,act:&Act)->Option<ShiftProof>{
        if slot!=Slot::Bar(Island::Apps)||!self.local_anchor_inputs_current(){return None;}
        let Act::App(id)=act else{return None;};
        let s=self.screens.get(n)?;
        if !s.profile_inputs_ready()||!s.side.shows(Island::Apps)||!self.st.bar_shows(s.m.id,Island::Apps)
            ||!s.surface(slot).is_some_and(|p|p.what==What::Island(Island::Apps)){return None;}
        let launcher=self.st.shift_click_launcher(id,s.m.id)?;
        let proof=ShiftProof{id:id.clone(),launcher,monitor:s.m.id,input:s.input,epoch:win::display_epoch()};
        (proof.valid()&&self.local_anchor_inputs_current()).then_some(proof)
    }
    pub(crate) fn retire_shift_click(&mut self){
        if let Grab::Press{shift_click,..}=&mut self.grab{shift_click.retire();}
    }
    fn press(&mut self,h:isize,button:Button,x:i32,y:i32,native:Option<win::NativeTrayDown>,modifier:MouseChord,scroll:Option<win::ScrollDown>) {
        let Some(n)=self.index(h)else{return;};
        if self.grab.ignores_app_drag_button(button){return;}
        if matches!(self.grab,Grab::App(..)){
            // A new left press cannot replace an unfinished drop receipt.
            self.grab.release_capture();
            self.let_go();
            // A capture held by another input belongs to that gesture.
            if win::captured(){return;}
        }
        let touch_tap=self.touch.action_point.is_some();
        if self.cancel_status_drag(){return;}
        self.before_tray_pointer(h,button,x,y,native);
        self.cancel_spotify_volume_drag();
        self.cancel_native_seek();
        if matches!(self.grab,Grab::Scrollbar{..}) {return;}
        self.clear_bar_popup();
        if matches!(self.grab, Grab::Window) {
            // Any other button means "never mind".
            win::capture(None);
            return self.let_go();
        }
        let pixels=(x,y);
        let (x, y) = self.screens[n].point(x, y);
        if self.touch.action_point.is_none(){self.point(n, Some((x, y)));}
        self.hide_tip();
        self.show_focus(None);
        let hit = self.screens[n].hit(&self.st, x, y);
        if !self.touch_action_matches(n,hit){return;}
        if self.shown.menu.is_some() && !matches!(hit, Some((Slot::Menu, _))) {
            self.close_menu();
            // The menu was in the way of whatever is under it: this click only closed it.
            return;
        }
        if self.touch.action_point.is_none()&&button==Button::Left{
            let current=win::scrollbar_down(h,pixels.0,pixels.1);
            match win::scroll_press(scroll.as_ref(),current.as_ref()){
                win::ScrollPress::Ordinary=>{},
                win::ScrollPress::Stale=>return,
                win::ScrollPress::Bound(down)=>{
                    let scrollbar=hit.and_then(|(slot,_)|{
                        let screen=&self.screens[n];let s=screen.surface(slot)?;
                        let(lx,ly)=s.local(x,y)?;let frame=ScrollFrame::new(screen,s);
                        if !down.matches_frame(frame.input,frame.epoch,frame.rect,frame.scale,frame.surface){return None;}
                        let drag=ScrollDrag::at(&s.page,&self.st,lx,ly,&down.rail)?;
                        Some((slot,s.what.clone(),frame,drag))
                    });
                    if let Some((slot,what,frame,drag))=scrollbar{
                        // Passive rail: capture only this exact real input window.
                        // Never activate an app, re-page Spotify or borrow focus.
                        self.reveal=false;
                        let capture=util::id(unsafe{GetCapture()});
                        if capture!=0&&capture!=h{return;} // never steal another gesture's native capture
                        if capture==0{win::capture(Some(h));}
                        if input_capture_current(h,h,util::id(unsafe{GetCapture()})){
                            let key=crate::views::key(&self.st,&what);
                            if let ScrollDrag::Music{extent,..}=&drag{
                                self.st.music_scroll_extent=extent.clone();
                            }
                            self.grab=Grab::Scrollbar{win:h,slot,what:what.clone(),key:key.clone(),frame,drag:drag.clone()};
                            if !self.drag_scrollbar(n,slot,&what,&key,frame,&drag,y){self.cancel_scrollbar_drag();}
                            self.watch_outside();
                        }
                    }
                    // Old rail with obsolete actual composition is not
                    // permission to click a replacement row.
                    return;
                }
            }
        }
        let grip = self.screens[n].island_grip_at(&self.st, x, y);
        let blank_bar = hit.is_none() && self.screens[n].edge_strip_at(&self.st, x, y);
        if hit.is_none() && button == Button::Left && self.screens[n].desktop_corner_at(&self.st, x, y) {
            win::capture(Some(h));
            self.grab = Grab::DesktopPress { win: h, x, y, foreground: wins::foreground() };
            self.watch_outside();
            return;
        }
        let Some((slot, place)) = hit.or_else(|| grip.map(|i| (Slot::Bar(i), None))) else {
            if blank_bar && button == Button::Right {
                self.open_menu(What::Menu(Menu::Bar), self.screens[n].m.id, x, y);
            }
            return;
        };
        let Some((spot, r)) = place.and_then(|p| self.screens[n].spot(slot, p)).map(|(s, r)| (s.clone(), r)) else {
            if let Slot::Bar(island) = slot {
                if self.is_island(n, slot) {
                    match button {
                        Button::Right => {
                            let m = if let Island::TrayGroup(id) = island { Menu::TrayGroup(id) } else { Menu::Bar };
                            self.open_menu(What::Menu(m), self.screens[n].m.id, x, y);
                            return;
                        }
                        Button::Left if self.shown.panel.is_none() || self.soft => {
                            if self.st.cfg.bar.locked{return;}
                            win::capture(Some(h));
                            self.grab = Grab::IslandPress { win: h, island, x, y };
                            self.watch_outside();
                            return;
                        }
                        _ => {}
                    }
                }
            }
            self.set_field(self.home_field());
            return;
        };
        let place = place.unwrap();
        if !self.touch_action_matches(n,Some((slot,Some(place)))){return;}
        let local_headset_menu=local_headset_right(slot,&spot,button);
        let tray=native.filter(|p|p.input==h&&p.button==button&&spot.native_tray==Some(p.rendered)&&spot.native_tray_current(&self.st));
        // A tray right-click hands focus over on release, after the click is confirmed.
        if button != Button::Right || !matches!(spot.alt, Act::TrayMenu(_)) {
            self.resume_tray_input(h);
        }
        // Using a panel that opened by itself makes it stay, and gives it the keyboard.
        if self.soft && button == Button::Left && matches!(spot.act, Act::Field(_)) {
            self.take_keyboard(h);
        }
        if matches!(spot.act,Act::Field(Field::NoteBody))&&self.panel()==Some(&What::Notebook)&&self.st.book.mode==crate::notebook::Mode::Browse{
            let now=std::time::Instant::now();
            let clicks=if button==Button::Left{
                let interval=unsafe{windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime()};
                let k=self.st.book.click.filter(|(when,a,b,_)|when.elapsed().as_millis()<=interval as u128&&(x-*a).abs()<5.&&(y-*b).abs()<5.).map_or(1,|(_,_,_,k)|k+1);
                self.st.book.click=(k<3).then_some((now,x,y,k));k
            }else{0};
            if clicks>=2||button==Button::Right{
                self.set_field(Some(Field::NoteBody));
                let old=self.st.drafts.get(&Field::NoteBody).map(|t|t.selection()).unwrap_or_default();
                self.place_caret(n,slot,Field::NoteBody,x,y,false);
                let t=self.st.drafts.entry(Field::NoteBody).or_default();
                if clicks>=3{t.select_all();}
                else if button==Button::Right && old.0<old.1 && (old.0..=old.1).contains(&t.caret){t.place(old.0,false);t.place(old.1,true);}
                else{crate::notebook::word(t);}
                if button==Button::Right{
                    if let Some(s)=self.screens[n].surface(slot){self.st.book.menu=Some((x-s.rect.x,y-s.rect.y));}
                }else{let selected=t.selected();if !selected.is_empty(){self.copy(&selected);}}
                self.grab=Grab::None;self.dirty|=topic::VIEW;return
            }
        }
        win::capture(Some(h));
        if let (Act::Slide(Slide::SpotifyVolume(source)), Button::Left) = (&spot.act, button) {
            if self.spotify_volume_rect(h, slot, source) == Some(r) {
                let mut pace = crate::spotify_volume::Drag::new(source.clone());
                if let Some(value) = pace.sample((x - r.x) / r.w) {
                    if util::id(unsafe { GetCapture() }) == h {
                        self.st.spotify_volume.preview(source.clone(), f32::from(value) / 100.0);
                        self.dirty |= topic::MEDIA;
                        self.grab = Grab::SpotifyVolume { win: h, slot, rect: r, pace };
                        self.flush_spotify_volume_drag();
                    } else {
                        // A passive window can receive an explicit click but
                        // be denied capture. That click is one-shot, not a held lease.
                        self.grab = Grab::None;
                        self.set_spotify_volume(source.clone(), value);
                    }
                } else {
                    if touch_tap{win::release_touch_capture(h);}else{win::capture(None);}
                }
            } else {
                if touch_tap{win::release_touch_capture(h);}else{win::capture(None);}
            }
            self.watch_outside();
            return;
        }
        self.grab = match (&spot.act, button) {
            (Act::Book(crate::notebook::Action::Grip(k)),Button::Left)=>{
                let Some(s)=self.screens[n].surface(slot)else{return};
                let (a,b)=self.st.book.columns(s.rect.w);
                Grab::BookGrip(*k,x,y,[s.rect.w,s.rect.h,a,b])
            }
            (Act::SettingsGrip, Button::Left) => {
                let s = self.screens[n].surface(Slot::Sheet).unwrap();
                Grab::Settings(x - s.rect.cx(), y - s.rect.cy())
            }
            (Act::Slide(s), Button::Left) => {
                let thick = spot.r.h > 26.0;
                self.slide(s, r, thick, x);
                Grab::Slide(s.clone(), r, thick)
            }
            (act,Button::Left) if self.st.field_for_action(act).is_some()=>{
                let f=self.st.field_for_action(act).unwrap();
                let prompt=match act{Act::WifiPasswordField(p)=>Some(p.clone()),_=>None};
                if f==Field::Search && !self.st.browsing {self.st.browsing=true;self.edited(Field::Search);}
                if self.custom_field_source_current(n,slot,f){self.set_field(Some(f));}
                if self.st.field_for_action(act)==Some(f)&&self.custom_field_interaction_current(n,slot,f){self.place_caret(n,slot,f,x,y,win::held(VK_SHIFT));Grab::Text(f,slot,prompt)}
                else{Grab::None}
            }
            _ => {
                if button == Button::Left && matches!(slot, Slot::Bar(_)) {
                    self.squeeze(n, slot, true);
                }
                self.feel(n, slot, place, Some((x, y)));
                let drag=if spot.native_tray_current(&self.st){spot.drag.clone()}else{None};
                let layout_origin=layout_press_threshold(slot,button,drag.is_some(),spot.status.is_some(),spot.take.is_some(),
                    self.panel()==Some(&What::Quick(Quick::Tray)),self.shown.panel.is_none()||self.soft);
                let shift_app=button==Button::Left&&slot==Slot::Bar(Island::Apps)&&matches!(&spot.act,Act::App(_));
                let shift_enabled=self.st.cfg.bar.shift_click_new_window;
                let proof=if shift_enabled&&shift_app&&modifier==MouseChord::ShiftMouse&&util::id(unsafe{GetCapture()})==h{
                    self.shift_click_proof(n,slot,&spot.act)
                }else{None};
                let shift_click=ShiftPress::begin(shift_enabled,shift_app,modifier,proof);
                Grab::Press { win:h,slot,place,label:spot.label.clone(),search:crate::search_identity::pointer_key(&self.st,self.screens[n].m.id,slot,&spot,self.search_menu_for(slot)),
                    button,x,y,drag,layout_origin,status:spot.status.clone(),take:spot.take,tray,local_headset_menu,shift_click }
            }
        };
        self.watch_outside();
    }
    fn scrollbar_paint_current(&self,n:usize,slot:Slot,what:&What,key:&crate::views::Key,frame:ScrollFrame,drag:&ScrollDrag)->bool{
        let Some(screen)=self.screens.get(n)else{return false;};
        let Some(s)=screen.surface(slot)else{return false;};
        let logical=match slot{
            Slot::Menu=>self.shown.menu.as_ref().is_some_and(|p|p.monitor==frame.monitor&&p.what==*what),
            Slot::Bar(i) if matches!(what,What::Island(_))=>screen.side.shows(i)&&self.st.bar_shows(frame.monitor,i),
            _=>self.shown.panel.as_ref().is_some_and(|p|p.monitor==frame.monitor&&p.what==*what),
        };
        let visible=|h|unsafe{use windows::Win32::UI::WindowsAndMessaging::{IsIconic,IsWindowVisible};
            h!=0&&IsWindowVisible(util::hwnd(h)).as_bool()&&!IsIconic(util::hwnd(h)).as_bool()};
        logical&&self.local_anchor_inputs_current()&&screen.profile_inputs_ready()&&screen.side!=Side::Gone
            &&visible(frame.input)&&visible(frame.show)&&frame.surface!=0
            &&(self.shown.menu.is_none()||slot==Slot::Menu)&&s.what==*what&&crate::views::key(&self.st,what)==*key
            &&ScrollFrame::new(screen,s)==frame
            &&!win::hibernate_invalidation_pending(frame.input,frame.show,|_,_|true)
            &&drag.matches_paint(&s.page,&self.st)
    }
    /// Do not treat a clamped/no-op or failed composition as a new UIA view.
    fn scroll_body(&mut self, n:usize, slot:Slot, scroll:impl FnOnce(&crate::surface::Cx,&mut crate::surface::Surface)->windows::core::Result<bool>)->bool {
        let done=self.screens[n].with(&self.st,self.motion,slot,|cx,surface|{
            let before=surface.page.offset_y();
            (before,scroll(cx,surface))
        });
        let Some((before,Ok(true)))=done else{return false;};
        // Overlay::with has already published the new hit geometry.
        crate::uia::body_scrolled(self,n,slot,before);
        true
    }
    fn drag_scrollbar(&mut self,n:usize,slot:Slot,what:&What,key:&crate::views::Key,frame:ScrollFrame,drag:&ScrollDrag,y:f32)->bool{
        if !self.scrollbar_paint_current(n,slot,what,key,frame,drag){return false;}
        let local_y=y-frame.rect.y;
        match drag{
            ScrollDrag::Body{grip,..}=>self.scroll_body(n,slot,|cx,s|{
                s.page.drag_scrollbar(cx,what,local_y,*grip)
            }),
            ScrollDrag::Music{rail,grip,..}=>{
                let Some(to)=rail.offset(local_y,*grip)else{return false;};
                if self.st.music_offset[rail.col]!=to{
                    self.st.music_offset[rail.col]=to;self.dirty|=topic::MEDIA;
                }
                true
            }
        }
    }
    fn end_scrollbar(&mut self,win:isize,slot:Slot,what:&What,key:&crate::views::Key,frame:ScrollFrame,drag:&ScrollDrag){
        if let ScrollDrag::Music{extent:Some(held),..}=drag{
            if self.st.music_scroll_extent.as_ref()==Some(held){
                self.st.music_scroll_extent=None;self.dirty|=topic::MEDIA;
            }
        }
        let ScrollDrag::Body{rail,..}=drag else{return;};
        if let Some(screen)=self.index(win).and_then(|n|self.screens.get(n)){
            // Reset only the same composed thumb's visual feedback, even if
            // a native visibility event has already revoked scrolling.
            if let Some(s)=screen.surface(slot).filter(|s|s.what==*what&&crate::views::key(&self.st,what)==*key
                &&ScrollFrame::new(screen,s)==frame&&s.page.body_rail()==Some(*rail)){
                let _=s.page.release_scrollbar();
            }
        }
    }
    fn request_collection_page(&mut self,receipt:&crate::spotify::paging::Receipt){
        if self.st.spotify.more_collection().as_ref()!=Some(receipt)||!self.spotify_controls_current(){return;}
        if self.st.spotify.more_collection().as_ref()==Some(receipt){
            crate::spotify::request_bound(&self.link,crate::spotify::Command::MoreCollection(receipt.clone()),self.st.spotify.provider);
        }
    }
    fn finish_collection_rail(&mut self,drag:&ScrollDrag,local_y:f32){
        let ScrollDrag::Music{rail,scope,initial,extent:Some(held),..}=drag else{return;};
        if rail.col!=1||!scope.matches(&self.st)||self.st.music_scroll_extent.as_ref()!=Some(held){return;}
        let current=self.st.music_offset[rail.col].min(rail.total-rail.cap);
        if music_rail_demands_page(current,*initial,rail.total,rail.cap,local_y,rail.rail.track.bottom()){
            if let Some(receipt)=held.original_more(){self.request_collection_page(receipt);}
        }
    }
    pub(crate) fn cancel_scrollbar_drag(&mut self){
        let Grab::Scrollbar{win,..}=&self.grab else{return;};let owner=*win;
        if util::id(unsafe{GetCapture()})==owner{win::capture(None);}
        self.let_go();
    }
    pub(crate) fn cancel_scrollbars_on(&mut self,monitors:&[isize]){
        if matches!(&self.grab,Grab::Scrollbar{frame,..} if monitors.contains(&frame.monitor)){self.cancel_scrollbar_drag();}
    }
    pub(crate) fn retire_stale_scrollbar(&mut self){
        let stale=matches!(&self.grab,Grab::Scrollbar{win,slot,what,key,frame,drag,..}
            if !input_capture_current(*win,*win,util::id(unsafe{GetCapture()}))
                ||self.index(*win).is_none_or(|n|!self.scrollbar_paint_current(n,*slot,what,key,*frame,drag)));
        if stale{self.cancel_scrollbar_drag();}
    }
    /// What was pressed gives way and lights up at that point; `None` when it is let go.
    fn feel(&mut self, n: usize, slot: Slot, place: Place, at: Option<(f32, f32)>) {
        let _ = self.screens[n].with(&self.st, self.motion, slot, |cx, s| {
            s.page.press(cx, place, at.map(|(x, y)| (x - s.rect.x, y - s.rect.y)))?;
            match s.page.spot(place).and_then(|p| p.pic.as_ref()) {
                Some(key) => s.page.poke(cx, key, if at.is_some() { Poke::Down } else { Poke::Up }),
                None => Ok(()),
            }
        });
    }
    /// A panel that has grown out of an island takes its place, but is not the bar.
    fn is_island(&self, n: usize, slot: Slot) -> bool {
        matches!(slot, Slot::Bar(_)) && matches!(self.screens[n].surface(slot).map(|s| &s.what), Some(What::Island(_)))
    }
    /// The glass gives way a little under the finger.
    fn squeeze(&mut self, n: usize, slot: Slot, down: bool) {
        let on = if down { self.motion.feedback() } else { self.motion.bounce() };
        let island = matches!(self.screens[n].surface(slot).map(|s| &s.what), Some(What::Island(i)) if *i != Island::Apps);
        // Letting go always counts, whatever the island has become since.
        if !down || island && !self.motion.reduced {
            let _ = self.screens[n].with(&self.st, self.motion, slot, |_, s| s.glass.press(down, on));
        }
    }

    fn release(&mut self,h:isize,button:Button,x:i32,y:i32,native:Option<win::NativeTrayUp>,modifier:MouseChord) {
        if self.grab.ignores_app_drag_button(button)
            ||button!=Button::Left&&matches!(self.grab,Grab::Scrollbar{..}|Grab::Status(_)|Grab::LocalIsland(_)){return;}
        self.release_inner(h,button,x,y,native,modifier);
        self.clear_tray_release();
        self.finish_click_activation();
    }

    fn release_inner(&mut self,h:isize,button:Button,x:i32,y:i32,native:Option<win::NativeTrayUp>,modifier:MouseChord) {
        let Some(n) = self.index(h) else { return };
        if matches!(self.grab, Grab::Window) {
            self.moved(h, x, y);
        }
        let (x, y) = self.screens[n].point(x, y);
        if self.grab.locked_cancel_at(self.st.cfg.bar.locked,x,y,self.panel()==Some(&What::Quick(Quick::Tray)),self.shown.panel.is_none()||self.soft){
            // A mouse-up can arrive with no intermediate move notification.
            self.cancel_locked_layout_drag();return;
        }
        let monitor = self.screens[n].m.id;
        // A queued mouse-up may arrive before the queued capture-loss event.
        // Snapshot the actual native capture before releasing it ourselves.
        let spotify_captured = matches!(&self.grab, Grab::SpotifyVolume { win, .. }
            if *win == h && util::id(unsafe { GetCapture() }) == h);
        let status_captured=matches!(&self.grab,Grab::Status(drag) if drag.win==h&&self.status_drag_current(drag));
        let local_captured=matches!(&self.grab,Grab::LocalIsland(drag) if drag.frame.input==h&&self.local_anchor_drag_current(drag));
        let shift_captured=matches!(&self.grab,Grab::Press{win,shift_click,..} if *win==h&&shift_click.armed())&&util::id(unsafe{GetCapture()})==h;
        let native_capture=util::id(unsafe{GetCapture()});
        let scrollbar_captured=matches!(&self.grab,Grab::Scrollbar{win,..}
            if button==Button::Left&&input_capture_current(*win,h,native_capture));
        let app_captured=matches!(&self.grab,Grab::App(_,win,..)
            if app_drag_release_current(*win,h,native_capture,button));
        let capture_owned=match &self.grab{
            Grab::Scrollbar{win,..}=>input_capture_current(*win,*win,native_capture),
            _=>self.grab.capture_may_release(native_capture),
        };
        let grab = std::mem::replace(&mut self.grab, Grab::None);
        if self.touch.action_point.is_some(){win::release_touch_capture(h);}
        else if capture_owned{win::capture(None);}
        match grab {
            Grab::Press {win,slot,place,label,search,button:b,tray,local_headset_menu,status,shift_click,x:px,y:py,..} if win==h&&b==button=>{
                self.squeeze(n, slot, false);
                self.feel(n, slot, place, None);
                let hit = self.screens[n].hit(&self.st, x, y);
                let Some((spot, from)) = self.screens[n].spot(slot, place).map(|(s, r)| (s.clone(), r)) else { return };
                // The page may have changed in the meantime; then this is a different button.
                if hit!=Some((slot,Some(place)))||spot.label!=label||spot.status!=status||!self.touch_action_matches(n,hit){return;}
                let local=local_headset_menu&&local_headset_right(slot,&spot,button);
                if !local {
                    if !spot.native_tray_current(&self.st){
                        if matches!(spot.act,Act::Tray(_))&&(button==Button::Left||button==Button::Right&&matches!(spot.alt,Act::TrayMenu(_))){
                            self.say(tr("That did not work"),tr("Could not verify this tray icon. Open the app directly."));
                        }
                        return;
                    }
                    if crate::search_identity::pointer_key(&self.st,monitor,slot,&spot,self.search_menu_for(slot))!=search{return;}
                    self.bind_tray_release(tray,native,spot.native_tray);
                }
                let at = At { monitor, slot, from, x, y, keyboard: false };
                match button {
                    Button::Left => {
                        let proof=if shift_click.armed()&&modifier==MouseChord::ShiftMouse&&shift_captured{self.shift_click_proof(n,slot,&spot.act)}else{None};
                        match shift_click.finish(modifier,proof,(x-px).hypot(y-py)<=APP_DRAG,shift_captured){
                            ShiftDecision::Ordinary=>self.act(spot.act,at),
                            ShiftDecision::Launch(id)=>self.act(Act::NewWindow(id),at),
                            ShiftDecision::Cancel=>{},
                        }
                    }
                    Button::Right => {
                        // The menu is about this one, so the card next to the results should be too.
                        if let Act::Result(invocation) = &spot.act {
                            if invocation.is_primary() {
                                let Some((i, _)) = crate::search_identity::resolve(&self.st, invocation) else { return; };
                                self.st.selected = i;
                                self.dirty |= topic::SEARCH;
                            }
                        }
                        let act = match (&spot.alt, slot) {
                            (Act::None, _) if self.is_island(n, slot) => Act::Open(What::Menu(Menu::Bar)),
                            (Act::TrayMenu(i), _) if win::held(VK_SHIFT) => match self.st.tray.get(*i).map(smooth_platform::tray::owner_pid) {
                                Some(p) if !smooth_platform::wins::is_shell(p) => Act::Open(What::Menu(Menu::Tray(p))),
                                _ => spot.alt,
                            },
                            _ => spot.alt,
                        };
                        self.act(act, at);
                    }
                    Button::Middle => match spot.act {
                        Act::App(id) if slot == Slot::Bar(Island::Apps) && self.st.cfg.bar.middle_click_closes => self.act(Act::CloseApp(id), at),
                        Act::App(id) => self.act(Act::NewWindow(id), at),
                        Act::Window(w) => self.act(Act::CloseWindow(w), at),
                        _ => {}
                    },
                }
            }
            Grab::Press { slot, place, .. } => {
                self.squeeze(n, slot, false);
                self.feel(n, slot, place, None);
            }
            Grab::BookGrip(..)=>{self.book_save();}
            Grab::Scrollbar{win,slot,what,key,frame,drag} => {
                if scrollbar_captured&&self.drag_scrollbar(n,slot,&what,&key,frame,&drag,y){
                    // Exactly one explicit release may demand the original
                    // next page; a cursor changed by an in-flight append
                    // cannot chain another unseen request here.
                    self.finish_collection_rail(&drag,y-frame.rect.y);
                }
                self.end_scrollbar(win,slot,&what,&key,frame,&drag);
            }
            Grab::SpotifyVolume { win, slot, rect, pace } => {
                let commit = spotify_captured && win == h && button == Button::Left;
                self.end_spotify_volume_drag(win, slot, rect, pace, commit.then_some(x), commit);
            }
            Grab::Slide(s, ..) => self.slide_end(&s),
            Grab::Pin(id) => {
                self.st.pin_drag = None;
                self.dirty |= topic::SEARCH;
                if let Some((Slot::Pop, Some(p))) = self.screens[n].hit(&self.st, x, y) {
                    if let Some((s, r)) = self.screens[n].spot(Slot::Pop, p) {
                        self.drop_pin(id, s.act.clone(), ((x - r.cx()).abs() > r.w * 0.32).then_some(x > r.cx()));
                    }
                }
            }
            Grab::App(_,_,before,pins_before) => {
                // Both axes need the original input's captured left-up.
                // Drag coordinates may cross a monitor without changing that owner.
                self.finish_app_drag(Some(n),&before,&pins_before,!app_captured);
            },
            Grab::Island(i, grip) => {
                self.shown.held = None;
                if button == Button::Left {
                    let mut merged = false;
                    if let Island::TrayGroup(source) = i {
                        let dest = self.screens[n].bar.iter().find_map(|(i, s)| {
                            if let Island::TrayGroup(id) = i {
                                (*id != source && s.rect.contains(x, y)).then_some(*id)
                            } else {
                                None
                            }
                        });
                        if let Some(dest) = dest {
                            self.set(|c| merged = c.bar.merge_tray_groups(source, dest));
                        }
                    }
                    if !merged {
                        let x=if crate::layout::vertical(&self.st,self.screens[n].ctx){y}else{x};
                        let anchor = self.snap_anchor(n,x,Some(i));
                        self.place_island(n, i, x - grip, anchor);
                    }
                }
                self.dirty |= topic::VIEW;
            }
            Grab::LocalIsland(drag)=>{
                self.shown.held=None;
                if local_captured&&button==Button::Left{self.drop_local_anchor(n,drag,x,y);}
                self.dirty|=topic::VIEW;
            }
            Grab::Status(drag)=>{
                self.end_tray_drag();
                if status_captured&&button==Button::Left{self.drop_status(n,drag,x,y);}
            }
            Grab::TrayIcon { key, from } => {
                self.end_tray_drag();
                if button == Button::Left {
                    self.drop_tray_icon(n, key, from, x, y);
                }
            }
            Grab::DesktopPress { win, x: down_x, y: down_y, foreground } if win == h && button == Button::Left
                && (x - down_x).hypot(y - down_y) <= ISLAND_DRAG
                && self.screens[n].hit(&self.st, x, y).is_none() && self.screens[n].desktop_corner_at(&self.st, x, y) =>
            {
                smooth_platform::shell_trace::note("desktop.corner", [monitor as i64, h as i64, 0, 0, 0]);
                self.show_desktop(foreground);
            }
            Grab::Window => self.drop_window(),
            _ => {}
        }
        // What was pressed may have taken the bar off this screen.
        if let Some(n) = self.screens.iter().position(|s| s.m.id == monitor) {
            self.point(n, Some((x, y)));
        }
    }
    /// The button was released where we could not see it.
    pub fn let_go(&mut self) {
        match std::mem::replace(&mut self.grab, Grab::None) {
            Grab::None => {}
            Grab::Press { win, slot, place, .. } => {
                if let Some(n) = self.index(win) {
                    self.squeeze(n, slot, false);
                    self.feel(n, slot, place, None);
                }
            }
            Grab::Scrollbar{win,slot,what,key,frame,drag} => self.end_scrollbar(win,slot,&what,&key,frame,&drag),
            Grab::SpotifyVolume { win, slot, rect, pace } => {
                // Capture loss is not a proved mouse-up for this gesture.
                // Retire its unsent target; already queued writes are not replayed.
                self.end_spotify_volume_drag(win, slot, rect, pace, None, false);
            }
            Grab::Slide(s, ..) => self.slide_end(&s),
            Grab::App(_,_,before,pins_before) => {
                // Capture loss and the outside-button poll are not a drop.
                self.finish_app_drag(None,&before,&pins_before,true);
            }
            Grab::Island(..)|Grab::LocalIsland(_) => {
                self.shown.held = None;
                self.dirty |= topic::VIEW;
            }
            Grab::Window => {
                self.shown.cargo = None;
                self.dirty |= topic::VIEW;
            }
            Grab::BookGrip(..)=>{self.book_save();}
            Grab::Text(..) | Grab::Settings(..) | Grab::DesktopPress { .. } | Grab::IslandPress { .. } => {}
            Grab::TrayIcon { .. } | Grab::Status(_) => self.end_tray_drag(),
            Grab::Pin(_) => {
                self.st.pin_drag = None;
                self.dirty |= topic::SEARCH;
            }
        }
        self.finish_click_activation();
    }

    /// Only the one visible, current Music slider is eligible; a retiring
    /// overlay, changed provider/geometry, or another panel cannot inherit it.
    fn spotify_volume_rect(&self, h: isize, slot: Slot, source: &crate::spotify_volume::Source) -> Option<Rect> {
        if self.run.hands_off || self.shown.menu.is_some() || !win::display_inputs_current()
            || self.st.display_profiles.pending() || self.st.spotify.auth != crate::spotify_web::connection()
            || crate::spotify_web::login_pending() || !self.st.spotify_control().is_some_and(|(current, _)| current == source) {
            return None;
        }
        let n = self.index(h)?;
        let screen = &self.screens[n];
        if self.front() != Some((n, slot)) || self.panel() != Some(&What::Music)
            || screen.side == Side::Gone || !screen.profile_inputs_ready() {
            return None;
        }
        let visible = |h| unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindowVisible};
            IsWindowVisible(util::hwnd(h)).as_bool() && !IsIconic(util::hwnd(h)).as_bool()
        };
        if !visible(h) || !visible(screen.show) { return None; }
        let surface = screen.surface(slot).filter(|s| s.what == What::Music)?;
        let mut actual = surface.page.order().into_iter().filter_map(|p| {
            let (spot, r) = screen.spot(slot, p)?;
            (matches!(&spot.act, Act::Slide(Slide::SpotifyVolume(s)) if s == source)
                && spot.role == Role::Slider && r.w.is_finite() && r.w > 0.0
                && screen.hit(&self.st, r.cx(), r.cy()) == Some((slot, Some(p)))).then_some(r)
        });
        let r = actual.next()?;
        actual.next().is_none().then_some(r)
    }
    fn sample_spotify_volume_drag(&mut self, x: f32) {
        let Grab::SpotifyVolume { win, slot, rect, pace } = &self.grab else { return };
        let (win, slot, rect, source) = (*win, *slot, *rect, pace.source().clone());
        if !self.st.spotify_volume.previewing(&source) || self.spotify_volume_rect(win, slot, &source) != Some(rect) {
            self.cancel_spotify_volume_drag();
            return;
        }
        let fraction = (x - rect.x) / rect.w;
        let Grab::SpotifyVolume { pace, .. } = &mut self.grab else { return };
        let previous = pace.desired();
        if let Some(value) = pace.sample(fraction).filter(|v| Some(*v) != previous) {
            self.st.spotify_volume.preview(source, f32::from(value) / 100.0);
            self.dirty |= topic::MEDIA;
        }
        self.flush_spotify_volume_drag();
    }
    pub(crate) fn flush_spotify_volume_drag(&mut self) {
        let Grab::SpotifyVolume { win, slot, rect, pace } = &self.grab else { return };
        let (win, slot, rect, source) = (*win, *slot, *rect, pace.source().clone());
        if !self.st.spotify_volume.previewing(&source) || self.spotify_volume_rect(win, slot, &source) != Some(rect) {
            self.cancel_spotify_volume_drag();
            return;
        }
        let Grab::SpotifyVolume { pace, .. } = &mut self.grab else { return };
        let send = pace.take_due(Instant::now(), false);
        let next = pace.next_due();
        if let Some(value) = send { self.set_spotify_volume(source, value); }
        self.cancel(Tick::SpotifyVolumeDrag);
        if let Some(next) = next { self.at(Tick::SpotifyVolumeDrag, next); }
    }
    pub(crate) fn tick_spotify_volume_drag(&mut self) {
        let Grab::SpotifyVolume { win, .. } = &self.grab else { return };
        if util::id(unsafe { GetCapture() }) != *win {
            self.cancel_spotify_volume_drag();
        } else {
            self.flush_spotify_volume_drag();
        }
    }
    fn end_spotify_volume_drag(&mut self, win: isize, slot: Slot, rect: Rect, mut pace: crate::spotify_volume::Drag, x: Option<f32>, commit: bool) {
        self.cancel(Tick::SpotifyVolumeDrag);
        let source = pace.source().clone();
        let current = self.st.spotify_volume.previewing(&source);
        let _ = self.st.spotify_volume.take();
        self.dirty |= topic::MEDIA;
        if !commit || !current || self.spotify_volume_rect(win, slot, &source) != Some(rect) { return; }
        if let Some(x) = x { if pace.sample((x - rect.x) / rect.w).is_none() { return; } }
        if let Some(value) = pace.take_due(Instant::now(), true) { self.set_spotify_volume(source, value); }
    }
    pub(crate) fn cancel_spotify_volume_drag_for(&mut self, source: &crate::spotify_volume::Source) {
        if matches!(&self.grab, Grab::SpotifyVolume { pace, .. } if pace.source() == source) {
            self.cancel_spotify_volume_drag();
        }
    }
    pub(crate) fn cancel_spotify_volume_drag(&mut self) {
        self.cancel(Tick::SpotifyVolumeDrag);
        let Grab::SpotifyVolume { win, .. } = &self.grab else { return };
        let h = *win;
        self.grab = Grab::None;
        if util::id(unsafe { GetCapture() }) == h { win::capture(None); }
        let _ = self.st.spotify_volume.take();
        self.dirty |= topic::MEDIA;
    }

    fn slide(&mut self, s: &Slide, r: Rect, thick: bool, x: f32) {
        let v = if thick { (x - r.x - r.h / 2.0) / (r.w - r.h) } else { (x - r.x) / r.w };
        self.slide_to(s, v.clamp(0.0, 1.0));
    }
    pub fn slide_to(&mut self, s: &Slide, v: f32) {
        match s {
            Slide::Mic => {
                self.st.sound.mic = v;
                let _ = self.to.audio.send(audio::Cmd::Mic(v));
                self.dirty |= topic::SOUND;
            }
            Slide::Volume => {
                if preview_master_volume(&mut self.st.sound, &self.to.audio, v) {
                    self.dirty |= topic::SOUND;
                }
            }
            Slide::App(exe) => {
                for x in self.st.sound.sessions.iter_mut().filter(|x| x.exe.eq_ignore_ascii_case(exe)) {
                    (x.volume, x.muted) = (v, false);
                }
                let _ = self.to.audio.send(audio::Cmd::Session(exe.clone(), v));
                self.dirty |= topic::SOUND;
            }
            Slide::SpotifyVolume(source) => {
                if self.st.spotify_control().is_some_and(|(current,_)|current==source){
                    self.st.spotify_volume.preview(source.clone(), v);
                }
                self.dirty |= topic::MEDIA;
            }
            Slide::BrightnessGroup(target)=>{
                if self.run.hands_off||self.run.trial||!self.group_brightness_visible()||!win::display_inputs_current()||self.shown.menu.is_some()
                    || !self.shown.panel.as_ref().is_some_and(|p|p.what==What::Quick(Quick::Main)&&p.monitor==target.monitor){return;}
                if let Some(current)=self.st.group_brightness_target(target.monitor){
                    if self.st.brightness_group.preview(&current,target,v){self.dirty|=topic::SOUND;}
                }
            }
            Slide::Brightness(target) => {
                // A display change can invalidate the rendered slider while it
                // is held. Never apply an old slider to a replacement target.
                if let Some(x)=self.st.screens.iter_mut().find(|x|x.target()==*target) {
                    x.level=v;
                    let _=self.to.light.send(smooth_platform::power::Cmd::Set(*target,v));
                    self.dirty|=topic::SOUND;
                }
            }
            Slide::Seek(source) => {
                if self.panel()==Some(&What::Music) && self.st.spotify.connect_selected(self.st.track.is_some()).is_some()
                    || !smooth_platform::media::transport_source(*source,self.st.media_source,true){
                    if self.st.seek_preview.take().is_some(){self.dirty|=topic::MEDIA;}
                    return;
                }
                self.st.preview_native_seek(*source,v);
                self.dirty |= topic::MEDIA;
            }
            Slide::Tint => self.set(|c| c.look.tint = 0.3 + 0.65 * v),
            Slide::Setting(k) => {
                let (lo, hi, _) = k.range();
                let n = (f32::from(lo) + f32::from(hi - lo) * v).round() as u16;
                if *k == SettingSlider::Scale {
                    self.st.settings_scale = Some(n);
                    self.dirty |= topic::VIEW;
                } else {
                    self.set(|c| k.put(c, n));
                }
            }
            Slide::Colour(k, axis) => {
                self.adjust_settings_colour(*k, *axis, v);
            }
        }
    }
    fn slide_end(&mut self, s: &Slide) {
        read_back_audio_slide(s, &self.to.audio);
        // Reconcile the released preview with the actual/quantized hardware
        // level, including a rejected or disconnected target.
        if matches!(s, Slide::Brightness(_)) {
            let _=self.to.light.send(smooth_platform::power::Cmd::Refresh);
        }
        // Keyboard/UIA absolute edits are one-shot. The physical held
        // Spotify gesture uses its separate paced and source-bound path.
        if let Slide::SpotifyVolume(expected)=&s {
            if let Some((source, percent)) = self.st.spotify_volume.take().filter(|(source,_)|source==expected) {
                self.set_spotify_volume(source, percent);
            }
        }
        if matches!(s, Slide::Setting(SettingSlider::Scale)) {
            if let Some(n) = self.st.settings_scale.take() {
                self.set(|c| SettingSlider::Scale.put(c, n));
            }
        }
        // A song is moved once, when the finger lifts.
        if let Slide::Seek(source)=s {
            let position=self.st.take_native_seek(*source);
            self.dirty|=topic::MEDIA;
            if self.panel()==Some(&What::Music) && self.st.spotify.connect_selected(self.st.track.is_some()).is_some(){return;}
            if let Some(position)=position.filter(|_|smooth_platform::media::transport_source(*source,self.st.media_source,true)){
                let cmd=smooth_platform::media::Cmd::Seek(position).bind(*source);
                let _=self.to.media.send(cmd);
            }
        }
    }

    pub fn set_spotify_volume(&mut self, source: crate::spotify_volume::Source, percent: u8) {
        self.dirty |= topic::MEDIA;
        if self.run.hands_off || self.panel() != Some(&What::Music) || !self.spotify_controls_current()
            || self.st.spotify.auth != crate::spotify_web::connection() || crate::spotify_web::login_pending() { return; }
        let Some((current, actual)) = self.st.spotify_control().cloned() else { return };
        if current != source {
            self.say(tr("Spotify volume"), tr("Playback moved to another device. Try again."));
            return;
        }
        let Some(provider)=self.st.spotify.provider else{return;};
        let Some(id)=crate::spotify::request_volume(&self.link,source.clone(),percent,self.st.spotify.control_view,self.st.spotify.auth,provider,self.st.spotify.volume_deadline())else{return;};
        self.st.spotify_volume.sent(id, source, percent, actual);
    }

    fn drag_app(&mut self, n: usize, x: f32,y:f32) {
        if self.st.cfg.bar.locked{return;}
        let Grab::App(id,win,..) = &self.grab else { return };
        let vertical=crate::layout::vertical(&self.st,self.screens[n].ctx);
        if vertical&&*win!=self.screens[n].input{return;}
        let id = id.clone();
        if unresolved_window(&id) { return; }
        let axis=if vertical{y}else{x};let scale=self.screens[n].scale;
        let _ = self.screens[n].with(&self.st, self.motion, Slot::Bar(Island::Apps), |_, s| {
            s.page.held = Some(id.clone());
            s.page.carry_axis(&id, axis-axis_start(s.rect,vertical), scale,vertical)
        });
        // The others make room along the actual dock axis.
        let Some(s) = self.screens[n].surface(Slot::Bar(Island::Apps)) else { return };
        let centres: Vec<(String,f32)>=s.page.out.spots.iter().filter_map(|p|Some((p.drag.clone()?,axis_center(p.r,vertical)+axis_start(s.rect,vertical)))).collect();
        if centres.windows(2).any(|w|!w[0].1.is_finite()||!w[1].1.is_finite()||w[0].1>=w[1].1){return;}
        let Some(from) = centres.iter().position(|c| c.0 == id) else { return };
        let to=drop_index(&centres.iter().map(|c|c.1).collect::<Vec<_>>(),from,axis);
        if to != from {
            let place = |st: &State, k: &str| st.order.iter().position(|o| o == k);
            if let (Some(a), Some(b)) = (place(&self.st, &id), place(&self.st, &centres[to].0)) {
                move_item(&mut self.st.order, a, b);
                self.windows();
            }
        }
    }
    fn finish_app_drag(&mut self,n:Option<usize>,before:&[String],pins_before:&[String],cancel:bool){
        if cancel||self.st.cfg.bar.locked{
            // This drag may already have moved the task projection while the
            // button was held. Restore just its preview, preserving new/live
            // window records and explicit pin settings. No native focus/work.
            for screen in &mut self.screens{
                let _=screen.with(&self.st,self.motion,Slot::Bar(Island::Apps),|_,s|s.page.held=None);
            }
            let pins=self.st.effective_pins();
            // A deliberate pin/unpin or native pin refresh may have arrived
            // mid-drag. Honor that new authority, just as windows() does.
            let changed=(pins.as_slice()!=pins_before).then_some(pins.as_slice());
            smooth_core::tasks::cancel_drag_preview(&mut self.st.order,&mut self.st.tasks,before,changed);
            self.dirty|=topic::APPS;return;
        }
        let Some(n)=n else{return;};
        let _ = self.screens[n].with(&self.st, self.motion, Slot::Bar(Island::Apps), |_, s| s.page.held = None);
        self.dirty |= topic::APPS;
        if self.st.cfg.bar.native_taskbar_pins { return; }
        let pins: Vec<String> = self.st.order.iter().filter(|o| !unresolved_window(o) && self.st.pins().contains(o)).cloned().collect();
        if pins != self.st.pins() {
            self.set(|c| c.bar.pins = Some(pins));
            self.persist_pin_settings();
        }
    }
    fn start_island_drag(&mut self, n: usize, i: Island, down:(f32,f32), x: f32,y:f32) {
        if self.st.cfg.bar.locked{self.cancel_locked_layout_drag();return;}
        let vertical=crate::layout::vertical(&self.st,self.screens[n].ctx);
        let x=if vertical{y}else{x};let down=if vertical{down.1}else{down.0};
        let grip=self.screens[n].island(i).map_or(0.0,|r|down-axis_center(r,vertical));
        if self.soft {
            self.close(false);
        }
        self.hide_tip();
        let monitor=self.screens[n].m.id;
        let profile=self.st.panels(monitor);
        // A compact preset has forced anchors. Dragging its bar must not
        // silently alter the shared main display or dormant local overrides.
        if profile.is_some_and(|p|p.compact){win::capture(None);self.let_go();return;}
        if profile.is_some_and(|p|p.anchor_override(i).is_some()){
            let target=self.st.display_profiles.local_anchor_target(&self.st.cfg.bar,monitor,i);
            let frame=self.local_anchor_frame(n,i);
            let Some((target,frame))=target.zip(frame).filter(|(_,f)|util::id(unsafe{GetCapture()})==f.input)else{
                win::capture(None);self.let_go();return;
            };
            let _=util::pressed(VK_ESCAPE);
            self.grab=Grab::LocalIsland(LocalAnchorDrag{target,frame,button_mask:logical_left_mask(),grip});
        }else{
            self.grab=Grab::Island(i,grip);
        }
        self.drag_island(n,i,x-grip);
        self.watch_outside();
    }
    fn local_anchor_frame(&self,n:usize,island:Island)->Option<LocalAnchorFrame>{
        if !self.local_anchor_inputs_current()||self.shown.menu.is_some(){return None;}
        let s=self.screens.get(n)?;
        if !s.local_anchor_surface_current(&self.st,island){return None;}
        let visible=|h|unsafe{
            use windows::Win32::UI::WindowsAndMessaging::{IsIconic,IsWindowVisible};
            IsWindowVisible(util::hwnd(h)).as_bool()&&!IsIconic(util::hwnd(h)).as_bool()
        };
        if !visible(s.input)||!visible(s.show)||![s.scale,s.ctx.w,s.ctx.h].into_iter().all(|v|v.is_finite()&&v>0.){return None;}
        Some(LocalAnchorFrame{monitor:s.m.clone(),input:s.input,show:s.show,scale:s.scale,w:s.ctx.w,h:s.ctx.h,
            side:crate::layout::side(&self.st,s.m.id),depth:crate::layout::depth(&self.st,s.ctx)})
    }
    fn local_anchor_drag_current(&self,drag:&LocalAnchorDrag)->bool{
        !self.st.cfg.bar.locked&&util::id(unsafe{GetCapture()})==drag.frame.input&&self.st.display_profiles.local_anchor_current(&self.st.cfg.bar,&drag.target)&&
            self.index(drag.frame.input).and_then(|n|self.local_anchor_frame(n,drag.target.island())).as_ref()==Some(&drag.frame)
    }
    fn drop_local_anchor(&mut self,n:usize,drag:LocalAnchorDrag,x:f32,y:f32){
        // Mouse-up capture was proved before release. Recheck the surviving
        // screen/scope without capture now; never fall back to shared order.
        if self.st.cfg.bar.locked||!self.st.display_profiles.local_anchor_current(&self.st.cfg.bar,&drag.target)||
            self.local_anchor_frame(n,drag.target.island()).as_ref()!=Some(&drag.frame){return;}
        let ctx=self.screens[n].ctx;
        let vertical=crate::layout::vertical(&self.st,ctx);
        if !local_anchor_drop_zone_axis(crate::layout::edge_strip(&self.st,ctx),ctx.w,ctx.h,x,y,vertical){return;}
        let anchor=if vertical{crate::layout::anchor_at(y,ctx.h)}else{crate::layout::anchor_at(x,ctx.w)};
        if self.st.display_profiles.island_anchor(&self.st.cfg.bar,drag.target.monitor(),drag.target.island())==anchor{return;}
        let mut applied=false;self.set(|c|{applied=drag.target.apply_proven(&mut c.bar,anchor);});
        if applied{self.persist_pin_settings();}
    }
    fn drag_island(&mut self, n: usize, i: Island, x: f32) {
        if self.st.cfg.bar.locked{return;}
        self.shown.held = Some((self.screens[n].m.id, i, x));
        self.dirty |= topic::VIEW;
    }
    fn snap_anchor(&self,n:usize,x:f32,skip:Option<Island>)->IslandAnchor {
        let screen=&self.screens[n];
        let vertical=crate::layout::vertical(&self.st,screen.ctx);
        screen.bar.iter().filter_map(|(i,s)|{
            if Some(*i)==skip{return None;}
            let anchor=self.st.display_profiles.shared_neighbor_anchor(&self.st.cfg.bar,screen.m.id,*i)?;
            (anchor!=IslandAnchor::Center).then(||((x-axis_end(s.rect,vertical)).max(axis_start(s.rect,vertical)-x).max(0.),anchor))
        })
            .filter(|(d,_)|*d<=72.).min_by(|a,b|a.0.total_cmp(&b.0)).map(|(_,a)|a)
            .unwrap_or_else(||crate::layout::anchor_at(x,if vertical{screen.ctx.h}else{screen.ctx.w}))
    }
    fn place_island(&mut self, n: usize, i: Island, x: f32, anchor: IslandAnchor) {
        if self.st.cfg.bar.locked||!win::display_inputs_current()||self.st.display_profiles.pending(){return;}
        // This is the established shared placement path. A stale shared
        // gesture may never overwrite a newly explicit built-in local anchor.
        if Island::ALL.contains(&i)&&self.st.panels(self.screens[n].m.id).is_some_and(|p|p.compact||p.anchor_override(i).is_some()){return;}
        let monitor=self.screens[n].m.id;
        let center=|r:Rect|if crate::layout::vertical(&self.st,self.screens[n].ctx){r.cy()}else{r.cx()};
        let next = self.screens[n].bar.iter()
            .filter(|b| b.0 != i && self.st.display_profiles.shared_neighbor_anchor(&self.st.cfg.bar,monitor,b.0)==Some(anchor) && center(b.1.rect) > x)
            .min_by(|a, b| center(a.1.rect).total_cmp(&center(b.1.rect))).map(|b| b.0);
        self.set(|c| {
            c.bar.order.retain(|o| *o != i);
            let at = next.and_then(|k| c.bar.order.iter().position(|o| *o == k)).unwrap_or(c.bar.order.len());
            c.bar.order.insert(at, i);
            c.bar.set_anchor(i, anchor);
        });
    }

    fn status_frame(&self,n:usize)->Option<StatusFrame>{
        if self.run.hands_off||!win::display_inputs_current()||self.st.display_profiles.pending()||self.shown.menu.is_some(){return None;}
        let s=self.screens.get(n)?;
        let monitor=s.m.id;
        if !s.profile_inputs_ready()||s.side!=Side::Here||!self.st.bar_shows(monitor,Island::Status)||self.st.time_only(monitor){return None;}
        let visible=|h|unsafe{
            use windows::Win32::UI::WindowsAndMessaging::{IsIconic,IsWindowVisible};
            IsWindowVisible(util::hwnd(h)).as_bool()&&!IsIconic(util::hwnd(h)).as_bool()
        };
        if !visible(s.input)||!visible(s.show){return None;}
        let surface=s.surface(STATUS_SLOT).filter(|s|s.what==What::Island(Island::Status))?;
        let mut rows:Vec<(StatusItem,Rect)>=Vec::new();
        let mut seen=std::collections::HashSet::new();
        for p in surface.page.order(){
            let Some((spot,r))=s.spot(STATUS_SLOT,p)else{continue;};
            let Some(key)=spot.status.as_ref()else{continue;};
            if !spot.native_tray_snapshot_current(&self.st){continue;}
            if ![r.x,r.y,r.w,r.h].into_iter().all(f32::is_finite)||r.w<=0.||r.h<=0. {return None;}
            if s.hit(&self.st,r.cx(),r.cy())!=Some((STATUS_SLOT,Some(p))) {continue;}
            if *key==StatusItem::DiscordVoice&&(!self.st.cfg.bar.discord_voice_grouped||spot.drag.as_deref()!=Some("control:voice")){return None;}
            if !seen.insert(key.clone()){
                // The two independently clickable icons are one contiguous
                // reorder receipt only in explicitly grouped Discord Voice.
                if !self.st.cfg.bar.discord_voice_grouped||*key!=StatusItem::DiscordVoice
                    ||spot.drag.as_deref()!=Some("control:voice"){return None;}
                let (last,old)=rows.last_mut()?;
                if &*last!=key||!join_voice_rect(old,r){return None;}
            }else{rows.push((key.clone(),r));}
        }
        let vertical=crate::layout::vertical(&self.st,s.ctx);
        rows.sort_by(|(_,a),(_,b)|axis_center(*a,vertical).total_cmp(&axis_center(*b,vertical)));
        if !nonoverlapping_axis(&rows,vertical){return None;}
        Some(StatusFrame{monitor,island:surface.rect,scale:s.scale,vertical,rows})
    }
    fn start_status_drag(&mut self,n:usize,h:isize,key:StatusItem,place:Place,down:(f32,f32)){
        if self.st.cfg.bar.locked{self.cancel_locked_layout_drag();return;}
        self.squeeze(n,STATUS_SLOT,false);
        self.feel(n,STATUS_SLOT,place,None);
        self.hide_tip();
        let frame=self.status_frame(n).filter(|frame|frame.rows.iter().any(|(i,r)|i==&key&&r.contains(down.0,down.1)));
        let captured=util::id(unsafe{GetCapture()})==h;
        let scoped=frame.filter(|_|captured).and_then(|frame|self.st.display_profiles.status_target(&self.st.cfg.bar,frame.monitor).map(|target|(frame,target)));
        match scoped {
            Some((frame,target))=>{
                // Do not mistake an earlier Escape for cancellation of this drag.
                let _=util::pressed(VK_ESCAPE);
                // The watchdog sees physical buttons; WM_LBUTTON is logical.
                let button_mask=logical_left_mask();
                self.grab=Grab::Status(StatusDrag{win:h,key,button_mask,frame,target});
                self.paint_tray_drag();
                self.watch_outside();
            },
            None=>{win::capture(None);self.let_go();}
        }
    }
    fn status_drag_current(&self,drag:&StatusDrag)->bool{
        !self.st.cfg.bar.locked&&util::id(unsafe{GetCapture()})==drag.win && self.st.display_profiles.status_current(&self.st.cfg.bar,&drag.target)
            && self.index(drag.win).and_then(|n|self.status_frame(n)).as_ref()==Some(&drag.frame)
    }
    /// Retire only a bar/tray layout press or drag when the opt-in lock is
    /// enabled. let_go's app branch explicitly rolls back a locked preview;
    /// all other layout branches already release without mutating config.
    pub(crate) fn cancel_locked_layout_drag(&mut self)->bool{
        if !self.st.cfg.bar.locked||!self.grab.layout_active()&&self.grab.layout_press(self.panel()==Some(&What::Quick(Quick::Tray)),self.shown.panel.is_none()||self.soft).is_none(){return false;}
        self.grab.release_capture();self.let_go();true
    }
    /// A measured side admission can change the physical axis or band while
    /// a gesture is held. Cancel the exact old press/drag and roll back only
    /// an Apps preview; do not turn a retiring coordinate into a pin write.
    pub(crate) fn cancel_side_geometry_gesture(&mut self){
        if matches!(self.grab,Grab::None){return;}
        if matches!(self.grab,Grab::Scrollbar{..}){self.cancel_scrollbar_drag();return;}
        // Unlike a real release, admission retirement cannot send a pending
        // seek, apply preview scale, or save note content through the grip.
        // Already-issued continuous mixer/brightness edits are not undone.
        if matches!(self.grab,Grab::SpotifyVolume{..}){
            self.cancel_spotify_volume_drag();self.finish_click_activation();return;
        }
        if matches!(self.grab,Grab::Slide(..)|Grab::BookGrip(..)|Grab::App(..)){
            let retired=std::mem::replace(&mut self.grab,Grab::None);
            retired.release_capture();
            match retired {
                Grab::App(_,win,before,pins_before)=>{
                    let n=self.index(win);self.finish_app_drag(n,&before,&pins_before,true);
                }
                Grab::Slide(s,..)=>{
                    self.dirty|=discard_retiring_slide_preview(&mut self.st,&s);
                    // Read back a continuously adjusted brightness without
                    // sending another scalar on the retiring geometry.
                    if matches!(s,Slide::Brightness(_)){let _=self.to.light.send(smooth_platform::power::Cmd::Refresh);}
                    read_back_audio_slide(&s,&self.to.audio);
                }
                Grab::BookGrip(..)=>{} // leave live drafts/preferences unsaved here
                _=>unreachable!(),
            }
            self.finish_click_activation();
        }else{win::capture(None);self.let_go();}
    }
    /// Retire either of the explicitly scoped layout gestures without any
    /// fallback commit (display retirement, capture loss, new press, Escape).
    pub(crate) fn cancel_status_drag(&mut self)->bool{
        if !matches!(self.grab,Grab::Status(_)|Grab::LocalIsland(_)){return false;}
        win::capture(None);self.let_go();true
    }
    pub(crate) fn status_overlay_lost(&mut self,h:isize){
        if matches!(&self.grab,Grab::Status(drag) if drag.win==h||self.index(drag.win).is_some_and(|n|self.screens[n].show==h))||
            matches!(&self.grab,Grab::LocalIsland(drag) if drag.frame.input==h||drag.frame.show==h){
            self.cancel_status_drag();
        }
    }
    pub(crate) fn check_status_drag(&mut self,down:u8){
        if matches!(&self.grab,Grab::Status(drag) if down&drag.button_mask==0||util::pressed(VK_ESCAPE)||!self.status_drag_current(drag))||
            matches!(&self.grab,Grab::LocalIsland(drag) if down&drag.button_mask==0||util::pressed(VK_ESCAPE)||!self.local_anchor_drag_current(drag)){
            self.cancel_status_drag();
        }
    }
    fn drop_status(&mut self,n:usize,drag:StatusDrag,x:f32,y:f32){
        if self.st.cfg.bar.locked||self.screens[n].m.id!=drag.target.monitor()||!self.st.display_profiles.status_current(&self.st.cfg.bar,&drag.target){return;}
        let hit=self.screens[n].hit(&self.st,x,y);
        if matches!(hit,Some((STATUS_SLOT,_))){
            let Some(next)=drag.frame.before(&drag.key,x,y)else{return;};
            let visible:Vec<_>=drag.frame.rows.iter().map(|(key,_)|key.clone()).collect();
            let mut order=drag.target.previous().clone();
            if order.move_before(&self.st.cfg.bar.default_status_order(),&visible,&drag.key,next){
                self.set(|c|{drag.target.apply_proven(&mut c.bar,order);});
                self.persist_pin_settings();
            }
        }else if let Some(key)=drag.key.detach_key().filter(|_|{
            let ctx=self.screens[n].ctx;
            rect(0.,0.,ctx.w,ctx.h).contains(x,y)
        }){
            // Preserve the established detach/group path, but never turn an
            // individual battery badge into a generic detached section.
            self.drop_tray_icon(n,key.into(),None,x,y);
        }
    }

    fn paint_tray_drag(&mut self) {
        let key=match &self.grab{
            Grab::TrayIcon{key,..}=>key.clone(),
            Grab::Status(drag)=>drag.key.detach_key().unwrap_or("control:headset").into(),
            _=>return,
        };
        let icon=if key.starts_with("control:") {
            use crate::ui::g;
            if !self.st.icons.borrow().contains_key(&key) {
                let glyph=match key.as_str(){
                    "control:notes"=>g::EDIT,"control:voice"=>g::HEADPHONES,"control:discord"=>g::MIC,"control:layout"=>g::KEYBOARD,"control:clock"=>g::CLOCK,"control:sound"=>g::VOLUME[3],"control:network"=>g::WIFI[4],
                    "control:desktop"=>'\u{E7F4}',"control:power"=>g::POWER,"control:headset"=>g::HEADPHONES,"control:weather"=>'\u{E706}',_=>'\u{E70E}',
                };
                let pal=self.st.island_palette();
                let Ok(px)=self.gfx.offscreen(64,64,1.,|p|{
                    p.fill(p.area(),24.,pal.solid);
                    p.icon(glyph,p.area(),34.,pal.text);
                }) else {return};
                self.st.icons.borrow_mut().insert(key.clone(),Some(smooth_compose::painter::Bitmap::new(64,64,px)));
            }
            self.st.icon(&key)
        } else {self.st.tray_keys.index(&key).and_then(|n|self.st.icon(&format!("tray:{n}")))};
        let Some(icon)=icon else {return};
        if self.taking.is_none() {
            for screen in &mut self.screens {
                let _ = screen.hold(self.motion, &icon, (30.0, 30.0), self.last, 0.0);
            }
        }
    }

    fn end_tray_drag(&mut self) {
        if self.taking.is_none() {
            for screen in &mut self.screens {
                screen.let_go(self.motion, false);
            }
        }
    }

    fn drop_tray_icon(&mut self, n: usize, key: String, from: Option<u16>, x: f32, y: f32) {
        if self.st.cfg.bar.locked{return;}
        let keys = self.st.tray_keys.clone();
        if !key.starts_with("control:") && keys.index(&key).is_none() {
            return;
        }
        let s = &self.screens[n];
        let hit = s.hit(&self.st, x, y);
        let dest = hit.and_then(|(slot, p)| {
            let (spot, _) = s.spot(slot, p?)?;
            spot.drag.clone()
        });
        if let Some((Slot::Bar(Island::TrayGroup(id)), _)) = hit {
            if from != Some(id) || dest.is_some() {
                self.set(|c| {
                    keys.migrate_one(&mut c.bar, &key);
                    if let Some(dest) = &dest {
                        keys.migrate_one(&mut c.bar, dest);
                    }
                    c.bar.place_tray_icon(key, Some(id), dest.as_deref());
                });
            }
        } else if key.starts_with("control:") && matches!(hit,Some((Slot::Bar(Island::Status),_))) {
            if let Some(id)=from {self.set(|c|c.bar.remove_tray_icon(id,&key));}
        } else if !key.starts_with("control:") && matches!(hit, Some((Slot::Pop, _))) && self.panel() == Some(&What::Quick(Quick::Tray)) {
            let mut order: Vec<_> = crate::views::quick::tray(&self.st).into_iter().filter_map(|i| self.st.tray_keys.get(i).cloned()).collect();
            if let Some(dest) = dest.filter(|d| d != &key) {
                if let (Some(a), Some(b)) = (order.iter().position(|k| *k == key), order.iter().position(|k| *k == dest)) {
                    move_item(&mut order, a, b);
                }
            }
            let inactive: Vec<_> = self.st.cfg.bar.tray_order.iter().filter(|saved| !order.iter().any(|key| key == keys.resolve(saved))).cloned().collect();
            order.extend(inactive);
            self.set(|c| {
                keys.migrate_one(&mut c.bar, &key);
                c.bar.tray_order = order;
                if let Some(id) = from {
                    c.bar.remove_tray_icon(id, &key);
                }
            });
        } else if matches!(hit, Some((Slot::Bar(_), _))) || s.edge_strip_at(&self.st, x, y)
            || s.bar.iter().any(|(_,surface)|if crate::layout::vertical(&self.st,s.ctx){(surface.rect.cx()-x).abs()<64.}else{(surface.rect.cy()-y).abs()<64.}) {
            let axis=if crate::layout::vertical(&self.st,s.ctx){y}else{x};
            if let Some(id)=from.filter(|id|self.st.cfg.bar.tray_group(*id).is_some_and(|g|g.icons.len()==1)){
                let island=Island::TrayGroup(id);
                self.place_island(n,island,axis,self.snap_anchor(n,axis,Some(island)));
                return;
            }
            let mut new = None;
            self.set(|c| {
                keys.migrate_one(&mut c.bar, &key);
                new = c.bar.place_tray_icon(key, None, None);
            });
            if let Some(id) = new {
                self.place_island(n, Island::TrayGroup(id), axis, self.snap_anchor(n,axis,None));
            }
        }
        self.dirty |= topic::TRAY;
    }

    fn wheel(&mut self, h: isize, delta: i32, x: i32, y: i32, fine: bool) {
        if matches!(self.grab,Grab::Scrollbar{..}) {self.calendar_wheel.reset();return;}
        let Some(n) = self.index(h) else {self.calendar_wheel.reset();return};
        let (x, y) = self.screens[n].point(x, y);
        let Some((slot, place)) = self.screens[n].hit(&self.st, x, y) else {self.calendar_wheel.reset();return};
        let calendar=if matches!(slot,Slot::Pop|Slot::Bar(Island::Pill))&&matches!(self.grab,Grab::None)&&self.local_anchor_inputs_current()
            &&self.st.cfg.home.calendar&&self.shown.menu.is_none()
            &&self.shown.panel.as_ref().is_some_and(|p|p.what==What::Home&&p.monitor==self.screens[n].m.id){
            let screen=&self.screens[n];
            screen.surface(slot).filter(|s|s.what==What::Home).and_then(|s|{
                let (lx,ly)=s.local(x,y)?;
                let area=s.page.out.calendar_wheel.filter(|a|a.rect.contains(lx,ly))?;
                Some(CalendarWheelScope{input:h,show:screen.show,monitor:screen.m.id,attached:matches!(slot,Slot::Bar(_)),area})
            })
        }else{None};
        if let Some(scope)=calendar{
            // A queued wheel cannot borrow an old grid after a date or mode
            // change. Preserve the existing standalone Calendar scrolling.
            if scope.area.day!=self.st.day||scope.area.month!=self.st.month{self.calendar_wheel.reset();return;}
            if let Some(day)=self.calendar_wheel.step(scope,delta,Instant::now()){
                // Match the existing Earlier/Later date-selection actions.
                // No config, reminders, events, subscription or file writes.
                self.st.retire_agenda_edits();
                self.st.day=day;self.st.agenda_page=0;self.st.center_page=0;
                self.dirty|=topic::VIEW;
            }
            return;
        }
        self.calendar_wheel.reset();
        if self.panel()==Some(&What::Notebook) && self.screens[n].surface(slot).is_some_and(|s|s.what==What::Notebook){
            if win::held(VK_CONTROL) && delta!=0{
                self.st.book.zoom(if delta>0{1.}else{-1.});
                self.later(Tick::BookSave,350);self.dirty|=topic::VIEW;return;
            }
            if let Some(s)=self.screens[n].surface(slot){
                let (a,b)=self.st.book.columns(s.rect.w);
                let col=if x-s.rect.x<a+8.{0}else if x-s.rect.x<a+b+16.{1}else{2};
                let book=&self.st.book;
                let (top,max)=match col{
                    0=>(book.offsets[0],book.index.folders.len().saturating_sub(((s.rect.h-111.)/37.).floor().max(1.) as usize)),
                    1=>(book.offsets[1],book.rows(self.st.draft(Field::NoteSearch)).count().saturating_sub(((s.rect.h-66.)/51.).floor().max(1.) as usize)),
                    _=>(s.page.out.note_top,usize::MAX)
                };
                self.st.book.offsets[col]=top.saturating_add_signed(if delta>0{-3}else{3}).min(max);
                if col==2{self.st.book.follow=false;}
                self.dirty|=topic::VIEW;
            }
            return;
        }
        if self.st.cfg.bar.wheel_audio && (self.soft || self.shown.panel.is_none()) && self.shown.menu.is_none() && delta!=0 {
            let current=match self.panel(){Some(What::AppVolume(id,exe))=>Some((id.clone(),exe.clone())),_=>None};
            let mut adjust=slot==Slot::Pop && current.is_some();
            if slot==Slot::Bar(Island::Apps){
                if let Some((spot,r))=place.and_then(|p|self.screens[n].spot(slot,p)){
                    if let Act::App(id)=&spot.act{
                        let monitor=self.screens[n].m.id;
                        let windows=self.st.windows_on(id,monitor);
                        let Some(w)=windows.first().filter(|w|!w.exe.is_empty() && windows.iter().all(|other|other.exe.eq_ignore_ascii_case(&w.exe))) else{return;};
                        if !current.as_ref().is_some_and(|(key,path)|key==id && path==&w.exe){
                            let popup=What::AppVolume(id.clone(),w.exe.clone());
                            self.hide_tip();
                            self.cancel(Tick::Unhover);
                            self.open_soft(popup,monitor,r);
                            return;
                        }
                        adjust=true;
                    }
                }
            }
            if let Some((_,exe))=current.filter(|_|adjust){
                if let Some(session)=self.st.sound.sessions.iter_mut().find(|s|s.exe.eq_ignore_ascii_case(&exe)){
                    let base=if session.muted{0.}else{session.volume};
                    let value=(base+0.02*(delta as f32/120.).clamp(-5.,5.)).clamp(0.,1.);
                    if value!=base{
                        session.volume=value;session.muted=false;
                        let _=self.to.audio.send(audio::Cmd::Session(session.exe.clone(),value));
                        self.dirty|=topic::SOUND;
                    }
                }
                return;
            }
        }
        if let Some(s) = self.screens[n].surface(slot).filter(|s| s.what == What::Music) {
            if self.st.external_media(){return;}
            let r=s.rect;
            let layout=smooth_core::player_layout::Player::new(smooth_core::rect(0.0,0.0,r.w,r.h));
            let Some(col)=layout.column_at(x-r.x,y-r.y) else {return;};
            let total=crate::views::home::music_row_count(&self.st,col);
            let cap=layout.columns[col].capacity();
            let off = self.st.music_offset[col];
            let next = off.saturating_add_signed(-2 * delta.signum() as isize).min(total.saturating_sub(cap));
            self.st.music_offset[col]=next;self.dirty|=topic::MEDIA;
            if self.st.spotify.web{
                if col==1&&delta<0&&music_near_tail(next,total,cap){
                    // Even a zero-match filtered loaded prefix admits one
                    // explicit downward wheel demand for its raw next page.
                    if let Some(receipt)=self.st.spotify.more_collection(){self.request_collection_page(&receipt);}
                }
            }else if next == off && col < 2 && total >= cap && self.st.draft(Field::MusicFilter).is_empty() {
                crate::spotify::request_bound(&self.link,crate::spotify::Command::Page(col,delta < 0),self.st.spotify.provider);
            }
            return;
        }
        // Use the *same currently hit* spot/slot above, not cached hover,
        // another monitor's tray row, or an arbitrary native index. No new
        // native read/dispatch is needed to ignore a tray-owned wheel.
        let what=self.screens[n].surface(slot).map(|s|&s.what);
        let spot=place.and_then(|p|self.screens[n].spot(slot,p)).map(|(s,_)|s);
        if let Some(steps)=resting_master_route(what,slot,spot).steps(&mut self.turned,delta){
            if steps!=0{self.volume(steps);}
            return;
        }
        self.scroll_body(n,slot,|cx,s|{
            let what = s.what.clone();
            if fine{s.page.touchpad_wheel(cx,&what,delta)}else{s.page.scroll(cx,&what,-(delta as f32/120.0)*NOTCH)}
        });
        self.hover = None;
        self.point(n, Some((x, y)));
        self.point_clip();
    }
    /// Louder or quieter, and show how much.
    pub fn volume(&mut self, steps: i32) {self.volume_with_cue(steps,None);}
    fn volume_with_cue(&mut self,steps:i32,cue:Option<audio::VolumeCue>){
        let command=match cue{
            Some(receipt) if receipt.valid()&&self.volume_feedback_allowed()&&!self.st.sound.device.is_empty()=>
                audio::Cmd::StepCue(steps,receipt,self.st.sound.device.clone()),
            _=>audio::Cmd::Step(steps),
        };
        let _=self.to.audio.send(command);
        self.st.sound.volume = (self.st.sound.volume + steps as f32 / 100.0).clamp(0.0, 1.0);
        if steps > 0 {
            self.st.sound.muted = false;
        }
        self.volume_shown();
    }
    pub(crate) fn volume_shown(&mut self) {
        self.st.volume_until = Some(Instant::now() + Duration::from_millis(1500));
        self.dirty |= topic::SOUND | topic::PILL;
    }

    // Text.

    /// The field that has the caret when nothing else does.
    fn home_field(&self) -> Option<Field> {
        match self.panel()? {
            What::Start if self.st.naming.is_some() => Some(Field::FolderName),
            What::Start => Some(Field::Search),
            What::Clips => Some(Field::Clips),
            _ => None,
        }
    }
    /// Saving an extra globally intercepted chord is a persistent policy
    /// change, not an ordinary draft edit. A search result on any Settings
    /// page is valid, but a retiring or clipped field is not.
    pub(crate) fn custom_shortcut_field_current(&self,f:Field)->bool{
        matches!(f,Field::CustomShortcut(_))&&self.settings_policy_field_current(f)
    }
    pub(crate) fn settings_policy_field_current(&self,f:Field)->bool{
        if !matches!(f,Field::CustomShortcut(_)|Field::CalendarLead|Field::TimerPresetMinutes)||self.run.hands_off||self.run.trial
            ||self.shown.menu.is_some()||!win::display_inputs_current()||self.st.display_profiles.pending()
            ||!matches!(self.panel(),Some(What::Settings(_))){return false;}
        let Some((n,Slot::Sheet))=self.front()else{return false;};
        let screen=&self.screens[n];
        if !screen.profile_inputs_ready(){return false;}
        let visible=|h|unsafe{
            use windows::Win32::UI::WindowsAndMessaging::{IsIconic,IsWindowVisible};
            IsWindowVisible(util::hwnd(h)).as_bool()&&!IsIconic(util::hwnd(h)).as_bool()
        };
        if !visible(screen.show)||!visible(screen.input){return false;}
        let Some(surface)=screen.surface(Slot::Sheet).filter(|s|Some(&s.what)==self.panel())else{return false;};
        if surface.page.edit(f).is_none(){return false;}
        surface.page.order().into_iter().any(|place|{
            let Some((spot,r))=screen.spot(Slot::Sheet,place)else{return false;};
            matches!(spot.act,Act::Field(current) if current==f)&&surface.rect.contains(r.cx(),r.cy())
                &&screen.hit(&self.st,r.cx(),r.cy())==Some((Slot::Sheet,Some(place)))
        })
    }
    /// A queued field request may still match the old action while the
    /// setting itself is no longer the current field on this surface.
    fn custom_field_source_current(&self,n:usize,slot:Slot,f:Field)->bool{
        !matches!(f,Field::CustomShortcut(_)|Field::CalendarLead|Field::TimerPresetMinutes)||self.front()==Some((n,slot))
    }
    fn custom_field_interaction_current(&self,n:usize,slot:Slot,f:Field)->bool{
        !matches!(f,Field::CustomShortcut(_)|Field::CalendarLead|Field::TimerPresetMinutes)||self.st.field==Some(f)
            &&self.custom_field_source_current(n,slot,f)&&self.settings_policy_field_current(f)
    }
    pub(crate) fn composing(&self) -> bool {
        self.st.field.and_then(|f| self.st.drafts.get(&f)).is_some_and(TextBox::composing)
    }
    pub(crate) fn cancel_ime(&mut self) {
        if let Some(f) = self.st.field {
            if let Some(t) = self.st.drafts.get_mut(&f) {
                if t.preedit.take().is_some() {
                    self.dirty |= topic::EDIT;
                }
            }
        }
        if let Some((n, _)) = self.front() {
            win::cancel_ime(self.screens[n].input);
        }
    }
    pub fn set_field(&mut self, f: Option<Field>) {
        if let Some(field@(Field::CustomShortcut(_)|Field::CalendarLead|Field::TimerPresetMinutes))=f{
            if !self.settings_policy_field_current(field){
                if self.st.field==Some(field){self.set_field(None);}
                return;
            }
        }
        if f.is_some() {
            // A passive popup only borrows the keyboard once the user chooses to type.
            if let Some(h) = self.shown.panel.as_ref().and_then(|p| self.screen(p.monitor)).map(|s| s.input) {
                self.take_keyboard(h);
            }
        }
        if self.st.field == f {
            return;
        }
        self.cancel_ime();
        self.commit_field();
        self.last_ime=None;
        let recording=matches!(self.st.field,Some(Field::CustomShortcut(_)))||matches!(f,Some(Field::CustomShortcut(_)));
        // Editor identity is about to change. Retire only the old exact keyboard.
        self.close_touch_keyboard();
        self.st.field = f;
        if recording {keys::configure_custom(self.hook_policy().custom);self.sync_system_tools_key();}
        if let Some(f) = f {
            self.st.drafts.entry(f).or_default();
        }
        self.dirty |= topic::EDIT;
    }
    fn place_caret(&mut self, n: usize, slot: Slot, f: Field, x: f32, y:f32, select: bool) {
        if self.composing() {
            self.cancel_ime();
        }
        if f==Field::NoteBody {
            let Some(s)=self.screens[n].surface(slot)else{return};
            let Some(&(row,at,len))=s.page.out.note_lines.iter().min_by(|a,b|
                (a.0.cy()+s.rect.y-y).abs().total_cmp(&(b.0.cy()+s.rect.y-y).abs()))else{return};
            let font=self.st.book.font();
            let t=self.st.drafts.entry(f).or_default();
            let text:String=t.text.chars().skip(at).take(len).collect();
            t.place(at+self.gfx.shared.char_at(&text,font,400,x-s.rect.x-row.x).min(len),select);
            self.st.book.offsets[2]=s.page.out.note_top;self.st.book.follow=false;
            self.dirty|=topic::EDIT;return;
        }
        let Some((left, size)) = self.screens[n].surface(slot).and_then(|s| s.page.edit(f).map(|(r, q)| (r.x + s.rect.x, q))) else { return };
        let sh = self.gfx.shared.clone();
        let Some(t) = self.st.drafts.get_mut(&f) else { return };
        let shown = if f == Field::WifiPassword { "•".repeat(t.len()) } else { t.text.clone() };
        t.place(sh.char_at(&shown, size, 400, x - left), select);
        self.dirty |= topic::EDIT;
    }
    /// Typing into a field; `true` when it changed the text.
    fn edit_key(&mut self, f: Field, k: VIRTUAL_KEY, ctrl: bool, shift: bool) -> bool {
        let host = self.link_host();
        let t = self.st.drafts.entry(f).or_default();
        let before = t.text.clone();
        match k {
            VK_BACK|VK_DELETE if f==Field::NoteBody && crate::notebook::erase_marker(t,k==VK_BACK)=>{},
            VK_LEFT => t.go(if ctrl { Move::WordLeft } else { Move::Left }, shift),
            VK_RIGHT => t.go(if ctrl { Move::WordRight } else { Move::Right }, shift),
            VK_HOME => t.go(Move::Start, shift),
            VK_END => t.go(Move::End, shift),
            VK_BACK => t.delete(if ctrl { Move::WordLeft } else { Move::Left }),
            VK_DELETE => t.delete(if ctrl { Move::WordRight } else { Move::Right }),
            VK_A if ctrl => t.select_all(),
            VK_C | VK_X | VK_INSERT if ctrl => {
                // A password is never copied out, including a transient copy of its selection.
                let s=if f==Field::WifiPassword{String::new()}else{t.selected()};
                if !s.is_empty() {
                    clipboard::write(host, &clipboard::Clip::Text(s));
                    if k == VK_X {
                        t.insert("");
                    }
                }
            }
            VK_V if ctrl => {
                if let Some(clipboard::Clip::Text(s)) = clipboard::read(host) {
                    if f==Field::NoteBody{t.insert_markdown(&s);}else{t.insert(&s);}
                }
            }
            _ => return false,
        }
        self.dirty |= topic::EDIT;
        if f==Field::NoteBody && matches!(k,VK_LEFT|VK_RIGHT|VK_HOME|VK_END|VK_BACK|VK_DELETE){
            crate::notebook::skip_marker(t,k==VK_LEFT,shift);
        }
        self.st.drafts[&f].text != before
    }
    pub fn ime(&mut self, ime: win::Ime) {
        if matches!(ime,win::Ime::End) && self.st.field.is_none(){return;}
        if self.shown.menu.is_some() {
            return;
        }
        if self.st.field.is_none() {
            self.set_field(self.home_field());
        }
        let Some(f) = self.st.field else { return };
        self.show_focus(None);
        match ime {
            win::Ime::Preedit(s, cursor) => {
                self.st.drafts.entry(f).or_default().set_preedit(&s, cursor);
                self.dirty |= topic::EDIT;
            }
            win::Ime::Commit(s) => {
                let changed = !s.is_empty();
                let t=self.st.drafts.entry(f).or_default();
                if f==Field::NoteBody{t.end_preedit();t.insert_markdown(&s);}else{t.commit_preedit(&s);}
                self.dirty |= topic::EDIT;
                if changed {
                    self.edited(f);
                }
            }
            win::Ime::End => {
                if let Some(t) = self.st.drafts.get_mut(&f) {
                    if t.preedit.take().is_some() {
                        self.dirty |= topic::EDIT;
                    }
                }
            }
        }
    }
    pub fn typed(&mut self, c: char) {
        if matches!(self.grab,Grab::Scrollbar{..}) {return;}
        if c==' ' && std::mem::take(&mut self.space_used){return;}
        if c.is_control() || win::held(VK_CONTROL) && !win::held(VK_MENU) {
            return;
        }
        if self.shown.menu.is_some() {
            return;
        }
        if self.st.field.is_none() {
            self.set_field(self.home_field());
        }
        let Some(f) = self.st.field else { return };
        self.show_focus(None);
        let t=self.st.drafts.entry(f).or_default();
        if f==Field::NoteBody{t.insert_markdown(c.encode_utf8(&mut [0;4]));}else{t.insert(c.encode_utf8(&mut [0;4]));}
        self.dirty |= topic::EDIT;
        self.edited(f);
    }
    /// The text of a field is different now.
    pub fn edited(&mut self, f: Field) {
        match f {
            Field::NoteBody|Field::NoteTitle=>{
                if f==Field::NoteBody{if let Some(t)=self.st.drafts.get(&f){self.st.book.adjust(&t.text);}}
                self.st.book.modified=true;self.st.book.follow=true;
                self.st.book.status=smooth_core::i18n::tr("Saving…").into();
                self.later(Tick::BookSave,650);self.dirty|=topic::EDIT;
            }
            Field::NoteSearch=>{self.st.book.offsets[1]=0;self.dirty|=topic::EDIT;}

            Field::Search => {
                self.refresh_hibernate_scope(smooth_core::hibernate::Scope::Search,true,self.st.monitor);
                crate::search_identity::advance(&mut self.st);
                self.st.browsing = true;
                self.reveal = true;
                (self.st.results, self.st.selected) = (crate::search::results(&self.st, self.st.draft(f)), 0);
                crate::jobs::invalidate_files();
                self.files_turn = None;
                self.later(Tick::Files, 120);
                self.dirty |= topic::SEARCH;
            }
            Field::SettingsSearch => {
                self.st.settings_file.retire_view();
                self.retire_rollback_preview();
                self.settings_y=Some(0.);
                self.st.settings_choice=None;
                self.dirty |= topic::VIEW;
            }
            Field::PaletteCode => self.dirty |= topic::VIEW,
            Field::Town => {
                self.st.towns.retire();
                self.dirty |= topic::VIEW;
                self.later(Tick::Towns, 350);
            }
            Field::MusicFilter => {
                self.st.music_scroll_extent=None;
                self.st.music_offset = [0; 3];
                self.dirty |= topic::MEDIA;
            }
            Field::Filter => self.filter_switcher(),
            Field::Clips => self.first_clip(),
            _ => {}
        }
    }

    // The keyboard.

    fn key_down(&mut self, k: u16) {
        self.space_used=false;
        let k = VIRTUAL_KEY(k);
        if self.composing(){return;}
        if matches!(self.grab,Grab::Scrollbar{..}|Grab::Status(_)|Grab::LocalIsland(_)) {
            if k==VK_ESCAPE {win::capture(None);self.let_go();}
            return;
        }
        let (ctrl, shift) = (win::held(VK_CONTROL), win::held(VK_SHIFT));
        if self.shown.panel.is_none() && self.shown.menu.is_none() {
            return;
        }
        let menu = self.shown.menu.is_some();
        if !menu&&self.panel()==Some(&What::Notebook)&&self.st.book.menu.is_some()&&k==VK_ESCAPE{
            return self.book_action(crate::notebook::Action::CloseFormat)
        }
        if !menu && self.panel()==Some(&What::Notebook) && self.st.book.mode==crate::notebook::Mode::Browse {
            if ctrl {match k{
                VK_B|VK_I if self.st.field==Some(Field::NoteBody)=>return self.book_action(crate::notebook::Action::Format(if k==VK_B{1}else{2})),
                VK_N=>return self.book_action(crate::notebook::Action::New),
                VK_S=>{self.book_save();return;}
                VK_F=>return self.set_field(Some(Field::NoteSearch)),
                _=>{}
            }}
            if self.st.field==Some(Field::NoteBody){
                self.st.book.follow=true;
                if matches!(k,VK_UP|VK_DOWN|VK_HOME|VK_END)&&!ctrl{
                    let t=self.st.drafts.entry(Field::NoteBody).or_default();
                    let left=t.before(t.caret);
                    let col=left.rsplit('\n').next().unwrap_or("").chars().count();
                    let start=t.caret-col;
                    let end=t.caret+t.text.chars().skip(t.caret).take_while(|c|*c!='\n').count();
                    let pos=match k{
                        VK_HOME=>start,VK_END=>end,
                        VK_UP if start>0=>{let len=left.rsplit('\n').nth(1).unwrap_or("").chars().count();start-1-len+col.min(len)}
                        VK_DOWN if end<t.len()=>end+1+col.min(t.text.chars().skip(end+1).take_while(|c|*c!='\n').count()),
                        _=>t.caret
                    };
                    t.place(pos,shift);crate::notebook::skip_marker(t,false,shift);self.dirty|=topic::EDIT;return;
                }
            }
        }
        if !menu && self.panel()==Some(&What::Music) && !self.st.external_media() && !shift
            && !win::held(VK_MENU) && !win::held(VK_LWIN) && !win::held(VK_RWIN) {
            use smooth_platform::media::Cmd;
            if ctrl && k==VK_F {self.set_field(Some(Field::MusicFilter));return;}
            if self.st.field.is_none() && self.focus.is_none(){
                let cmd=match (k,ctrl){
                    (VK_SPACE,false)=>Some(Cmd::Toggle),
                    (VK_LEFT,true)=>Some(Cmd::Prev),
                    (VK_RIGHT,true)=>Some(Cmd::Next),
                    _=>None,
                };
                if let Some(cmd)=cmd {
                    self.space_used=k==VK_SPACE;
                    if self.spotify_controls_current(){
                        let action=crate::views::home::transport_action(&self.st,cmd);
                        self.act(action,self.keyboard());
                    }
                    return;
                }
            }
        }
        if let Some(f@Field::CustomShortcut(_))=self.st.field {
            if !menu && ctrl && shift && !win::held(VK_MENU) && !win::held(VK_LWIN) && !win::held(VK_RWIN) {
                if let Some(chord)=smooth_core::custom_shortcuts::Chord::from_vk(k.0){
                    if self.custom_shortcut_field_current(f){
                        self.st.drafts.insert(f,TextBox::new(&chord.label()));
                        self.dirty|=topic::EDIT;
                        self.submit(f);
                    }
                    return;
                }
            }
        }
        let searching = self.panel() == Some(&What::Start) && self.st.browsing;
        match k {
            VK_ESCAPE if menu => return self.close_menu(),
            VK_ESCAPE if searching && self.st.draft(Field::Search).is_empty() => return self.act(Act::Folder(self.st.folder.clone()), self.keyboard()),
            VK_ESCAPE if self.panel() == Some(&What::Start) && !searching && (self.st.naming.is_some() || self.st.folder.is_some()) => {
                let name = if self.st.naming.is_some() { self.st.folder.clone() } else { None };
                return self.act(Act::Folder(name), self.keyboard());
            }
            VK_ESCAPE => {
                match escape_edit(&self.st) {
                    EscapeEdit::Clear(f) => {
                        self.st.drafts.insert(f, TextBox::default());
                        self.dirty |= topic::EDIT;
                        self.edited(f);
                    }
                    EscapeEdit::StopRecording => self.set_field(None),
                    EscapeEdit::ForgetWifi => {
                        self.set_field(None);
                        self.forget_password();
                        self.dirty |= topic::VIEW;
                    }
                    EscapeEdit::Close => self.close(true),
                }
                return;
            }
            _ if self.clips_key(k, ctrl) => return,
            VK_PRIOR | VK_NEXT | VK_HOME | VK_END if !menu && !ctrl && !shift && self.st.field.is_none()
                && matches!(self.grab,Grab::None) && matches!(self.panel(),Some(What::Settings(_))) => {
                let key=match k{VK_PRIOR=>PageKey::Up,VK_NEXT=>PageKey::Down,VK_HOME=>PageKey::Home,_=>PageKey::End};
                if self.settings_page_key(key){return;}
            }
            VK_PRIOR | VK_NEXT if !menu && self.st.field.is_none() && self.focus.is_none() => {
                if let Some((n,slot))=self.front() {
                    let scrolled=self.scroll_body(n,slot,|cx,s| {
                        let what=s.what.clone(); s.page.page_scroll(cx,&what,k==VK_NEXT)
                    });
                    if scrolled {self.reveal=false;return;}
                }
            }
            VK_TAB => return self.step(if shift { -1 } else { 1 }),
            VK_LEFT | VK_RIGHT if searching&&!menu&&!ctrl&&!shift&&!win::held(VK_MENU)
                &&!win::held(VK_LWIN)&&!win::held(VK_RWIN)&&self.search_result_side(k)=>return,
            VK_UP | VK_DOWN if menu => return self.step(if k == VK_UP { -1 } else { 1 }),
            VK_UP | VK_DOWN if searching && self.focus.is_none() => {
                self.reveal = true;
                let n = self.st.results.len();
                if n > 0 {
                    self.st.selected = smooth_core::result_binding::next(self.st.selected, n, k == VK_UP);
                    self.dirty |= topic::SEARCH;
                }
                return;
            }
            VK_RETURN if self.focus.is_none() => {
                if searching {
                    let index = self.st.selected;
                    if let Some(h) = self.st.results.get(index) {
                        let admin = if ctrl { crate::search::actions(&self.st, h).into_iter().find(|m| matches!(m.2, Act::Admin(_))).map(|m| m.2) } else { None };
                        let action = admin.as_ref().map_or_else(|| crate::search_identity::primary(&self.st, index, true),
                            |act| crate::search_identity::secondary(&self.st, index, act));
                        self.act(action, self.keyboard());
                    }
                } else if let Some(f) = self.st.field {
                    self.submit(f);
                } else if let Some(What::Welcome(n)) = self.panel() {
                    let next = if *n < 2 { Act::Open(What::Welcome(n + 1)) } else { Act::Close };
                    self.act(next, self.keyboard());
                }
                return;
            }
            VK_RETURN | VK_SPACE if self.focus.is_some() => {self.space_used=k==VK_SPACE;return self.press_focus(false);},
            VK_APPS | VK_F10 if (k == VK_APPS || shift) && !menu => return self.press_focus(true),
            _ => {}
        }
        if let (Some(f), None) = (self.st.field, self.focus) {
            if self.edit_key(f, k, ctrl, shift) {
                self.edited(f);
            }
            if !matches!(k, VK_UP | VK_DOWN) {
                return;
            }
        }
        match k {
            VK_LEFT | VK_RIGHT if self.nudge(if k == VK_LEFT { -0.05 } else { 0.05 }) => {}
            VK_LEFT => self.go(-1.0, 0.0),
            VK_RIGHT => self.go(1.0, 0.0),
            VK_UP => self.go(0.0, -1.0),
            VK_DOWN => self.go(0.0, 1.0),
            _ => {}
        }
    }
    /// Only plain Right beyond committed text (or the exact selected row)
    /// enters the existing result actions. No synthetic invocation, caret
    /// relocation, search reranking or changes to Enter/Tab/menu operations.
    fn search_result_side(&mut self,k:VIRTUAL_KEY)->bool{
        use crate::search_identity::{self,ArrowResultControl};
        if !self.local_anchor_inputs_current()||self.shown.menu.is_some()
            ||self.panel()!=Some(&What::Start)||!self.st.browsing||self.st.naming.is_some()
            ||!matches!(self.grab,Grab::None){return false;}
        let Some((n,slot))=self.front()else{return false;};
        let screen=&self.screens[n];
        // A queued key from a departed input HWND must not borrow keyboard
        // focus back from a different foreground application.
        if wins::foreground()!=screen.input{return false;}
        let Some(surface)=screen.surface(slot).filter(|s|s.what==What::Start)else{return false;};
        if surface.page.edit(Field::Search).is_none(){return false;}
        let win=screen.input;
        if let Some((h,s,p))=self.focus{
            if h!=win||s!=slot{return false;}
            let Some(spot)=surface.page.spot(p)else{return false;};
            let key=search_identity::keyboard_key(&self.st,screen.m.id,slot,spot,None);
            if key.is_none()||key!=self.focus_search{return false;}
            let Some(kind)=search_identity::selected_arrow_control(&self.st,&spot.act,spot.role)else{return false;};
            if kind!=ArrowResultControl::Row{
                if k==VK_LEFT{
                    // The editor retains its original caret and text. This
                    // merely returns keyboard focus to the actual field.
                    self.show_focus(None);
                    self.set_field(Some(Field::Search));
                    self.dirty|=topic::EDIT;
                    return true;
                }
                return k==VK_RIGHT;
            }
        }else if k!=VK_RIGHT||self.st.field!=Some(Field::Search)
            ||!self.st.drafts.get(&Field::Search).is_some_and(TextBox::at_end_without_selection){
            return false;
        }
        if k!=VK_RIGHT{return false;}
        // The wide primary/secondary card takes priority. Compact Start
        // instead focuses that exact row's existing overflow/menu button.
        let candidate=surface.page.order().into_iter().filter_map(|place|{
            let spot=surface.page.spot(place)?;
            let kind=search_identity::selected_arrow_control(&self.st,&spot.act,spot.role)?;
            let rank=kind.priority()?;
            if !spot.navigation_role(&self.st).focusable(){return None;}
            let key=search_identity::keyboard_key(&self.st,screen.m.id,slot,spot,None)?;
            Some((rank,place,key))
        }).min_by_key(|(rank,_,_)|*rank);
        let Some((_,place,key))=candidate else{return false;};
        self.focus_on(n,slot,place);
        self.focus==Some((win,slot,place))&&self.focus_search.as_ref()==Some(&key)
    }
    fn settings_page_key(&mut self,key:PageKey)->bool{
        let Some((n,slot))=self.front().filter(|(_,slot)|*slot==Slot::Sheet) else{return false;};
        let win=self.screens[n].input;
        let focus=match self.focus{
            Some((h,s,p))=>{
                if h!=win||s!=slot{return false;}
                let Some((spot,_))=self.screens[n].spot(slot,p) else{self.show_focus(None);return false;};
                if spot.navigation_role(&self.st)==Role::Field||!spot.navigation_role(&self.st).focusable()
                    ||self.st.field_for_action(&spot.act).is_some()
                    ||crate::search_identity::keyboard_key(&self.st,self.screens[n].m.id,slot,spot,self.search_menu_for(slot))!=self.focus_search{
                    self.show_focus(None);return false;
                }
                Some(p)
            }
            None=>None,
        };
        let moved=self.screens[n].with(&self.st,self.motion,slot,|cx,s|{
            let what=s.what.clone();s.page.keyboard_page(cx,&what,key,focus)
        });
        let moved=match moved{
            Some(Ok(v))=>v,
            Some(Err(_))=>{self.show_focus(None);self.dirty|=topic::VIEW;return true;},
            None=>return false,
        };
        match moved{
            PageNavigation::Unavailable=>false,
            PageNavigation::Scrolled=>{self.reveal=false;crate::uia::publish(self);true},
            PageNavigation::ClearFocus=>{self.reveal=false;self.show_focus(None);crate::uia::publish(self);true},
            PageNavigation::Focus(p)=>{
                self.reveal=false;
                // Reprove the actual post-paint visible control; the caller
                // already owns the keyboard and has no field, so drawing
                // the ring must not scroll/paint or change field/focus again.
                let visible=self.screens[n].surface(slot).is_some_and(|surface|{
                    surface.page.spot(p).is_some_and(|s|{
                        let r=s.navigation_role(&self.st);r.focusable()&&r!=Role::Field&&self.st.field_for_action(&s.act).is_none()
                    })&&surface.page.place(p).is_some_and(|r|surface.page.in_view(r))
                });
                if visible{self.show_focus_impl(Some((win,slot,p)),false);}
                else{self.show_focus(None);crate::uia::publish(self);}
                true
            }
        }
    }

    /// An action started from the keyboard happens on the open panel.
    pub fn keyboard(&self) -> At {
        let monitor = self.shown.panel.as_ref().map_or(self.st.monitor, |p| p.monitor);
        let r = self.screens.iter().find(|s| s.m.id == monitor).and_then(|s| s.island(Island::Pill)).unwrap_or_default();
        At { monitor, slot: Slot::Pop, from: r, x: r.cx(), y: r.y, keyboard: true }
    }
    /// The surface that has the keyboard.
    pub fn front(&self) -> Option<(usize, Slot)> {
        let p = self.shown.menu.as_ref().or(self.shown.panel.as_ref())?;
        let n = self.screens.iter().position(|s| s.m.id == p.monitor && s.profile_inputs_ready()&&!s.touch_workspace_blocked())?;
        let actual=|slot|self.screens[n].surface(slot).is_some_and(|s|s.what==p.what);
        let slot = [Slot::Menu, Slot::Sheet, Slot::Pop].into_iter().find(|s|actual(*s));
        Some((n, slot.or_else(||crate::overlay::grows_from(&self.st,&p.what).filter(|i|self.st.bar_shows(p.monitor,*i)).map(Slot::Bar).filter(|s|actual(*s)))?))
    }
    /// Move the focus along the reading order.
    fn step(&mut self, by: isize) {
        let Some((n, slot)) = self.front() else { return };
        let Some(s) = self.screens[n].surface(slot) else { return };
        let all = s.page.focus_order(&self.st);
        let now=self.focus.filter(|f|f.0==self.screens[n].input && f.1==slot)
            .and_then(|f|all.iter().position(|p|*p==f.2));
        let field=self.st.field.and_then(|f|all.iter().position(|p|
            s.page.spot(*p).and_then(|s|self.st.field_for_action(&s.act))==Some(f)));
        if let Some(next)=smooth_core::accessibility::step(all.len(),now,field,by<0){
            self.focus_on(n,slot,all[next]);
        }
    }
    /// Move the focus to the nearest place in a direction.
    fn go(&mut self, dx: f32, dy: f32) {
        let Some((n, slot)) = self.front() else { return };
        let Some(s) = self.screens[n].surface(slot) else { return };
        let all: Vec<(Place, Rect)> = s.page.focus_order(&self.st).into_iter().filter_map(|p|Some((p,s.page.place(p)?))).collect();
        let here = match self.focus.filter(|f|f.0==self.screens[n].input && f.1==slot).and_then(|f|s.page.place(f.2)) {
            Some(r) => r,
            None => match self.st.field.and_then(|f| s.page.edit(f)) {
                Some((r, _)) => r,
                None => return self.step(1),
            },
        };
        let best = all
            .into_iter()
            .filter_map(|(p, r)| {
                let (ox, oy) = (r.cx() - here.cx(), r.cy() - here.cy());
                let (along, across) = if dx != 0.0 { (ox * dx, (oy.abs() - (r.h + here.h) / 2.0).max(0.0)) } else { (oy * dy, (ox.abs() - (r.w + here.w) / 2.0).max(0.0)) };
                let edge = if dx != 0.0 { along - (r.w + here.w) / 2.0 } else { along - (r.h + here.h) / 2.0 };
                (edge > -4.0 && along > 1.0).then(|| (p, edge.max(0.0) + across * 3.0 + if dx != 0.0 { oy.abs() } else { ox.abs() } * 0.2))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((p, _)) = best {
            self.focus_on(n, slot, p);
        }
    }
    fn focus_on(&mut self, n: usize, slot: Slot, p: Place) {
        let win=self.screens[n].input;
        let Some((spot,_))=self.screens[n].spot(slot,p) else{return;};
        if !spot.navigation_role(&self.st).focusable() ||
            matches!(slot,Slot::Bar(Island::TrayGroup(_))) &&
            crate::search_identity::keyboard_key(&self.st,self.screens[n].m.id,slot,spot,self.search_menu_for(slot)).is_none(){return;}
        let act=spot.act.clone();
        if let Some(f)=self.st.field_for_action(&act) {
            if !self.custom_field_source_current(n,slot,f){return;}
            self.show_focus(None);self.set_field(Some(f));
            if !self.custom_field_interaction_current(n,slot,f){return;}
            self.reveal=false;
            if let Some(n)=self.index(win).filter(|&n|self.screens[n].spot(slot,p)
                .is_some_and(|(s,_)|self.st.field_for_action(&s.act)==Some(f))) {
                let _=self.screens[n].with(&self.st,self.motion,slot,|cx,s|{
                    let what=s.what.clone();s.page.reveal_place(cx,&what,p)
                });
                crate::uia::focused_place(self,win,slot,p);
            }
            return;
        }
        if matches!(act,Act::WifiPasswordField(_)){return;}
        if self.st.field.is_some() && self.st.field != self.home_field() {
            self.set_field(None);
        }
        // This path is called by keyboard navigation or an accessibility focus action.
        self.take_keyboard(self.screens[n].input);
        self.show_focus(Some((self.screens[n].input, slot, p)));
    }
    pub fn show_focus(&mut self,f:Option<(isize,Slot,Place)>){
        self.show_focus_impl(f,true);
    }
    fn show_focus_impl(&mut self, f: Option<(isize, Slot, Place)>,reveal:bool) {
        if f.is_none() && self.focus.is_none() {
            self.focus_search = None;
            return;
        }
        self.focus_search = f.and_then(|(w, slot, p)| {
            let n = self.index(w)?;
            let (spot, _) = self.screens[n].spot(slot, p)?;
            crate::search_identity::keyboard_key(&self.st,self.screens[n].m.id,slot,spot,self.search_menu_for(slot))
        });
        if let Some((w, slot, _)) = self.focus.filter(|o| f.is_none_or(|n| (n.0, n.1) != (o.0, o.1))) {
            if let Some(n) = self.index(w) {
                let _ = self.screens[n].with(&self.st, self.motion, slot, |cx, s| s.page.focus(cx, &s.what.clone(), None));
            }
        }
        self.focus = f;
        if let Some((w, slot, p)) = f {
            if let Some(n) = self.index(w) {
                let _ = self.screens[n].with(&self.st, self.motion, slot, |cx, s| {
                    let what=s.what.clone();
                    if reveal{s.page.focus(cx,&what,Some(p))}else{s.page.focus_visible(cx,&what,Some(p))}
                });
            }
        }
        crate::uia::focused(self);
    }
    fn press_focus(&mut self, menu: bool) {
        let Some((w, slot, p)) = self.focus else { return };
        let Some(n) = self.index(w) else { return };
        let Some((s, r)) = self.screens[n].spot(slot, p).map(|(s, r)| (s.clone(), r)) else { return };
        if !s.native_tray_current(&self.st) || crate::search_identity::keyboard_key(&self.st,self.screens[n].m.id,slot,&s,self.search_menu_for(slot)) != self.focus_search {
            self.show_focus(None);
            return;
        }
        // Shift+F10 opens the normal menu, never the Shift+right click action (End task).
        let act = if menu { s.alt } else { s.act };
        if !crate::ui::action_available(&self.st,&act){return;}
        let (x, y) = if matches!(act, Act::Tray(_) | Act::TrayMenu(_)) { r.center_point() } else { (r.x, r.bottom()) };
        self.act(act, At { monitor: self.screens[n].m.id, slot, from: r, x, y, keyboard: true });
    }
    /// Arrow keys on a slider change it.
    fn nudge(&mut self, by: f32) -> bool {
        let Some((w, slot, p)) = self.focus else { return false };
        let Some(n) = self.index(w) else { return false };
        let Some((spot,_))=self.screens[n].spot(slot,p) else{return false;};
        if crate::search_identity::keyboard_key(&self.st,self.screens[n].m.id,slot,spot,self.search_menu_for(slot))!=self.focus_search{self.show_focus(None);return false;}
        let (Act::Slide(s),mut v)=(spot.act.clone(),spot.value) else{return false;};
        if let Slide::BrightnessGroup(target)=&s {
            if !crate::ui::action_available(&self.st,&Act::Slide(s.clone())){return false;}
            if let Some(d)=self.st.brightness_group.draft(target){v=f32::from(d.percent)/100.0;}
        }
        if let Slide::SpotifyVolume(source)=&s {
            if self.spotify_volume_rect(w, slot, source).is_none() { return false; }
            let Some((_, actual))=self.st.spotify_control() else{return false;};
            // Repeated arrow messages may be queued before another frame is
            // drawn. Advance from the latest optimistic value, not that frame.
            v=f32::from(self.st.spotify_volume.shown(source,*actual))/100.0;
            if (v+by).clamp(0.0,1.0)==v {return true;}
        }
        if matches!(s,Slide::Seek(_)){self.cancel_native_seek();}
        self.slide_to(&s,(v+by).clamp(0.0,1.0));
        self.slide_end(&s);
        true
    }
    /// After repainting: places have new numbers or are gone, and pages may be new.
    pub fn check_focus(&mut self) {
        if let Some(next)=self.panel_merge_focus_next.take(){
            let current=self.st.settings_choice==Some(SettingsChoice::MergeTrayPanels)
                && self.st.panel_merge_revision==next.revision
                && crate::ui::action_available(&self.st,&next.target);
            if current&&wins::foreground()==next.win&&self.shown.menu.is_none(){
                if let Some((n,slot))=self.front().filter(|(n,slot)|*slot==Slot::Sheet&&self.screens[*n].input==next.win&&self.screens[*n].m.id==next.monitor){
                    let key=crate::search_identity::activation_key(&next.target,None);
                    let place=self.screens[n].surface(slot).and_then(|surface|surface.page.order().into_iter().find(|&p|{
                        let Some(spot)=surface.page.spot(p)else{return false;};
                        key.is_some()&&crate::ui::action_available(&self.st,&spot.act)
                            &&crate::search_identity::activation_key(&spot.act,None)==key
                    }));
                    if let Some(place)=place{self.show_focus(Some((next.win,slot,place)));}
                }
            }
        }
        if let Some(next)=self.status_focus_next.take(){
            let selected=self.st.status_selected.as_ref()==Some(&next.item);
            let current=self.st.settings_choice==Some(SettingsChoice::StatusOrder)&&self.st.display_profiles.status_current(&self.st.cfg.bar,&next.target);
            if selected&&current&&wins::foreground()==next.win&&self.shown.menu.is_none(){
                if let Some((n,slot))=self.front().filter(|(n,slot)|*slot==Slot::Sheet&&self.screens[*n].input==next.win&&self.screens[*n].m.id==next.monitor){
                    let find=|preferred:bool|self.screens[n].surface(slot).and_then(|surface| surface.page.order().into_iter().find(|&p|{
                        let Some(spot)=surface.page.spot(p)else{return false;};
                        crate::ui::action_available(&self.st,&spot.act)&&if preferred {
                            matches!(&spot.act,Act::StatusMove(target,step) if target==&next.target&&step.item()==&next.item&&step.direction()==next.direction)
                        }else{matches!(&spot.act,Act::StatusSelect(target,item) if target==&next.target&&item==&next.item)}
                    }));
                    if let Some(place)=find(true).or_else(||find(false)){self.show_focus(Some((next.win,slot,place)));}
                }
            }
        }
        if std::mem::take(&mut self.focus_tray) && self.panel() == Some(&What::Quick(Quick::Tray)) && self.shown.menu.is_none() {
            if let Some((n, slot)) = self.front() {
                let p = self.screens[n].surface(slot).and_then(|s| first_tray(s.page.order().into_iter().filter_map(|p| Some((p, &s.page.spot(p)?.act)))));
                if let Some(p) = p {
                    self.focus_on(n, slot, p);
                }
            }
        } else if let Some((w, slot, p)) = self.focus {
            let there=self.index(w).is_some_and(|n|self.screens[n].spot(slot,p)
                .is_some_and(|(spot,_)|spot.navigation_role(&self.st).focusable() &&
                    crate::search_identity::keyboard_key(&self.st,self.screens[n].m.id,slot,spot,self.search_menu_for(slot))==self.focus_search));
            // A Tab-focused search control that has been replaced is no
            // longer a safe keyboard activation target.
            self.show_focus(there.then_some((w, slot, p)));
        }
        if let (Some((w, x, y)), Grab::None) = (self.pointer, &self.grab) {
            if let Some(n) = self.index(w) {
                let over = self.hover;
                let hit = self.screens[n].hit(&self.st, x, y).map(|(s, p)| (w, s, p));
                if hit == over {
                    if let Some((_, slot, place)) = over {
                        let _ = self.screens[n].with(&self.st, self.motion, slot, |cx, s| s.page.hover(cx, place));
                    }
                } else {
                    self.point(n, Some((x, y)));
                }
            }
        }
        if self.st.field.is_some() {
            if let Some((n, slot)) = self.front() {
                let s = &self.screens[n];
                if let Some(r) = s.surface(slot).and_then(|f| Some(f.page.caret()?.offset(f.rect.x, f.rect.y))) {
                    let r = crate::surface::px(r, s.scale);
                    let next=(s.input,r.x as i32,r.y as i32,r.h as i32);
                    if self.last_ime!=Some(next) && wins::foreground()==s.input {
                        self.last_ime=Some(next);
                        win::caret(next.0,next.1,next.2,next.3);
                    }
                }
            }
        }
    }

    // Keys pressed anywhere, from the hook.

    pub fn key(&mut self, k: keys::Key) {
        use keys::Key;
        if matches!(k,Key::LockHint(_)){return;} // passive local Msg only, never a shortcut or helper action
        // Never reinterpret a stale or privileged Custom event as a built-in
        // Win shortcut. These actions run in the same medium UI only.
        let k=match k{
            Key::Custom(e)=>{
                if self.hook_policy().custom.get(e.action)!=Some(e.chord)||!keys::custom_current(e)
                    ||!win::display_inputs_current()||self.st.display_profiles.pending(){return;}
                use smooth_core::custom_shortcuts::Action::*;
                match e.action{Start=>Key::Search,Quick=>Key::Quick,Tray=>Key::Tray,Clips=>Key::Clips,
                    Notifications=>Key::Notifications,Sound=>Key::Sound}
            },
            Key::Quick|Key::Tray|Key::Search=>{
                let index=match k{Key::Quick=>0,Key::Tray=>1,_=>2};
                [Key::Quick,Key::Tray,Key::Search][self.st.cfg.panel_keys()[index] as usize]
            }
            other=>other,
        };
        self.cancel_pending_tray_toggle();
        self.cancel_tray_loan();
        let toggle = |a: &mut App, w: What, any: bool| {
            let here = a.shortcut_monitor();
            let open = a.shown.panel.as_ref().filter(|_| !a.soft).map(|p| (&p.what, p.monitor));
            match shortcut_answer(open, &w, here, any) {
                ShortcutAnswer::Close => a.close(true),
                ShortcutAnswer::Open => a.open(w, Some(here), None),
                ShortcutAnswer::Move => a.move_shortcut_panel(w, here),
            }
        };
        match k {
            Key::Custom(_)|Key::LockHint(_)=>return, // handled before dispatch
            Key::Win | Key::CtrlEsc(..) => {
                if let Key::CtrlEsc(h,pid)=k {
                    if !keys::ctrl_escape_current(h,pid) {return;}
                }
                smooth_platform::shell_trace::focused("app.win");
                if self.st.cfg.general.replace_taskbar && !self.run.trial {
                    smooth_platform::taskbar::cover();
                    self.after(Tick::Cover, 0);
                }
                toggle(self, What::Start, true)
            }
            Key::WinBlocked(pid) => self.elevated_win_blocked(pid),
            Key::Search => toggle(self, What::Start, false),
            Key::Clips => toggle(self, What::Clips, false),
            Key::Quick => toggle(self, What::Quick(Quick::Main), false),
            Key::SystemTools(event)=>{
                if !keys::system_tools_current(event)||!self.local_anchor_inputs_current(){return;}
                let m=event.monitor;
                let Some(screen)=self.screen(m).filter(|s|s.profile_inputs_ready())else{return;};
                // Use the captured monitor and its actual bar position, not a
                // newer cursor sample. Never modify its configured layout.
                let (x,y)=screen.island(Island::Apps).map(|r|(r.x+8.0,r.cy()))
                    .unwrap_or((8.0,if self.st.cfg.bar.edge==smooth_core::config::Edge::Bottom{screen.ctx.h-1.0}else{1.0}));
                let target=What::Menu(Menu::SystemTools);
                if self.shown.menu.as_ref().is_some_and(|p|p.what==target&&p.monitor==m){self.close_menu();return;}
                self.cancel_switch_for_action();
                self.open_menu_with_keyboard(target,m,x,y,true);
            }
            Key::Sound => toggle(self, What::Quick(Quick::Sound), false),
            Key::Notifications => {
                if !self.st.cfg.home.notifications { return; }
                let here=self.shortcut_monitor();
                let target=if self.st.cfg.home.center_rows>0{What::Calendar}else{What::Home};
                let current=self.shown.panel.as_ref().filter(|p| !self.soft && p.what==target);
                let action=notification_shortcut(current.map(|p|p.monitor),target==What::Calendar || self.st.tab==Tab::Notes,here);
                match action {
                    ShortcutAnswer::Close => self.close(true),
                    ShortcutAnswer::Open => { self.set_field(None); self.st.tab=Tab::Notes; self.open(target,Some(here),None); },
                    ShortcutAnswer::Move => { self.set_field(None); self.st.tab=Tab::Notes; self.move_shortcut_panel(target,here); },
                }
            }
            Key::Tray => {
                self.open(What::Quick(Quick::Tray), Some(self.shortcut_monitor()), None);
                // The icons only have places once Quick settings has been painted.
                self.focus_tray = true;
            }
            Key::App(n, new) => {
                if self.st.display_profiles.pending() || !win::display_inputs_current() ||
                    !self.screen(self.st.main).is_some_and(|s|s.profile_inputs_ready()){return;}
                // Counted along the bar of the main screen, whatever the others show.
                let at = At { monitor: self.st.main, ..self.keyboard() };
                if let Some(id) = self.st.tasks_on(at.monitor).get(n).map(|t| t.id.clone()) {
                    self.act(if new { Act::NewWindow(id) } else { Act::App(id) }, at);
                }
            }
            Key::VolumeUp => self.volume(2),
            Key::VolumeDown => self.volume(-2),
            Key::VolumeCue(steps,receipt)=>self.volume_with_cue(steps,Some(receipt)),
            Key::Mute => {
                let _ = self.to.audio.send(audio::Cmd::ToggleMute);
                self.st.sound.muted ^= true;
                self.volume_shown();
            }
            Key::Switch(id, back) => {
                use crate::switch_session::Gesture;
                if !keys::switch_allowed(id) { return; }
                match self.switch_session.classify(id) {
                    Gesture::Stale => return,
                    Gesture::Repeat => {
                        if self.switch_gesture_current(id){self.choose(if back { -1 } else { 1 });}
                        else{self.finish_switch(id);}
                    },
                    Gesture::New => {
                        // A newer physical gesture is a different session, not
                        // a cycle of an old filtered/queued view.
                        if self.switch_session.active() || self.panel() == Some(&What::Switcher) { self.clear_switch_ui(); }
                        self.cancel_focus_for_new_switch();
                        let Some((foreground,front,origin))=self.switch_snapshot() else{keys::finish_switch(id);return;};
                        let owner=front.hwnd;
                        let fallback = self.screens.iter().any(|s| s.input == foreground || s.input == owner)
                            .then_some(self.st.active);
                        let scope=if self.st.cfg.general.switch_this_screen{
                            // Freeze the same display on which this gesture
                            // will open, including the own-only focus rule.
                            let own=self.screens.iter().find(|s|s.input==owner).map(|s|s.m.id);
                            let m=crate::switch_session::open_monitor(front,origin,own,self.here());
                            let Some(scope)=self.capture_switch_monitor(m) else{keys::finish_switch(id);return;};
                            Some(scope)
                        }else{None};
                        self.windows();
                        // Window enumeration can change fullscreen/hook policy.
                        if !keys::switch_allowed(id)||!self.display_focus_current()||!self.switch_snapshot().is_some_and(|(_,_,current)|current==origin) {
                            keys::finish_switch(id);return;
                        }
                        let candidates: Vec<_> = self.st.wins.iter().filter_map(|w| {
                            let pid = wins::pid(util::hwnd(w.hwnd));
                            // Do not infer a local candidate just from a
                            // nearest-monitor fallback on an offscreen HWND.
                            let monitor=if scope.is_some_and(|s|w.monitor==s.monitor&&!wins::on_monitor(w.hwnd,s.monitor)){0}else{w.monitor};
                            (pid != 0).then_some((crate::switch_session::Target { hwnd: w.hwnd, pid },monitor))
                        }).collect();
                        let (targets,scope)=crate::switch_session::scope_targets(candidates,scope);
                        if scope.is_some_and(|s|!self.switch_monitor_current(s)){
                            keys::finish_switch(id);return;
                        }
                        let (order, selected) = crate::views::switcher::seed_switch(
                            targets.iter().map(|w| w.hwnd).collect(), foreground, owner, fallback, back);
                        self.switch_session.begin_scoped(id, origin,
                            order.iter().filter_map(|h| targets.iter().find(|t| t.hwnd == *h).copied()).collect(),scope);
                        self.st.switch = order;
                        self.st.switch_selected = selected;
                        self.st.drafts.remove(&Field::Filter);
                        self.dirty |= topic::VIEW;
                        // A quick gesture switches without showing anything.
                        self.after(Tick::Switcher, 90);
                    }
                }
            }
            Key::SwitchKey(id,k) => {
                if self.switch_gesture_current(id) { self.switch_key(id,VIRTUAL_KEY(k)); }
                else{self.finish_switch(id);}
            }
            Key::SwitchDone(id) => {
                if !self.switch_gesture_current(id){self.finish_switch(id);return;}
                // Capture the actual chosen identity before refreshing, so a
                // disappearing selection cannot become a different target.
                let to = self.st.switch.get(self.st.switch_selected).copied().and_then(|h| self.live_switch_target(h));
                let scope=self.switch_session.monitor(id);
                let monitor = self.shown.panel.as_ref().filter(|p| p.what == What::Switcher)
                    .map(|p| p.monitor).or_else(||scope.map(|s|s.monitor)).unwrap_or_else(|| self.here());
                let front=self.switch_current_front(id);
                if to.is_none(){self.return_cancelled_switch_focus(id);}
                self.finish_switch(id);
                if let (Some(target),Some((front,origin))) = (to,front) {
                    // Closing can retire the display. Reprove the frozen
                    // screen and actual chosen HWND once more at selection.
                    if scope.is_some_and(|s|!self.switch_monitor_current(s)
                        ||s.restricted().is_some_and(|m|!wins::on_monitor(target.hwnd,m))){return;}
                    self.select_completed_switch_window(target.hwnd, monitor, target.pid,id,front,origin);
                }
            }
        }
    }
    fn choose(&mut self, by: isize) {
        let next = crate::switch_session::cycle(self.st.switch_selected,self.st.switch.len(),by);
        if next != self.st.switch_selected { self.st.switch_selected = next; self.dirty |= topic::VIEW; }
    }
    pub fn open_switcher(&mut self) {
        if let Some(id)=self.switch_session.current().filter(|id|keys::active_switch()==*id) {
            if let Some((front,origin))=self.switch_current_front(id){
                if self.switch_session.has_targets(){
                    // A rapid second gesture can start with the actual input
                    // HWND still foreground after its previous sheet closed.
                    // Without a proven external owner, keep that own-only
                    // gesture on its monitor rather than moving its input.
                    let own=self.screens.iter().find(|s|s.input==front.hwnd).map(|s|s.m.id);
                    let monitor=self.switch_session.monitor(id).map_or_else(||
                        crate::switch_session::open_monitor(front,origin,own,self.here()),|s|s.monitor);
                    self.open_switcher_on(id,monitor);
                }
            }else{self.finish_switch(id);}
        }
    }
    /// A completion/escape from this exact old gesture never cancels a later
    /// physical capture, even if it arrived before this UI event was drained.
    fn finish_switch(&mut self, id: u64) {
        if self.switch_session.owns(id) {
            keys::finish_switch(id);
            self.clear_switch_ui();
        }
    }
    pub fn end_switch(&mut self) {
        keys::cancel_switching();
        self.clear_switch_ui();
    }
    fn clear_switch_ui(&mut self) {
        self.cancel(Tick::Switcher);
        self.st.switch.clear();
        self.st.switch_selected = crate::switch_session::NO_SELECTION;
        self.switch_session.end();
        self.discard_switch_return();
        if self.panel() == Some(&What::Switcher) {
            self.close_after_switch();
        }
    }
    pub fn remove_switch_window(&mut self, h: isize) {
        if self.st.switch_selected == crate::switch_session::NO_SELECTION {
            self.st.switch.retain(|x| *x != h);
        } else {
            self.st.switch_selected = crate::views::switcher::remove_switch_window(&mut self.st.switch, self.st.switch_selected, h);
        }
        self.switch_session.remove(h);
        self.dirty |= topic::VIEW;
    }
    pub(crate) fn live_switch_target(&mut self, h: isize) -> Option<crate::switch_session::Target> {
        let id=self.switch_session.current()?;
        if !self.switch_gesture_current(id){self.finish_switch(id);return None;}
        let target = self.switch_session.target(h).filter(|_| self.st.switch.contains(&h))?;
        self.refresh_switch_targets_only();
        if !self.switch_gesture_current(id){self.finish_switch(id);return None;}
        (self.switch_session.target(h) == Some(target) && self.st.switch.contains(&h)
            && self.switch_session.restricted_monitor().is_none_or(|m|wins::on_monitor(h,m))
            && wins::pid(util::hwnd(h)) == target.pid).then_some(target)
    }
    pub(crate) fn close_switch_window(&mut self, h: isize) {
        if let Some(target) = self.live_switch_target(h) {
            self.remove_switch_window(h);
            if wins::pid(util::hwnd(h)) == target.pid { wins::close(h); }
            self.after(Tick::Windows, 200);
        }
    }
    /// An explicit app action wins over a still-held Alt or a queued switcher popup.
    pub fn cancel_switch_for_action(&mut self) {
        // Also invalidate a quick physical gesture whose Switch/Done messages
        // have not reached the UI yet (active capture may already be zero).
        if self.switch_session.active() || self.panel() == Some(&What::Switcher) { self.end_switch(); }
        else { keys::cancel_switching(); }
    }
    fn switch_key(&mut self, id: u64, k: VIRTUAL_KEY) {
        if !self.switch_session.owns(id) || !keys::switch_allowed(id) { return; }
        let filter = !self.st.draft(Field::Filter).is_empty();
        match k {
            VK_ESCAPE => {
                self.return_cancelled_switch_focus(id);
                return self.finish_switch(id);
            }
            VK_LEFT => return self.choose(-1),
            VK_RIGHT => return self.choose(1),
            VK_UP | VK_DOWN => return self.go_switcher(if k == VK_UP { -1.0 } else { 1.0 }),
            VK_DELETE => {
                if let Some(h) = self.st.switch.get(self.st.switch_selected).copied() {
                    self.close_switch_window(h);
                }
                return;
            }
            VK_RETURN => return self.key(keys::Key::SwitchDone(id)),
            VIRTUAL_KEY(0x31..=0x39) if !filter => {
                let i = (k.0 - VK_1.0) as usize;
                if i < self.st.switch.len() {
                    self.st.switch_selected = i;
                    self.key(keys::Key::SwitchDone(id));
                }
                return;
            }
            VK_BACK => self.st.drafts.entry(Field::Filter).or_default().delete(Move::Left),
            _ => {
                let c = unsafe { char::from_u32(MapVirtualKeyW(k.0 as u32, MAPVK_VK_TO_CHAR) & 0xffff) };
                let Some(c) = c.filter(|c| c.is_alphanumeric() || *c == ' ') else { return };
                self.st.drafts.entry(Field::Filter).or_default().insert(&c.to_lowercase().to_string());
            }
        }
        self.filter_switcher();
    }
    /// One row up or down.
    fn go_switcher(&mut self, dy: f32) {
        if self.st.switch_selected >= self.st.switch.len() { self.choose(if dy < 0.0 { -1 } else { 1 }); return; }
        let Some((n, slot)) = self.front() else { return };
        let Some(s) = self.screens[n].surface(slot) else { return };
        if s.compact_switcher(){self.choose(if dy<0.{-1}else{1});return;}
        let best = crate::views::switcher::vertical_neighbor(&self.st.switch, self.st.switch_selected,
            s.page.out.spots.iter().map(|spot| (&spot.act, spot.r)), dy);
        if let Some(i) = best {
            self.st.switch_selected = i;
            self.dirty |= topic::VIEW;
        }
    }
    fn filter_switcher(&mut self) {
        let q = self.st.draft(Field::Filter).trim().to_string();
        let st = &self.st;
        let fits = |h: &isize| {
            let Some(w) = st.wins.iter().find(|w| w.hwnd == *h) else { return false };
            let app = st.owner.get(h).map(|o| st.app_name(o)).unwrap_or_default();
            q.is_empty() || smooth_core::search::score(&q, &app).max(smooth_core::search::score(&q, &w.title)).is_some()
        };
        let v: Vec<isize> = self.switch_session.handles().filter(|h| fits(h)).collect();
        self.st.switch_selected = crate::switch_session::select_filtered(&self.st.switch, self.st.switch_selected, &v);
        self.st.switch = v;
        self.dirty |= topic::VIEW | topic::EDIT;
        if self.waiting(Tick::Switcher) {
            self.later(Tick::Switcher, 0);
        }
    }

    // Dragging from other programs. A real OLE gesture may hover over a live
    // app without ever reading or consuming the dragged file/text.
    fn drag_window(&self,n:usize,x:f32,y:f32)->Option<crate::drop_policy::Target> {
        let s=&self.screens[n];let (slot,place)=s.hit(&self.st,x,y)?;
        let hwnd=match &s.spot(slot,place?)?.0.act {
            Act::App(id) => {
                // The delayed OLE hover target stores only HWND and PID, not
                // the profile AUMID/proof. Do not let a same-process profile
                // replacement authorize a later restore. Ordinary apps keep
                // their existing hover behavior.
                if self.st.known_browser_profile(id) || id.starts_with("smooth:unresolved-window:") { return None; }
                self.st.windows_on(id, s.m.id).first()?.hwnd
            },
            Act::Window(h) => {
                if let Some(What::Windows(id)) = s.surface(slot).map(|p| &p.what) {
                    if self.st.known_browser_profile(id) || id.starts_with("smooth:unresolved-window:") { return None; }
                    if !self.st.windows_on(id, s.m.id).iter().any(|w| w.hwnd == *h) { return None; }
                }
                *h
            },
            _=>return None,
        };
        let listed=self.st.wins.iter().find(|w|w.hwnd==hwnd)?;
        if self.st.browser_drag_blocked(listed)
            || !wins::matches_listed_pid(hwnd, listed.pid)
            || (self.st.own_only(s.m.id) && !wins::on_monitor(hwnd, s.m.id)) { return None; }
        let pid=wins::pid(util::hwnd(hwnd));
        (pid!=0).then_some(crate::drop_policy::Target{hwnd,pid})
    }
    pub fn restore_drag_target(&mut self) {
        use crate::drop_policy::Policy;
        let Some((origin,target))=self.drag_hover.fire() else{return;};
        if self.run.hands_off || self.st.cfg.bar.drag_delay==0 || unsafe{GetAsyncKeyState(VK_LBUTTON.0 as i32)}>=0{return;}
        let (x,y)=self.pointer();
        let Some(n)=self.index(origin.win) else{return;};
        let s=&self.screens[n];
        if util::monitor_at(x,y)!=s.m.id || win::drop_at(origin.win,x-s.m.x,y-s.m.y)!=Policy::Hover{return;}
        let (x,y)=s.point(x-s.m.x,y-s.m.y);
        if self.drag_window(n,x,y)==Some(target){let _=wins::drag_restore(target.hwnd,target.pid);}
    }
    pub(crate) fn dragged(&mut self,origin:crate::drop_policy::Origin,at:Option<(i32,i32)>,policy:crate::drop_policy::Policy,intent:bool) {
        use crate::drop_policy::{Policy,Change};
        let Some((px,py))=at else {
            if self.drag_hover.leave(origin){self.cancel(Tick::DragRestore);self.after(Tick::Unhover,350);}
            return;
        };
        let Some(n)=self.index(origin.win) else{return;};
        let (x,y)=self.screens[n].point(px,py);
        let target=if policy==Policy::Hover && !self.run.hands_off && self.st.cfg.bar.drag_delay>0
            && win::drop_at(origin.win,px,py)==Policy::Hover {self.drag_window(n,x,y)} else {None};
        match self.drag_hover.observe(origin,target) {
            Change::Ignored=>return,
            Change::Changed=>{self.cancel(Tick::DragRestore);if target.is_some(){self.after(Tick::DragRestore,self.st.cfg.bar.drag_delay);}},
            Change::Same=>{},
        }
        // Only the current genuine held OLE drag may reveal the passive edge;
        // a queued event from a cancelled gesture cannot reveal anything.
        if intent && !self.run.hands_off && win::drag_interaction_enabled() {
            self.last=(self.screens[n].m.x+px,self.screens[n].m.y+py);
            self.at_the_edge(n);
        }
        if policy==Policy::Pill && self.st.cfg.home.stash && self.shown.panel.is_none()
            && win::drop_at(origin.win,px,py)==Policy::Pill {
            (self.st.tab,self.st.day)=(Tab::Stash,self.st.today());
            if let Some(r)=self.screens[n].island(Island::Pill){self.open_soft(What::Home,self.screens[n].m.id,r);}
        }
        if policy==Policy::Reject {self.after(Tick::Unhover,350);}else{self.cancel(Tick::Unhover);}
    }
    pub(crate) fn dropped(&mut self,origin:crate::drop_policy::Origin,payload:crate::drop_policy::Payload) {
        use crate::drop_policy::Payload;
        use smooth_core::stash::StashKind;
        // A queued event has exactly one live OLE origin, already destination-
        // checked before reading. Respect a user disabling Stash before delivery.
        if !self.drag_hover.claim_drop(origin){return;}
        self.cancel(Tick::DragRestore);
        if !self.st.cfg.home.stash || self.run.hands_off{return;}
        match payload {
            Payload::Files(f) if !f.is_empty()=>self.keep(StashKind::Files(f)),
            Payload::Text(t) if !t.trim().is_empty()=>self.keep(StashKind::Text(t)),
            _=>{},
        }
        self.after(Tick::Unhover,1200);
    }
    /// Asked for by a screen reader.
    pub fn asked(&mut self, h: isize, id: usize, what: Ask) {
        self.cancel_tray_loan();
        let Some((slot, place)) = crate::uia::decode(id) else { return };
        let Some(n) = self.index(h) else { return };
        if !self.screens[n].profile_inputs_ready() || matches!(slot,Slot::Bar(i) if !self.screens[n].side.shows(i)||!self.st.bar_shows(self.screens[n].m.id,i)){return;}
        if (self.screens[n].touch_workspace_blocked()||self.touch_keyboard_awaiting_editor(Some(h)))
            &&!self.screens[n].surface(slot).is_some_and(|s|matches!(s.what,What::Island(_))){return;}
        let Some((s,r))=self.screens[n].spot(slot,place).map(|(s,r)|(s.clone(),r)) else{return;};
        let actual=crate::uia::spot_key(&self.st,self.screens[n].m.id,slot,&s,self.search_menu_for(slot));
        if !s.native_tray_current(&self.st){return;}
        let role=s.navigation_role(&self.st);
        let bound_tray = matches!(slot,Slot::Bar(Island::TrayGroup(_)))
            || crate::search_identity::status_headset_spot(slot,&s);
        if !what.matches(&actual,role)||bound_tray&&actual.is_none(){return;}
        if !matches!(&what,Ask::Press(..)){self.status_focus_next=None;self.panel_merge_focus_next=None;}
        self.cancel_pending_tray_toggle();
        self.abandon_settings_resume_on_input();
        self.cancel_spotify_volume_drag();
        match (what,&s.act) {
            (Ask::Focus(_,_),_) if role.focusable()=>self.focus_on(n,slot,place),
            (Ask::Press(_,_),_) if role.pressable()=>{
                let (x,y)=if matches!(s.act,Act::Tray(_)|Act::TrayMenu(_)){r.center_point()}else{(r.x,r.bottom())};
                self.act(s.act,At{monitor:self.screens[n].m.id,slot,from:r,x,y,keyboard:true});
            }
            (Ask::Value(_,v),Act::Slide(x)) if v.is_finite()=>{
                if matches!(x,Slide::Seek(_)){self.cancel_native_seek();}
                self.slide_to(x,v);self.slide_end(x);
            }
            (Ask::Text(_,t),act)=>{
                let Some(f)=self.st.field_for_action(act) else{return;};
                if !self.custom_field_source_current(n,slot,f){return;}
                self.set_field(Some(f));
                if self.st.field_for_action(act)!=Some(f)||!self.custom_field_interaction_current(n,slot,f){return;}
                let value=t.into_string();
                if f==Field::WifiPassword && value.len()>64{smooth_platform::net::discard_wifi_password(Some(value));return;}
                let caret=value.chars().count();
                let previous=self.st.drafts.insert(f,TextBox{text:value,caret,anchor:caret,preedit:None});
                if f==Field::WifiPassword{smooth_platform::net::discard_wifi_password(previous.map(|t|t.text));}
                self.dirty|=topic::EDIT;self.edited(f);
            }
            // A queued value/text/focus request must not fall through to
            // launching whichever search result now occupies its old place.
            _ => {},
        }
    }

    /// Beside the pointer, far enough for its shadow not to change the colour being picked.
    pub fn cursor_tip(&mut self, text: String, x: i32, y: i32) {
        let id = util::monitor_at(x, y);
        let Some(s) = self.screens.iter().find(|s| s.m.id == id) else { return };
        let (ux, uy) = s.point(x - s.m.x, y - s.m.y);
        let side = if ux + 180.0 > s.ctx.w { -90.0 } else { 90.0 };
        self.shown.picker = Some(Panel { what: What::Tip(text), monitor: id, from: rect(ux + side - 20.0, uy + 10.0, 40.0, 20.0) });
        self.dirty |= topic::VIEW;
    }
}

fn discard_retiring_slide_preview(st:&mut State,s:&Slide)->u32{
    match s {
        Slide::Seek(_)=>{let _=st.seek_preview.take();topic::MEDIA},
        Slide::Setting(SettingSlider::Scale)=>{st.settings_scale=None;topic::VIEW},
        // The special paced Grab::SpotifyVolume uses its exact cancellation
        // path above. Never commit even a generic provisional value here.
        Slide::SpotifyVolume(_)=>{let _=st.spotify_volume.take();topic::MEDIA},
        _=>0,
    }
}

fn local_headset_right(slot:Slot,spot:&crate::ui::Spot,button:Button)->bool {
    button==Button::Right&&matches!(slot,Slot::Bar(Island::Status|Island::TrayGroup(_)))&&
        matches!(spot.act,Act::Tray(_))&&spot.drag.as_deref()==Some("control:headset")&&matches!(spot.alt,Act::Open(What::Menu(Menu::Bar)))
}

#[test]
fn tray_wheel_ignores_only_current_resting_master_slot_and_preserves_delta_receipt(){
    let status=What::Island(Island::Status);let pill=What::Island(Island::Pill);
    let bar=Slot::Bar(Island::Status);let mut turned=30;
    let mut spot=crate::ui::Spot{native_tray:Some(crate::app::tray_popup::RenderedTray::fixture(8)),r:Rect::default(),act:Act::Tray(1),alt:Act::Open(What::Menu(Menu::Bar)),
        label:"fixture headset".into(),detail:String::new(),role:Role::Button,glow:None,value:0.,tip:None,
        drag:Some("control:headset".into()),status:Some(StatusItem::HeadsetFallback),take:None,pic:None};
    assert_eq!(resting_master_route(Some(&status),bar,Some(&spot)),MasterWheel::IgnoreTray);
    assert_eq!(resting_master_route(Some(&status),bar,Some(&spot)).steps(&mut turned,120),Some(0));assert_eq!(turned,30);
    // A now-inert painted native tray cell is never a master-volume fallback.
    spot.native_tray=None;spot.act=Act::Tray(usize::MAX);
    assert_eq!(resting_master_route(Some(&status),bar,Some(&spot)).steps(&mut turned,-240),Some(0));assert_eq!(turned,30);
    // A normal local Bluetooth/sound control, even with a context action,
    // is not the native tray primary action. Old master fraction survives.
    spot.act=Act::Toggle(What::Quick(Quick::Bluetooth));spot.alt=Act::TrayMenu(1);
    assert_eq!(resting_master_route(Some(&status),bar,Some(&spot)).steps(&mut turned,30),Some(1));assert_eq!(turned,0);
    assert_eq!(resting_master_route(Some(&pill),Slot::Bar(Island::Pill),None).steps(&mut turned,-45),Some(0));assert_eq!(turned,-45);
    assert_eq!(resting_master_route(Some(&status),bar,None).steps(&mut turned,-15),Some(-1));assert_eq!(turned,0);
    spot.act=Act::Tray(1);
    // An inline Quick tray is a scrollable panel, not the resting Status.
    for what in [What::Quick(Quick::Tray),What::Home,What::Calendar,What::Music,What::Notebook,What::AppVolume("fixture".into(),"fixture.exe".into())]{
        assert_eq!(resting_master_route(Some(&what),bar,Some(&spot)).steps(&mut turned,120),None);assert_eq!(turned,0);
    }
    let detached=What::Island(Island::TrayGroup(3));
    assert_eq!(resting_master_route(Some(&detached),Slot::Bar(Island::TrayGroup(3)),Some(&spot)),MasterWheel::Other);
    assert_eq!(resting_master_route(None,bar,None),MasterWheel::Other);
}

#[cfg(test)]
#[test]
fn real_side_axes_keep_status_order_and_dock_reorder_independent_of_cross_axis(){
    use smooth_core::status_order::Item::{Weather,Sound,Clock};
    let rows=vec![(Weather,rect(10.,10.,76.,30.)),(Sound,rect(10.,50.,50.,30.)),(Clock,rect(10.,90.,90.,30.))];
    assert!(nonoverlapping_axis(&rows,true));assert!(!nonoverlapping_axis(&rows,false));
    let side=StatusFrame{monitor:1,island:rect(0.,0.,110.,150.),scale:1.5,vertical:true,rows:rows.clone()};
    assert_eq!(side.before(&Clock,20.,11.),Some(Some(&Weather)));
    assert_eq!(side.before(&Weather,85.,125.),Some(None));
    assert_eq!(side.before(&Weather,300.,65.),None);
    let centres:Vec<_>=rows.iter().map(|(_,r)|axis_center(*r,true)).collect();
    assert_eq!(drop_index(&centres,0,110.),2);assert_eq!(drop_index(&centres,2,15.),0);
    let r=rect(0.,0.,100.,720.);assert!(local_anchor_drop_zone_axis(r,1024.,720.,109.,350.,true));
    assert!(!local_anchor_drop_zone_axis(r,1024.,720.,113.,350.,true));assert!(!local_anchor_drop_zone_axis(r,1024.,720.,10.,720.,true));
    let r=rect(924.,0.,100.,720.);assert!(local_anchor_drop_zone_axis(r,1024.,720.,914.,350.,true));
    assert!(!local_anchor_drop_zone_axis(r,1024.,720.,911.,350.,true));
}
#[cfg(test)]
#[test]
fn legacy_headset_local_menu_does_not_require_a_native_callback(){
    let spot=crate::ui::Spot{native_tray:None,r:Rect::default(),act:Act::Tray(1),alt:Act::Open(What::Menu(Menu::Bar)),
        label:"fixture".into(),detail:String::new(),role:Role::Button,glow:None,value:0.,tip:None,
        drag:Some("control:headset".into()),status:None,take:None,pic:None};
    assert!(local_headset_right(Slot::Bar(Island::Status),&spot,Button::Right));
    assert!(local_headset_right(Slot::Bar(Island::TrayGroup(3)),&spot,Button::Right));
    assert!(!local_headset_right(Slot::Pop,&spot,Button::Right));
    assert!(!local_headset_right(Slot::Bar(Island::Status),&spot,Button::Left));
    let mut other=spot.clone();other.alt=Act::TrayMenu(1);
    assert!(!local_headset_right(Slot::Bar(Island::Status),&other,Button::Right));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EscapeEdit { Clear(Field), StopRecording, ForgetWifi, Close }

fn escape_edit(st: &State) -> EscapeEdit {
    match st.field {
        // Leaving the recorder restores the last accepted binding and
        // re-enables its normal keyboard policy, without closing Settings.
        Some(Field::CustomShortcut(_)) => EscapeEdit::StopRecording,
        Some(Field::WifiPassword) => EscapeEdit::ForgetWifi,
        Some(f @ (Field::Search | Field::SettingsSearch | Field::Filter | Field::Clips | Field::MusicFilter))
            if !st.draft(f).is_empty() => EscapeEdit::Clear(f),
        _ => EscapeEdit::Close,
    }
}

/// A global panel shortcut is local to the pointer monitor. Bare Win may
/// dismiss any hard panel on that monitor; a dedicated shortcut toggles
/// only its own panel. Over another screen, show the requested panel there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShortcutAnswer { Open, Close, Move }
fn shortcut_answer(open: Option<(&What, isize)>, wanted: &What, here: isize, any: bool) -> ShortcutAnswer {
    match open {
        Some((w, _)) if !any && w != wanted => ShortcutAnswer::Open,
        Some((_, monitor)) if monitor == here => ShortcutAnswer::Close,
        Some(_) => ShortcutAnswer::Move,
        None => ShortcutAnswer::Open,
    }
}

fn notification_shortcut(home: Option<isize>, notes: bool, here: isize) -> ShortcutAnswer {
    match home {
        Some(m) if m!=here => ShortcutAnswer::Move,
        Some(_) if notes => ShortcutAnswer::Close,
        _ => ShortcutAnswer::Open,
    }
}

fn first_tray<'a>(mut spots: impl Iterator<Item = (Place, &'a Act)>) -> Option<Place> {
    spots.find_map(|(p, a)| matches!(a, Act::Tray(_)).then_some(p))
}


#[cfg(test)]
mod tests {
    #[test]
    fn side_geometry_retirement_clears_only_pending_native_and_scale_previews(){
        use smooth_platform::media::Track;
        let look=smooth_platform::util::SystemLook{dark:true,transparency:true,animations:false,h24:true,language:smooth_core::config::Lang::En};
        let mut st=State::new(Default::default(),look);
        let at=Instant::now();let track=Track{app:"fixture".into(),title:"Synthetic track".into(),artist:"Fixture".into(),cover:None,
            playing:false,position:23.,duration:200.,at,pill_progress:None,can_next:true,can_prev:true,can_toggle:true,pill_explicit_play:None,can_seek:true,sources:1};
        st.media_source=7;st.track=Some(track.clone());st.settings_scale=Some(137);
        let saved=st.cfg.clone();
        st.preview_native_seek(7,0.5);
        assert_eq!(st.native_seek_position(st.track.as_ref().unwrap()),100.);
        assert_eq!(st.track.as_ref().unwrap().position,23.);
        assert_eq!(discard_retiring_slide_preview(&mut st,&Slide::Seek(7)),topic::MEDIA);
        assert_eq!(st.native_seek_position(st.track.as_ref().unwrap()),23.);
        assert_eq!(st.take_native_seek(7),None); // a queued old release has no target
        assert_eq!(st.settings_scale,Some(137));
        assert_eq!(discard_retiring_slide_preview(&mut st,&Slide::Setting(SettingSlider::Scale)),topic::VIEW);
        assert_eq!(st.settings_scale,None);assert_eq!(st.cfg,saved);
        st.preview_native_seek(7,0.25);
        let mut periodic=track.clone();periodic.at+=Duration::from_secs(4);periodic.position+=0.25;
        assert_eq!(st.track.as_ref(),Some(&periodic)); // existing accepted-equality branch retains the old observation
        assert!(!st.seek_preview_replaced(7,Some(&periodic)));
        assert!(st.seek_preview_current());
        assert_eq!(st.native_seek_position(st.track.as_ref().unwrap()),50.);
        assert_eq!(st.take_native_seek(7),Some(50.)); // a periodic equal refresh cannot spoil ordinary release
        st.preview_native_seek(7,0.75);
        let mut next=track;next.position=8.;next.at+=Duration::from_secs(1);
        assert!(st.seek_preview_replaced(7,Some(&next)));
        st.track=Some(next);
        assert_eq!(st.native_seek_position(st.track.as_ref().unwrap()),8.);
        assert_eq!(st.take_native_seek(7),None); // late observation never inherits preview
        st.preview_native_seek(7,0.75);st.media_source=8;
        assert_eq!(st.take_native_seek(7),None);
        assert_eq!(discard_retiring_slide_preview(&mut st,&Slide::Volume),0);
        assert_eq!(discard_retiring_slide_preview(&mut st,&Slide::Mic),0);
    }
    #[test]
    fn local_anchor_release_stays_on_the_same_taskbar_strip(){
        use super::{local_anchor_drop_zone,rect};
        let bottom=rect(0.,700.,1024.,20.);let top=rect(0.,0.,1024.,20.);
        assert!(local_anchor_drop_zone(bottom,720.,10.,710.));
        assert!(local_anchor_drop_zone(bottom,720.,10.,689.));
        assert!(!local_anchor_drop_zone(bottom,720.,10.,687.));
        assert!(!local_anchor_drop_zone(bottom,720.,1025.,710.));
        assert!(!local_anchor_drop_zone(bottom,720.,10.,720.));
        assert!(local_anchor_drop_zone(top,720.,10.,31.));
        assert!(!local_anchor_drop_zone(top,720.,10.,32.));
        assert!(!local_anchor_drop_zone(top,720.,10.,-1.));
        assert!(!local_anchor_drop_zone(top,720.,f32::NAN,1.));
    }
    use super::*;

    #[test]
    fn master_slider_enqueues_one_absolute_edit_without_toggling_stale_mute() {
        let (worker, rx) = std::sync::mpsc::channel();
        let mut sound = audio::Sound { volume: 0.7, muted: true, ..Default::default() };
        for (requested, level, muted) in [(0.3, 0.3, false), (0.001, 0.001, true),
                                           (0.0, 0.0, true), (2.0, 1.0, false)] {
            assert!(preview_master_volume(&mut sound, &worker, requested));
            assert_eq!((sound.volume, sound.muted), (level, muted));
            assert!(matches!(rx.try_recv(), Ok(audio::Cmd::Volume(value)) if value == level));
            assert!(rx.try_recv().is_err());
        }
        assert!(!preview_master_volume(&mut sound, &worker, f32::NAN));
        assert!(rx.try_recv().is_err());
        drop(rx);
        assert!(!preview_master_volume(&mut sound, &worker, 0.6));
        assert_eq!((sound.volume, sound.muted), (1.0, false));
    }

    #[test]
    fn app_slider_release_and_retirement_request_readback_not_another_edit() {
        let (worker, rx) = std::sync::mpsc::channel();
        let slider = Slide::App("fixture.exe".into());
        // Release and lost capture share the same slide-end path.
        worker.send(audio::Cmd::Session("fixture.exe".into(), 0.75)).unwrap();
        read_back_audio_slide(&slider, &worker);
        assert!(matches!(rx.try_recv(), Ok(audio::Cmd::Session(exe, v)) if exe == "fixture.exe" && v == 0.75));
        assert!(matches!(rx.try_recv(), Ok(audio::Cmd::SessionReadback(exe)) if exe == "fixture.exe"));
        assert!(rx.try_recv().is_err());
        // Display/geometry retirement should read only, without replaying
        // an old coordinate or handing its gain to any replacement app.
        let bounds = rect(0.0, 0.0, 100.0, 20.0);
        Grab::Slide(slider, bounds, false).read_back_audio_slide(&worker);
        assert!(matches!(rx.try_recv(), Ok(audio::Cmd::SessionReadback(exe)) if exe == "fixture.exe"));
        Grab::Slide(Slide::Volume, bounds, false).read_back_audio_slide(&worker);
        assert!(matches!(rx.try_recv(), Ok(audio::Cmd::VolumeReadback)));
        Grab::None.read_back_audio_slide(&worker);
        read_back_audio_slide(&Slide::Seek(1), &worker);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn mic_slider_release_and_retirement_send_only_readback() {
        let (worker, rx) = std::sync::mpsc::channel();
        worker.send(audio::Cmd::Mic(0.75)).unwrap();
        read_back_audio_slide(&Slide::Mic, &worker);
        assert!(matches!(rx.try_recv(), Ok(audio::Cmd::Mic(v)) if v == 0.75));
        assert!(matches!(rx.try_recv(), Ok(audio::Cmd::MicReadback)));
        assert!(rx.try_recv().is_err());

        let bounds = rect(0.0, 0.0, 100.0, 20.0);
        Grab::Slide(Slide::Mic, bounds, false).read_back_audio_slide(&worker);
        assert!(matches!(rx.try_recv(), Ok(audio::Cmd::MicReadback)));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn locked_layout_rejects_only_existing_drag_gestures_not_clicks_or_start() {
        let press=|slot,button,drag,status:Option<StatusItem>,take|Grab::Press{
            win:1,slot,place:Place::Body(0),label:"fixture".into(),search:None,tray:None,local_headset_menu:false,
            button,x:0.,y:0.,drag:if drag{Some("drag-key".into())}else{None},layout_origin:None,status,take,shift_click:ShiftPress::Ordinary,
        };
        let watched=[
            (press(Slot::Bar(Island::Apps),Button::Left,true,None,None),false,true,APP_DRAG),
            (press(STATUS_SLOT,Button::Left,true,None,None),false,true,APP_DRAG),
            (press(STATUS_SLOT,Button::Left,false,Some(StatusItem::Clock),None),false,true,APP_DRAG),
            (press(STATUS_SLOT,Button::Left,false,Some(StatusItem::Battery("receiver:exact".into())),None),false,false,APP_DRAG),
            (press(Slot::Bar(Island::TrayGroup(3)),Button::Left,true,None,None),false,true,APP_DRAG),
            (press(Slot::Pop,Button::Left,true,None,None),true,false,APP_DRAG),
            (press(Slot::Bar(Island::Pill),Button::Left,false,None,None),false,true,ISLAND_DRAG),
        ];
        for (g,tray,can_island,threshold) in &watched{
            assert!(!g.locked_cancel_at(false,50.,0.,*tray,*can_island));
            assert!(!g.locked_cancel_at(true,*threshold,0.,*tray,*can_island));
            assert!(g.locked_cancel_at(true,*threshold+0.1,0.,*tray,*can_island));
        }
        for (g,tray,can_island) in [
            (press(Slot::Pop,Button::Left,true,None,None),false,true), // Start pins
            (press(Slot::Pop,Button::Left,false,None,None),false,true), // real window preview
            (press(Slot::Bar(Island::Apps),Button::Right,true,None,None),false,true),
            (press(Slot::Bar(Island::Apps),Button::Middle,true,None,None),false,true),
            (press(Slot::Bar(Island::Clipboard),Button::Left,false,None,Some(3)),false,true),
            (press(Slot::Bar(Island::Pill),Button::Left,false,None,None),false,false),
            (press(Slot::Sheet,Button::Left,false,None,None),false,true),
        ]{assert!(!g.locked_cancel_at(true,100.,0.,tray,can_island));}
        // The popup changed from Tray to Start while the exact old press
        // was held; the stale tray key cannot slip into Start's drag path.
        let mut old_tray=press(Slot::Pop,Button::Left,true,None,None);
        if let Grab::Press{layout_origin,..}=&mut old_tray{*layout_origin=Some(APP_DRAG);}
        assert!(!old_tray.locked_cancel_at(true,APP_DRAG,0.,false,true));
        assert!(old_tray.locked_cancel_at(true,APP_DRAG+0.1,0.,false,true));
        assert!(!old_tray.locked_cancel_at(false,100.,0.,false,true));
        let actual_start=press(Slot::Pop,Button::Left,true,None,None);
        assert!(!actual_start.locked_cancel_at(true,100.,0.,false,true));
        // If a non-layout press has become a tray layout candidate instead,
        // the current threshold also prevents the newly reclassified drag.
        assert!(actual_start.locked_cancel_at(true,100.,0.,true,true));
        for g in [Grab::App("id".into(),1,vec!["other".into()],vec![]),Grab::IslandPress{win:1,island:Island::Apps,x:0.,y:0.},Grab::Island(Island::Apps,0.),Grab::TrayIcon{key:"tray".into(),from:None}]{
            assert!(g.locked_cancel_at(true,0.,0.,false,true));assert!(!g.locked_cancel_at(false,100.,0.,false,true));
        }
        for g in [Grab::Pin("start".into()),Grab::Window,Grab::Settings(0.,0.),Grab::DesktopPress{win:1,x:0.,y:0.,foreground:2},Grab::BookGrip(1,0.,0.,[0.;4])]{
            assert!(!g.locked_cancel_at(true,100.,0.,true,true));
        }
    }

    #[test]
    fn escape_cancels_only_shortcut_recording_without_closing_settings() {
        use smooth_core::custom_shortcuts::Action;
        let look = smooth_platform::util::SystemLook {
            dark: true, transparency: true, animations: false, h24: true,
            language: smooth_core::config::Lang::En,
        };
        let mut st = State::new(Default::default(), look);
        for action in Action::ALL {
            let field = Field::CustomShortcut(action);
            st.field = Some(field);
            assert_eq!(escape_edit(&st), EscapeEdit::StopRecording);
            // A proposed binding, including a rejected duplicate, isn't a
            // committed edit and doesn't make Escape clear the draft in place.
            st.drafts.insert(field, TextBox::new("Ctrl+Shift+F8"));
            assert_eq!(escape_edit(&st), EscapeEdit::StopRecording);
        }
        st.field = Some(Field::SettingsSearch);
        assert_eq!(escape_edit(&st), EscapeEdit::Close);
        st.drafts.insert(Field::SettingsSearch, TextBox::new("shortcut"));
        assert_eq!(escape_edit(&st), EscapeEdit::Clear(Field::SettingsSearch));
        st.field = Some(Field::WifiPassword);
        assert_eq!(escape_edit(&st), EscapeEdit::ForgetWifi);
        st.field = None;
        assert_eq!(escape_edit(&st), EscapeEdit::Close);
    }

    #[test]
    fn keyboard_shortcuts_move_the_panel_to_the_pointer_monitor_on_first_press() {
        use ShortcutAnswer::*;
        let (start, clips, quick) = (What::Start, What::Clips, What::Quick(Quick::Main));
        assert_eq!(shortcut_answer(None, &start, 2, true), Open);
        assert_eq!(shortcut_answer(Some((&start, 1)), &start, 1, true), Close);
        assert_eq!(shortcut_answer(Some((&start, 1)), &start, 2, true), Move);
        assert_eq!(shortcut_answer(Some((&clips, 1)), &start, 1, true), Close);
        assert_eq!(shortcut_answer(Some((&clips, 1)), &start, 2, true), Move);
        assert_eq!(shortcut_answer(Some((&clips, 1)), &clips, 2, false), Move);
        assert_eq!(shortcut_answer(Some((&quick, 2)), &quick, 2, false), Close);
        assert_eq!(shortcut_answer(Some((&clips, 1)), &quick, 1, false), Open);
        assert_eq!(shortcut_answer(Some((&clips, 1)), &quick, 2, false), Open);
        // A passive hover panel is excluded by the caller and treated as Open.
        assert_eq!(shortcut_answer(None, &clips, 1, false), Open);
    }

    #[test]
    fn notification_toggle_only_closes_same_monitor_notes() {
        use ShortcutAnswer::*;
        assert_eq!(notification_shortcut(None,false,1),Open);
        assert_eq!(notification_shortcut(Some(1),false,1),Open);
        assert_eq!(notification_shortcut(Some(1),true,1),Close);
        assert_eq!(notification_shortcut(Some(1),false,2),Move);
        assert_eq!(notification_shortcut(Some(1),true,2),Move);
    }

    #[test]
    fn win_b_skips_controls_and_hidden_icons() {
        let controls = [(Place::Chrome(0), &Act::Wifi(true))];
        assert_eq!(first_tray(controls.into_iter()), None);
        let icons = [(Place::Chrome(1), &Act::Tray(3)), (Place::Chrome(2), &Act::Tray(6))];
        assert_eq!(first_tray(controls.into_iter().chain(icons)), Some(Place::Chrome(1)));
    }


}
