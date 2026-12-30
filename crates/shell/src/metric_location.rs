//! An explicit local folder action from the exact visible CPU/RAM row.
//! Neither repainting the panel nor right-clicking its menu reads a token
//! or filesystem path. A single worker exists only after the actual command.
use crate::{acts::At,app::App,overlay::{Overlay,Side,Slot},state::{Act,Menu,State,What},win};
use smooth_core::{config::Island,Rect};
use smooth_platform::{stats::{self,Process,ProcessLocation},util,wins::WindowBirth};
use std::sync::{Arc,atomic::{AtomicBool,AtomicU64,Ordering::SeqCst}};
use std::time::{Duration,Instant};
use windows::Win32::{
    Foundation::POINT,
    Graphics::Dwm::{DwmGetWindowAttribute,DWMWA_CLOAKED},
    System::{Com::{CoInitializeEx,CoUninitialize,COINIT_APARTMENTTHREADED},Threading::{GetCurrentProcessId,GetCurrentThreadId}},
    UI::WindowsAndMessaging::*,
};

#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Row{lease:u64,memory:bool,index:usize,target:ProcessLocation}
fn measured(p:&Process,memory:bool)->Option<&ProcessLocation>{
    (if memory{p.memory.is_some()}else{p.cpu.is_some_and(|f| f.is_finite()&&(0.0..=1.0).contains(&f))})
        .then_some(p.location.as_ref()).flatten()
}
impl Row{
    pub(crate) fn at(st:&State,memory:bool,index:usize)->Option<Self>{
        let (lease,mode)=st.top_location_scope?;
        if lease==0||mode!=memory||index>=6{return None;}
        Some(Self{lease,memory,index,target:measured(st.top.get(index)?,memory)?.clone()})
    }
    pub(crate) fn matches(&self,scope:Option<(u64,bool)>,rows:&[Process])->bool{
        scope==Some((self.lease,self.memory))&&rows.get(self.index).and_then(|p|measured(p,self.memory))==Some(&self.target)
    }
    pub(crate) fn current(&self,st:&State)->bool{self.matches(st.top_location_scope,&st.top)}
    fn widget(&self)->What{What::Widget(if self.memory{Island::Memory}else{Island::Cpu})}
}
#[derive(Default)]
pub(crate) struct Dispatch{generation:Arc<AtomicU64>}
impl Dispatch{
    pub(crate) fn retire(&self){self.generation.fetch_add(1,SeqCst);}
}
static BUSY:AtomicBool=AtomicBool::new(false);
static NATIVE_EPOCH:AtomicU64=AtomicU64::new(0);
pub(crate) fn retire_native(){NATIVE_EPOCH.fetch_add(1,SeqCst);}
struct Worker;
impl Drop for Worker{fn drop(&mut self){BUSY.store(false,SeqCst);}}

fn visible(h:isize,thread:u32)->bool{unsafe{
    let w=util::hwnd(h);let mut pid=0;
    if h==0||thread==0||GetWindowThreadProcessId(w,Some(&mut pid))!=thread||pid!=GetCurrentProcessId()
        ||!IsWindowVisible(w).as_bool()||IsIconic(w).as_bool(){return false;}
    let mut name=[0u16;32];let n=GetClassNameW(w,&mut name).max(0)as usize;
    let mut cloak=0u32;
    name[..n].iter().copied().eq("SmoothShell".encode_utf16())&&
        DwmGetWindowAttribute(w,DWMWA_CLOAKED,(&mut cloak as *mut u32).cast(),size_of::<u32>()as u32).is_ok()&&cloak==0
}}
fn pair(input:isize,show:isize,thread:u32)->bool{input!=show&&visible(input,thread)&&visible(show,thread)}
fn fresh_native(fresh:impl Fn()->bool,native:impl FnOnce()->bool)->bool{
    fresh()&&native()&&fresh()
}
fn current_screen(s:&Overlay)->bool{
    s.profile_inputs_ready()&&s.side!=Side::Gone&&!s.touch_workspace_blocked()
       &&pair(s.input,s.show,unsafe{GetCurrentThreadId()})
       &&!win::metric_invalidation_pending(s.input,s.show)
}
fn whole(w:f32,h:f32,r:Rect)->bool{
    [r.x,r.y,r.w,r.h,w,h].into_iter().all(f32::is_finite)
        &&r.x>=0.&&r.y>=0.&&r.w>0.&&r.h>0.&&r.right()<=w&&r.bottom()<=h
}
fn exact_row(app:&App,s:&Overlay,slot:Slot,from:Option<Rect>,shown:&What,top:bool,wants:impl Fn(&crate::ui::Spot)->bool)->bool{
    let Some(surface)=s.surface(slot).filter(|p|&p.what==shown)else{return false;};
    let mut hits=surface.page.order().into_iter().filter(|&p|{
        s.spot(slot,p).is_some_and(|(spot,r)|from.is_none_or(|from|from==r)
            &&wants(spot)&&whole(s.ctx.w,s.ctx.h,r)&&surface.page.whole_row_visible(p,surface.rect)
            &&(!top||{
                let m=0.5f32.min(r.w/4.).min(r.h/4.);
                [(r.cx(),r.cy()),(r.x+m,r.y+m),(r.right()-m,r.y+m),(r.x+m,r.bottom()-m),(r.right()-m,r.bottom()-m)]
                    .into_iter().all(|(x,y)|s.hit(&app.st,x,y)==Some((slot,Some(p))))
            }))
    });
    hits.next().is_some()&&hits.next().is_none()
}
impl App{
    fn metric_source(&self,row:&Row,monitor:isize)->Option<&Overlay>{
        (self.local_anchor_inputs_current()&&!self.game&&!self.soft&&row.current(&self.st)
            &&self.shown.panel.as_ref().is_some_and(|p|p.monitor==monitor&&p.what==row.widget()))
            .then(||self.screen(monitor)).flatten().filter(|s|current_screen(s))
    }
    pub(crate) fn open_metric_location_menu(&mut self,row:Row,at:At){
        if at.slot!=Slot::Pop||self.shown.menu.is_some(){return;}
        let Some(s)=self.metric_source(&row,at.monitor)else{return;};
        let menu=What::Menu(Menu::MetricLocation(row.clone()));
        if !exact_row(self,s,Slot::Pop,Some(at.from),&row.widget(),true,|spot|
            matches!(&spot.alt,Act::Open(what) if what==&menu)){return;}
        self.open_menu_with_keyboard(menu,at.monitor,at.x,at.y,at.keyboard);
    }
    pub(crate) fn open_metric_location(&mut self,row:Row,at:At){
        if at.slot!=Slot::Menu||!smooth_platform::elevated_input::medium_process(){return;}
        let menu=What::Menu(Menu::MetricLocation(row.clone()));
        if !self.shown.menu.as_ref().is_some_and(|p|p.monitor==at.monitor&&p.what==menu){return;}
        let Some(s)=self.metric_source(&row,at.monitor)else{return;};
        // The current menu may overlay its origin. Require the exact row
        // still arranged there and the chosen menu item itself topmost.
        if !exact_row(self,s,Slot::Pop,None,&row.widget(),false,|spot|
            matches!(&spot.alt,Act::Open(what) if what==&menu))
            || !exact_row(self,s,Slot::Menu,Some(at.from),&menu,true,|spot|
                matches!(&spot.act,Act::MetricFileLocation(current) if current==&row)){return;}
        let (input,show,thread)=(s.input,s.show,unsafe{GetCurrentThreadId()});
        let physical=|dip:f32,origin:i32,size:i32|{
            let p=(dip*s.scale).floor();
            (p.is_finite()&&p>=0.&&p<size as f32).then_some(())
                .and_then(|_|origin.checked_add(p as i32))
        };
        let (Some(x),Some(y))=(physical(at.from.cx(),s.m.x,s.m.w),physical(at.from.cy(),s.m.y,s.m.h))else{return;};
        let point=POINT{x,y};
        let (Some(a),Some(b))=(WindowBirth::capture(input),WindowBirth::capture(show))else{return;};
        let epoch=NATIVE_EPOCH.load(SeqCst);
        if !current_screen(s)||!win::pointer_over(input,point)||epoch!=NATIVE_EPOCH.load(SeqCst)||BUSY.swap(true,SeqCst){return;}
        let generation=self.metric_dispatch.generation.clone();let number=generation.load(SeqCst);
        let deadline=Instant::now()+Duration::from_secs(2);
        let started=std::thread::Builder::new().name("metric folder".into()).stack_size(512*1024).spawn(move||{
            let _guard=Worker;
            let lost=std::cell::Cell::new(false);
            let live=||{
                let fresh=||!lost.get()&&generation.load(SeqCst)==number&&Instant::now()<=deadline
                    &&NATIVE_EPOCH.load(SeqCst)==epoch;
                let allowed=fresh_native(fresh,||a.live()&&b.live()&&pair(input,show,thread)&&win::pointer_over(input,point));
                if !allowed{lost.set(true);}allowed
            };
            if live()&&unsafe{CoInitializeEx(None,COINIT_APARTMENTTHREADED)}.is_ok(){
                stats::open_location(&row.target,live);
                unsafe{CoUninitialize();}
            }
        });
        if started.is_err(){BUSY.store(false,SeqCst);}
    }
}

#[test]
fn metric_context_is_not_an_authority_for_an_out_of_bounds_row(){
    use smooth_core::rect;
    assert!(whole(300.,450.,rect(18.,412.,264.,38.)));
    for r in [rect(18.,413.,264.,38.),rect(18.,412.,283.,38.),rect(-1.,0.,10.,10.),rect(0.,0.,0.,10.),rect(0.,f32::NAN,10.,10.)]{
        assert!(!whole(300.,450.,r));
    }
}

#[test]
fn metric_generation_revoked_during_the_native_read_cannot_dispatch(){
    use std::cell::Cell;
    let current=Cell::new(true);
    assert!(fresh_native(||current.get(),||true));
    assert!(!fresh_native(||current.get(),||{current.set(false);true}));
    assert!(!fresh_native(||current.get(),||panic!("must not probe a retired request")));
}
