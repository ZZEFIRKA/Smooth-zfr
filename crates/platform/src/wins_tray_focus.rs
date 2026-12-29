//! A denied native tray callback may have one already-open taskbar window
//! of that exact callback process. No hidden-window discovery/forcing, input
//! injection, compatibility switch, elevated RPC or broad foreground grant.
use super::*;
use crate::tray::{self,Icon,PopupOwner};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo,LASTINPUTINFO};
fn input_stamp()->Option<u32> {
    let mut i=LASTINPUTINFO{cbSize:size_of::<LASTINPUTINFO>() as u32,dwTime:0};
    unsafe{GetLastInputInfo(&mut i).as_bool().then_some(i.dwTime)}
}

fn filetime(t:FILETIME)->u64 {(u64::from(t.dwHighDateTime)<<32)|u64::from(t.dwLowDateTime)}
fn process_birth(pid:u32)->Option<u64> {
    unsafe {
        let p=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,false,pid).ok()?;
        let (mut c,mut e,mut k,mut u)=(FILETIME::default(),FILETIME::default(),FILETIME::default(),FILETIME::default());
        let result=GetProcessTimes(p,&mut c,&mut e,&mut k,&mut u);let _=CloseHandle(p);result.ok()?;
        let birth=filetime(c);(birth!=0).then_some(birth)
    }
}
/// Read-only process lifetime stamp for a rendered preview's listed
/// content PID and actual owning frame. Refuse an unreadable process;
/// a newer process can reuse the same numeric PID.
pub fn preview_process_birth(pid:u32)->Option<u64>{(pid!=0).then(||process_birth(pid)).flatten()}
fn thread_birth(tid:u32)->Option<u64> {
    unsafe {
        let t=OpenThread(THREAD_QUERY_LIMITED_INFORMATION,false,tid).ok()?;
        let (mut c,mut e,mut k,mut u)=(FILETIME::default(),FILETIME::default(),FILETIME::default(),FILETIME::default());
        let result=GetThreadTimes(t,&mut c,&mut e,&mut k,&mut u);let _=CloseHandle(t);result.ok()?;
        let birth=filetime(c);(birth!=0).then_some(birth)
    }
}
fn raw_owner(h:HWND)->Option<(u32,u32)> {
    if h.is_invalid()||!unsafe{IsWindow(Some(h))}.as_bool(){return None;}
    let mut p=0;let t=unsafe{GetWindowThreadProcessId(h,Some(&mut p))};
    (p!=0&&t!=0).then_some((p,t))
}
/// Read-only identity of one live HWND and its process and thread lifetimes.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct WindowBirth {handle:isize,pid:u32,thread:u32,process_created:u64,thread_created:u64}
impl WindowBirth {
    pub fn pid(&self)->u32 {self.pid}
    pub fn capture(h:isize)->Option<Self> {
        let target=hwnd(h);let (pid,thread)=raw_owner(target)?;
        let process_created=process_birth(pid)?;let thread_created=thread_birth(thread)?;
        (raw_owner(target)==Some((pid,thread))).then_some(Self{handle:h,pid,thread,process_created,thread_created})
    }
    pub fn live(&self)->bool {Self::capture(self.handle).as_ref()==Some(self)}
}

/// A shell FLASH is only a wake. Require the current normal taskbar
/// HWND, its raw process/thread birth and the listed content process lifetime,
/// and fresh native AUMID/executable matching the cached window. A name from
/// the catalog or a recycled HWND alone is never evidence of chat activity.
/// The result is a presentation label, not a launch authority.
pub fn messenger_attention(w: &Win) -> Option<&'static str> {
    if w.hwnd == 0 || w.pid == 0 || w.exe.is_empty() { return None; }
    let h = hwnd(w.hwnd);
    let birth = WindowBirth::capture(w.hwnd)?;
    let listed_birth = process_birth(w.pid)?;
    if !on_taskbar(h) || !matches_listed_pid(w.hwnd, w.pid) { return None; }
    let current = owner_of(h, w.pid)?;
    attention_identity(w, &current, birth.live()
        && process_birth(w.pid) == Some(listed_birth)
        && matches_listed_pid(w.hwnd, w.pid) && on_taskbar(h))
}
fn attention_identity(w: &Win, current: &Owner, live: bool) -> Option<&'static str> {
    if !live || w.pid == 0 || current.pid != w.pid || current.exe.is_empty()
        || !current.exe.eq_ignore_ascii_case(&w.exe)
        || !current.aumid.eq_ignore_ascii_case(&w.aumid) { return None; }
    smooth_core::messenger::attention_app(&current.aumid, &current.exe)
}
#[test]
fn attention_identity_rejects_replaced_unknown_and_conflicting_sources() {
    let w=Win { hwnd:1, title:"Fixture".into(), aumid:"Telegram.TelegramDesktop".into(),
        exe:r"C:\Fixture\Telegram.exe".into(), pid:7, minimized:false, extent:(1,1), monitor:1 };
    let mut owner=Owner {aumid:w.aumid.clone(),exe:w.exe.clone(),pid:w.pid};
    assert_eq!(attention_identity(&w,&owner,true),Some("Telegram"));
    assert_eq!(attention_identity(&w,&owner,false),None);
    owner.pid=8;
    assert_eq!(attention_identity(&w,&owner,true),None);
    owner.pid=7;owner.exe=r"C:\Different\Telegram.exe".into();
    assert_eq!(attention_identity(&w,&owner,true),None);
    owner.exe=w.exe.clone();owner.aumid="Discord.exe".into();
    assert_eq!(attention_identity(&w,&owner,true),None);
}

/// The exact former foreground of the real tray click. Returning it later
/// requires the same own input HWND still in front and the former HWND's
/// process/thread birth; never synthesize input or restore a minimized app.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct TrayReturn(WindowBirth);
impl TrayReturn {
    pub fn hwnd(&self)->isize{self.0.handle}
    pub fn current(&self)->bool{self.0.live()}
    pub fn capture(previous:isize)->Option<Self> {
        let proof=WindowBirth::capture(previous)?;
        (proof.pid!=unsafe{GetCurrentProcessId()}&&visible_target(hwnd(previous))&&proof.live()).then_some(Self(proof))
    }
    pub fn return_if_owned(&self,input:isize,stamp:u32)->bool {
        let w=hwnd(self.0.handle);let holder=hwnd(input);
        if input==0||foreground()!=input||input_stamp()!=Some(stamp)||pid(holder)!=unsafe{GetCurrentProcessId()}
            ||!self.0.live()||!visible_target(w)||unsafe{IsIconic(w)}.as_bool(){return false;}
        unsafe {
            if !self.0.live()||!visible_target(w)||IsIconic(w).as_bool()||GetForegroundWindow()!=holder||pid(holder)!=GetCurrentProcessId()||input_stamp()!=Some(stamp){return false;}
            let _=SetForegroundWindow(w);GetForegroundWindow()==w
        }
    }
}

/// Same normal taskbar filter as Lister, plus raw and listed owner equality.
/// A hidden tray callback HWND, hosted frame with different raw/content PID,
/// taskbar exclusions and empty-title helper windows are not candidates.
fn raw_task_candidate(h:HWND,owner:u32)->bool {
    owner!=0&&pid(h)==owner&&on_taskbar(h)&&!title(id(h)).is_empty()
}
fn task_candidate(h:HWND,owner:u32)->bool {raw_task_candidate(h,owner)&&listed_pid(h)==owner}
fn exactly_one<T>(mut candidates:impl Iterator<Item=T>)->Option<T> {
    let first=candidates.next()?;candidates.next().is_none().then_some(first)
}
fn normal_outcome(focused:bool,accepted:bool)->Activation {
    if focused{Activation::Focused}else if accepted{Activation::Pending}else{Activation::Unavailable}
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct TrayWindow {birth:WindowBirth,class:String,title:String}
impl TrayWindow {
    pub fn handle(&self)->isize {self.birth.handle}
    pub fn owner(&self)->u32 {self.birth.pid}
    fn capture(h:isize,owner:u32,created:u64)->Option<Self> {
        let w=hwnd(h);let birth=WindowBirth::capture(h)?;
        if birth.pid!=owner||birth.process_created!=created||!task_candidate(w,owner){return None;}
        let class=class(w);let title=title(h);
        (!class.is_empty()&&!title.is_empty()&&birth.live()).then_some(Self{birth,class,title})
    }
    fn live(&self)->bool {Self::capture(self.handle(),self.owner(),self.birth.process_created).as_ref()==Some(self)}
    pub fn still_sole(&self)->bool {sole_tray_window(self.owner(),self.birth.process_created).as_ref()==Some(self)}
    /// A same-process modal may legitimately receive the keyboard, but a
    /// different process/root or hidden last-active popup never does.
    fn target(&self)->Option<WindowBirth> {
        let w=hwnd(self.handle());let target=activation_target(w)?;
        let t=WindowBirth::capture(id(target))?;
        (t.pid==self.owner()&&t.process_created==self.birth.process_created&&self.live()&&t.live()).then_some(t)
    }
    pub fn focused(&self)->bool {
        if !self.live(){return false;}
        let w=hwnd(self.handle());let Some(target)=self.target() else{return false;};
        unsafe {
            let front=GetForegroundWindow();
            let selected=!IsIconic(w).as_bool() && pid(front)==self.owner() &&
                (front==w||front==hwnd(target.handle)) && visible_target(front)&&!IsIconic(front).as_bool();
            selected&&self.birth.live()&&target.live()&&GetForegroundWindow()==front&&pid(front)==self.owner()
        }
    }
    fn owner_matches(&self,icon:&Icon,owner:&PopupOwner)->bool {
        owner.pid()==self.owner()&&owner.process_created()==self.birth.process_created&&tray::popup_owner(icon).as_ref()==Some(owner)
    }
    /// Confirm only a normal, currently focused taskbar root of this live
    /// tray registration. A hidden callback HWND is never a window target.
    pub fn from_tray_foreground(icon:&Icon,owner:&PopupOwner)->Option<Self>{
        if owner.pid()==0||is_shell(owner.pid())||owner.pid()==unsafe{GetCurrentProcessId()}
            ||tray::popup_owner(icon).as_ref()!=Some(owner){return None;}
        let front=foreground();
        let target=Self::capture(root_owner(front),owner.pid(),owner.process_created())?;
        (target.focused()&&target.visible_front(front)&&foreground()==front&&target.owner_matches(icon,owner)).then_some(target)
    }
    fn same_toggle_window(&self,other:&Self)->bool{self.birth==other.birth&&self.class==other.class}
    fn visible_front(&self,front:isize)->bool{
        if !self.live(){return false;}
        // A tray callback and its app's visible root may use different GUI
        // threads. Do not minimize a native menu on either thread.
        let Some((_,thread))=raw_owner(hwnd(front)) else{return false;};
        let mut info=GUITHREADINFO{cbSize:size_of::<GUITHREADINFO>()as u32,..Default::default()};
        if unsafe{GetGUIThreadInfo(thread,&mut info)}.is_err()||
            (info.flags.contains(GUI_INMENUMODE)||info.flags.contains(GUI_POPUPMENUMODE)||info.flags.contains(GUI_SYSTEMMENUMODE))||!info.hwndMenuOwner.is_invalid(){return false;}
        let Some(target)=self.target() else{return false;};
        let w=hwnd(self.handle());let f=hwnd(front);
        unsafe{ (f==w||f==hwnd(target.handle))&&pid(f)==self.owner()
            &&visible_target(w)&&visible_target(f)&&!IsIconic(w).as_bool()&&!IsIconic(f).as_bool()
            &&self.birth.live()&&target.live() }
    }
    /// Title changes are ordinary app behavior. Retake a current taskbar
    /// proof, but never accept another HWND/class/process/thread birth.
    pub fn reprove_toggle(&self,icon:&Icon,owner:&PopupOwner,stamp:u32,borrow:Option<(isize,TrayReturn)>)->Option<Self>{
        use smooth_core::tray_menu::PopupSample;
        let fresh=Self::capture(self.handle(),self.owner(),self.birth.process_created)?;
        if !fresh.same_toggle_window(self)||!fresh.owner_matches(icon,owner)
            ||input_stamp()!=Some(stamp)||tray::popup_sample(icon,owner)!=PopupSample::Idle{return None;}
        let actual=foreground();
        let proved=fresh.visible_front(actual)||borrow.is_some_and(|(holder,prior)|
            holder!=0&&holder==actual&&pid(hwnd(holder))==unsafe{GetCurrentProcessId()}
            &&prior.current()&&fresh.visible_front(prior.hwnd()));
        (proved&&foreground()==actual&&input_stamp()==Some(stamp)&&fresh.owner_matches(icon,owner)).then_some(fresh)
    }
    /// One fixed ordinary minimize command, giving the app its own
    /// WM_SYSCOMMAND handling. No SW_HIDE, close, kill or elevated relay.
    pub fn minimize_tray_toggle(&self,icon:&Icon,owner:&PopupOwner,stamp:u32,borrow:Option<(isize,TrayReturn)>)->bool{
        let Some(target)=self.reprove_toggle(icon,owner,stamp,borrow) else{return false;};
        if target.reprove_toggle(icon,owner,stamp,borrow).as_ref()!=Some(&target){return false;}
        unsafe{PostMessageW(Some(hwnd(target.handle())),WM_SYSCOMMAND,WPARAM(SC_MINIMIZE as usize),LPARAM(0)).is_ok()}
    }
    fn authorized(&self,holder:isize,stamp:u32,icon:&Icon,owner:&PopupOwner,monitor:Option<isize>)->bool {
        holder!=0&&self.still_sole()&&self.owner_matches(icon,owner)&&monitor.is_none_or(|m|on_monitor(self.handle(),m))
            &&foreground()==holder&&input_stamp()==Some(stamp)
    }
    /// One normal request under an explicit, still-current foreground lease.
    /// Reprove native registration, exact owner/sole target, and input at
    /// every mutation boundary. No initial compatibility input or helper.
    pub fn activate(&self,holder:isize,stamp:u32,icon:&Icon,owner:&PopupOwner,initial:bool,monitor:Option<isize>)->Activation {
        if !self.owner_matches(icon,owner)||input_stamp()!=Some(stamp){return Activation::Unavailable;}
        if self.focused(){return Activation::Focused;}
        if !self.authorized(holder,stamp,icon,owner,monitor){return Activation::Unavailable;}
        let w=hwnd(self.handle());
        let accepted=unsafe {
            if IsIconic(w).as_bool(){
                // Ask for restore only on the explicit initial click, never
                // repeatedly force a window that remains minimized.
                if !initial{return Activation::Pending;}
                if !self.authorized(holder,stamp,icon,owner,monitor)||!self.live()
                    ||foreground()!=holder||input_stamp()!=Some(stamp){return Activation::Unavailable;}
                if IsIconic(w).as_bool(){
                    let requested=ShowWindowAsync(w,SW_RESTORE).as_bool();
                    if self.focused(){return Activation::Focused;}
                    if IsIconic(w).as_bool(){return if requested{Activation::Pending}else{Activation::Unavailable};}
                }
            }
            let Some(target)=self.target() else{return Activation::Unavailable;};
            if !self.authorized(holder,stamp,icon,owner,monitor)||self.target()!=Some(target)||!target.live()
                ||monitor.is_some_and(|m|!on_monitor(self.handle(),m)||!on_monitor(target.handle,m))
                ||foreground()!=holder||input_stamp()!=Some(stamp){return Activation::Unavailable;}
            SetForegroundWindow(hwnd(target.handle)).as_bool()
        };
        normal_outcome(self.focused(),accepted)
    }
}

/// Enumerate only current, normal taskbar windows of the exact callback
/// process. A second eligible window or failed enumeration stops the fallback.
/// No dependence on ordering, cached title guesses, or another process.
pub fn sole_tray_window(owner:u32,created:u64)->Option<TrayWindow> {
    if owner==0||created==0||owner==unsafe{GetCurrentProcessId()}||is_shell(owner)||process_birth(owner)!=Some(created){return None;}
    struct Search {owner:u32,found:Vec<isize>}
    unsafe extern "system" fn add(h:HWND,l:LPARAM)->BOOL {
        let state=unsafe{&mut *(l.0 as *mut Search)};
        // A different hosted content PID is still ambiguity for the raw owner.
        if raw_task_candidate(h,state.owner){state.found.push(id(h));}
        (state.found.len()<2).into()
    }
    let mut state=Search{owner,found:Vec::with_capacity(2)};
    if unsafe{EnumWindows(Some(add),LPARAM(&mut state as *mut _ as isize))}.is_err(){return None;}
    let h=exactly_one(state.found.into_iter())?;
    TrayWindow::capture(h,owner,created)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeat_toggle_target_keeps_dynamic_title_but_not_recycled_identity(){
        let old=TrayWindow{birth:WindowBirth{handle:10,pid:20,thread:30,process_created:40,thread_created:50},
            class:"Application".into(),title:"Old title".into()};
        let mut title=old.clone();title.title="New title".into();
        assert!(old.same_toggle_window(&title));
        let mut changed=old.clone();changed.birth.thread_created+=1;assert!(!old.same_toggle_window(&changed));
        changed=old.clone();changed.birth.process_created+=1;assert!(!old.same_toggle_window(&changed));
        changed=old.clone();changed.birth.handle+=1;assert!(!old.same_toggle_window(&changed));
        changed=old.clone();changed.birth.pid+=1;assert!(!old.same_toggle_window(&changed));
        changed=old.clone();changed.class="Other".into();assert!(!old.same_toggle_window(&changed));
    }
    #[test]
    fn a_denied_tray_click_never_chooses_between_eligible_windows() {
        assert_eq!(exactly_one([].into_iter()),None::<u32>);
        assert_eq!(exactly_one([11].into_iter()),Some(11));
        assert_eq!(exactly_one([11,12].into_iter()),None);
        assert_eq!(exactly_one([12,11].into_iter()),None);
    }
    #[test]
    fn normal_foreground_refusal_never_becomes_a_compatibility_retry() {
        assert_eq!(normal_outcome(false,false),Activation::Unavailable);
        assert_eq!(normal_outcome(false,true),Activation::Pending);
        assert_eq!(normal_outcome(true,false),Activation::Focused);
    }
}
