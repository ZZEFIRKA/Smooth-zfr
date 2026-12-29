//! Native group Apply owns one actual UI-thread input/glass pair. The group
//! worker never trusts delayed UI events or a newly visible/reused HWND.
use std::{cell::RefCell,sync::{Arc,Weak}};
use windows::Win32::{Foundation::HWND,Graphics::Dwm::{DwmGetWindowAttribute,DWMWA_CLOAKED},
    System::Threading::{GetCurrentProcessId,GetCurrentThreadId},UI::WindowsAndMessaging::{
        GetAncestor,GetWindowThreadProcessId,IsWindow,IsWindowVisible,IsIconic,GA_ROOT}};
#[path="power_brightness_group_view_model.rs"]
mod model;
use model::{Latch,Observed,Owner};

// Registered only after an accepted explicit Apply on the owning UI thread;
// WndProc can retire this same batch synchronously without borrowing App.
thread_local!{static ACTIVE:RefCell<Option<Weak<Latch>>>=const{RefCell::new(None)};}

#[derive(Clone)]
pub struct GroupView(Arc<Latch>);
impl std::fmt::Debug for GroupView{
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.write_str("GroupView(<local window receipt>)")}
}
fn observe(raw:isize)->Option<Observed>{
    let h=HWND(raw as _);
    unsafe{
        if !IsWindow(Some(h)).as_bool()||GetAncestor(h,GA_ROOT)!=h{return None;}
        let mut pid=0;let thread=GetWindowThreadProcessId(h,Some(&mut pid));
        if pid==0||thread==0{return None;}
        let visible=IsWindowVisible(h).as_bool();let iconic=IsIconic(h).as_bool();
        if !visible||iconic{return None;}
        let mut cloak=0u32;
        DwmGetWindowAttribute(h,DWMWA_CLOAKED,(&mut cloak as *mut u32).cast(),size_of::<u32>()as u32).ok()?;
        // Reject ownership changes during the native visibility observations.
        let mut again=0;
        if GetWindowThreadProcessId(h,Some(&mut again))!=thread||again!=pid||!IsWindowVisible(h).as_bool()||IsIconic(h).as_bool(){return None;}
        Some(Observed{pid,thread,visible,iconic,uncloaked:cloak==0})
    }
}
impl GroupView{
    pub fn capture(input:isize,show:isize)->Option<Self>{
        let owner=Owner::new(input,show,unsafe{GetCurrentProcessId()},unsafe{GetCurrentThreadId()})?;
        let view=Self(Arc::new(Latch::new(owner)));
        ACTIVE.with_borrow_mut(|slot|{
            if let Some(old)=slot.take().and_then(|old|old.upgrade()){old.retire();}
            *slot=Some(Arc::downgrade(&view.0));
        });
        view.current().then_some(view)
    }
    pub(super) fn current(&self)->bool{self.0.current(|owner|owner.proves(observe))}
    /// Notify the exact currently registered pair before queuing the hide,
    /// minimize or destroy event. A later ShowWindow cannot undo retirement.
    pub fn retire_window(window:isize){Self::with_active(|view|view.retire_window(window));}
    /// Global session/display topology invalidation, not another pane hiding.
    pub fn retire_all(){Self::with_active(Latch::retire);}
    fn with_active(f:impl FnOnce(&Latch)){
        let _=ACTIVE.try_with(|slot|{
            // No App callback, native call or blocking lock inside WndProc.
            if let Ok(slot)=slot.try_borrow(){if let Some(view)=slot.as_ref().and_then(Weak::upgrade){f(&view);}}
        });
    }
}

#[cfg(test)]
#[test]
fn group_view_native_hidden_fixture_cannot_authorize_any_write(){
    use windows::{core::w,Win32::UI::WindowsAndMessaging::{CreateWindowExW,DestroyWindow,WINDOW_EX_STYLE,WS_POPUP}};
    let make=||unsafe{CreateWindowExW(WINDOW_EX_STYLE(0),w!("STATIC"),w!(""),WS_POPUP,
        0,0,1,1,None,None,None,None)};
    let input=make().unwrap();let show=make().unwrap();
    // Never show the synthetic fixture or call any brightness backend.
    assert!(GroupView::capture(input.0 as isize,show.0 as isize).is_none());
    assert!(GroupView::capture(input.0 as isize,input.0 as isize).is_none());
    unsafe{DestroyWindow(show).unwrap();DestroyWindow(input).unwrap();}
}
