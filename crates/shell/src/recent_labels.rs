//! Explicit read-only Recent view. Source menu and native app identity are
//! proved on the UI thread; the worker reads a bounded set of display names.
use crate::{acts::At,app::App,jobs::{Link,Msg},overlay::Slot,state::{Act,Menu,What},views::topic,win};
use smooth_core::recent_labels::{Read,Request,Target};
use std::sync::atomic::{AtomicBool,AtomicU64,Ordering::SeqCst};

static BUSY:AtomicBool=AtomicBool::new(false);
static CURRENT:AtomicU64=AtomicU64::new(0);
/// Close/replacement cancels work not yet read and discards an already
/// running native call's return. This is not a periodic history watcher.
pub(crate) fn cancel_worker(){CURRENT.store(0,SeqCst);}
struct Worker;
impl Drop for Worker{fn drop(&mut self){BUSY.store(false,SeqCst);}}
fn start_worker(link:&Link,request:Request){
    if BUSY.swap(true,SeqCst){link.send(Msg::AppRecent(request,Read::Unavailable));return;}
    CURRENT.store(request.serial,SeqCst);
    let worker=link.clone();let asked=request.clone();
    let spawned=std::thread::Builder::new().name("recent labels".into()).stack_size(512*1024).spawn(move||{
        let _busy=Worker;
        let serial=asked.serial;let current=||CURRENT.load(SeqCst)==serial;
        if !current(){return;}
        use windows::Win32::System::Com::{CoInitializeEx,CoUninitialize,COINIT_MULTITHREADED};
        let result=if unsafe{CoInitializeEx(None,COINIT_MULTITHREADED)}.is_ok(){
            let r=smooth_platform::recent_labels::read(&asked.target,&current);unsafe{CoUninitialize();}r
        }else{Read::Unavailable};
        if current(){worker.send(Msg::AppRecent(asked,result));}
    });
    if spawned.is_err(){cancel_worker();BUSY.store(false,SeqCst);link.send(Msg::AppRecent(request,Read::Unavailable));}
}
impl App{
    fn current_recent_scope(&self,r:&Request)->bool{
        self.local_anchor_inputs_current()&&r.epoch==win::display_epoch()&&
        self.shown.menu.as_ref().is_some_and(|p|p.monitor==r.monitor&&p.what==What::Menu(Menu::AppRecent(r.serial)))&&
        self.screen(r.monitor).is_some_and(|s|s.input==r.input&&s.profile_inputs_ready())&&
        self.st.app_recent_target(r.target.aumid(),r.monitor).as_ref()==Some(&r.target)&&
        self.st.recent_label_view.active(r.serial,r.monitor).is_some_and(|(active,_)|active==r)
    }
    pub(crate) fn open_app_recent(&mut self,target:Target,at:At){
        // Never start from a guessed app row, arbitrary command, or another
        // current app's menu. Check the actual drawn action at the receipt.
        if !self.local_anchor_inputs_current()||at.slot!=Slot::Menu||
            self.st.app_recent_target(target.aumid(),at.monitor).as_ref()!=Some(&target)||
            !self.shown.menu.as_ref().is_some_and(|p|p.monitor==at.monitor&&p.what==What::Menu(Menu::App(target.aumid().into()))){return;}
        let Some(screen)=self.screen(at.monitor).filter(|s|s.profile_inputs_ready())else{return;};
        let Some(surface)=screen.surface(Slot::Menu).filter(|p|p.what==What::Menu(Menu::App(target.aumid().into())))else{return;};
        if !surface.page.order().into_iter().any(|place|screen.spot(Slot::Menu,place).is_some_and(|(s,r)|r==at.from&&
            matches!(&s.act,Act::ReadAppRecent(current) if current==&target)&&screen.hit(&self.st,r.cx(),r.cy())==Some((Slot::Menu,Some(place))))){return;}
        let input=screen.input;let epoch=win::display_epoch();let monitor=at.monitor;
        self.close_menu();
        if !self.local_anchor_inputs_current()||epoch!=win::display_epoch()||
            !self.screen(monitor).is_some_and(|s|s.input==input&&s.profile_inputs_ready())||self.st.app_recent_target(target.aumid(),monitor).as_ref()!=Some(&target){return;}
        let Some(request)=self.st.recent_label_view.begin(target,monitor,input,epoch)else{return;};
        self.open_menu_with_keyboard(What::Menu(Menu::AppRecent(request.serial)),monitor,at.x,at.y,at.keyboard);
        if self.current_recent_scope(&request){
            if smooth_platform::recent_labels::tracking_limit().is_some(){start_worker(&self.link,request);}
            else{self.st.recent_label_view.enforce_privacy(None);}
        }else{self.st.recent_label_view.retire();}
    }
    pub(crate) fn retire_stale_app_recent(&mut self){
        let Some((serial,monitor))=self.shown.menu.as_ref().and_then(|p|
            if let What::Menu(Menu::AppRecent(serial))=p.what{Some((serial,p.monitor))}else{None})else{return;};
        let current=self.st.recent_label_view.active(serial,monitor).is_some_and(|(r,_)|self.current_recent_scope(r));
        if !current{self.close_menu();return;}
        // No background history query. Recheck only the privacy policy while
        // this explicit view is live, before any new paint, and remove cached
        // labels immediately. Denial stays terminal until another user click.
        if self.st.recent_label_view.active(serial,monitor).is_some_and(|(_,r)|matches!(r,Some(Read::Disabled))){return;}
        let limit=smooth_platform::recent_labels::tracking_limit();
        if self.st.recent_label_view.enforce_privacy(limit){
            if limit.is_none(){cancel_worker();}
            self.dirty|=topic::VIEW;
        }
    }
    pub(crate) fn finish_app_recent(&mut self,request:Request,result:Read){
        if !self.current_recent_scope(&request){return;}
        // Revoke even an already displayed result if administrator/user
        // policy changed. A denied old worker cannot revive the labels.
        let limit=smooth_platform::recent_labels::tracking_limit();
        if self.st.recent_label_view.enforce_privacy(limit){
            if limit.is_none(){cancel_worker();}
            self.dirty|=topic::VIEW;
        }
        if self.st.recent_label_view.accept(&request,true,limit,result){self.dirty|=topic::VIEW;}
    }
}
