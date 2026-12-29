use crate::util::hwnd;
use windows::Win32::{System::Threading::*,Foundation::*,UI::WindowsAndMessaging::*};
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
