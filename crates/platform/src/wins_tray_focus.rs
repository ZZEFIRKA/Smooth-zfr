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
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
struct WindowBirth {handle:isize,pid:u32,thread:u32,process_created:u64,thread_created:u64}
impl WindowBirth {
    fn capture(h:isize)->Option<Self> {
        let target=hwnd(h);let (pid,thread)=raw_owner(target)?;
        let process_created=process_birth(pid)?;let thread_created=thread_birth(thread)?;
        (raw_owner(target)==Some((pid,thread))).then_some(Self{handle:h,pid,thread,process_created,thread_created})
    }
    fn live(&self)->bool {Self::capture(self.handle).as_ref()==Some(self)}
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
