//! Observe a *native* menu after a successful explicit click on a visible
//! native tray group item or legacy WirelessBattery headset badge. Pending
//! evidence is non-blocking; only a proven popup can suppress the ordinary
//! raise on the exact clicked monitor.
use super::{App, Tick};
use crate::{acts::At, overlay::{Overlay, Slot}, state::{Act, Quick, State, What}, views::bar::{self, BarTraySource}};
use smooth_core::{config::Island, tray_menu::{PopupWatch, PopupDecision}};
use smooth_platform::{tray, wins};
use std::time::{Duration,Instant};
use crate::win;


/// Identity recorded at the actual render, never reconstructed from a stale
/// row index after a receiver update. A missing stable *pin key* is not a
/// missing native registration: the Quick tray can still dispatch that icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RenderedTray {
    index: usize, generation: u64, registration: u64, window: isize,
    uid: u32, pid: u32, callback: tray::CallbackIdentity,
}
impl RenderedTray {
    #[cfg(test)]
    pub(crate) fn fixture(registration:u64)->Self {Self{index:1,generation:2,registration,window:4,uid:5,pid:6,callback:tray::CallbackIdentity{message:1234,version:4}}}
    pub(crate) fn capture(st: &State, index: usize) -> Option<Self> {
        let icon=st.tray.get(index)?;
        let registration=icon.registration_id();
        let pid=tray::owner_pid(icon);
        if registration==0 || pid==0 || icon.callback_identity().message==0 {return None;}
        Some(Self {index,generation:st.tray_access_generation,registration,window:icon.hwnd,
            uid:icon.uid,pid,callback:icon.callback_identity()})
    }
    pub(crate) fn generation(self)->u64 {self.generation}
    /// A cheap comparison for published geometry and accessibility. Native
    /// process/thread proof is repeated only at actual activation/dispatch.
    pub(crate) fn snapshot_current(self,st:&State,index:usize)->bool {
        self.index==index && Self::capture(st,index)==Some(self)
    }
    pub(crate) fn current(self, st:&State,index:usize)->bool {
        self.snapshot_current(st,index) &&
            st.tray.get(index).is_some_and(|icon|tray::registration(icon)==Some(self.registration))
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ClickKey {
    monitor: isize, input: isize, slot: Slot, generation: u64,
    index: usize, registration: u64, key: Option<String>, window: isize, uid: u32, pid: u32, callback: tray::CallbackIdentity,
    bar_source: Option<BarTraySource>,
    headset_path: Option<String>,
}

impl ClickKey {
    pub(crate) fn headset_target(&self) -> Option<(u32, &str)> {
        self.headset_path.as_deref().map(|path| (self.pid, path))
    }
    fn rendered(&self)->RenderedTray {RenderedTray{index:self.index,generation:self.generation,registration:self.registration,window:self.window,uid:self.uid,pid:self.pid,callback:self.callback}}
    pub(crate) fn owner_pid(&self)->u32 {self.pid}
    pub(crate) fn monitor(&self)->isize {self.monitor}
    pub(crate) fn input(&self)->isize {self.input}
    pub(crate) fn current_icon<'a>(&self,st:&'a State)->Option<&'a tray::Icon> {
        if st.tray_access_generation!=self.generation || st.tray_keys.get(self.index)!=self.key.as_ref() {return None;}
        let i=st.tray.get(self.index)?;
        (i.hwnd==self.window && i.uid==self.uid && tray::owner_pid(i)==self.pid && i.callback_identity()==self.callback &&
            tray::registration(i)==Some(self.registration)).then_some(i)
    }
}

/// A first callback only earns a receipt after actual foreground proof.
/// A subsequent same-registration click may use the app's own native
/// action first, then one ordinary minimize if its exact window remains.
const TOGGLE_OPEN_LIMIT:Duration=Duration::from_secs(4);
const TOGGLE_FALLBACK_LIMIT:Duration=Duration::from_secs(1);
const TOGGLE_CLOSE_DELAY:Duration=Duration::from_millis(220);
const TOGGLE_CLOSE_LIMIT:Duration=Duration::from_millis(650);
pub(crate) struct ToggleIntent {
    key:ClickKey,owner:tray::PopupOwner,stamp:u32,
    borrow:Option<(isize,wins::TrayReturn)>,target:Option<wins::TrayWindow>,
}
impl ToggleIntent{
    pub(crate) fn repeated(&self)->bool{self.target.is_some()}
}
pub(crate) enum TrayToggle {
    Opening(ToggleIntent,Instant),
    /// A denied native first click has a separately authorized exact normal
    /// focus request. Only its actual successful completion may arm it.
    OpeningFallback{key:ClickKey,owner:tray::PopupOwner,stamp:u32,target:wins::TrayWindow,began:Instant},
    Open{key:ClickKey,owner:tray::PopupOwner,target:wins::TrayWindow},
    Closing(ToggleIntent,Instant),
}
pub(crate) fn native_repeat_click(again:bool,confirmed:bool)->tray::Click{
    if again&&!confirmed{tray::Click::Double}else{tray::Click::Left}
}
pub(crate) fn repeated_denied_action(confirmed:bool,click:tray::Click,no_delivery:bool)->bool{
    confirmed&&click==tray::Click::Left&&no_delivery
}
fn toggle_deadline(scope:bool,same_input:bool,elapsed:Duration,limit:Duration)->bool{
    scope&&same_input&&elapsed<limit
}

/// A real inline Quick tray is a panel, even if it occupies the Status
/// island's slot. Neither its left nor right click is a resting-bar gesture.
fn inline_quick_surface(slot: Slot, what: &What, matching_panel: bool, floating: bool) -> bool {
    slot == Slot::Bar(Island::Status) && *what == What::Quick(Quick::Tray) && matching_panel && !floating
}

/// At dispatch, require the exact rendered rectangle returned by the input
/// or accessibility path. After dispatch, a re-layout may move the same
/// live control, but a replaced surface/command/marker cannot keep the lease.
fn rendered_bar_source(st: &State, screen: &Overlay, slot: Slot, idx: usize, from: Option<smooth_core::Rect>) -> Option<BarTraySource> {
    let Slot::Bar(island) = slot else { return None; };
    let surface = screen.surface(slot)?;
    if !screen.profile_inputs_ready() || !st.bar_shows(screen.m.id,island) || !screen.side.shows(island) || surface.what != What::Island(island) { return None; }
    surface.page.order().into_iter().find_map(|place| {
        let (spot, r) = screen.spot(slot, place)?;
        if from.is_some_and(|expected| expected != r) || !surface.rect.contains(r.cx(),r.cy()) ||
            !matches!(spot.act, Act::Tray(n) if n == idx) || !spot.native_tray_current(st) {
            return None;
        }
        bar::tray_source(st, island, idx, spot.drag.as_deref())
    })
}

/// A short-lived foreground opportunity after Windows accepted the complete
/// callback and granted the exact owner foreground eligibility. No focus is
/// sent to the owner; it must open its own window. Never activate an unrelated
/// process or restore a previous game after another user input/focus change.
const HANDOFF_LIMIT:Duration=Duration::from_millis(900);
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum HandoffDecision {Wait,Return,Forget}
fn handoff_decision(holder:bool,scope:bool,same_input:bool,owner:bool,elapsed:Duration)->HandoffDecision {
    if !holder || !scope || !same_input {HandoffDecision::Forget}
    else if !owner || elapsed>=HANDOFF_LIMIT {HandoffDecision::Return}
    else {HandoffDecision::Wait}
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) struct TrayBorrow {pub previous:wins::TrayReturn,pub down:win::NativeTrayDown,pub stamp:u32,pub released:bool}
impl TrayBorrow {
    pub(crate) fn new(previous:wins::TrayReturn,down:win::NativeTrayDown)->Self{Self{previous,down,stamp:down.stamp,released:false}}
    pub(crate) fn finish(self){if self.released{self.previous.return_if_owned(self.down.input,self.stamp);}}
}
/// A new unrelated scene or focus intent must not inherit the short loan.
fn loan_scene(quick:bool,monitor:isize,panel:Option<(&What,isize)>,menu:bool,competing:bool)->bool {
    !menu&&!competing&&panel.is_none_or(|(w,m)|quick&&m==monitor&&*w==What::Quick(Quick::Tray))
}
fn verified_release(down:Option<win::NativeTrayDown>,up:Option<win::NativeTrayUp>,rendered:Option<RenderedTray>,stamp:Option<u32>)->Option<win::NativeTrayUp>{
    up.filter(|p|Some(p.down)==down&&Some(p.down.rendered)==rendered&&stamp==Some(p.stamp))
}
pub(crate) struct TrayHandoff {
    key:ClickKey, owner:tray::PopupOwner, previous:wins::TrayReturn,
    input_stamp:u32, began:Instant,
}
impl TrayHandoff {
    pub(crate) fn input(&self)->isize {self.key.input}
}

pub(crate) struct BarPopup {
    key: ClickKey,
    pub(crate) owner: tray::PopupOwner,
    watch: PopupWatch,
    started: Instant,
}

impl App {
    /// Reprove the exact Quick tray/monitor and rendered rectangle. A
    /// floating fallback may be used even when the shared preference is inline.
    fn quick_tray_spot(&self, idx:usize, at:At)->bool {
        let Some(screen)=self.screen(at.monitor).filter(|s|s.profile_inputs_ready()) else {return false;};
        let Some(surface)=screen.surface(at.slot) else {return false;};
        let matching_panel=self.shown.panel.as_ref().is_some_and(|p|p.monitor==at.monitor&&p.what==What::Quick(Quick::Tray));
        if !matching_panel || surface.what!=What::Quick(Quick::Tray) || self.shown.menu.is_some(){return false;}
        if at.slot!=Slot::Pop && !(screen.side.shows(Island::Status) && self.st.bar_shows(at.monitor,Island::Status) &&
            inline_quick_surface(at.slot,&surface.what,matching_panel,self.st.cfg.bar.floating_panels)){return false;}
        surface.page.order().into_iter().any(|place|screen.spot(at.slot,place).is_some_and(|(spot,r)|
            r==at.from && surface.rect.contains(r.cx(),r.cy()) && matches!(spot.act,Act::Tray(n) if n==idx) && matches!(spot.alt,Act::TrayMenu(n) if n==idx) &&
            spot.native_tray_current(&self.st)))
    }

    /// Reuse the exact current registration after a deliberately closed
    /// Quick tray. Never require a retired Quick spot to reappear.
    pub(crate) fn tray_fallback_icon<'a>(&'a self,key:&ClickKey)->Option<&'a tray::Icon> {
        if !self.visible || self.run.hands_off || self.run.trial || !win::display_inputs_current() ||
            self.st.display_profiles.pending() || !self.screen(key.monitor).is_some_and(|s|s.input==key.input&&s.profile_inputs_ready()){return None;}
        if let Some(source)=key.bar_source {
            let screen=self.screen(key.monitor)?;
            if rendered_bar_source(&self.st,screen,key.slot,key.index,None)!=Some(source){return None;}
        }
        key.current_icon(&self.st)
    }
    pub(crate) fn tray_release_stamp(&self,key:&ClickKey,at:At,c:tray::Click)->Option<u32>{
        if at.keyboard{return None;}
        let up=self.tray_release?;
        let button=if c==tray::Click::Right{win::Button::Right}else{win::Button::Left};
        (up.down.input==key.input&&up.down.button==button&&up.down.rendered==key.rendered()&&
            win::last_input_stamp()==Some(up.stamp)&&wins::foreground()==up.foreground).then_some(up.stamp)
    }
    pub(crate) fn tray_borrow(&self,key:&ClickKey)->Option<(isize,wins::TrayReturn)> {
        let p=self.click_tray_activation?;
        let up=self.tray_release?;
        (p.released&&p.down==up.down&&p.stamp==up.stamp&&p.down.input==key.input&&p.down.rendered==key.rendered()&&
            up.foreground==key.input&&wins::foreground()==key.input&&p.previous.current()&&win::last_input_stamp()==Some(up.stamp)&&
            win::display_inputs_current()&&!self.st.display_profiles.pending()).then_some((key.input,p.previous))
    }
    pub(crate) fn bind_tray_release(&mut self,down:Option<win::NativeTrayDown>,up:Option<win::NativeTrayUp>,rendered:Option<RenderedTray>) {
        self.tray_release=verified_release(down,up,rendered,win::last_input_stamp());
        if let (Some(b),Some(up))=(&mut self.click_tray_activation,self.tray_release){if b.down==up.down&&up.foreground==b.down.input&&wins::foreground()==b.down.input{b.stamp=up.stamp;b.released=true;}}
    }
    pub(crate) fn clear_tray_release(&mut self){self.tray_release=None;}
    fn tray_loan_scene(&self,key:&ClickKey)->bool {
        loan_scene(key.bar_source.is_none(),key.monitor,self.shown.panel.as_ref().map(|p|(&p.what,p.monitor)),
            self.shown.menu.is_some(),self.focus_request.is_some()||self.passing.is_some())
    }
    pub(crate) fn begin_tray_handoff(&mut self,key:&ClickKey,owner:tray::PopupOwner,input_stamp:Option<u32>) {
        let Some((_,proof))=self.tray_borrow(key) else{return;};
        let Some(input_stamp)=input_stamp.filter(|t|win::last_input_stamp()==Some(*t))else{return;};
        if !self.tray_loan_scene(key)||self.tray_fallback_icon(key).and_then(tray::popup_owner).as_ref()!=Some(&owner){return;}
        self.accept_click_activation();
        self.tray_handoff=Some(TrayHandoff {key:key.clone(),owner,previous:proof,input_stamp,began:Instant::now()});
        self.after(Tick::TrayHandoff,40);
    }
    pub(crate) fn cancel_tray_handoff(&mut self) {
        self.tray_handoff=None;self.cancel(Tick::TrayHandoff);
    }
    /// A tray borrow never stores its old HWND in the general `before`.
    /// Any newer unrelated intent drops this separate loan, not generic focus.
    pub(crate) fn cancel_tray_loan(&mut self){
        self.click_tray_activation=None;self.tray_release=None;self.cancel_tray_handoff();
    }
    pub(crate) fn tray_handoff_input(&mut self)->Option<isize> {
        let p=self.tray_handoff.take()?;
        let holder=wins::foreground()==p.key.input;
        let scope=self.visible&&!self.run.hands_off&&!self.run.trial&&win::display_inputs_current()&&!self.st.display_profiles.pending()&&
            self.tray_loan_scene(&p.key)&&self.screen(p.key.monitor).is_some_and(|s|s.input==p.key.input&&s.profile_inputs_ready());
        let same_input=win::last_input_stamp()==Some(p.input_stamp);
        let owner=self.tray_fallback_icon(&p.key).and_then(tray::popup_owner).as_ref()==Some(&p.owner);
        match handoff_decision(holder,scope,same_input,owner,p.began.elapsed()) {
            HandoffDecision::Wait=>{let input=p.key.input;self.tray_handoff=Some(p);self.after(Tick::TrayHandoff,40);Some(input)}
            HandoffDecision::Return=>{self.cancel(Tick::TrayHandoff);p.previous.return_if_owned(p.key.input,p.input_stamp);self.active=self.has_keyboard();None}
            HandoffDecision::Forget=>{self.cancel(Tick::TrayHandoff);None}
        }
    }
    /// Only an independently current, hardware-classified down on the exact
    /// same native registration can inherit the previous physical loan.
    pub(crate) fn before_tray_pointer(&mut self,h:isize,button:win::Button,x:i32,y:i32,down:Option<win::NativeTrayDown>) {
        self.tray_release=None;
        let key=(|| {
            let down=down?;
            let screen=self.screens.iter().find(|s|s.input==h)?;
            let (x,y)=screen.point(x,y);
            let (slot,Some(place))=screen.hit(&self.st,x,y)? else{return None;};
            let (spot,from)=screen.spot(slot,place)?;
            let Act::Tray(i)=spot.act else{return None;};
            if down.input!=h||down.button!=button||spot.native_tray!=Some(down.rendered){return None;}
            if button!=win::Button::Left && !(button==win::Button::Right && !win::held(windows::Win32::UI::Input::KeyboardAndMouse::VK_SHIFT) && matches!(spot.alt,Act::TrayMenu(n) if n==i)){return None;}
            self.tray_click_key(i,At{monitor:screen.m.id,slot,from,x,y,keyboard:false})
        })();
        // A WndProc borrow immediately precedes its own exact Press event;
        // never reinterpret a later/mismatched press as that physical click.
        if !self.click_tray_activation.is_some_and(|p|Some(p.down)==down&&key.as_ref().is_some_and(|k|k.rendered()==p.down.rendered)){
            self.click_tray_activation=None;
        }
        if let Some(p)=self.tray_handoff.take(){
            self.cancel(Tick::TrayHandoff);
            if let Some(down)=down.filter(|d|key.as_ref()==Some(&p.key)&&d.input==p.key.input&&d.rendered==p.key.rendered()){
                if p.began.elapsed()<HANDOFF_LIMIT && wins::foreground()==p.key.input && self.tray_loan_scene(&p.key)&&
                    self.tray_fallback_icon(&p.key).and_then(tray::popup_owner).as_ref()==Some(&p.owner)&&p.previous.current(){
                    self.click_tray_activation=Some(TrayBorrow::new(p.previous,down));self.before=0;
                }
            }
        }
    }

    pub(crate) fn clear_tray_toggle(&mut self){
        self.last_tray_open=None;
        self.cancel(Tick::TrayToggle);
    }
    /// New actual focus/panel/input intent retires deferred operations.
    /// A confirmed open receipt is only evidence, never a delayed action.
    pub(crate) fn cancel_pending_tray_toggle(&mut self){
        if matches!(&self.last_tray_open,Some(TrayToggle::Opening(..)|TrayToggle::OpeningFallback{..}|TrayToggle::Closing(..))){
            self.clear_tray_toggle();
        }
    }
    pub(crate) fn begin_denied_tray_open(&mut self,key:&ClickKey,owner:tray::PopupOwner,stamp:u32,target:&wins::TrayWindow){
        if !self.st.cfg.bar.tray_toggle{return;}
        self.last_tray_open=Some(TrayToggle::OpeningFallback{key:key.clone(),owner,stamp,target:target.clone(),began:Instant::now()});
        self.after(Tick::TrayToggle,TOGGLE_FALLBACK_LIMIT.as_millis()as u64);
    }
    /// Take only the first denied-open receipt for this exact focus lease.
    /// This lets its deliberate Quick close retire every competing intent
    /// without losing the one already proven completion.
    pub(crate) fn take_denied_tray_open(&mut self,key:&ClickKey,owner:&tray::PopupOwner,stamp:u32,target:&wins::TrayWindow)->bool{
        let matching=matches!(&self.last_tray_open,Some(TrayToggle::OpeningFallback{
            key:prior,owner:previous,stamp:input,target:window,began
        }) if prior==key&&previous==owner&&*input==stamp&&window==target&&began.elapsed()<TOGGLE_FALLBACK_LIMIT);
        if matching{self.clear_tray_toggle();}
        matching
    }
    pub(crate) fn confirm_denied_tray_open(&mut self,key:&ClickKey,owner:&tray::PopupOwner,stamp:u32,target:&wins::TrayWindow){
        if !self.st.cfg.bar.tray_toggle||!self.display_focus_current()||!self.tray_loan_scene(key){return;}
        let Some(icon)=self.tray_fallback_icon(key)else{return;};
        if tray::popup_owner(icon).as_ref()==Some(owner)&&tray::popup_sample(icon,owner)==smooth_core::tray_menu::PopupSample::Idle
            &&target.focused()&&win::last_input_stamp()==Some(stamp){
            self.last_tray_open=Some(TrayToggle::Open{key:key.clone(),owner:*owner,target:target.clone()});
        }
    }

    /// Capture the second click's actual native provenance before dispatch
    /// can borrow/release foreground. Quick icons need no persisted pin ID.
    pub(crate) fn tray_toggle_intent(&mut self,key:&ClickKey,at:At)->Option<ToggleIntent>{
        let old=self.last_tray_open.take();self.cancel(Tick::TrayToggle);
        if !self.st.cfg.bar.tray_toggle||self.run.hands_off||self.run.trial{return None;}
        let stamp=self.tray_release_stamp(key,at,tray::Click::Left)?;
        let icon=key.current_icon(&self.st)?;
        let owner=tray::popup_owner(icon)?;
        if owner.pid()==std::process::id()||wins::is_shell(owner.pid()){return None;}
        let borrow=self.tray_borrow(key);
        let target=match old{
            Some(TrayToggle::Open{key:previous,owner:prior,target}) if previous==*key&&prior==owner=>
                target.reprove_toggle(icon,&owner,stamp,borrow),
            _=>None,
        };
        Some(ToggleIntent{key:key.clone(),owner,stamp,borrow,target})
    }
    pub(crate) fn finish_tray_toggle(&mut self,intent:Option<ToggleIntent>,accepted:bool){
        if let Some(intent)=intent.filter(|_|accepted&&self.st.cfg.bar.tray_toggle){
            let now=Instant::now();
            if intent.repeated(){
                self.last_tray_open=Some(TrayToggle::Closing(intent,now));
                self.at(Tick::TrayToggle,now+TOGGLE_CLOSE_DELAY);
            }else{
                self.last_tray_open=Some(TrayToggle::Opening(intent,now));
                self.tick_tray_toggle();
            }
        }
    }
    pub(crate) fn tick_tray_toggle(&mut self){
        let Some(state)=self.last_tray_open.take()else{return;};
        let (intent,began,closing)=match state{
            TrayToggle::Opening(intent,began)=>(intent,began,false),
            TrayToggle::Closing(intent,began)=>(intent,began,true),
            // Existing exact denied-open focus request owns completion; any
            // untouched marker expires instead of polling another target.
            TrayToggle::OpeningFallback{..}=>return,
            held@TrayToggle::Open{..}=>{self.last_tray_open=Some(held);return;},
        };
        let limit=if closing{TOGGLE_CLOSE_LIMIT}else{TOGGLE_OPEN_LIMIT};
        let scene=self.tray_loan_scene(&intent.key);
        let scope=self.st.cfg.bar.tray_toggle&&self.display_focus_current()&&self.visible&&!self.run.hands_off&&!self.run.trial&&scene;
        if !toggle_deadline(scope,win::last_input_stamp()==Some(intent.stamp),began.elapsed(),limit){return;}
        let Some(icon)=self.tray_fallback_icon(&intent.key) else{return;};
        if tray::popup_owner(icon).as_ref()!=Some(&intent.owner){return;}
        if closing{
            // The application's native left action may already have hidden
            // or minimized it. Only a still-active exact target may fall back.
            if let Some(target)=&intent.target{
                let _=target.minimize_tray_toggle(icon,&intent.owner,intent.stamp,intent.borrow);
            }
            return;
        }
        if tray::popup_sample(icon,&intent.owner)==smooth_core::tray_menu::PopupSample::Idle{
            if let Some(target)=wins::TrayWindow::from_tray_foreground(icon,&intent.owner){
                // Native owner/window metadata may take time. A newer input
                // cannot retrospectively confirm this earlier click.
                if tray::popup_owner(icon).as_ref()==Some(&intent.owner)&&target.focused()&&
                    win::last_input_stamp()==Some(intent.stamp)&&began.elapsed()<TOGGLE_OPEN_LIMIT{
                    self.last_tray_open=Some(TrayToggle::Open{key:intent.key,owner:intent.owner,target});
                }
                return;
            }
        }
        self.last_tray_open=Some(TrayToggle::Opening(intent,began));
        self.after(Tick::TrayToggle,50);
    }

    pub(crate) fn tray_dispatch_allowed(&self, idx:usize, at:At, key:Option<&ClickKey>)->bool {
        key.is_some_and(|k|k.index==idx&&k.monitor==at.monitor&&k.slot==at.slot&&k.current_icon(&self.st).is_some())
    }

    /// A double click is the same icon, surface and generation, not an index
    /// that might now point to a different icon. All raw tray actions must
    /// have a real rendered source, including Quick icons without pin keys.
    pub(crate) fn tray_click_key(&self,idx:usize,at:At)->Option<ClickKey> {
        let icon=self.st.tray.get(idx)?;
        let key=self.st.tray_keys.get(idx).cloned();
        let screen=self.screen(at.monitor).filter(|s|s.profile_inputs_ready())?;
        let pid=tray::owner_pid(icon);
        let registration=tray::registration(icon)?;
        if pid==0 || self.shown.menu.is_some(){return None;}
        let bar_source=if self.quick_tray_spot(idx,at){None}else{
            let key=key.as_ref()?;
            if self.st.tray_keys.index(key)!=Some(idx){return None;}
            Some(rendered_bar_source(&self.st,screen,at.slot,idx,Some(at.from))?)
        };
        let headset_path=if matches!(bar_source,Some(BarTraySource::Headset(_))){
            let path=self.st.tray_paths.get(idx)?;
            if !tray::wireless_callback_matches(icon,pid,path){return None;}
            Some(path.clone())
        }else{None};
        Some(ClickKey {monitor:at.monitor,input:screen.input,slot:at.slot,generation:self.st.tray_access_generation,index:idx,
            registration,key,window:icon.hwnd,uid:icon.uid,pid,callback:icon.callback_identity(),bar_source,headset_path})
    }

    fn popup_scope(&self, key: &ClickKey) -> Option<&tray::Icon> {
        if !self.visible || self.run.hands_off || self.run.trial || self.shown.panel.is_some() || self.shown.menu.is_some()
            || self.st.tray_access_generation != key.generation { return None; }
        let expected = key.bar_source?;
        let screen = self.screen(key.monitor)?;
        let idx = self.st.tray_keys.index(key.key.as_ref()?)?;
        if screen.input != key.input || rendered_bar_source(&self.st, screen, key.slot, idx, None) != Some(expected) { return None; }
        let icon = key.current_icon(&self.st)?;
        if let BarTraySource::Headset(_) = expected {
            let (pid, path) = key.headset_target()?;
            if self.st.tray_paths.get(idx).is_none_or(|current| !current.eq_ignore_ascii_case(path))
                || !tray::wireless_callback_matches(icon, pid, path) { return None; }
        }
        (icon.hwnd == key.window && icon.uid == key.uid && tray::owner_pid(icon) == key.pid
            && icon.callback_identity() == key.callback).then_some(icon)
    }

    pub(crate) fn prepare_bar_popup(&mut self, idx: usize, at: At) -> Option<BarPopup> {
        self.clear_bar_popup();
        let key = self.tray_click_key(idx, at)?;
        if key.pid == std::process::id() || wins::is_shell(key.pid) { return None; }
        let icon = self.popup_scope(&key)?;
        let owner = tray::popup_owner(icon)?;
        let watch = PopupWatch::begin(tray::popup_sample(icon, &owner))?;
        Some(BarPopup { key, owner, watch, started: Instant::now() })
    }

    pub(crate) fn observe_bar_popup(&mut self, proof: Option<BarPopup>, sent: bool) {
        self.bar_popup = if sent { proof } else { None };
        if self.bar_popup.is_some() { self.tray_popup_input(); }
    }

    pub(crate) fn clear_bar_popup(&mut self) {
        self.bar_popup = None;
        self.cancel(Tick::TrayPopup);
    }

    /// Check fresh native state synchronously before every affected raise.
    /// No cached suppression, no lowering, no hiding or foreground requests.
    pub(crate) fn tray_popup_input(&mut self) -> Option<isize> {
        let mut popup = self.bar_popup.take()?;
        let sample = self.popup_scope(&popup.key).map(|i| tray::popup_sample(i, &popup.owner));
        let decision = popup.watch.observe(sample.is_some(), popup.started.elapsed(),
            sample.unwrap_or(smooth_core::tray_menu::PopupSample::Unavailable));
        match decision {
            PopupDecision::Stop => { self.cancel(Tick::TrayPopup); None }
            PopupDecision::Pending => {
                self.bar_popup = Some(popup);
                self.after(Tick::TrayPopup, 50);
                None
            }
            PopupDecision::SuppressRaise => {
                let input = popup.key.input;
                self.bar_popup = Some(popup);
                self.after(Tick::TrayPopup, 200);
                Some(input)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inline_quick_tray_is_not_the_resting_status_bar() {
        let slot = Slot::Bar(Island::Status);
        let tray = What::Quick(Quick::Tray);
        assert!(inline_quick_surface(slot, &tray, true, false));
        assert!(!inline_quick_surface(slot, &tray, false, false));
        assert!(!inline_quick_surface(slot, &tray, true, true));
        assert!(!inline_quick_surface(slot, &What::Island(Island::Status), true, false));
        assert!(!inline_quick_surface(slot, &What::Quick(Quick::Main), true, false));
        assert!(!inline_quick_surface(Slot::Bar(Island::TrayGroup(3)), &tray, true, false));
        assert!(!inline_quick_surface(Slot::Pop, &tray, true, false));
    }
    #[test]
    fn double_click_cannot_cross_icon_group_monitor_or_generation() {
        let old = ClickKey { monitor: 1, input: 2, slot: Slot::Bar(Island::TrayGroup(3)),
            generation: 4, index:0, registration:11, key: Some("guid:1".into()), window: 5, uid: 6, pid: 7,
            callback: tray::CallbackIdentity { message: 1234, version: 3 },
            bar_source: Some(BarTraySource::NativeGroup(3)), headset_path: None };
        assert_eq!(old.bar_source, Some(BarTraySource::NativeGroup(3)));
        assert!(old == old.clone());
        for changed in [
            ClickKey { monitor: 9, ..old.clone() },
            ClickKey { input: 9, ..old.clone() },
            ClickKey { slot: Slot::Bar(Island::TrayGroup(9)), ..old.clone() },
            ClickKey { generation: 9, ..old.clone() },
            ClickKey { key: Some("guid:2".into()), ..old.clone() },
            ClickKey { registration:12, ..old.clone() },
            ClickKey { index:1, ..old.clone() },
            ClickKey { key:None, ..old.clone() },
            ClickKey { window: 9, ..old.clone() },
            ClickKey { uid: 9, ..old.clone() },
            ClickKey { pid: 9, ..old.clone() },
            ClickKey { callback: tray::CallbackIdentity { message: 1234, version: 4 }, ..old.clone() },
            ClickKey { callback: tray::CallbackIdentity { message: 5678, version: 3 }, ..old.clone() },
            ClickKey { bar_source: Some(BarTraySource::Headset(Island::TrayGroup(3))), ..old.clone() },
            ClickKey { bar_source: Some(BarTraySource::Headset(Island::Status)), ..old.clone() },
            ClickKey { bar_source: None, slot: Slot::Pop, ..old.clone() },
            ClickKey { headset_path: Some(r"C:\Other\WirelessBattery.exe".into()), ..old.clone() },
        ] { assert!(old != changed); }
    }
}

#[cfg(test)]
#[test]
fn tray_toggle_preserves_native_double_until_first_open_is_proven(){
    assert!(matches!(native_repeat_click(false,false),tray::Click::Left));
    assert!(matches!(native_repeat_click(true,false),tray::Click::Double));
    assert!(matches!(native_repeat_click(true,true),tray::Click::Left));
    assert!(matches!(native_repeat_click(false,true),tray::Click::Left));
    assert!(repeated_denied_action(true,tray::Click::Left,true));
    assert!(!repeated_denied_action(true,tray::Click::Left,false)); // partial/unknown delivery
    assert!(!repeated_denied_action(false,tray::Click::Left,true)); // first denied keeps open fallback
    assert!(!repeated_denied_action(true,tray::Click::Double,true));
    let now=Duration::from_millis(220);
    assert!(toggle_deadline(true,true,now,TOGGLE_CLOSE_LIMIT));
    assert!(!toggle_deadline(false,true,now,TOGGLE_CLOSE_LIMIT)); // target/surface retired or toggle off
    assert!(!toggle_deadline(true,false,now,TOGGLE_CLOSE_LIMIT)); // newer user input
    assert!(!toggle_deadline(true,true,TOGGLE_CLOSE_LIMIT,TOGGLE_CLOSE_LIMIT));
    assert!(toggle_deadline(true,true,now,TOGGLE_OPEN_LIMIT));
    assert!(!toggle_deadline(true,true,TOGGLE_OPEN_LIMIT,TOGGLE_OPEN_LIMIT));
    assert!(!toggle_deadline(true,true,TOGGLE_FALLBACK_LIMIT,TOGGLE_FALLBACK_LIMIT));
}

#[cfg(test)]
#[test]
fn tray_handoff_waits_only_for_current_own_holder_and_unchanged_input() {
    use HandoffDecision::*;
    let short=Duration::from_millis(40);
    assert_eq!(handoff_decision(true,true,true,true,short),Wait);
    assert_eq!(handoff_decision(true,true,true,true,HANDOFF_LIMIT),Return);
    assert_eq!(handoff_decision(true,true,true,false,short),Return);
    for (holder,scope,same) in [(false,true,true),(true,false,true),(true,true,false)] {
        assert_eq!(handoff_decision(holder,scope,same,true,HANDOFF_LIMIT),Forget);
    }
}

#[cfg(test)]
#[test]
fn rendered_tray_proof_distinguishes_same_position_and_reannounced_registration() {
    let p=RenderedTray {index:1,generation:2,registration:3,window:4,uid:5,pid:6,callback:tray::CallbackIdentity{message:1234,version:4}};
    // Pin key is deliberately not a member: unknown pin identities may use a proven native registration.
    assert_eq!(p,p);
    for q in [RenderedTray{index:9,..p},RenderedTray{generation:9,..p},RenderedTray{registration:9,..p},
        RenderedTray{window:9,..p},RenderedTray{uid:9,..p},RenderedTray{pid:9,..p},
        RenderedTray{callback:tray::CallbackIdentity{message:1234,version:3},..p}] { assert_ne!(p,q); }
}

#[cfg(test)]
#[test]
fn tray_loan_cannot_restore_over_new_unrelated_panel_or_focus_intent(){
    let q=What::Quick(Quick::Tray);let other=What::Settings(crate::state::Page::General);
    assert!(loan_scene(true,1,Some((&q,1)),false,false));
    assert!(loan_scene(true,1,None,false,false)); // intended Quick close
    assert!(!loan_scene(true,1,Some((&q,2)),false,false));
    assert!(!loan_scene(true,1,Some((&other,1)),false,false));
    assert!(!loan_scene(false,1,Some((&q,1)),false,false));
    assert!(!loan_scene(true,1,None,true,false));
    assert!(!loan_scene(true,1,None,false,true));
}

#[cfg(test)]
#[test]
fn queued_same_position_release_needs_original_down_serial_and_latest_stamp(){
    let rendered=RenderedTray::fixture(8);
    let down=win::NativeTrayDown{serial:9,input:10,button:win::Button::Left,rendered,stamp:500};
    let up=win::NativeTrayUp{down,stamp:520,foreground:10};
    assert_eq!(verified_release(Some(down),Some(up),Some(rendered),Some(520)),Some(up));
    assert!(verified_release(Some(win::NativeTrayDown{serial:10,..down}),Some(up),Some(rendered),Some(520)).is_none());
    assert!(verified_release(Some(down),Some(up),Some(RenderedTray::fixture(9)),Some(520)).is_none());
    assert!(verified_release(Some(down),Some(up),Some(rendered),Some(521)).is_none());
    assert!(verified_release(Some(down),None,Some(rendered),Some(520)).is_none());
}
