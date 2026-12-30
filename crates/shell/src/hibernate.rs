//! An opt-in power command must originate in the exact current composed
//! menu or Start result. This never introduces a global shortcut or a job.
use crate::{acts::At,app::App,overlay::{Overlay,Side,Slot},surface::{Place,Surface},search_identity::{self,Invocation},state::{Act,Field,Menu,Session,What},views::topic};
use smooth_core::{Rect,hibernate::{self,Scope,Target}};
use smooth_platform::{util::{self,session},wins};

/// Query only the current thread's own desktop and its own session state.
/// UOI_IO proves the *actual* input desktop without opening/switching one.
/// Deny logon/UAC/lock, disconnected sessions, or any unavailable evidence.
fn interactive_session()->Option<u32>{
    use windows::core::PWSTR;
    use windows::Win32::{Foundation::HANDLE,System::{RemoteDesktop::*,StationsAndDesktops::*,Threading::{GetCurrentProcessId,GetCurrentThreadId}}};
    unsafe{
        fn named(h:HANDLE,expected:&str)->bool{
            let mut name=[0u16;64];let mut len=0u32;
            if unsafe{GetUserObjectInformationW(h,UOI_NAME,Some(name.as_mut_ptr() as _),(name.len()*2)as u32,Some(&mut len))}.is_err(){return false;}
            name.iter().position(|v|*v==0).is_some_and(|n|name[..n].iter().copied().eq(expected.encode_utf16()))
        }
        let own=GetCurrentProcessId();let front=wins::foreground();let pid=wins::pid(util::hwnd(front));
        if own==0||front==0||pid==0{return None;}
        let(mut own_session,mut front_session)=(0u32,0u32);
        ProcessIdToSessionId(own,&mut own_session).ok()?;
        ProcessIdToSessionId(pid,&mut front_session).ok()?;
        if own_session==0||own_session!=front_session{return None;}
        let(mut buffer,mut size)=(PWSTR::null(),0u32);
        let read=WTSQuerySessionInformationW(Some(WTS_CURRENT_SERVER_HANDLE),own_session,WTSConnectState,&mut buffer,&mut size);
        let active=read.is_ok()&&!buffer.0.is_null()&&size==size_of::<i32>()as u32&&
            std::ptr::read_unaligned(buffer.0.cast::<i32>())==WTSActive.0;
        if !buffer.0.is_null(){WTSFreeMemory(buffer.0.cast());}
        if !active{return None;}
        let station=GetProcessWindowStation().ok()?;let desk=GetThreadDesktop(GetCurrentThreadId()).ok()?;
        if !named(HANDLE(station.0),"WinSta0")||!named(HANDLE(desk.0),"Default"){return None;}
        let(mut receiving,mut size)=(0i32,0u32);
        GetUserObjectInformationW(HANDLE(desk.0),UOI_IO,Some(&mut receiving as *mut _ as _),size_of::<i32>()as u32,Some(&mut size)).ok()?;
        (receiving!=0&&size==size_of::<i32>()as u32&&wins::foreground()==front&&wins::pid(util::hwnd(front))==pid).then_some(own_session)
    }
}
/// Both native windows must be the current thread's real Smooth overlay,
/// visible, not iconic or desktop-cloaked. A previous hitmap is not proof.
pub(crate) fn native_visible(h:isize)->bool{
    use windows::Win32::{Graphics::Dwm::{DwmGetWindowAttribute,DWMWA_CLOAKED},
        System::Threading::{GetCurrentProcessId,GetCurrentThreadId},UI::WindowsAndMessaging::*};
    unsafe{
        let w=util::hwnd(h);let mut pid=0u32;
        if h==0||!IsWindow(Some(w)).as_bool()||!IsWindowVisible(w).as_bool()||IsIconic(w).as_bool()
            ||GetWindowThreadProcessId(w,Some(&mut pid))!=GetCurrentThreadId()||pid!=GetCurrentProcessId(){return false;}
        let mut class=[0u16;32];let n=GetClassNameW(w,&mut class).max(0)as usize;
        if !class[..n].iter().copied().eq("SmoothShell".encode_utf16()){return false;}
        let mut cloaked=0u32;DwmGetWindowAttribute(w,DWMWA_CLOAKED,&mut cloaked as *mut _ as _,size_of::<u32>()as u32).is_ok()&&cloaked==0
    }
}
/// Keep the entire row inside the real page/monitor. Also check the
/// interior corners and center, not just a hit on an occluded/slivered row.
fn full_visible_row(app:&App,screen:&Overlay,surface:&Surface,slot:Slot,place:Place,r:Rect)->bool{
    if !surface.page.whole_row_visible(place,surface.rect)
        ||!hibernate::full_row([0.,0.,screen.ctx.w,screen.ctx.h],[r.x,r.y,r.w,r.h]){return false;}
    let margin=0.5f32.min(r.w/4.).min(r.h/4.);
    [(r.cx(),r.cy()),(r.x+margin,r.y+margin),(r.right()-margin,r.y+margin),
        (r.x+margin,r.bottom()-margin),(r.right()-margin,r.bottom()-margin)].into_iter().all(|(x,y)|
            screen.hit(&app.st,x,y)==Some((slot,Some(place))))
}

impl App{
    fn hibernate_owner_pending(&self,screen:&Overlay)->bool{
        let token=self.touch_keyboard_token(screen.input);
        crate::win::hibernate_invalidation_pending(screen.input,screen.show,|receipt,bounds|
            token==Some(receipt)&&screen.touch_height_for(bounds)!=screen.touch_viewport_height())
    }
    pub(crate) fn refresh_hibernate_scope(&mut self,scope:Scope,renew:bool,monitor:isize)->bool{
        // Old profiles do not even read the capability/power policy.
        let current=|app:&Self|app.screen(monitor).is_some_and(|s|!s.touch_workspace_blocked()&&!app.hibernate_owner_pending(s));
        let allowed=self.st.cfg.general.hibernate_menu&&self.local_anchor_inputs_current()&&current(self)
            &&session::can_hibernate()&&current(self);
        let changed=self.st.hibernate_offers.refresh(scope,allowed,renew);
        if changed{self.dirty|=topic::VIEW|topic::SEARCH;}changed
    }
    pub(crate) fn retire_hibernate_offers(&mut self){
        self.st.hibernate_offers.retire_all();
        if self.st.results.iter().any(|h|matches!(h.act,Act::Session(Session::Hibernate(_)))){
            let previous=self.st.selected;let chosen=search_identity::selected_target(&self.st);
            self.st.results.retain(|h|!matches!(h.act,Act::Session(Session::Hibernate(_))));
            search_identity::restore_selection(&mut self.st,previous,chosen);
        }
        self.dirty|=topic::VIEW|topic::SEARCH;
    }
    pub(crate) fn refresh_hibernate_search_results(&mut self){
        if !self.st.browsing{return;}
        let previous=self.st.selected;let chosen=search_identity::selected_target(&self.st);
        self.st.results=crate::search::refresh(&self.st,self.st.draft(Field::Search),&self.st.results);
        search_identity::restore_selection(&mut self.st,previous,chosen);
        self.dirty|=topic::SEARCH;
    }
    pub(crate) fn refresh_open_hibernate(&mut self){
        if !self.st.cfg.general.hibernate_menu{return;}
        if let Some(monitor)=self.shown.menu.as_ref().filter(|p|p.what==What::Menu(Menu::Power)).map(|p|p.monitor){
            self.refresh_hibernate_scope(Scope::Menu,false,monitor);
        }
        if let Some(monitor)=self.shown.panel.as_ref().filter(|p|p.what==What::Start).map(|p|p.monitor){
            if self.refresh_hibernate_scope(Scope::Search,false,monitor){self.refresh_hibernate_search_results();}
        }
    }
    fn hibernate_current(&self,target:Target)->bool{
        self.local_anchor_inputs_current()&&self.st.hibernate_target(target.scope())==Some(target)
    }
    fn hibernate_source(&self,monitor:isize,slot:Slot,screen:&Overlay)->Option<u32>{
        if screen.touch_workspace_blocked()||self.hibernate_owner_pending(screen){return None;}
        let context=interactive_session()?;
        hibernate::source_permitted(self.local_anchor_inputs_current()&&screen.profile_inputs_ready(),
            screen.side!=Side::Gone,native_visible(screen.show),native_visible(screen.input),
            self.front().is_some_and(|(n,s)|s==slot&&self.screens[n].m.id==monitor&&self.screens[n].input==screen.input),
            Some(context),!self.hibernate_owner_pending(screen)).then_some(context)
    }
    pub(crate) fn hibernate_from_menu(&mut self,target:Target,at:At){
        if target.scope()!=Scope::Menu||!self.hibernate_current(target)||at.slot!=Slot::Menu
            ||!self.shown.menu.as_ref().is_some_and(|p|p.monitor==at.monitor&&p.what==What::Menu(Menu::Power)){return;}
        let Some(screen)=self.screen(at.monitor).filter(|s|s.profile_inputs_ready())else{return;};
        let Some(surface)=screen.surface(Slot::Menu).filter(|s|s.what==What::Menu(Menu::Power))else{return;};
        let Some(context)=self.hibernate_source(at.monitor,Slot::Menu,screen)else{return;};
        let actual=surface.page.order().into_iter().any(|place|screen.spot(Slot::Menu,place).is_some_and(|(spot,r)|
            r==at.from&&matches!(&spot.act,Act::Session(Session::Hibernate(t)) if *t==target)
            &&full_visible_row(self,screen,surface,Slot::Menu,place,r)));
        if actual{self.execute_hibernate(target,at.monitor,Slot::Menu,context);}
    }
    pub(crate) fn hibernate_from_search(&mut self,target:Target,invocation:&Invocation,index:usize,at:At){
        if target.scope()!=Scope::Search||!self.hibernate_current(target)||!invocation.is_primary()||self.shown.menu.is_some()
            ||!self.shown.panel.as_ref().is_some_and(|p|p.monitor==at.monitor&&p.what==What::Start){return;}
        let Some((n,slot))=self.front()else{return;};let screen=&self.screens[n];
        if screen.m.id!=at.monitor||!screen.profile_inputs_ready(){return;}
        let Some(surface)=screen.surface(slot).filter(|s|s.what==What::Start)else{return;};
        let Some(context)=self.hibernate_source(at.monitor,slot,screen)else{return;};
        // Only direct Enter in the current search editor can use the
        // existing synthetic keyboard anchor, and the selected command still
        // needs a visible exact primary row. All other sources need their
        // own current hit rectangle and exact rendered invocation.
        let direct_enter=at.keyboard&&self.focus.is_none()&&self.st.field==Some(Field::Search)
            &&wins::foreground()==screen.input&&self.st.selected==index
            &&at.slot==self.keyboard().slot&&at.from==self.keyboard().from;
        let actual=surface.page.order().into_iter().any(|place|screen.spot(slot,place).is_some_and(|(spot,r)|{
            let Some(v)=search_identity::invocation(&spot.act)else{return false;};
            let same=search_identity::resolve(&self.st,v).is_some_and(|(i,a)|i==index
                &&matches!(a,Act::Session(Session::Hibernate(t)) if t==target));
            v.is_primary()&&same&&(direct_enter||(slot==at.slot&&r==at.from&&v==invocation))
                &&full_visible_row(self,screen,surface,slot,place,r)
        }));
        if actual{self.execute_hibernate(target,at.monitor,slot,context);}
    }
    fn execute_hibernate(&mut self,target:Target,monitor:isize,slot:Slot,context:u32){
        if !self.hibernate_current(target)||self.screen(monitor).and_then(|screen|self.hibernate_source(monitor,slot,screen))!=Some(context){return;}
        if !session::can_hibernate(){
            self.retire_hibernate_offers();return;
        }
        if !self.hibernate_current(target)||self.screen(monitor).and_then(|screen|self.hibernate_source(monitor,slot,screen))!=Some(context)
            ||!self.st.hibernate_offers.consume(target){return;}
        self.close(false);self.save();
        // Native route rechecks permission/capability immediately before the
        // only call. No deferred callback; no restart/shutdown/sleep fallback.
        #[cfg(not(test))]
        if !session::hibernate(||interactive_session()==Some(context)){self.say(smooth_core::i18n::tr("That did not work"),smooth_core::i18n::tr("Hibernate"));}
        #[cfg(test)]
        { /* Native synthetic tests never enter a real power state. */ }
    }
}
