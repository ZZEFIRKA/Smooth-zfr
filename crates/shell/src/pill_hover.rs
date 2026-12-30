//! One optional, fixed-width native media hover. It only renders/reuses the
//! already observed native session and never starts a reader or opens a panel.
use crate::{acts::At,app::{App,Tick},overlay::{Overlay,Slot},state::{Act,Pill,State,What},views::topic,win};
use smooth_core::config::Island;
use smooth_platform::{media::{self,PillButton,Track},util};
use windows::Win32::{
    Foundation::POINT,
    Graphics::Dwm::{DwmGetWindowAttribute,DWMWA_CLOAKED},
    System::Threading::{GetCurrentProcessId,GetCurrentThreadId},
    UI::WindowsAndMessaging::*,
};

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) struct Candidate{
    monitor:isize,input:isize,show:isize,display:u64,source:u64,width:u16,
    rect:[u32;4],scale:u32,
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) struct Hover{candidate:Candidate,epoch:u64}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Target{hover:Hover,button:PillButton}

fn native(st:&State)->Option<&Track>{
    if !st.cfg.bar.native_media_hover||!st.external_media()||st.media_source==0
        ||st.pill()!=Pill::Media||st.spotify.connect_selected(true).is_some(){return None;}
    st.track.as_ref().filter(|t|!t.app.trim().is_empty()&&!media::spotify_source(&t.app)
        &&!t.title.trim().is_empty()&&(t.can_prev||t.pill_explicit_play.is_some()||t.can_next))
}
pub(crate) fn rendered(st:&State,monitor:isize)->Option<Hover>{
    let h=st.pill_media_hover?;
    (h.candidate.monitor==monitor&&h.candidate.source==st.media_source
        &&media::pill_hover_current(h.epoch)&&native(st).is_some()).then_some(h)
}
pub(crate) fn action(st:&State,h:Hover,button:PillButton)->Act{
    let target=Target{hover:h,button};
    if available(st,target){Act::PillTransport(target)}else{Act::None}
}
pub(crate) fn available(st:&State,target:Target)->bool{
    rendered(st,target.hover.candidate.monitor)==Some(target.hover)&&native(st).is_some_and(|t|
        match target.button{
            PillButton::Prev=>t.can_prev,
            PillButton::Next=>t.can_next,
            PillButton::Play=>t.pill_explicit_play==Some(true)&&!t.playing,
            PillButton::Pause=>t.pill_explicit_play==Some(false)&&t.playing,
        })
}

fn visible(h:isize,thread:u32)->bool{unsafe{
    let w=util::hwnd(h);let mut pid=0;
    if h==0||thread==0||GetWindowThreadProcessId(w,Some(&mut pid))!=thread||pid!=GetCurrentProcessId()
        ||!IsWindowVisible(w).as_bool()||IsIconic(w).as_bool(){return false;}
    let mut name=[0u16;32];let n=GetClassNameW(w,&mut name).max(0)as usize;
    let mut cloak=0u32;
    name[..n].iter().copied().eq("SmoothShell".encode_utf16())&&
        DwmGetWindowAttribute(w,DWMWA_CLOAKED,(&mut cloak as *mut u32).cast(),size_of::<u32>()as u32).is_ok()&&cloak==0
}}
fn physical(s:&Overlay,x:f32,y:f32)->Option<POINT>{
    let axis=|dip:f32,origin:i32,size:i32|{
        let p=(dip*s.scale).floor();
        (p.is_finite()&&p>=0.&&p<size as f32).then_some(())
            .and_then(|_|origin.checked_add(p as i32))
    };
    Some(POINT{x:axis(x,s.m.x,s.m.w)?,y:axis(y,s.m.y,s.m.h)?})
}
fn top_at(s:&Overlay,st:&State,x:f32,y:f32)->bool{
    matches!(s.hit(st,x,y),Some((Slot::Bar(Island::Pill),Some(_))))
        &&physical(s,x,y).is_some_and(|p|win::pointer_over(s.input,p))
}
impl App{
    fn candidate_pill_hover(&self)->Option<Candidate>{
        if !self.st.cfg.bar.native_media_hover{return None;}
        let (input,Slot::Bar(Island::Pill),Some(_))=self.hover? else{return None;};
        native(&self.st)?;
        if !self.local_anchor_inputs_current()||self.game||self.waiting(Tick::LostTrack)
            ||self.shown.panel.is_some()||self.shown.menu.is_some()||self.drag_hover.is_active(){return None;}
        let s=self.screens.iter().find(|s|s.input==input)?;
        if !s.local_anchor_surface_current(&self.st,Island::Pill)||s.touch_workspace_blocked()
            ||crate::layout::vertical(&self.st,s.ctx)||s.input==s.show
            ||win::media_pill_invalidation_pending(s.input,s.show){return None;}
        let (input,show,thread)=(s.input,s.show,unsafe{GetCurrentThreadId()});
        if !visible(input,thread)||!visible(show,thread){return None;}
        let pill=s.surface(Slot::Bar(Island::Pill))?.rect;
        let width=self.st.cfg.bar.player_width.clamp(224,320);
        if (pill.w-width as f32).abs()>0.5||pill.h<30.0{return None;}
        let mut p=POINT::default();
        unsafe{GetCursorPos(&mut p).ok()?};
        let x=(i64::from(p.x)-i64::from(s.m.x))as f32/s.scale;
        let y=(i64::from(p.y)-i64::from(s.m.y))as f32/s.scale;
        if ![x,y].into_iter().all(f32::is_finite)||!top_at(s,&self.st,x,y)||!win::pointer_over(input,p){return None;}
        Some(Candidate{monitor:s.m.id,input,show,display:win::display_epoch(),source:self.st.media_source,width,
            rect:[pill.x,pill.y,pill.w,pill.h].map(f32::to_bits),scale:s.scale.to_bits()})
    }
    pub(crate) fn retire_pill_hover(&mut self){
        self.cancel(Tick::PillMediaHover);
        self.pill_hover_candidate=None;
        if self.st.pill_media_hover.take().is_some(){
            media::retire_pill_hover();self.dirty|=topic::PILL;
        }
    }
    pub(crate) fn sync_pill_hover(&mut self,dwell:bool){
        let now=self.candidate_pill_hover();
        if self.st.pill_media_hover.is_some_and(|h|Some(h.candidate)!=now||!media::pill_hover_current(h.epoch)){
            self.retire_pill_hover();
        }
        let same=now==self.pill_hover_candidate;
        if !same{self.cancel(Tick::PillMediaHover);self.pill_hover_candidate=now;}
        if self.st.pill_media_hover.is_some()||now.is_none(){return;}
        if !matches!(self.grab,crate::input::Grab::None){
            self.cancel(Tick::PillMediaHover);return;
        }
        if dwell&&same{
            if let Some(candidate)=now{
                self.st.pill_media_hover=Some(Hover{candidate,epoch:media::retire_pill_hover()});
                self.dirty|=topic::PILL;
            }
        }else if !self.waiting(Tick::PillMediaHover){self.after(Tick::PillMediaHover,140);}
    }
    pub(crate) fn press_pill_transport(&mut self,target:Target,at:At){
        if at.slot!=Slot::Bar(Island::Pill)||at.monitor!=target.hover.candidate.monitor
            ||!available(&self.st,target)||self.candidate_pill_hover()!=Some(target.hover.candidate){return;}
        let Some(s)=self.screen(at.monitor)else{return;};
        let Some(surface)=s.surface(at.slot).filter(|p|p.what==What::Island(Island::Pill))else{return;};
        let matches=surface.page.order().into_iter().filter(|place|
            s.spot(at.slot,*place).is_some_and(|(spot,r)|matches!(&spot.act,Act::PillTransport(t) if *t==target)
                &&r==at.from&&surface.page.whole_row_visible(*place,surface.rect)
                &&[r.x,r.y,r.w,r.h].into_iter().all(f32::is_finite)&&r.w>0.&&r.h>0.
                &&r.x>=0.&&r.y>=0.&&r.right()<=s.ctx.w&&r.bottom()<=s.ctx.h
                &&{
                    let margin=0.5f32.min(r.w/4.).min(r.h/4.);
                    [(r.cx(),r.cy()),(r.x+margin,r.y+margin),(r.right()-margin,r.y+margin),
                        (r.x+margin,r.bottom()-margin),(r.right()-margin,r.bottom()-margin)]
                        .into_iter().all(|(x,y)|s.hit(&self.st,x,y)==Some((at.slot,Some(*place)))
                            &&top_at(s,&self.st,x,y))
                })).count();
        if matches!=1||self.candidate_pill_hover()!=Some(target.hover.candidate){return;}
        let Some(ticket)=media::PillTicket::new(target.hover.candidate.source,target.hover.epoch,target.button)else{return;};
        let _=self.to.media.send(media::Cmd::Pill(ticket));
    }
}

#[test]
#[ignore="Windows synthetic offscreen native non-Spotify hover; no real media calls"]
fn one_native_hover_keeps_pill_width_and_other_displays_and_never_renders_spotify()->windows::core::Result<()>{
    if crate::isolated_graphics_test(concat!(module_path!(),"::one_native_hover_keeps_pill_width_and_other_displays_and_never_renders_spotify")){return Ok(());}
    use crate::{ui::{Ctx,Ui},views::bar};
    use smooth_core::config::Lang;
    use smooth_platform::util::SystemLook;
    use std::time::Instant;
    use windows::Win32::System::WinRT::*;
    unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
    let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>()as u32,
        threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
    let gfx=smooth_compose::Gfx::new()?;
    let mut st=State::new(Default::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
    st.media_source=3;st.cfg.bar.spotify_only=false;
    st.track=Some(Track{app:"Example.Player".into(),title:"Synthetic track".into(),artist:"Artist".into(),cover:None,
        playing:true,position:30.,duration:100.,at:Instant::now(),pill_progress:None,
        can_next:true,can_prev:true,can_toggle:true,pill_explicit_play:Some(false),can_seek:true,sources:1});
    for width in [224,254,320]{
        st.cfg.bar.player_width=width;
        let h=Hover{candidate:Candidate{monitor:1,input:2,show:3,display:1,source:3,width,rect:[0;4],scale:1.0f32.to_bits()},epoch:media::retire_pill_hover()};
        st.pill_media_hover=Some(h);
        let draw=|st:&State,monitor,controls:usize|->windows::core::Result<()>{
            let ctx=Ctx{apps:0,monitor,w:1200.,h:800.};let (w,height)=bar::size(st,&gfx.shared,ctx,Island::Pill);
            assert_eq!(w,width as f32);
            gfx.offscreen(w.ceil()as u32,height.ceil()as u32,1.,|p|{
                let mut ui=Ui::new(p,st,ctx);bar::draw(&mut ui,Island::Pill);
                assert!(ui.out.wave.is_some());
                let whole=&ui.out.spots[0];
                assert!(matches!(whole.act,Act::Toggle(What::Music|What::Home)));
                let buttons:Vec<_>=ui.out.spots.iter().filter(|s|matches!(s.act,Act::PillTransport(_))).collect();
                assert_eq!(buttons.len(),controls);
                assert!(buttons.iter().all(|s|s.r.x>=48.&&s.r.right()<=w-56.));
            })?;Ok(())
        };
        st.cfg.bar.native_media_hover=false;draw(&st,1,0)?;
        st.cfg.bar.native_media_hover=true;draw(&st,1,3)?;draw(&st,2,0)?;
        let pause=Target{hover:h,button:PillButton::Pause};
        assert!(available(&st,pause));st.track.as_mut().unwrap().playing=false;st.track.as_mut().unwrap().pill_explicit_play=Some(true);
        assert!(!available(&st,pause));draw(&st,1,3)?;
        // A toggle-only player remains visible but cannot lend a play/pause button.
        st.track.as_mut().unwrap().pill_explicit_play=None;draw(&st,1,2)?;
        // If a provider advertises only toggle, preserve the normal title instead
        // of replacing it by three disabled controls.
        st.track.as_mut().unwrap().can_prev=false;
        st.track.as_mut().unwrap().can_next=false;
        assert!(native(&st).is_none());draw(&st,1,0)?;
        st.track.as_mut().unwrap().can_prev=true;
        st.track.as_mut().unwrap().can_next=true;
        st.track.as_mut().unwrap().pill_explicit_play=Some(true);
        st.track.as_mut().unwrap().can_prev=false;draw(&st,1,2)?;st.track.as_mut().unwrap().can_prev=true;
        st.track.as_mut().unwrap().app="Spotify.exe".into();draw(&st,1,0)?;
        st.track.as_mut().unwrap().app="Example.Player".into();st.media_source=4;draw(&st,1,0)?;
        st.media_source=3;media::retire_pill_hover();draw(&st,1,0)?;
        st.track.as_mut().unwrap().playing=true;st.track.as_mut().unwrap().pill_explicit_play=Some(false);
    }
    Ok(())
}
