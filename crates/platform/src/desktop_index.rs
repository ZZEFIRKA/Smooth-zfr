//! Optional read-only virtual desktop number: an Explorer registry snapshot
//! is accepted only when the documented IVirtualDesktopManager corroborates
//! the exact stable top-level foreground HWND on the current desktop.
#[path="desktop_index_model.rs"] mod model;
pub use model::{Demand,Guard,Lease,Position};
use model::{Evidence,MAX_BYTES};
use crate::{util,wins,Post};
use std::time::{Duration,Instant};
use windows::core::{GUID,HSTRING};
use windows::Win32::System::{Com::*,Registry::*};
use windows::Win32::UI::{Shell::{IVirtualDesktopManager,VirtualDesktopManager},WindowsAndMessaging::*};
const PLACE:&str=r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops";
fn bytes(name:&str,cap:usize)->Option<Vec<u8>>{
    // Fixed maximum before asking the registry; no arbitrary type or size.
    let mut buffer=[0u8;MAX_BYTES];let mut len=u32::try_from(cap).ok()?;
    if cap>buffer.len(){return None;}
    unsafe{RegGetValueW(HKEY_CURRENT_USER,&HSTRING::from(PLACE),&HSTRING::from(name),RRF_RT_REG_BINARY,None,Some(buffer.as_mut_ptr().cast()),Some(&mut len)).ok().ok()?;}
    let n=usize::try_from(len).ok()?;(n<=cap).then(||buffer[..n].to_vec())
}
fn evidence(guard:&Guard)->Option<Evidence>{
    if !guard.current(){return None;}
    let ids=bytes("VirtualDesktopIDs",MAX_BYTES)?;
    if !guard.current(){return None;}
    let current=bytes("CurrentVirtualDesktop",16)?;
    if !guard.current(){return None;}
    Evidence::parse(&ids,&current)
}
fn guid_bytes(id:GUID)->[u8;16]{
    let mut bytes=[0u8;16];bytes[..4].copy_from_slice(&id.data1.to_le_bytes());
    bytes[4..6].copy_from_slice(&id.data2.to_le_bytes());bytes[6..8].copy_from_slice(&id.data3.to_le_bytes());
    bytes[8..].copy_from_slice(&id.data4);bytes
}
#[derive(Clone,Copy)]
struct Foreground {raw:isize,root:isize,raw_birth:wins::WindowBirth,root_birth:wins::WindowBirth}
impl Foreground {
    fn get()->Option<Self>{
        let raw=wins::foreground();let root=wins::root_owner(raw);
        if raw==0||root==0{return None;}
        let raw_birth=wins::WindowBirth::capture(raw)?;let root_birth=wins::WindowBirth::capture(root)?;
        if root_birth.pid()==std::process::id()||raw_birth.pid()==std::process::id()||unsafe{!IsWindowVisible(util::hwnd(root)).as_bool()||IsIconic(util::hwnd(root)).as_bool()}{return None;}
        let front=Self{raw,root,raw_birth,root_birth};
        front.current().then_some(front)
    }
    fn same_handles(self)->bool{
        wins::foreground()==self.raw&&wins::root_owner(self.raw)==self.root
            &&wins::pid(util::hwnd(self.raw))==self.raw_birth.pid()&&wins::pid(util::hwnd(self.root))==self.root_birth.pid()
    }
    fn current(self)->bool{self.same_handles()&&self.raw_birth.live()&&self.root_birth.live()
        &&unsafe{IsWindowVisible(util::hwnd(self.root)).as_bool()&&!IsIconic(util::hwnd(self.root)).as_bool()}
        &&self.same_handles()}
}
#[derive(Clone,Copy)]
pub struct Reading {front:Foreground,position:Position,seen:Instant}
impl Reading {
    pub fn verified(self)->bool{Instant::now().saturating_duration_since(self.seen)<=Duration::from_millis(750)&&self.front.current()}
    fn fresh(self)->bool{Instant::now().saturating_duration_since(self.seen)<=Duration::from_millis(2500)}
    pub fn position(self)->Option<Position>{(self.fresh()&&self.front.same_handles()).then_some(self.position)}
}
fn read(guard:&Guard)->Option<Reading>{
    if !guard.current(){return None;}
    let front=Foreground::get()?;
    let h=util::hwnd(front.root);
    // Windows owns the desktop list and order (registry is not a public
    // desktop-enumeration API); no fallback writes, fabricated label or IPC.
    let manager:IVirtualDesktopManager=unsafe{CoCreateInstance(&VirtualDesktopManager,None,CLSCTX_INPROC_SERVER).ok()?};
    let ask=||unsafe{
        if !guard.current(){return None;}
        let id=guid_bytes(manager.GetWindowDesktopId(h).ok()?);
        if !guard.current(){return None;}
        Some((id,manager.IsWindowOnCurrentVirtualDesktop(h).ok()?.as_bool()))
    };
    if !guard.current(){return None;}
    let first=evidence(guard)?;
    if !guard.current(){return None;}
    let membership=ask()?;
    if !guard.current()||!front.current(){return None;}
    let same=ask()?;
    if !guard.current(){return None;}
    let again=evidence(guard)?;let position=first.confirm(again,membership,same)?;
    if !guard.current()||!front.current(){return None;}
    Some(Reading{front,position,seen:Instant::now()})
}
/// Worker creation is bounded by the UI's one in-flight lease; even a
/// delayed or hung COM call cannot accumulate jobs behind itself.
pub fn request(lease:Lease,guard:Guard,post:Post<(Lease,Option<Reading>)>)->bool {
    if !guard.current(){return false;}
    std::thread::Builder::new().name("desktop index".into()).stack_size(512*1024).spawn(move||{
        let com=guard.current()&&unsafe{CoInitializeEx(None,COINIT_MULTITHREADED)}.is_ok();
        let value=if com{let result=read(&guard);unsafe{CoUninitialize();}result}else{None};
        post((lease,value.filter(|_|guard.current())));
    }).is_ok()
}
#[test]
fn guid_bytes_match_the_windows_registry_layout(){
    let guid=GUID::from_u128(0x12345678_90ab_cdef_1122_334455667788);
    assert_eq!(guid_bytes(guid),[0x78,0x56,0x34,0x12,0xab,0x90,0xef,0xcd,0x11,0x22,0x33,0x44,0x55,0x66,0x77,0x88]);
}
