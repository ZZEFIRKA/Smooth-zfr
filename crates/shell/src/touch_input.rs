//! Explicit experimental direct touch: exact one-shot taps/holds and pixel
//! list scroll only. A finger never owns a persistent mouse Grab. Therefore
//! loss, replacement, cancellation or display retirement cannot commit an
//! Apps pin/layout drag, a pending slider target, or another input's capture.
use super::{App, Button, Field, Grab, Place, Slot, Tick};
use crate::{state::{Act,What},ui::Role,views::{self,topic},win::{self,Touch,TouchTicket}};
use smooth_core::config::Island;
use smooth_core::finger::{self,Finger,Lift,Step,Under};
use smooth_core::Rect;
use smooth_platform::wins;
use std::time::{Duration,Instant};

const TOUCH_REST:Duration=Duration::from_secs(4);
const FRAME_MS:u64=16;
#[derive(Default)]
pub(crate) struct TouchState {
    contact:Option<Contact>,
    fling:Option<Fling>,
    /// Only while the already-proved one-shot action is being dispatched.
    /// Never supply an old touch position to normal mouse/tray/drag/focus.
    pub action_point:Option<(i32,i32)>,
    action_receipt:Option<(Slot,ButtonAt)>,
    keyboard:Option<TouchKeyboard>,
    // A native Hiding callback can be followed by queued input events in
    // the same batch, before the editor has actually been painted again.
    keyboard_recovery:Option<TouchKeyboard>,
    keyboard_next:u64,
}
impl TouchState{
    pub fn in_progress(&self)->bool{self.contact.is_some()||self.fling.is_some()}
}
struct TouchKeyboard{lease:smooth_core::touch_route::EditorLease<Field>,slot:Slot,what:What,epoch:u64,room:smooth_core::touch_route::KeyboardRoom}
/// A docked input pane makes Overlay move the *same* grown panel from
/// its owner island into Pop. That intentional one-way reflow must not
/// retire the exact editor's keyboard. No other slot replacement is valid.
fn keyboard_slot_kept(original:Slot,actual:Slot,owner:Option<Island>,docked:bool)->bool{
    original==actual||docked&&actual==Slot::Pop&&owner.is_some_and(|i|original==Slot::Bar(i))
}
struct Contact{
    ticket:TouchTicket,
    input:isize,
    epoch:u64,
    from:(i32,i32),
    finger:Finger,
    target:Option<Target>,
    button:Option<ButtonAt>,
    holds_menu:bool,
    felt:bool,
}
#[derive(Clone)]
struct Target{slot:Slot,what:What,key:views::Key}
/// Capture exact primary and alternate action receipts and actual current
/// render, including geometry. An unkeyed mutable action can never fall
/// back to a same-label/discriminant control on a new render.
#[derive(Clone,PartialEq)]
struct ButtonAt{
    place:Place,
    rect:Rect,
    stamp:(u64,u64),
    label:String,
    action:std::mem::Discriminant<Act>,
    alternate:std::mem::Discriminant<Act>,
    role:Role,
    field:Option<Field>,
    drag:Option<String>,
    search:Option<crate::search_identity::PressKey>,
    primary_key:Option<crate::search_identity::ActivationKey>,
    alternate_key:Option<crate::search_identity::ActivationKey>,
}
struct Fling{input:isize,epoch:u64,target:Target,motion:Momentum}
struct Momentum{started:Instant,last:Instant,speed:f32}
impl Momentum{
    fn new(now:Instant,speed:f32)->Self{Self{started:now,last:now,speed}}
    fn step(&mut self,now:Instant)->Option<f32>{
        if self.speed.abs()<24.0||now.saturating_duration_since(self.started)>=Duration::from_millis(650){return None;}
        let seconds=now.saturating_duration_since(self.last).as_secs_f32();
        let decay=(-7.0*seconds).exp();
        let delta=self.speed*(1.0-(-7.0*seconds.min(0.032)).exp())/7.0;
        self.last=now;self.speed*=decay;Some(delta)
    }
}
impl Target{
    fn current(&self,app:&App,n:usize)->bool{
        let Some(s)=app.screens.get(n)else{return false;};
        app.touch_policy()&&s.profile_inputs_ready()&&
            !matches!(self.slot,Slot::Bar(i) if !s.side.shows(i)||!app.st.bar_shows(s.m.id,i))
            &&s.surface(self.slot).is_some_and(|p|p.what==self.what)&&views::key(&app.st,&self.what)==self.key
    }
    fn fresh(&self,app:&App,n:usize)->bool{
        self.current(app,n)&&app.dirty&views::live_topics(&app.st,&self.what,app.screens[n].m.id)==0
    }
}
impl App{
    pub(crate) fn touch_policy(&self)->bool{
        if !self.st.cfg.bar.experimental_touch||!self.local_anchor_inputs_current()||self.game{return false;}
        // The coverage watcher may lag behind a real fullscreen/elevated
        // foreground. The experimental input path must not overtake it.
        let front=wins::foreground();let pid=wins::pid(smooth_platform::util::hwnd(front));
        front!=0&&pid!=0&&wins::exists(front)&&wins::fullscreen(front).is_none()&&(pid==std::process::id()||wins::confirmed_elevated(pid)==Some(false))&&wins::foreground()==front
    }
    pub(crate) fn sync_touch_policy(&mut self){
        let on=self.touch_policy();
        if !on&&self.touch.in_progress(){self.reset_touch();}
        if !on{self.close_touch_keyboard();}else{self.sync_touch_keyboard_scope();}
        win::configure_touch(on);
    }
    fn touch_button(&self,n:usize,slot:Slot,place:Place)->Option<ButtonAt>{
        let screen=self.screens.get(n)?;
        let (spot,rect)=screen.spot(slot,place)?;
        let surface=screen.surface(slot)?;
        // Native tray/its detached group has no touch callback authority.
        // Explicit experimental mode ignores these direct touch taps; mouse
        // and default native pointer promotion retain their original route.
        if matches!(slot,Slot::Bar(Island::TrayGroup(_)))||spot.native_tray.is_some()
            ||matches!(spot.act,Act::Tray(_)|Act::TrayMenu(_)|Act::SettingsGrip|Act::Book(crate::notebook::Action::Grip(_)))
            ||matches!(spot.alt,Act::Tray(_)|Act::TrayMenu(_)){return None;}
        if !screen.profile_inputs_ready()||!spot.native_tray_snapshot_current(&self.st){return None;}
        let guard=self.search_menu_for(slot);
        Some(ButtonAt{place,rect,stamp:surface.page.touch_stamp(place)?,label:spot.label.clone(),
            action:std::mem::discriminant(&spot.act),alternate:std::mem::discriminant(&spot.alt),role:spot.navigation_role(&self.st),
            field:self.st.field_for_action(&spot.act),drag:spot.drag.clone(),
            search:crate::search_identity::pointer_key(&self.st,screen.m.id,slot,spot,guard),
            primary_key:crate::uia::spot_key(&self.st,screen.m.id,slot,spot,guard),
            alternate_key:crate::search_identity::activation_key(&spot.alt,guard)})
    }
    fn same_touch_target(&self,touch:&Contact,n:usize,button:Button,release:Option<(f32,f32)>)->bool{
        if touch.epoch!=win::display_epoch()||!self.touch_policy()||!matches!(self.grab,Grab::None)||win::captured(){return false;}
        let (Some(target),Some(before))=(touch.target.as_ref(),touch.button.as_ref())else{return false;};
        if !target.fresh(self,n){return false;}
        let screen=&self.screens[n];
        let (x,y)=screen.point(touch.from.0,touch.from.1);
        let hit=Some((target.slot,Some(before.place)));
        if screen.hit(&self.st,x,y)!=hit||release.is_some_and(|(x,y)|screen.hit(&self.st,x,y)!=hit){return false;}
        if self.touch_button(n,target.slot,before.place).as_ref()!=Some(before){return false;}
        let Some((spot,_))=screen.spot(target.slot,before.place)else{return false;};
        let act=if button==Button::Right{&spot.alt}else{&spot.act};
        !matches!(act,Act::None)&&crate::ui::action_available(&self.st,act)
    }
    pub(super) fn touch_input(&mut self,h:isize,kind:Touch,ticket:TouchTicket,at:(i32,i32)){
        if kind==Touch::Lost{
            if self.touch.contact.as_ref().is_some_and(|c|c.ticket==ticket){self.end_touch();}
            return;
        }
        if !self.touch_policy()||ticket.key.0!=h||!(win::touch_live(ticket)||win::touch_completed(ticket)){return;}
        let Some(n)=self.index(h)else{return;};
        let now=Instant::now();let point=self.screens[n].point(at.0,at.1);
        if kind==Touch::Down{
            let stopping=self.touch.fling.as_ref().is_some_and(|f|f.input==h&&f.target.current(self,n)&&
                self.screens[n].surface(f.target.slot).and_then(|s|s.local(point.0,point.1).map(|(x,y)|s.page.touch_list(x,y))).unwrap_or(false));
            self.end_touch();
            if !matches!(self.grab,Grab::None)||win::captured()||!self.screens[n].profile_inputs_ready(){return;}
            self.point(n,None);self.cancel(Tick::Unhover);
            let hit=self.screens[n].hit(&self.st,point.0,point.1);
            let target=hit.and_then(|(slot,_)|{let what=self.screens[n].surface(slot)?.what.clone();Some(Target{slot,key:views::key(&self.st,&what),what})});
            let button=hit.and_then(|(slot,place)|self.touch_button(n,slot,place?));
            let spot=hit.and_then(|(slot,place)|self.screens[n].spot(slot,place?));
            let under=if stopping{Under::Moving}else if spot.is_some_and(|(s,_)|matches!(s.act,Act::Slide(_))){Under::Slider}
                else if hit.is_some_and(|(slot,_)|self.is_island(n,slot)){Under::Bar}else{Under::Page};
            let holds_menu=!stopping&&button.is_some()&&spot.is_some_and(|(s,_)|!matches!(s.alt,Act::None)&&crate::ui::action_available(&self.st,&s.alt));
            let mut contact=Contact{ticket,input:h,epoch:win::display_epoch(),from:at,finger:Finger::down(under,point,now),target,button,holds_menu,felt:false};
            if !stopping{self.touch_feel(n,&mut contact,Some(point));}
            if holds_menu{self.later(Tick::TouchHold,finger::HOLD.as_millis()as u64);}
            self.touch.contact=Some(contact);return;
        }
        let Some(mut contact)=self.touch.contact.take()else{return;};
        if contact.ticket!=ticket||contact.input!=h{self.touch.contact=Some(contact);return;}
        if contact.epoch!=win::display_epoch(){self.stop_contact(contact);return;}
        match kind{
            Touch::Move=>{
                let step=contact.finger.moved(point,now);
                if !contact.finger.resting(){self.cancel(Tick::TouchHold);self.touch_feel(n,&mut contact,None);}
                match step{
                    // No synthetic persistent Grab. Horizontal touch drags
                    // are spent; a canceled contact cannot commit anything.
                    Step::Take|Step::Follow=>contact.finger.spend(),
                    Step::Scroll(delta)=>{if let Some(target)=&contact.target{let from=self.screens[n].point(contact.from.0,contact.from.1);if self.touch_can_scroll(n,target,from){self.touch_scroll(n,target,delta);}}}
                    Step::Nothing=>(),
                }
                self.touch.contact=Some(contact);
            }
            Touch::Up=>{
                self.cancel(Tick::TouchHold);self.touch_feel(n,&mut contact,None);
                if !win::touch_completed(ticket){self.touch_gone(n);return;}
                match contact.finger.lift(now){
                    Lift::Tap if contact.finger.inside_tap(point)&&self.same_touch_target(&contact,n,Button::Left,Some(point))=>{
                        let field=contact.button.as_ref().and_then(|b|b.field);
                        let edited=self.touch_click(&contact,Button::Left);
                        if let Some(field)=field.filter(|f|edited&&!matches!(f,Field::CustomShortcut(_))){
                            if self.st.field==Some(field)&&wins::foreground()==h&&self.touch_policy(){if let Some(t)=&contact.target{self.show_touch_keyboard(h,field,t.slot,&t.what);}}
                        }
                    }
                    Lift::Push(speed) if !self.motion.reduced=>{if let Some(target)=contact.target.filter(|t|{
                        let from=self.screens[n].point(contact.from.0,contact.from.1);self.touch_can_scroll(n,t,from)
                    }){self.touch.fling=Some(Fling{input:h,epoch:contact.epoch,target,motion:Momentum::new(now,speed)});self.after(Tick::TouchFling,FRAME_MS);}}
                    _=>{}, // no persistent layout/slider drop in experimental touch
                }
                if let Some(n)=self.index(h){self.touch_gone(n);}
            }
            Touch::Down|Touch::Lost=>{},
        }
    }
    pub(crate) fn touch_hold(&mut self){
        let Some(mut c)=self.touch.contact.take()else{return;};
        if !win::touch_live(c.ticket){self.stop_contact(c);return;}
        if let Some(n)=self.index(c.input){
            if c.holds_menu&&c.finger.resting()&&self.same_touch_target(&c,n,Button::Right,None){
                self.touch_feel(n,&mut c,None);c.finger.spend();self.touch_click(&c,Button::Right);
                if let Some(n)=self.index(c.input){self.touch_gone(n);}
            }
        }
        if win::touch_live(c.ticket)&&self.touch_policy(){self.touch.contact=Some(c);}
    }
    pub(crate) fn touch_fling(&mut self){
        let Some(mut f)=self.touch.fling.take()else{return;};let Some(n)=self.index(f.input)else{return;};
        if !self.touch_policy()||self.motion.reduced||f.epoch!=win::display_epoch()||!f.target.current(self,n)||!matches!(self.grab,Grab::None)||win::captured(){return;}
        if let Some(by)=f.motion.step(Instant::now()){if self.touch_scroll(n,&f.target,by){self.touch.fling=Some(f);self.after(Tick::TouchFling,FRAME_MS);}}
    }
    fn touch_can_scroll(&self,n:usize,target:&Target,point:(f32,f32))->bool{
        target.current(self,n)&&self.screens[n].surface(target.slot).is_some_and(|s|s.local(point.0,point.1).is_some_and(|(x,y)|s.page.touch_list(x,y)))
    }
    fn touch_scroll(&mut self,n:usize,target:&Target,delta:f32)->bool{
        if !target.current(self,n)||!matches!(self.grab,Grab::None)||win::captured(){return false;}
        matches!(self.screens[n].with(&self.st,self.motion,target.slot,|cx,surface|surface.page.touch_scroll(cx,&target.what,delta)),Some(Ok(true)))
    }
    fn touch_click(&mut self,c:&Contact,button:Button)->bool{
        let h=c.input;let (x,y)=c.from;
        let Some(n)=self.index(h)else{return false;};
        if !self.same_touch_target(c,n,button,None){return false;}
        let (Some(t),Some(b))=(&c.target,&c.button)else{return false;};
        self.touch.action_point=Some((self.screens[n].m.x.saturating_add(x),self.screens[n].m.y.saturating_add(y)));
        self.touch.action_receipt=Some((t.slot,b.clone()));
        self.press(h,button,x,y,None,super::MouseChord::Ordinary,None);
        // Synchronous one-shot only. Never hand a touch-created Grab back to
        // the event loop, and do not release an unrelated native capture.
        let allowed=match &self.grab{Grab::Press{win,..}|Grab::SpotifyVolume{win,..}=>*win==h,Grab::Slide(..)|Grab::Text(..)=>true,_=>false};
        let release=allowed&&self.touch.action_receipt.is_some()&&self.index(h).is_some_and(|n|{
            let (x,y)=self.screens[n].point(x,y);self.touch_action_matches(n,self.screens[n].hit(&self.st,x,y))
        })&&smooth_core::touch_route::can_finish_tap(h,win::capture_owner());
        let edited=release&&matches!(&self.grab,Grab::Text(..));
        if release{self.release(h,button,x,y,None,super::MouseChord::Ordinary);}
        // press() can acquire native capture and then reject the field
        // guard, leaving Grab::None. Still clear our exact capture, never
        // a different HWND; retire a leftover synthetic grab without saving.
        let left=std::mem::replace(&mut self.grab,Grab::None);
        match left{
            Grab::Press{win,slot,place,..} if win==h=>if let Some(n)=self.index(h){self.squeeze(n,slot,false);self.feel(n,slot,place,None);},
            Grab::SpotifyVolume{win,slot,rect,pace} if win==h=>self.end_spotify_volume_drag(win,slot,rect,pace,None,false),
            Grab::Slide(slide,..)=>{self.dirty|=super::discard_retiring_slide_preview(&mut self.st,&slide);},
            _=>{},
        }
        win::release_touch_capture(h);
        self.touch.action_point=None;self.touch.action_receipt=None;edited
    }
    /// Original press/release can perform local UI work before dispatch.
    /// For an experimental click, recheck its exact painted action at both
    /// gates; never let a mouse's weaker label fallback retarget that action.
    pub(super) fn touch_action_matches(&self,n:usize,hit:Option<(Slot,Option<Place>)>)->bool{
        let Some((slot,b))=&self.touch.action_receipt else{return self.touch.action_point.is_none();};
        self.touch_policy()&&hit==Some((*slot,Some(b.place)))&&self.touch_button(n,*slot,b.place).as_ref()==Some(b)
    }
    fn touch_feel(&mut self,n:usize,c:&mut Contact,point:Option<(f32,f32)>){
        if c.felt==point.is_some(){return;}c.felt=point.is_some();
        if let (Some(t),Some(b))=(&c.target,&c.button){
            if t.current(self,n)&&self.touch_button(n,t.slot,b.place).as_ref()==Some(b){self.feel(n,t.slot,b.place,point);}
        }
    }
    fn touch_gone(&mut self,n:usize){self.point(n,None);if self.soft{self.later(Tick::Unhover,TOUCH_REST.as_millis()as u64);}}
    fn stop_contact(&mut self,mut c:Contact){
        self.cancel(Tick::TouchHold);
        if let Some(n)=self.index(c.input){self.touch_feel(n,&mut c,None);self.touch_gone(n);}
        // No let_go, release, capture or focus operation here. Real mouse
        // state and already committed user actions belong to their sources.
    }
    fn end_touch(&mut self){
        if let Some(c)=self.touch.contact.take(){self.stop_contact(c);}
        self.touch.fling=None;self.cancel(Tick::TouchFling);
    }
    pub(super) fn cancel_touch_input(&mut self){win::retire_touch();self.end_touch();}
    pub(crate) fn reset_touch(&mut self){self.cancel_touch_input();self.close_touch_keyboard();self.touch.action_point=None;self.touch.action_receipt=None;}
    fn keyboard_actual_editor(&self,k:&TouchKeyboard,n:usize)->bool{
        let s=&self.screens[n];s.profile_inputs_ready()&&self.front().is_some_and(|(front,slot)|front==n&&
            keyboard_slot_kept(k.slot,slot,crate::overlay::panel_owner(&k.what),s.touch_keyboard_docked())&&
            s.surface(slot).is_some_and(|p|p.what==k.what&&p.page.has_action(|a|self.st.field_for_action(a)==Some(k.lease.editor))))
    }
    fn keyboard_same_logical_panel(&self,k:&TouchKeyboard,n:usize)->bool{
        self.shown.menu.is_none()&&self.shown.panel.as_ref().is_some_and(|p|p.monitor==self.screens[n].m.id&&p.what==k.what)
    }
    fn keyboard_editor_current(&self,k:&TouchKeyboard)->bool{
        k.lease.current(wins::foreground(),self.st.field,self.index(k.lease.input).is_some_and(|n|{
            let s=&self.screens[n];
            let topology=self.display_focus_current()&&k.epoch==win::display_epoch();
            // In too little reported docked room, the actual editor is
            // intentionally not rendered. This exception ONLY retains its
            // previously proved native lease to await Hiding. No command
            // can be delivered to an absent surface or a different scene.
            k.room.scope(topology,self.keyboard_actual_editor(k,n),s.touch_keyboard_docked(),s.touch_workspace_blocked(),self.keyboard_same_logical_panel(k,n))
        }))
    }
    fn keyboard_commands_wait(&self,k:&TouchKeyboard,h:Option<isize>)->bool {
        if !k.room.hide_requested()||h.is_some_and(|h|h!=k.lease.input){return false;}
        let Some(n)=self.index(k.lease.input)else{return false;};
        let same=self.display_focus_current()&&k.epoch==win::display_epoch()&&
            k.lease.current(wins::foreground(),self.st.field,self.keyboard_same_logical_panel(k,n));
        k.room.commands_awaiting_editor(same,same&&self.keyboard_actual_editor(k,n))
    }
    /// Reported room or native Hiding may precede successful composition.
    /// Retain only command suppression for the same focused logical editor.
    /// The default path returns before any new foreground/native query.
    pub(super) fn touch_keyboard_awaiting_editor(&self,h:Option<isize>)->bool{
        self.touch.keyboard.as_ref().is_some_and(|k|self.keyboard_commands_wait(k,h))||
            self.touch.keyboard_recovery.as_ref().is_some_and(|k|self.keyboard_commands_wait(k,h))
    }
    pub(crate) fn sync_touch_keyboard_scope(&mut self){
        if self.touch.keyboard.as_ref().is_some_and(|k|!self.keyboard_editor_current(k)){self.retire_touch_keyboard(false);}
        if self.touch.keyboard_recovery.as_ref().is_some_and(|k|!self.keyboard_commands_wait(k,None)){self.touch.keyboard_recovery=None;}
    }
    fn show_touch_keyboard(&mut self,h:isize,field:Field,slot:Slot,what:&What){
        self.sync_touch_keyboard_scope();
        // A re-tap on the same intentionally relocated editor keeps its
        // current showing token; avoid hide/show churn on a visible keyboard.
        if self.touch.keyboard.as_ref().is_some_and(|k|k.lease.input==h&&k.lease.editor==field&&k.what==*what&&
            self.index(h).is_some_and(|n|self.front()==Some((n,slot)))){return;}
        self.close_touch_keyboard();
        let Some(token)=self.touch.keyboard_next.checked_add(1)else{return;};self.touch.keyboard_next=token;
        let k=TouchKeyboard{lease:smooth_core::touch_route::EditorLease{input:h,token,editor:field},slot,what:what.clone(),epoch:win::display_epoch(),room:Default::default()};
        if self.touch_policy()&&self.keyboard_editor_current(&k)&&matches!(win::keyboard(h,token,true,false),Ok(true)){self.touch.keyboard=Some(k);}
    }
    pub(super) fn touch_keyboard_event(&mut self,h:isize,token:u64,bounds:Option<(i32,i32,i32,i32)>){
        self.sync_touch_keyboard_scope();
        if !self.touch_policy()||!self.touch.keyboard.as_ref().is_some_and(|k|k.lease.callback(h,token)){return;}
        if let Some(bounds)=bounds{
            // Scope above proved the exact original editor before geometry
            // can suppress it. Keep the token and local obstruction even
            // if the one native hide request is refused.
            let blocked=self.keyboard_bounds(h,Some(bounds));
            let Some(mut k)=self.touch.keyboard.take()else{return;};k.room.report(blocked);
            if blocked {
                // Commit neither the hidden editor nor unfinished IME text.
                // Keep its actual draft and cancel only local preedit.
                if let Some(t)=self.st.drafts.get_mut(&k.lease.editor){t.preedit=None;}
            }
            let still_exact=self.keyboard_editor_current(&k)&&self.touch_policy();
            let request=k.room.take_hide_request(still_exact);
            self.touch.keyboard=Some(k);
            if blocked&&!still_exact{self.retire_touch_keyboard(false);return;}
            // Failed/false TryHide is not Hiding. Do not retry, unclip or
            // unadvise until the native callback or actual scope retirement.
            if request{let _=win::request_touch_keyboard_hide(h,token);}
        }else if let Some(k)=self.touch.keyboard.take(){
            let waiting=self.keyboard_commands_wait(&k,Some(h));
            // No longer reachable by a native token/callback. Only the exact
            // command blocker may survive until settle/composition.
            let _=win::keyboard(h,token,false,false);
            self.keyboard_bounds(h,None);
            self.touch.keyboard_recovery=waiting.then_some(k);
        }
    }
    pub(crate) fn touch_keyboard_token(&self,input:isize)->Option<u64>{
        self.touch.keyboard.as_ref().filter(|k|k.lease.input==input).map(|k|k.lease.token)
    }
    fn keyboard_bounds(&mut self,h:isize,bounds:Option<(i32,i32,i32,i32)>)->bool{
        if let Some(n)=self.index(h){
            let was_blocked=self.screens[n].touch_workspace_blocked();
            let height=self.screens[n].touch_viewport_height();
            let blocked=self.screens[n].touch_keyboard(bounds);
            let monitor=self.screens[n].m.id;
            if height!=self.screens[n].touch_viewport_height(){self.retire_f13_overlay_authority(&[monitor]);}
            if blocked&&!was_blocked {
                if self.shown.panel.as_ref().is_some_and(|p|p.monitor==monitor&&p.what==What::Quick(crate::state::Quick::Main)){
                    self.retire_brightness_group_view();
                }
                if self.shown.menu.as_ref().is_some_and(|p|p.monitor==monitor&&matches!(p.what,What::Menu(crate::state::Menu::AppRecent(_)))){
                    crate::recent_labels::cancel_worker();
                    self.st.recent_label_view.retire();
                }
            }
            self.dirty|=topic::VIEW;blocked
        }else{false}
    }
    fn retire_touch_keyboard(&mut self,hide_owned:bool){
        if let Some(k)=self.touch.keyboard.take(){
            let h=k.lease.input;let hide=hide_owned&&!k.room.hide_requested()&&self.keyboard_editor_current(&k);
            let _=win::keyboard(h,k.lease.token,false,hide);self.keyboard_bounds(h,None);
        }
    }
    pub(super) fn close_touch_keyboard(&mut self){self.touch.keyboard_recovery=None;self.retire_touch_keyboard(true);}
}

#[test]
fn exact_docked_editor_allows_only_its_owner_to_pop_reflow(){
    let home=Slot::Bar(Island::Pill);let notebook=Slot::Bar(Island::Status);
    assert!(keyboard_slot_kept(home,home,Some(Island::Pill),false));
    assert!(keyboard_slot_kept(home,Slot::Pop,Some(Island::Pill),true));
    assert!(keyboard_slot_kept(notebook,Slot::Pop,Some(Island::Status),true));
    assert!(!keyboard_slot_kept(home,Slot::Pop,Some(Island::Pill),false));
    assert!(!keyboard_slot_kept(home,Slot::Pop,Some(Island::Status),true));
    assert!(!keyboard_slot_kept(home,Slot::Pop,None,true));
    assert!(!keyboard_slot_kept(home,Slot::Sheet,Some(Island::Pill),true));
    assert!(!keyboard_slot_kept(Slot::Pop,home,Some(Island::Pill),true));
    assert!(!keyboard_slot_kept(Slot::Menu,Slot::Pop,Some(Island::Pill),true));
    // Relocation does not relax the independent editor/foreground/token lease.
    let k=smooth_core::touch_route::EditorLease{input:4,token:9,editor:Field::Todo};
    assert!(k.current(4,Some(Field::Todo),true));assert!(!k.current(4,Some(Field::Agenda),true));
    assert!(!k.current(8,Some(Field::Todo),true));assert!(!k.callback(4,10));assert!(k.callback(4,9));
}

#[test]
fn momentum_slows_and_does_not_make_up_for_pauses(){
    let now=Instant::now();
    for direction in [-1.0,1.0]{
        let mut m=Momentum::new(now,300.0*direction);let first=m.step(now+Duration::from_millis(16)).unwrap()*direction;
        let second=m.step(now+Duration::from_millis(32)).unwrap()*direction;assert!(first>second&&second>0.0);
        let resumed=m.step(now+Duration::from_millis(400)).unwrap()*direction;assert!(resumed<first*2.0);
        assert!(m.step(now+Duration::from_secs(1)).is_none());
    }
}

#[test]
fn same_label_and_discriminant_never_retargets_a_new_paint_or_action(){
    let receipt=|stamp,act:Act,alt:Act|ButtonAt{place:Place::Body(0),rect:smooth_core::rect(0.,0.,20.,20.),stamp:(stamp,stamp),label:"same".into(),
        action:std::mem::discriminant(&act),alternate:std::mem::discriminant(&alt),role:Role::Button,field:None,drag:None,
        search:crate::search_identity::press_key(&act,&alt,None),primary_key:crate::search_identity::activation_key(&act,None),alternate_key:crate::search_identity::activation_key(&alt,None)};
    let a=receipt(1,Act::App("left".into()),Act::CloseApp("left".into()));
    let b=receipt(1,Act::App("right".into()),Act::CloseApp("left".into()));assert!(a!=b);
    let mut replaced=receipt(1,Act::App("left".into()),Act::CloseApp("right".into()));assert!(a!=replaced);
    replaced=receipt(2,Act::App("left".into()),Act::CloseApp("left".into()));assert!(a!=replaced);
    // Unknown payload/positional controls cannot compare just discriminants
    // and None activation keys across a replaced render.
    let old=receipt(3,Act::TodoDelete(0),Act::None);let new=receipt(4,Act::TodoDelete(1),Act::None);assert!(old!=new);
}
#[test]
fn horizontal_touch_drag_is_spent_before_lift_can_drop(){
    let now=Instant::now();
    for under in [Under::Bar,Under::Slider]{
        let mut f=Finger::down(under,(0.,0.),now);
        assert_eq!(f.moved((14.,2.),now+Duration::from_millis(10)),Step::Take);
        f.spend();assert_eq!(f.lift(now+Duration::from_millis(20)),Lift::Nothing);
    }
}
