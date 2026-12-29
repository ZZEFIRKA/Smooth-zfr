//! One route per exact touch contact group. Default: native promotion.
//! Explicit experimental direct mode consumes the whole touch stream; it
//! never invokes native tray callbacks or falls back to promoted mouse clicks.
use super::{Ev,hwnd,id,push};
use smooth_core::touch_route::{Routes,Route,Ticket};
use std::cell::RefCell;
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::ScreenToClient,
    UI::{
        Input::{GetCurrentInputMessageSource, IMDT_TOUCHPAD, IMDT_TOUCH, INPUT_MESSAGE_SOURCE, Pointer::GetPointerType},
        Shell::{FrameworkInputPane, IFrameworkInputPane, IFrameworkInputPaneHandler, IFrameworkInputPaneHandler_Impl},
        WindowsAndMessaging::*,
    },
};
use windows::core::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Touch {Down,Move,Up,Lost}

thread_local! {
    static ROUTES:RefCell<Routes>=RefCell::new(Routes::default());
    static PANE: RefCell<Option<(isize,u64,IFrameworkInputPane,u32)>> = const { RefCell::new(None) };
}
fn lost(ticket:Option<Ticket>){if let Some(t)=ticket{push(Ev::Touch(t.key.0,Touch::Lost,t,0,0));}}
pub fn configure_touch(on:bool){lost(ROUTES.with_borrow_mut(|r|r.configure(on)));}
pub fn retire_touch(){lost(ROUTES.with_borrow_mut(Routes::retire));}
pub fn touch_enabled()->bool{ROUTES.with_borrow(Routes::enabled)}
pub fn touch_live(ticket:Ticket)->bool{ROUTES.with_borrow(|r|r.live(ticket))}
pub fn touch_completed(ticket:Ticket)->bool{ROUTES.with_borrow(|r|r.completed(ticket))}
pub(super) fn forget_window(h:HWND){lost(ROUTES.with_borrow_mut(|r|r.forget_window(id(h))));}
fn finger(pointer:u32)->bool{
    let mut kind=POINTER_INPUT_TYPE::default();
    unsafe{GetPointerType(pointer,&mut kind).is_ok()&&kind==PT_TOUCH}
}
/// Windows documents hardware touch promotion via the message source and
/// tablet extra-info signature. Never suppress ordinary mouse or pen input,
/// nor a sequence whose native route began before the opt-in.
pub(super) fn promoted_touch(h:HWND,message:u32)->bool{
    if !matches!(message,WM_MOUSEMOVE|WM_LBUTTONDOWN|WM_LBUTTONUP|WM_LBUTTONDBLCLK|WM_RBUTTONDOWN|WM_RBUTTONUP|WM_MBUTTONDOWN|WM_MBUTTONUP){return false;}
    if !ROUTES.with_borrow(|r|r.direct_mouse_promotion(id(h))){return false;}
    let mut source=INPUT_MESSAGE_SOURCE::default();
    unsafe{
        let extra=GetMessageExtraInfo().0 as u32;
        (GetCurrentInputMessageSource(&mut source).is_ok()&&source.deviceType==IMDT_TOUCH)
            ||extra&0xffffff80==0xff515780
    }
}

pub(super) fn dispatch(h:HWND,message:u32,w:WPARAM,mut point:POINT)->Option<LRESULT>{
    if !matches!(message,WM_POINTERACTIVATE|WM_POINTERENTER|WM_POINTERDOWN|WM_POINTERUPDATE|WM_POINTERUP|WM_POINTERLEAVE|WM_POINTERCAPTURECHANGED){return None;}
    let pointer=(w.0&0xffff)as u32;let key=(id(h),pointer);
    // Terminal messages may arrive after GetPointerType is unavailable.
    let terminal=matches!(message,WM_POINTERUP|WM_POINTERLEAVE|WM_POINTERCAPTURECHANGED);
    if terminal&&!finger(pointer){
        let (route,ended)=ROUTES.with_borrow_mut(|r|r.end(key,false,true));
        lost(ended.map(|(t,_)|t));return (route==Some(Route::Direct)).then_some(LRESULT(0));
    }
    if !finger(pointer){return None;}
    let flags=(w.0>>16)as u32;
    let canceled=flags&POINTER_MESSAGE_FLAG_CANCELED!=0;
    let primary=flags&POINTER_MESSAGE_FLAG_PRIMARY!=0;
    let consume=Some(LRESULT(0));
    match message{
        WM_POINTERACTIVATE=>{
            let route=ROUTES.with_borrow_mut(|r|r.route(key,true));
            (route==Route::Direct).then_some(LRESULT(PA_NOACTIVATE as isize))
        }
        WM_POINTERENTER=>{
            let route=ROUTES.with_borrow_mut(|r|r.route(key,true));
            (route==Route::Direct).then_some(LRESULT(0))
        }
        WM_POINTERDOWN=>{
            let (route,old,next)=ROUTES.with_borrow_mut(|r|r.down(key,primary&&!canceled));lost(old);
            if route==Route::Native{return None;}
            if let Some(t)=next{
                if unsafe{ScreenToClient(h,&mut point)}.as_bool(){push(Ev::Touch(key.0,Touch::Down,t,point.x,point.y));}
                else{lost(ROUTES.with_borrow_mut(Routes::retire));}
            }
            consume
        }
        WM_POINTERUPDATE=>{
            let route=ROUTES.with_borrow_mut(|r|r.route(key,false));if route==Route::Native{return None;}
            if canceled{let (_,ended)=ROUTES.with_borrow_mut(|r|r.end(key,false,false));lost(ended.map(|(t,_)|t));}
            else if let Some(t)=ROUTES.with_borrow(|r|r.move_ticket(key)){
                if unsafe{ScreenToClient(h,&mut point)}.as_bool(){push(Ev::Touch(key.0,Touch::Move,t,point.x,point.y));}
                else{lost(ROUTES.with_borrow_mut(Routes::retire));}
            }
            consume
        }
        WM_POINTERUP|WM_POINTERLEAVE|WM_POINTERCAPTURECHANGED=>{
            let up=message==WM_POINTERUP&&!canceled&&unsafe{ScreenToClient(h,&mut point)}.as_bool();
            let (route,ended)=ROUTES.with_borrow_mut(|r|r.end(key,up,message!=WM_POINTERUP));
            if let Some((t,complete))=ended{if complete{push(Ev::Touch(key.0,Touch::Up,t,point.x,point.y));}else{lost(Some(t));}}
            (route==Some(Route::Direct)).then_some(LRESULT(0))
        }
        _=>None,
    }
}

pub(super) fn touchpad() -> bool {
    let mut source = INPUT_MESSAGE_SOURCE::default();
    unsafe { GetCurrentInputMessageSource(&mut source).is_ok() && source.deviceType == IMDT_TOUCHPAD }
}

#[implement(IFrameworkInputPaneHandler)]
struct Pane(isize,u64);
impl IFrameworkInputPaneHandler_Impl for Pane_Impl {
    fn Showing(&self, rect:*const RECT,_:BOOL)->Result<()>{
        push(Ev::Keyboard(self.0,self.1,unsafe{rect.as_ref()}.map(|r|(r.left,r.top,r.right,r.bottom))));Ok(())
    }
    fn Hiding(&self,_:BOOL)->Result<()>{push(Ev::Keyboard(self.0,self.1,None));Ok(())}
}
fn pane_matches(h:isize,token:u64)->bool{token!=0&&PANE.with_borrow(|p|p.as_ref().is_some_and(|(win,g,_,_)|*win==h&&*g==token))}
/// Request one hide for the already-owned, currently focused input. Keep
/// the exact subscription alive to receive Hiding; false/error is not
/// evidence the keyboard has gone away. The caller owns the one-shot gate.
pub fn request_touch_keyboard_hide(h:isize,token:u64)->Result<bool>{
    use windows::UI::ViewManagement::InputPane;
    use windows::Win32::System::WinRT::IInputPaneInterop;
    unsafe{
        if !pane_matches(h,token)||GetForegroundWindow()!=hwnd(h){return Ok(false);}
        let input:InputPane=factory::<InputPane,IInputPaneInterop>()?.GetForWindow(hwnd(h))?;
        if !pane_matches(h,token)||GetForegroundWindow()!=hwnd(h){return Ok(false);}
        input.TryHide()
    }
}
/// Only our exact subscription and currently focused touched editor may
/// change touch keyboard geometry. A failed TryShow owns nothing.
pub fn keyboard(h:isize,token:u64,show:bool,hide_owned:bool)->Result<bool>{
    use windows::UI::ViewManagement::InputPane;
    use windows::Win32::System::{Com::{CLSCTX_INPROC_SERVER,CoCreateInstance},WinRT::IInputPaneInterop};
    unsafe{
        if !show {
            if !pane_matches(h,token){return Ok(false);}
            if let Some((_,_,pane,cookie))=PANE.take(){let _=pane.Unadvise(cookie);}
            if !hide_owned||GetForegroundWindow()!=hwnd(h){return Ok(false);}
            let input:InputPane=factory::<InputPane,IInputPaneInterop>()?.GetForWindow(hwnd(h))?;
            if GetForegroundWindow()!=hwnd(h){return Ok(false);}
            return input.TryHide();
        }
        if !touch_enabled()||GetForegroundWindow()!=hwnd(h)||token==0{return Ok(false);}
        if let Some((_,_,pane,cookie))=PANE.take(){let _=pane.Unadvise(cookie);}
        let input:InputPane=factory::<InputPane,IInputPaneInterop>()?.GetForWindow(hwnd(h))?;
        let pane:IFrameworkInputPane=CoCreateInstance(&FrameworkInputPane,None,CLSCTX_INPROC_SERVER)?;
        let cookie=pane.AdviseWithHWND(hwnd(h),&IFrameworkInputPaneHandler::from(Pane(h,token)))?;
        let shown=input.TryShow();
        if shown.as_ref().is_ok_and(|v|*v){PANE.set(Some((h,token,pane,cookie)));}else{let _=pane.Unadvise(cookie);}
        shown
    }
}
