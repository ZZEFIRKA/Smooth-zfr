//! Explicit read-only Recent view. Source menu and native app identity are
//! proved on the UI thread; the worker reads a bounded set of display names.
use crate::{acts::At,app::App,jobs::{Link,Msg},overlay::{Overlay,Side,Slot},state::{Act,Menu,What},views::topic,win};
use smooth_core::recent_labels::{Read,Request,Target};
use std::sync::atomic::{AtomicBool,AtomicU64,Ordering::SeqCst};

static BUSY:AtomicBool=AtomicBool::new(false);
static CURRENT:AtomicU64=AtomicU64::new(0);
/// Close/replacement cancels work not yet read and discards an already
/// running native call's return. This is not a periodic history watcher.
pub(crate) fn cancel_worker(){CURRENT.store(0,SeqCst);}
struct Worker;
impl Drop for Worker{fn drop(&mut self){BUSY.store(false,SeqCst);}}
fn recent_native_window(h:isize)->bool{
    use smooth_platform::util;
    use windows::Win32::{Graphics::Dwm::{DwmGetWindowAttribute,DWMWA_CLOAKED},
        System::Threading::GetCurrentProcessId,UI::WindowsAndMessaging::*};
    unsafe{
        let w=util::hwnd(h);let mut pid=0u32;
        if h==0||!IsWindow(Some(w)).as_bool()||!IsWindowVisible(w).as_bool()||IsIconic(w).as_bool()||GetWindowThreadProcessId(w,Some(&mut pid))==0||pid!=GetCurrentProcessId(){return false;}
        let mut cloaked=0u32;
        DwmGetWindowAttribute(w,DWMWA_CLOAKED,&mut cloaked as *mut _ as _,size_of::<u32>()as u32).is_ok()&&cloaked==0
    }
}
fn recent_visible_pair(input:isize,show:isize,mut visible:impl FnMut(isize)->bool)->bool{
    input!=0&&show!=0&&input!=show&&visible(input)&&visible(show)
}
fn recent_read_current(retired:&std::cell::Cell<bool>,fresh:bool,input:isize,show:isize,visible:impl FnMut(isize)->bool)->bool{
    if retired.get(){return false;}
    let current=fresh&&recent_visible_pair(input,show,visible);
    if !current{retired.set(true);}current
}
fn recent_delivery(same_serial:bool,visible:bool,result:Read)->Option<Read>{
    same_serial.then_some(if visible{result}else{Read::Unavailable})
}
fn recent_screen_current(s:&Overlay)->bool{
    s.profile_inputs_ready()&&s.side!=Side::Gone&&!s.touch_workspace_blocked()&&recent_visible_pair(s.input,s.show,recent_native_window)
}
fn start_worker(link:&Link,request:Request,show:isize){
    if BUSY.swap(true,SeqCst){link.send(Msg::AppRecent(request,Read::Unavailable));return;}
    CURRENT.store(request.serial,SeqCst);
    let worker=link.clone();let asked=request.clone();
    let spawned=std::thread::Builder::new().name("recent labels".into()).stack_size(512*1024).spawn(move||{
        let _busy=Worker;
        // The native HWND can hide before its shell event reaches the UI
        // thread. Retire this one read at the first missed proof; do not
        // revive it if the same HWND later becomes visible.
        let retired=std::cell::Cell::new(false);
        let current=||recent_read_current(&retired,CURRENT.load(SeqCst)==asked.serial,asked.input,show,recent_native_window);
        use windows::Win32::System::Com::{CoInitializeEx,CoUninitialize,COINIT_MULTITHREADED};
        let result=if current()&&unsafe{CoInitializeEx(None,COINIT_MULTITHREADED)}.is_ok(){
            let r=smooth_platform::recent_labels::read(&asked.target,&current);unsafe{CoUninitialize();}r
        }else{Read::Unavailable};
        let visible=current();
        // An observed hide cannot leave the same explicit view pending if
        // the HWND is shown again before the UI processes its message.
        if let Some(result)=recent_delivery(CURRENT.load(SeqCst)==asked.serial,visible,result){
            worker.send(Msg::AppRecent(asked,result));
        }
    });
    if spawned.is_err(){cancel_worker();BUSY.store(false,SeqCst);link.send(Msg::AppRecent(request,Read::Unavailable));}
}
impl App{
    fn current_recent_scope(&self,r:&Request)->Option<isize>{
        if !self.local_anchor_inputs_current()||r.epoch!=win::display_epoch()||
            !self.shown.menu.as_ref().is_some_and(|p|p.monitor==r.monitor&&p.what==What::Menu(Menu::AppRecent(r.serial)))||
            self.st.app_recent_target(r.target.aumid(),r.monitor).as_ref()!=Some(&r.target)||
            !self.st.recent_label_view.active(r.serial,r.monitor).is_some_and(|(active,_)|active==r){return None;}
        self.screen(r.monitor).filter(|s|s.input==r.input&&recent_screen_current(s)).map(|s|s.show)
    }
    pub(crate) fn open_app_recent(&mut self,target:Target,at:At){
        // Never start from a guessed app row, arbitrary command, or another
        // current app's menu. Check the actual drawn action at the receipt.
        if !self.local_anchor_inputs_current()||at.slot!=Slot::Menu||
            self.st.app_recent_target(target.aumid(),at.monitor).as_ref()!=Some(&target)||
            !self.shown.menu.as_ref().is_some_and(|p|p.monitor==at.monitor&&p.what==What::Menu(Menu::App(target.aumid().into()))){return;}
        let Some(screen)=self.screen(at.monitor).filter(|s|recent_screen_current(s))else{return;};
        let Some(surface)=screen.surface(Slot::Menu).filter(|p|p.what==What::Menu(Menu::App(target.aumid().into())))else{return;};
        if !surface.page.order().into_iter().any(|place|screen.spot(Slot::Menu,place).is_some_and(|(s,r)|r==at.from&&
            matches!(&s.act,Act::ReadAppRecent(current) if current==&target)&&screen.hit(&self.st,r.cx(),r.cy())==Some((Slot::Menu,Some(place))))){return;}
        let input=screen.input;let epoch=win::display_epoch();let monitor=at.monitor;
        self.close_menu();
        if !self.local_anchor_inputs_current()||epoch!=win::display_epoch()||
            !self.screen(monitor).is_some_and(|s|s.input==input&&recent_screen_current(s))||self.st.app_recent_target(target.aumid(),monitor).as_ref()!=Some(&target){return;}
        let Some(request)=self.st.recent_label_view.begin(target,monitor,input,epoch)else{return;};
        self.open_menu_with_keyboard(What::Menu(Menu::AppRecent(request.serial)),monitor,at.x,at.y,at.keyboard);
        if let Some(show)=self.current_recent_scope(&request){
            if smooth_platform::recent_labels::tracking_limit().is_some(){start_worker(&self.link,request,show);}
            else{self.st.recent_label_view.enforce_privacy(None);}
        }else{self.st.recent_label_view.retire();}
    }
    pub(crate) fn retire_stale_app_recent(&mut self){
        let Some((serial,monitor))=self.shown.menu.as_ref().and_then(|p|
            if let What::Menu(Menu::AppRecent(serial))=p.what{Some((serial,p.monitor))}else{None})else{return;};
        let current=self.st.recent_label_view.active(serial,monitor).is_some_and(|(r,_)|self.current_recent_scope(r).is_some());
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
        if self.current_recent_scope(&request).is_none(){
            if self.shown.menu.as_ref().is_some_and(|p|p.monitor==request.monitor&&p.what==What::Menu(Menu::AppRecent(request.serial)))
                &&self.st.recent_label_view.active(request.serial,request.monitor).is_some_and(|(r,_)|r==&request){self.close_menu();}
            return;
        }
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

#[test]
fn native_hidden_recent_windows_cannot_start_or_resume_a_read(){
    use windows::{core::w,Win32::{Foundation::HWND,UI::WindowsAndMessaging::*}};
    struct Fixture(HWND);
    impl Drop for Fixture{fn drop(&mut self){unsafe{let _=DestroyWindow(self.0);}}}
    let make=||Fixture(unsafe{CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW,w!("Static"),w!("Synthetic Recent proof"),
        WS_POPUP,0,0,1,1,None,None,None,None).unwrap()});
    // Hidden native windows only. Do not query shell history or show a window.
    let input=make();let show=make();
    let (a,b)=(input.0.0 as isize,show.0.0 as isize);
    assert!(!recent_native_window(a)&&!recent_native_window(b));
    let denied=std::cell::Cell::new(false);
    assert!(!recent_read_current(&denied,true,a,b,recent_native_window));
    let accepted=std::cell::Cell::new(false);
    assert!(recent_read_current(&accepted,true,a,b,|h|h==a||h==b));
    assert!(!recent_read_current(&accepted,true,a,b,|h|h==a),"both exact source windows must remain visible");
    assert!(!recent_read_current(&accepted,true,a,b,|_|true),"restored visibility never revives a retired read");
    assert!(!recent_visible_pair(a,a,|_|true));
    let unavailable=recent_delivery(true,false,Read::labels(["synthetic".into()]));
    assert!(matches!(unavailable,Some(Read::Unavailable)));
    assert!(matches!(recent_delivery(true,true,Read::Disabled),Some(Read::Disabled)));
    assert!(recent_delivery(false,false,Read::labels(["discarded".into()])).is_none());
}
