//! Notification-area icons. Programs send them to whatever window is called `Shell_TrayWnd`;
//! this one stands in front of Explorer's, keeps a copy, and passes every message on.
use crate::image::{self, Pixels};
use crate::util::{hwnd, id, text};
use crate::Post;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Mutex, atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering::{Relaxed, AcqRel, Acquire, Release}}};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[path = "tray_callback.rs"]
mod callback;
#[path = "tray_popup.rs"]
mod popup;
#[path = "tray_registry_model.rs"]
mod registry;
pub use callback::{PopupOwner, ClickOutcome, Delivery, Failure, ForegroundGrant};
pub use popup::sample as popup_sample;

#[derive(Clone, Debug, PartialEq)]
pub struct Icon {
    pub hwnd: isize,
    pub uid: u32,
    guid: u128,
    pub tip: String,
    pub image: Option<std::sync::Arc<Pixels>>,
    pub hidden: bool,
    callback: u32,
    version: u32,
    /// Exact native lifetime observed at ADD, even when no callback was
    /// supplied. An unknown birth cannot acquire callback authority later.
    native_birth:Option<callback::NativeOwner>,
    registration: Option<PopupOwner>,
}

/// The registered notification message and negotiated wire format are part
/// of a click target, even when its visible icon/HWND/UID never change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallbackIdentity {
    pub message: u32,
    pub version: u32,
}

impl Icon {
    pub fn callback_identity(&self) -> CallbackIdentity {
        CallbackIdentity { message: self.callback, version: self.version }
    }
    fn wire(&self) -> callback::Wire {
        callback::Wire { window: self.hwnd, uid: self.uid, guid: self.guid, callback: self.callback, version: self.version }
    }
    /// Immutable snapshot serial (zero means no proven native registration).
    /// At dispatch, also require a live registration/owner proof.
    pub fn registration_id(&self) -> u64 { self.registration.map_or(0, |p| p.registration_id()) }
    /// Native GUIDs survive window recreation; process path and UID are a fallback only.
    pub fn group_identity(&self, process_path: Option<&str>) -> smooth_core::tray_keys::Identity {
        smooth_core::tray_keys::Identity::new(self.guid, process_path, &self.tip, self.uid)
    }
    /// Volume, network, battery and notifications, which Windows itself puts there.
    pub fn of_windows(&self) -> bool {
        (0x7820_AE73..=0x7820_AE76).contains(&(self.guid as u32))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Icons(Vec<Icon>),
    /// An old-style balloon: icon owner, title, text.
    Balloon {
        hwnd: isize,
        title: String,
        body: String,
    },
}

/// One request to add, change or remove an icon, as it travels between processes.
#[derive(Debug, PartialEq)]
struct Request {
    what: u32,
    hwnd: isize,
    uid: u32,
    flags: u32,
    callback: u32,
    hicon: isize,
    tip: String,
    state: u32,
    mask: u32,
    info: String,
    version: u32,
    title: String,
    guid: u128,
}
fn parse(b: &[u8]) -> Option<Request> {
    let u = |at: usize| b.get(at..at + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()));
    let s = |at: usize, n: usize| b.get(at..at + n * 2).map(|x| text(&x.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>())).unwrap_or_default();
    if u(0)? != 0x3475_3423 {
        return None;
    }
    const N: usize = 8;
    Some(Request {
        what: u(4)?,
        // Handles travel as 32 bits and are sign-extended.
        hwnd: u(N + 4)? as i32 as isize,
        uid: u(N + 8)?,
        flags: u(N + 12)?,
        callback: u(N + 16)?,
        hicon: u(N + 20)? as i32 as isize,
        tip: s(N + 24, 128),
        state: u(N + 280).unwrap_or(0),
        mask: u(N + 284).unwrap_or(0),
        info: s(N + 288, 256),
        version: u(N + 800).unwrap_or(0),
        title: s(N + 804, 64),
        guid: b.get(N + 936..N + 952).map_or(0, |x| u128::from_le_bytes(x.try_into().unwrap())),
    })
}

const ADD: u32 = 0;
const MODIFY: u32 = 1;
const DELETE: u32 = 2;
const SETVERSION: u32 = 4;

fn by_guid(r: &Request) -> bool { r.flags & NIF_GUID.0 != 0 && r.guid != 0 }
fn request_index(list: &[Icon], r: &Request) -> Option<Option<usize>> {
    let key=registry::Key::from_request(r.hwnd,r.uid,r.flags & NIF_GUID.0!=0,r.guid)?;
    registry::find(list.iter().map(|i|registry::Key::stored(i.hwnd,i.uid,i.guid)),key)
}
/// Apply a request. Returns whether the list changed, or `None` if there was no such icon.
fn apply(list: &mut Vec<Icon>, r: &Request, image: impl Fn(isize) -> Option<Pixels>) -> Option<bool> {
    let at = request_index(list, r)?;
    match r.what {
        DELETE => at.map(|i| {
            list.remove(i);
            true
        }),
        SETVERSION => at.map(|i| {
            // The UI's callback payload changes with the negotiated version.
            // Publish a new snapshot even though the artwork is unchanged.
            let changed = list[i].version != r.version;
            list[i].version = r.version;
            changed
        }),
        ADD | MODIFY => {
            // NIM_MODIFY can only update an observed ADD. A complete image
            // and callback are not proof that Explorer actually registered
            // this new UID/GUID, and the original wire version is unknown.
            // Unknown updates pass through to the native receiver instead.
            if !registry::may_create(r.what==ADD,at){return None;}
            let i = at.unwrap_or_else(|| {
                list.push(Icon { hwnd: r.hwnd, uid: r.uid, guid: if by_guid(r) { r.guid } else { 0 }, tip: String::new(), image: None, hidden: false, callback: 0, version: 0, native_birth:None, registration: None });
                list.len() - 1
            });
            let before = list[i].clone();
            let o = &mut list[i];
            // A fresh ADD has not yet negotiated a wire version. It cannot
            // inherit a callback from a prior registration without NIF_MESSAGE.
            if r.what == ADD { o.callback = 0; o.version = 0; o.native_birth=None; }
            // A program that names its icon by GUID may leave its window out of later requests.
            // Keep the one we know, or the icon is taken for dead and removed.
            if r.hwnd != 0 {
                (o.hwnd, o.uid) = (r.hwnd, r.uid);
            }
            if r.flags & NIF_MESSAGE.0 != 0 {
                o.callback = r.callback;
            }
            if r.flags & NIF_TIP.0 != 0 {
                o.tip = r.tip.clone();
            }
            if r.flags & NIF_ICON.0 != 0 {
                if let Some(p) = image(r.hicon) {
                    if o.image.as_deref() != Some(&p) {
                        o.image = Some(p.into());
                    }
                }
            }
            if r.flags & NIF_STATE.0 != 0 && r.mask & NIS_HIDDEN.0 != 0 {
                o.hidden = r.state & NIS_HIDDEN.0 != 0;
            }
            Some(before != list[i] || at.is_none())
        }
        _ => None,
    }
}

#[derive(Default)]
struct Restart {
    shell:Option<(isize,u32)>,
    settle:u8,
    lost:Vec<(isize,u32,u128,callback::NativeOwner)>,
}
impl Restart {
    fn remember(&mut self,icon:&Icon,shell:Option<(isize,u32)>){
        if shell==self.shell && self.settle==0{return;}
        let Some(owner)=icon.native_birth else{return;};
        let row=(icon.hwnd,icon.uid,icon.guid,owner);
        if self.lost.len()<512 && !self.lost.contains(&row){self.lost.push(row);}
    }
    fn tick(&mut self,shell:Option<(isize,u32)>,first:bool,icons:&[Icon])->Vec<(isize,callback::NativeOwner)>{
        if shell!=self.shell {self.shell=shell;self.settle=2;return vec![];}
        if shell.is_none() || !first || self.settle==0{return vec![];}
        self.settle-=1;
        if self.settle>0{return vec![];}
        let mut ask=vec![];
        for (window,uid,guid,owner) in self.lost.drain(..){
            if icons.iter().any(|i|if guid==0{(i.hwnd,i.uid)==(window,uid)}else{i.guid==guid}){continue;}
            if !ask.contains(&(window,owner)){ask.push((window,owner));}
        }
        ask
    }
}
#[test]
fn shell_restart_requests_missing_registrations_once_per_owner(){
    let owner=callback::NativeOwner{pid:3,thread:4,process_created:5,thread_created:6};
    let icon=Icon{hwnd:10,uid:2,guid:0,tip:String::new(),image:None,hidden:false,callback:0,version:0,native_birth:Some(owner),registration:None};
    let old=Some((11,12));let new=Some((12,13));
    let mut r=Restart{shell:old,..Default::default()};
    r.remember(&icon,old);assert!(r.lost.is_empty());
    r.remember(&icon,None);r.remember(&Icon{uid:7,..icon.clone()},None);
    assert!(r.tick(None,true,&[]).is_empty());
    assert!(r.tick(new,false,&[]).is_empty());
    assert!(r.tick(new,true,&[]).is_empty());
    assert_eq!(r.tick(new,true,&[]),[(10,owner)]);
    assert!(r.tick(new,true,&[]).is_empty());
    r.remember(&icon,old);r.tick(old,true,&[]);r.tick(old,true,&[]);
    assert!(r.tick(old,true,&[icon]).is_empty());
}

struct Host {
    restart: Restart,
    icons: Vec<Icon>,
    post: Post<Event>,
}
thread_local!(static HOST: RefCell<Option<Host>> = const { RefCell::new(None) });
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static STARTING_OR_LIVE: AtomicBool = AtomicBool::new(false);
static REGISTRATIONS: Mutex<Vec<PopupOwner>> = Mutex::new(Vec::new());
static NEXT_REGISTRATION: AtomicU64 = AtomicU64::new(1);

fn next_registration() -> Option<u64> {
    NEXT_REGISTRATION.fetch_update(Relaxed, Relaxed, |n| n.checked_add(1)).ok()
}
fn publish_registrations(icons: &[Icon]) {
    if let Ok(mut live) = REGISTRATIONS.lock() {
        *live = icons.iter().filter_map(|i| i.registration.filter(|p| p.wire == i.wire()&&i.native_birth==Some(p.native))).collect();
    }
}
fn retire_registration(old: PopupOwner) {
    if let Ok(mut live) = REGISTRATIONS.lock() { live.retain(|p| *p != old); }
}
fn current_registration(owner: PopupOwner) -> bool {
    WINDOW.load(Acquire) != 0 && REGISTRATIONS.lock().is_ok_and(|live| callback::unique_current(&live, owner))
}
/// The registration was received by the existing tray host, not minted by a
/// cached HWND or a UI index. The Win32 WM_COPYDATA protocol does not furnish
/// an authenticated sender capability; this is only an explicit click on a
/// currently received notification registration, never an elevation relay.
pub fn popup_owner(i: &Icon) -> Option<PopupOwner> {
    let owner = i.registration?;
    if !i.wire().valid() || owner.wire != i.wire() || i.native_birth!=Some(owner.native)||!current_registration(owner) { return None; }
    if popup::native_owner(i.hwnd) != Some(owner.native) { return None; }
    current_registration(owner).then_some(owner)
}
pub fn registration(i: &Icon) -> Option<u64> { popup_owner(i).map(|p| p.registration_id()) }

/// A stale local row can be removed without accepting the incoming native
/// request. Keep presentation changes separate from the reply authority.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
struct Observation {changed:bool,retired:bool,handled:bool}
#[cfg(test)]
impl Observation {
    fn handled(changed:bool,retired:bool)->Self{Self{changed,retired,handled:true}}
}
/// Revoke an old changed registration before potentially expensive icon/owner
/// reads, then publish the exact observed replacement before any UI event.
fn observed_request(icons: &mut Vec<Icon>, r: &Request, image: impl Fn(isize) -> Option<Pixels>,
    mut native_owner: impl FnMut(isize) -> Option<callback::NativeOwner>, next: impl FnOnce() -> Option<u64>,
    retire: impl FnOnce(PopupOwner)) -> Option<Observation> {
    let at=request_index(icons,r)?;
    let previous=at.and_then(|n|icons[n].registration);
    let birth=at.and_then(|n|icons[n].native_birth);
    let reannounced=matches!(r.what,ADD|MODIFY)&&r.flags & NIF_MESSAGE.0!=0;
    let mut verified_native=None;
    if matches!(r.what,MODIFY|SETVERSION) {
        if let Some(n)=at {
            let window=icons[n].hwnd;
            // A GUID-only update may omit HWND; keep the exact one from ADD.
            // An actual HWND move requires native acceptance and a new exact
            // callback proof. This mirror cannot establish that atomically,
            // so forward the move and wait for an explicit re-ADD instead.
            if r.what==MODIFY&&r.hwnd!=0&&r.hwnd!=window{
                // The native receiver may accept that move during forward.
                // Retire the old callback now; it must not remain clickable
                // after the native icon has changed its window.
                if let Some(old)=previous{retire(old);}
                icons.remove(n);
                return Some(Observation{changed:true,retired:previous.is_some(),handled:false});
            }
            if let Some(birth)=birth {
                let current=native_owner(window);
                if current.is_some_and(|now|now!=birth){
                    // A recycled HWND is no longer the observed ADD, even
                    // before the periodic cleanup. Never let a full MODIFY
                    // create a fresh serial or locally acknowledge it now.
                    if let Some(old)=previous{retire(old);}
                    icons.remove(n);
                    return Some(Observation{changed:true,retired:previous.is_some(),handled:false});
                }
                verified_native=current.filter(|now|*now==birth);
            }
        }
    }
    let potentially_changed=previous.is_some_and(|p|match r.what {
        ADD|DELETE => true,
        SETVERSION => r.version!=p.wire.version,
        MODIFY => (reannounced&&r.callback!=p.wire.callback)
            ||(r.hwnd!=0&&(r.hwnd,r.uid)!=(p.wire.window,p.wire.uid)),
        _=>false,
    });
    if potentially_changed{retire(previous.unwrap());}
    let mut changed=apply(icons,r,image)?;
    let mut handled=true;
    if matches!(r.what,ADD|MODIFY|SETVERSION) {
        if let Some(n)=request_index(icons,r).flatten(){
            let i=&mut icons[n];
            if r.what==ADD {
                // Only an observed ADD can establish a new owner lifetime.
                let current=if r.hwnd!=0{native_owner(i.hwnd)}else{None};
                changed|=i.native_birth!=current;
                i.native_birth=current;
                verified_native=current;
            }
            let wire=i.wire();
            if potentially_changed||reannounced||previous.is_none()||previous.is_some_and(|p|p.wire!=wire){
                // An unchanged explicit NIF_MESSAGE retains only identical
                // native proof. A later callback on a real ADD is allowed
                // when its original observed lifetime is still exact.
                let explicit=reannounced&&r.hwnd!=0&&r.hwnd==i.hwnd;
                let native=verified_native.filter(|p|i.native_birth==Some(*p));
                let replacement=callback::observe(previous,wire,native,explicit,r.what==ADD,next);
                changed|=i.registration!=replacement;
                i.registration=replacement;
                // Keep presentation, but never invent native success for a
                // callback update whose owner cannot be proved. The actual
                // forward response will be returned to its sender.
                if r.what==MODIFY&&reannounced&&replacement.is_none(){handled=false;}
            }
        }
    }
    Some(Observation{changed,retired:potentially_changed,handled})
}
fn apply_received(host:&mut Host,r:&Request)->(bool,bool){
    if r.what==DELETE && !host.icons.is_empty(){
        if let Some(Some(n))=request_index(&host.icons,r){
            host.restart.remember(&host.icons[n],crate::taskbar::primary_identity());
        }
    }
    let Some(result)=observed_request(&mut host.icons,r,|i|image::from_hicon(HICON(i as _)),
        |h|popup::native_owner(h).filter(|n|n.pid!=std::process::id()),next_registration,retire_registration)
    else{return (false,false);};
    if result.changed||result.retired{publish_registrations(&host.icons);}
    (result.handled,result.changed)
}

fn explorer() -> Option<HWND> {
    crate::taskbar::explorer_bars().into_iter().next()
}
/// The icon clicked last and its place on screen.
struct Clicked {
    hwnd: isize,
    uid: u32,
    guid: u128,
    place: RECT,
}
static CLICKED: Mutex<Option<(Clicked, PopupOwner, std::time::Instant)>> = Mutex::new(None);

/// A program asks where its icon is (`Shell_NotifyIconGetRect`), often to put a menu there. It asks
/// twice, for the corner and for the size. Explorer would name a place on its hidden taskbar.
/// Only the icon clicked last is known. Questions about others still go to Explorer.
fn whereabouts(b: &[u8], clicked: &Clicked) -> Option<isize> {
    let u = |at: usize| b.get(at..at + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()));
    if u(0)? != 0x3475_3423 {
        return None;
    }
    let guid = u128::from_le_bytes(b.get(24..40)?.try_into().unwrap());
    let same = if guid != 0 { guid == clicked.guid } else { (u(16)? as i32 as isize, u(20)?) == (clicked.hwnd, clicked.uid) };
    let (x, y) = match u(4)? {
        1 => (clicked.place.left, clicked.place.top),
        2 => (clicked.place.right - clicked.place.left, clicked.place.bottom - clicked.place.top),
        _ => return None,
    };
    same.then_some(((y as i16 as i32) << 16 | x as u16 as i32) as isize)
}

#[test]
fn a_program_learns_where_its_icon_was_clicked() {
        let ask = |what: u32, window: u32, uid: u32, guid: u128| {
            let mut b: Vec<u8> = [0x3475_3423, what, 40, 0, window, uid].iter().flat_map(|v: &u32| v.to_le_bytes()).collect();
            b.extend(guid.to_le_bytes());
            b
        };
        // On a screen to the left of the main one.
        let mut i = Clicked { hwnd: -256, uid: 7, guid: 0, place: RECT { left: -300, top: 1030, right: -268, bottom: 1062 } };
        let pair = |v: Option<isize>| v.map(|v| (v as i16, (v >> 16) as i16));
        assert_eq!(pair(whereabouts(&ask(1, 0xFFFF_FF00, 7, 0), &i)), Some((-300, 1030)));
        assert_eq!(pair(whereabouts(&ask(2, 0xFFFF_FF00, 7, 0), &i)), Some((32, 32)), "the size and not the other corner");
        assert_eq!(whereabouts(&ask(1, 0xFFFF_FF00, 8, 0), &i), None, "another icon");
        assert_eq!(whereabouts(&ask(1, 0, 0, 5), &i), None);
        i.guid = 5;
        assert_eq!(pair(whereabouts(&ask(1, 0, 0, 5), &i)), Some((-300, 1030)));
        assert_eq!(whereabouts(&ask(1, 0, 0, 5)[..30], &i), None);
        assert_eq!(whereabouts(&[], &i), None);
    }

fn forward(m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let Some(h) = explorer() else { return LRESULT(0) };
    // Explorer must finish starting its own taskbar outside this send.
    const START_TASKBAR:u32=0x574;
    if m==START_TASKBAR {
        let _=unsafe{PostMessageW(Some(h),m,w,l)};
        return LRESULT(0);
    }
    let mut out = 0usize;
    let accepted=unsafe {
        SendMessageTimeoutW(h,m,w,l,SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG,1500,Some(&mut out)).0!=0
    };
    LRESULT(registry::forwarded(accepted,out as isize))
}

/// Keep the ITaskbarList bridge on our receiver only. Explorer and its
/// taskband must both still be live and owned by the verified shell process.
unsafe fn lend_tasks(our: HWND) {
    const NAME: PCWSTR = w!("TaskbandHWND");
    unsafe {
        let target = crate::taskbar::primary_identity().and_then(|(bar, pid)| {
            let taskband = GetPropW(hwnd(bar), NAME);
            if taskband.is_invalid() { return None; }
            let mut owner = 0;
            GetWindowThreadProcessId(HWND(taskband.0), Some(&mut owner));
            (owner == pid && owner != 0).then_some(taskband)
        }).unwrap_or_default();
        if GetPropW(our, NAME) == target { return; }
        let _ = if target.is_invalid() { RemovePropW(our, NAME).map(|_| ()) } else { SetPropW(our, NAME, Some(target)) };
    }
}

const RAISE: usize = 1;
const WARM:usize=2;
const MANUAL:usize=3;
const REFRESH:u32=WM_APP+87;
/// Ask only after our tray host is first in z-order. Never synthesize callback owners.
pub fn refresh(){
    let h=WINDOW.load(Acquire);
    if h!=0{unsafe{let _=PostMessageW(Some(hwnd(h)),REFRESH,WPARAM(0),LPARAM(0));}}
}
unsafe fn replay(h:HWND){
    unsafe{
        if FindWindowW(w!("Shell_TrayWnd"),None).ok()!=Some(h){return;}
        let message=RegisterWindowMessageW(w!("TaskbarCreated"));
        if message!=0{let _=SendNotifyMessageW(HWND_BROADCAST,message,WPARAM(0),LPARAM(0));}
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_COPYDATA => {
                let Some(c) = (l.0 as *const COPYDATASTRUCT).as_ref() else { return forward(m, w, l) };
                if c.dwData==3 && !c.lpData.is_null() && c.cbData==40 {
                    let bytes=std::slice::from_raw_parts(c.lpData as *const u8,40);
                    let answer=CLICKED.lock().ok().and_then(|last|{
                        let (icon,owner,at)=last.as_ref()?;
                        (at.elapsed()<std::time::Duration::from_secs(8)).then_some((whereabouts(bytes,icon)?,*owner))
                    });
                    if let Some((at,owner))=answer {
                        if current_registration(owner) && popup::native_owner(owner.wire.window)==Some(owner.native){return LRESULT(at);}
                    }
                }
                if c.dwData != 1 || c.lpData.is_null() {
                    return forward(m, w, l);
                }
                let bytes = std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize);
                let Some(r) = parse(bytes) else { return forward(m, w, l) };
                let mut handled_locally=false;
                let mut events = vec![];
                HOST.with_borrow_mut(|host| {
                    let Some(host) = host else { return };
                    let (handled,changed)=apply_received(host,&r);
                    handled_locally=handled;
                    if changed{
                        let count=host.icons.iter().filter(|i|!i.of_windows()).count();
                        let _=SetPropW(h,w!("Smooth.TrayCountPlusOne"),Some(HANDLE((count+1) as *mut _)));
                        events.push((host.post.clone(),Event::Icons(host.icons.clone())));
                    }
                    if handled_locally && r.what <= MODIFY && r.flags & NIF_INFO.0 != 0 && !r.info.is_empty() {
                        events.push((host.post.clone(), Event::Balloon { hwnd: r.hwnd, title: r.title.clone(), body: r.info.clone() }));
                    }
                });
                for (p, e) in events {
                    p(e);
                }
                // Forward exactly once as before, but do not keep an old local
                // callback live while a changed registration waits on Explorer.
                // A reentrant native request must not publish the older snapshot
                // after this forwarding call returns.
                let through = forward(m, w, l);
                LRESULT(registry::reply(handled_locally,through.0))
            }
            REFRESH => {
                SetTimer(Some(h),MANUAL,150,None);
                LRESULT(0)
            }
            WM_TIMER => {
                if w.0==WARM || w.0==MANUAL {let _=KillTimer(Some(h),w.0);}
                lend_tasks(h);
                // Explorer raises its own window now and then; whoever is in front gets the icons.
                if FindWindowW(w!("Shell_TrayWnd"), None).is_ok_and(|f| f != h) {
                    let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
                let first=FindWindowW(w!("Shell_TrayWnd"),None).ok()==Some(h);
                let shell=crate::taskbar::primary_identity();
                let (missing,changed)=HOST.with_borrow(|host|host.as_ref().map_or((false,false),|s|
                    (s.icons.iter().filter(|i|!i.of_windows()).count()<3,shell.is_some() && shell!=s.restart.shell)));
                if changed{SetTimer(Some(h),WARM,3200,None);}
                if first && (w.0==MANUAL || w.0==WARM && missing) {replay(h);}
                let mut ask=vec![];
                let dead = HOST.with_borrow_mut(|host| {
                    let host = host.as_mut()?;
                    let n = host.icons.len();
                    // Window handles can be reused before the next timer.
                    // Read a known callback owner's native proof at most once
                    // per HWND; inaccessible metadata does not delete a row.
                    let mut owners=HashMap::new();
                    host.icons.retain(|i| {
                        let exists=IsWindow(Some(hwnd(i.hwnd))).as_bool();
                        let observed=i.native_birth;
                        let current=if exists&&observed.is_some(){
                            *owners.entry(i.hwnd).or_insert_with(||popup::native_owner(i.hwnd))
                        }else{None};
                        registry::retains(exists,observed,current)
                    });
                    ask=host.restart.tick(shell,first,&host.icons);
                    (n != host.icons.len()).then(|| {
                        publish_registrations(&host.icons);
                        (host.post.clone(), host.icons.clone())
                    })
                });
                for (window,owner) in ask{
                    if popup::native_owner(window)==Some(owner){
                        let msg=RegisterWindowMessageW(w!("TaskbarCreated"));
                        if msg!=0 {let _=PostMessageW(Some(hwnd(window)),msg,WPARAM(0),LPARAM(0));}
                    }
                }
                if let Some((p, i)) = dead {
                    p(Event::Icons(i));
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(h);
                LRESULT(0)
            }
            WM_DESTROY => {
                publish_registrations(&[]);
                let _ = RemovePropW(h, w!("TaskbandHWND"));
                PostQuitMessage(0);
                LRESULT(0)
            }
            // Everything else that programs ask of the taskbar goes to the real one.
            _ if m >= WM_USER => forward(m, w, l),
            _ => DefWindowProcW(h, m, w, l),
        }
    }
}

// Only one host can publish this registration table, including during
// asynchronous startup/teardown. If spawning fails the captured guard drops.
struct HostGuard;
impl Drop for HostGuard {
    fn drop(&mut self) {
        publish_registrations(&[]);
        WINDOW.store(0, Release);
        STARTING_OR_LIVE.store(false, Release);
    }
}
/// Start collecting icons. Programs are asked to send theirs again.
pub fn start(post: Post<Event>) {
    if STARTING_OR_LIVE.compare_exchange(false, true, AcqRel, Acquire).is_err() { return; }
    let guard = HostGuard;
    crate::util::thread("tray", move || unsafe {
        let _guard = guard;
        let Ok(hi) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi.into(), lpszClassName: w!("Shell_TrayWnd"), ..Default::default() };
        RegisterClassW(&wc);
        publish_registrations(&[]);
        HOST.set(Some(Host { restart:Restart{shell:crate::taskbar::primary_identity(),..Default::default()},icons: vec![], post }));
        let Ok(h) = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("Shell_TrayWnd"), None, WS_POPUP, 0, 0, 0, 0, None, None, Some(hi.into()), None) else { return };
        // Programs look for the notification area inside.
        let _ = CreateWindowExW(Default::default(), w!("Static"), None, WS_CHILD, 0, 0, 0, 0, Some(h), None, Some(hi.into()), None);
        // Programs running as administrator are allowed to talk to us, and so are the ones below.
        let _ = ChangeWindowMessageFilterEx(h, WM_COPYDATA, MSGFLT_ALLOW, None);
        lend_tasks(h);
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        WINDOW.store(id(h), Release);
        SetTimer(Some(h), RAISE, 2000, None);
        replay(h);
        // Some apps answer Explorer instead while both taskbars settle at sign-in.
        SetTimer(Some(h),WARM,3600,None);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
        let _ = UnregisterClassW(w!("Shell_TrayWnd"), Some(hi.into()));
    });
}
pub fn stop() {
    let h = WINDOW.load(Acquire);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(Some(hwnd(h)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        for _ in 0..100 {
            if WINDOW.load(Acquire) == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Click {
    Left,
    /// The second click; the first was already sent.
    Double,
    Right,
    Middle,
}

/// The cached legacy badge must still refer to the same *full* executable
/// path, not just another file with the same basename. Both values come from
/// QueryFullProcessImageName; compare without expanding or following aliases.
fn same_wireless_path(cached: &str, live: &str) -> bool {
    cached.to_ascii_lowercase().ends_with(r"\wirelessbattery.exe") && live.eq_ignore_ascii_case(cached)
}

/// Presentation cache identity is not callback authority. Use the process
/// lifetime already observed at ADD, never an HWND that Windows can recycle.
fn path_owner(icon: &Icon) -> Option<(u32, u64)> {
    icon.native_birth.map(|n| (n.pid, n.process_created))
}

pub fn icon_paths(previous: &[Icon], paths: &[String], current: &[Icon]) -> Vec<String> {
    path_snapshot(previous, paths, current, crate::util::process_path_at)
}

fn path_snapshot(previous: &[Icon], paths: &[String], current: &[Icon],
    mut read: impl FnMut(u32, u64) -> Option<String>) -> Vec<String> {
    let mut known: HashMap<_, _> = previous.iter().zip(paths).filter_map(|(icon, path)| {
        if path.is_empty() { return None; }
        Some((path_owner(icon)?, path.clone()))
    }).collect();
    current.iter().map(|icon| {
        let Some((pid, created)) = path_owner(icon) else { return String::new(); };
        known.entry((pid, created)).or_insert_with(|| read(pid, created).unwrap_or_default()).clone()
    }).collect()
}

/// Cache identity alone must not authorize a click on the legacy badge.
/// Recheck its exact full executable path at dispatch.
pub fn wireless_callback_matches(i: &Icon, expected_pid: u32, cached: &str) -> bool {
    expected_pid != 0 && owner_pid(i) == expected_pid
        && crate::util::process_path(expected_pid).is_some_and(|live| same_wireless_path(cached, &live))
        && owner_pid(i) == expected_pid
}

fn callback_messages(c: Click, version: u32) -> &'static [u32] {
    match c {
        Click::Left if version >= 3 => &[WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT],
        Click::Left => &[WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP],
        Click::Double => &[WM_MOUSEMOVE, WM_LBUTTONDBLCLK, WM_LBUTTONUP],
        Click::Right if version >= 3 => &[WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU],
        Click::Right => &[WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP],
        Click::Middle => &[WM_MOUSEMOVE, WM_MBUTTONDOWN, WM_MBUTTONUP],
    }
}
/// Notify the current exact registered owner of an explicit tray click.
/// Native acceptance means queued, not opened; a failed foreground grant
/// does not itself justify replay, and a partial callback is never replayed.
pub fn click(i: &Icon, c: Click, x: i32, y: i32, bounds:[i32;4], observed: Option<&PopupOwner>,
    headset: Option<(u32, &str)>) -> ClickOutcome {
    let denied = |delivery| ClickOutcome { delivery, foreground: ForegroundGrant::NotAttempted };
    let wire = i.wire();
    if wire.payload(WM_MOUSEMOVE, x, y).is_none() { return denied(Delivery::Invalid); }
    let Some(owner) = popup_owner(i) else { return denied(Delivery::Stale) };
    if observed.is_some_and(|p| *p != owner) { return denied(Delivery::Stale); }
    let current = || {
        if headset.is_some_and(|(pid, path)| pid != owner.pid() || !wireless_callback_matches(i, pid, path)) {
            return false;
        }
        popup_owner(i) == Some(owner)
    };
    if !current() { return denied(Delivery::Stale); }
    let foreground = if unsafe { AllowSetForegroundWindow(owner.pid()) }.is_ok() {
        ForegroundGrant::Granted
    } else { ForegroundGrant::Failed };
    let [left,top,right,bottom]=bounds;
    if let Ok(mut last)=CLICKED.lock(){
        *last=(left<right && top<bottom).then(||(
            Clicked{hwnd:i.hwnd,uid:i.uid,guid:i.guid,place:RECT{left,top,right,bottom}},owner,std::time::Instant::now()));
    }
    let msgs = callback_messages(c, wire.version);
    let delivery = callback::deliver(msgs, |msg| {
        let (w, l) = wire.payload(msg, x, y).ok_or(Failure::Failed)?;
        if !current() { return Err(Failure::Stale); }
        // The last error is only meaningful for this native send. The native
        // UIPI access-denied result is not a request for elevated IPC.
        unsafe {
            SetLastError(WIN32_ERROR(0));
            SendNotifyMessageW(hwnd(wire.window), wire.callback, WPARAM(w), LPARAM(l))
                .map_err(|e| if e.code().0 as u32 == 0x8007_0005 { Failure::AccessDenied } else { Failure::Failed })
        }
    });
    ClickOutcome { delivery, foreground }
}
pub fn owner_pid(i: &Icon) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd(i.hwnd), Some(&mut pid)) };
    pid
}
pub fn double_click_time() -> std::time::Duration {
    std::time::Duration::from_millis(unsafe { GetDoubleClickTime() } as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wire(what: u32, uid: u32, flags: u32, tip: &str) -> Vec<u8> {
        let mut b = vec![0u8; 8 + 956];
        let mut put = |at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(0, 0x3475_3423);
        put(4, what);
        put(8 + 4, 0xFFFF_FF00);
        put(8 + 8, uid);
        put(8 + 12, flags);
        put(8 + 16, 1234);
        for (i, u) in tip.encode_utf16().enumerate() {
            b[8 + 24 + i * 2..][..2].copy_from_slice(&u.to_le_bytes());
        }
        b
    }
    #[test]
    fn life_of_an_icon() {
        let mut l = vec![];
        let go = |l: &mut Vec<Icon>, b: Vec<u8>| apply(l, &parse(&b).unwrap(), |_| None);
        assert_eq!(go(&mut l, wire(MODIFY, 7, 5, "x")), None, "changing an unknown icon fails");
        assert_eq!(go(&mut l, wire(ADD, 7, 5, "Zażółć")), Some(true));
        assert_eq!((l[0].tip.as_str(), l[0].hwnd, l[0].callback), ("Zażółć", -256, 1234));
        assert_eq!(go(&mut l, wire(MODIFY, 7, 4, "Zażółć")), Some(false), "same tip, nothing to redraw");
        assert_eq!(go(&mut l, wire(DELETE, 7, 0, "")), Some(true));
        assert!(l.is_empty());
    }
    fn path_fixture(hwnd: isize, uid: u32, guid: u128, owner: Option<callback::NativeOwner>) -> Icon {
        let mut req = parse(&wire(ADD, uid, 5, "Fixture")).unwrap();
        req.hwnd = hwnd;
        req.guid = guid;
        if guid != 0 { req.flags |= NIF_GUID.0; }
        let mut icons = vec![];
        observed_request(&mut icons, &req, |_| None, |_| owner, || Some(1), |_| {}).unwrap();
        icons.pop().unwrap()
    }

    #[test]
    fn tray_path_cache_does_not_transfer_a_saved_group_on_reused_hwnd_and_pid() {
        use smooth_core::{config::Config, tray_keys::Keys};
        let old_owner = callback::NativeOwner { pid: 7, thread: 8, process_created: 9, thread_created: 10 };
        let new_owner = callback::NativeOwner { process_created: 19, thread_created: 20, ..old_owner };
        let old = path_fixture(-256, 7, 0, Some(old_owner));
        let current = [path_fixture(old.hwnd, old.uid, 0, Some(new_owner)),
            path_fixture(-257, 8, 0, Some(new_owner))];
        let old_path = r"C:\Apps\Before.exe";
        let new_path = r"C:\Apps\After.exe";
        let first = Keys::new([old.group_identity(Some(old_path))]);
        let old_key = first.get(0).unwrap().clone();
        let mut cfg = Config::default();
        let saved = cfg.bar.place_tray_icon(old_key.clone(), None, None).unwrap();

        let mut reads = vec![];
        let paths = path_snapshot(&[old], &[old_path.into()], &current, |pid, birth| {
            reads.push((pid, birth));
            Some(new_path.into())
        });
        assert_eq!(reads, [(7, 19)], "one lookup for both icons from the new process");
        assert_eq!(paths, [new_path, new_path]);
        let next = first.refresh(current.iter().zip(&paths).map(|(i, p)| i.group_identity(Some(p))), &cfg.bar);
        let new_key = next.get(0).unwrap();
        assert_ne!(new_key, &old_key);
        assert_eq!(next.group_of(&cfg.bar, new_key), None);
        assert_eq!(cfg.bar.tray_group(saved).unwrap().icons, [old_key]);
        assert_eq!(path_snapshot(&current, &paths, &current, |_, _| panic!("exact birth already cached")), paths);
    }

    #[test]
    fn tray_path_cache_never_borrows_a_path_for_an_unproved_add() {
        use smooth_core::tray_keys::Keys;
        let old_owner = callback::NativeOwner { pid: 7, thread: 8, process_created: 9, thread_created: 10 };
        let old = path_fixture(-256, 7, 0, Some(old_owner));
        let current = [path_fixture(old.hwnd, old.uid, 0, None), path_fixture(-257, 8, 0x123, None)];
        let paths = path_snapshot(&[old], &[r"C:\Apps\Before.exe".into()], &current,
            |_, _| panic!("no observed birth, no path lookup"));
        assert!(paths.iter().all(String::is_empty));
        let keys = Keys::new(current.iter().map(|i| i.group_identity(None)));
        assert!(keys.get(0).is_none());
        assert_eq!(keys.get(1).map(String::as_str), Some("guid:00000000000000000000000000000123"));
    }

    #[test]
    fn wireless_badge_path_must_match_the_actual_full_executable() {
        let cached = r"C:\Devices\WirelessBattery.exe";
        assert!(same_wireless_path(cached, r"c:\devices\wirelessbattery.exe"));
        assert!(!same_wireless_path(cached, r"C:\Other\WirelessBattery.exe"));
        assert!(!same_wireless_path(cached, r"C:\Devices\other.exe"));
        assert!(!same_wireless_path(r"C:\Devices\other.exe", r"C:\Devices\other.exe"));
        assert!(!same_wireless_path("WirelessBattery.exe", "WirelessBattery.exe"));
        assert!(!same_wireless_path(cached, ""));
    }
    #[test]
    fn callback_and_wire_version_changes_publish_even_when_artwork_is_unchanged() {
        let mut icons = vec![];
        let apply_wire = |icons: &mut Vec<Icon>, bytes: Vec<u8>| apply(icons, &parse(&bytes).unwrap(), |_| None);
        assert_eq!(apply_wire(&mut icons, wire(ADD, 7, NIF_MESSAGE.0, "")), Some(true));
        let old = icons[0].clone();
        assert_eq!(old.callback_identity(), CallbackIdentity { message: 1234, version: 0 });
        let mut set = wire(SETVERSION, 7, 0, "");
        set[808..812].copy_from_slice(&4u32.to_le_bytes());
        assert_eq!(apply_wire(&mut icons, set.clone()), Some(true));
        let modern = icons[0].clone();
        assert_eq!(modern.callback_identity(), CallbackIdentity { message: 1234, version: 4 });
        assert_ne!(modern.callback_identity(), old.callback_identity());
        assert_eq!((modern.hwnd, modern.uid, modern.guid), (old.hwnd, old.uid, old.guid));
        assert_eq!(apply_wire(&mut icons, set), Some(false), "same version is not churn");
        let mut change = wire(MODIFY, 7, NIF_MESSAGE.0, "");
        change[24..28].copy_from_slice(&9876u32.to_le_bytes());
        assert_eq!(apply_wire(&mut icons, change.clone()), Some(true));
        assert_eq!(icons[0].callback_identity(), CallbackIdentity { message: 9876, version: 4 });
        assert_eq!((icons[0].hwnd, icons[0].uid, icons[0].guid), (old.hwnd, old.uid, old.guid));
        assert_eq!(apply_wire(&mut icons, change), Some(false), "same callback is not churn");
    }
    #[test]
    fn complete_unseen_graph_updates_do_not_create_tray_icons(){
        let mut icons=vec![];
        let owner=callback::NativeOwner{pid:3,thread:4,process_created:5,thread_created:6};
        let graph=|what,uid,n|{
            let mut r=parse(&wire(what,uid,NIF_MESSAGE.0|NIF_TIP.0|NIF_ICON.0,"CPU usage")).unwrap();
            r.hicon=n;
            r
        };
        let art=|n:isize|Some(Pixels{w:1,h:1,bgra:vec![n as u8,0,0,255]});
        // Unregistered changes never allocate a row, query image/owner or
        // issue a callback serial, even if they look exactly like a real meter.
        for uid in 1..=64{
            let r=graph(MODIFY,uid,1);
            assert_eq!(observed_request(&mut icons,&r,|_|panic!("unknown art"),|_|panic!("unknown owner"),||panic!("unknown registration"),|_|panic!()),None);
        }
        assert!(icons.is_empty());
        let add=graph(ADD,7,1);
        assert_eq!(observed_request(&mut icons,&add,art,|_|Some(owner),||Some(1),|_|panic!()),Some(Observation::handled(true,false)));
        for n in 2..=64{
            let change=graph(MODIFY,7,n);
            assert_eq!(observed_request(&mut icons,&change,art,|_|Some(owner),||panic!("same serial"),|_|panic!()),Some(Observation::handled(true,false)));
            assert_eq!(icons.len(),1);
            assert_eq!(icons[0].registration_id(),1);
            assert_eq!(icons[0].image.as_deref().unwrap().bgra[0],n as u8);
            assert_eq!(apply(&mut icons,&graph(MODIFY,100+n as u32,n),|_|panic!("unknown art")),None);
        }
        // Real two icons of the same process, same HWND and same art have
        // different explicit registered UIDs. Keep both; delete exactly one.
        let other=graph(ADD,8,64);
        assert_eq!(observed_request(&mut icons,&other,art,|_|Some(owner),||Some(2),|_|panic!()),Some(Observation::handled(true,false)));
        assert_eq!(icons.len(),2);
        assert_eq!(icons[0].image,icons[1].image);
        assert_eq!(apply(&mut icons,&graph(DELETE,7,1),|_|panic!()),Some(true));
        assert_eq!((icons.len(),icons[0].uid,icons[0].registration_id()),(1,8,2));
    }
    /// As Proton VPN does it: the window comes with the icon and is left out afterwards.
    #[test]
    fn an_icon_named_by_guid_keeps_its_window() {
        let named = |what: u32, window: u32, state: u32| {
            let mut b = wire(what, 0, NIF_GUID.0 | NIF_STATE.0, "");
            let mut put = |at: usize, v: u32| b[8 + at..][..4].copy_from_slice(&v.to_le_bytes());
            put(4, window);
            put(280, state);
            put(284, NIS_HIDDEN.0);
            put(936, 0x5048_7227);
            b
        };
        let mut l = vec![];
        let go = |l: &mut Vec<Icon>, b: Vec<u8>| apply(l, &parse(&b).unwrap(), |_| None);
        assert_eq!(go(&mut l, named(ADD, 67296, NIS_HIDDEN.0)), Some(true));
        assert_eq!(go(&mut l, named(MODIFY, 0, 0)), Some(true), "it comes out of hiding");
        assert_eq!((l.len(), l[0].hwnd, l[0].hidden), (1, 67296, false));
    }
    #[test]
    fn native_guid_icons_with_the_same_uid_keep_distinct_group_keys() {
        let native = |guid: u128| {
            let mut bytes = wire(ADD, 7, NIF_GUID.0 | NIF_TIP.0, "the same app");
            bytes[8 + 936..8 + 952].copy_from_slice(&guid.to_le_bytes());
            parse(&bytes).unwrap()
        };
        let mut l = vec![];
        assert_eq!(apply(&mut l, &native(0x123), |_| None), Some(true));
        assert_eq!(apply(&mut l, &native(0x456), |_| None), Some(true));
        assert_eq!(l.len(), 2);
        // Neither a tooltip nor plain HWND/UID is enough to choose between these icons.
        let keys = smooth_core::tray_keys::Keys::new(l.iter().map(|i| i.group_identity(Some("C:/Apps/Example.exe"))));
        assert_ne!(keys.get(0).unwrap(), keys.get(1).unwrap());
        assert_eq!(keys.resolve("C:/Apps/Example.exe:7"), "C:/Apps/Example.exe:7");
        assert_eq!(apply(&mut l, &parse(&wire(MODIFY, 7, NIF_TIP.0, "ambiguous")).unwrap(), |_| None), None);
        assert!(l.iter().all(|i| i.tip == "the same app"));
        // The same raw HWND+UID is still a different protocol identity when
        // it was explicitly registered in the legacy namespace. Do not
        // rename or delete either GUID icon via a non-GUID request.
        let legacy=parse(&wire(ADD,7,NIF_TIP.0,"legacy")).unwrap();
        assert_eq!(apply(&mut l,&legacy,|_|None),Some(true));
        assert_eq!(l.len(),3);
        assert_eq!(apply(&mut l,&parse(&wire(MODIFY,7,NIF_TIP.0,"legacy updated")).unwrap(),|_|None),Some(true));
        assert_eq!((l[0].tip.as_str(),l[1].tip.as_str(),l[2].tip.as_str()),("the same app","the same app","legacy updated"));
        assert_eq!(apply(&mut l,&parse(&wire(DELETE,7,0,"")).unwrap(),|_|None),Some(true));
        assert_eq!(l.len(),2);
    }
    #[test]
    fn observed_registration_is_retired_and_never_resurrected_by_a_tip() {
        let mut icons = vec![];
        let owner = callback::NativeOwner { pid: 3, thread: 4, process_created: 5, thread_created: 6 };
        let request = |what, flags| parse(&wire(what, 7, flags, "VPN")).unwrap();
        let change = |icons: &mut Vec<Icon>, r: Request, n, native, expected| {
            observed_request(icons, &r, |_| None, |_| native, || Some(n), |retired| {
                assert_eq!(Some(retired.registration_id()), expected);
            })
        };
        assert_eq!(change(&mut icons, request(ADD, NIF_MESSAGE.0), 1, Some(owner), None), Some(Observation::handled(true,false)));
        assert_eq!(icons[0].registration_id(), 1);
        assert_eq!(change(&mut icons, request(MODIFY, NIF_TIP.0), 2, None, None), Some(Observation::handled(true,false)));
        assert_eq!(icons[0].registration_id(), 1, "artwork/tooltip cannot create a new owner");
        // Some clients reannounce identical callback bits with every status
        // change. An unchanged live proof is not revoked, nor reissued (ABA).
        assert_eq!(observed_request(&mut icons, &request(MODIFY, NIF_MESSAGE.0), |_| None, |_| Some(owner),
            || panic!("unchanged registration must not spend a serial"), |_| panic!("unchanged lease must not be retired")), Some(Observation::handled(false,false)));
        assert_eq!(icons[0].registration_id(), 1);
        let mut set = request(SETVERSION, 0);
        set.version = 4;
        assert_eq!(change(&mut icons, set, 2, Some(owner), Some(1)), Some(Observation::handled(true,true)));
        assert_eq!(icons[0].registration_id(), 2);
        assert_eq!(change(&mut icons, request(DELETE, 0), 3, None, Some(2)), Some(Observation::handled(true,true)));
        assert!(icons.is_empty());
        assert_eq!(change(&mut icons, request(MODIFY, NIF_TIP.0), 3, Some(owner), None), None);
        assert_eq!(change(&mut icons, request(ADD, NIF_MESSAGE.0), 3, Some(owner), None), Some(Observation::handled(true,false)));
        assert_eq!(icons[0].registration_id(), 3);
        assert_eq!(icons[0].callback_identity().version, 0, "new ADD negotiates anew");
        // Recycled raw HWND/UID before the timer is NOT an observed ADD.
        // Even a full reannouncement cannot bootstrap a different birth.
        let new_owner=callback::NativeOwner{thread_created:19,..owner};
        assert_eq!(observed_request(&mut icons,&request(MODIFY,NIF_MESSAGE.0),|_|panic!("stale art"),
            |_|Some(new_owner),||panic!("stale serial"),|old|assert_eq!(old.registration_id(),3)),
            Some(Observation{changed:true,retired:true,handled:false}));
        assert!(icons.is_empty());
        assert_eq!(change(&mut icons,request(MODIFY,NIF_MESSAGE.0),4,Some(new_owner),None),None);
        assert_eq!(change(&mut icons,request(ADD,NIF_MESSAGE.0),4,Some(new_owner),None),Some(Observation::handled(true,false)));
        assert_eq!(icons[0].registration_id(),4);
        let mut callback_changed = request(MODIFY, NIF_MESSAGE.0);
        callback_changed.callback = 0x601;
        assert_eq!(change(&mut icons, callback_changed, 5, Some(new_owner), Some(4)), Some(Observation::handled(true,true)));
        assert_eq!(icons[0].registration_id(), 5);
        let mut callback_reverted = request(MODIFY, NIF_MESSAGE.0);
        callback_reverted.callback = 1234;
        assert_eq!(change(&mut icons, callback_reverted, 6, Some(new_owner), Some(5)), Some(Observation::handled(true,true)));
        assert_eq!(icons[0].registration_id(), 6, "a reverted callback does not revive its old serial");
    }
    #[test]
    fn callback_after_add_requires_the_same_observed_birth(){
        let mut icons=vec![];
        let owner=callback::NativeOwner{pid:3,thread:4,process_created:5,thread_created:6};
        let add=parse(&wire(ADD,7,NIF_TIP.0,"Meter")).unwrap();
        let callback=parse(&wire(MODIFY,7,NIF_MESSAGE.0,"Meter")).unwrap();
        // An ADD with no callback can remember an exact lifetime. A later
        // explicit message is safely activated only when it matches.
        assert_eq!(observed_request(&mut icons,&add,|_|None,|_|Some(owner),||panic!(),|_|panic!()),Some(Observation::handled(true,false)));
        assert_eq!(icons[0].native_birth,Some(owner));assert_eq!(icons[0].registration_id(),0);
        assert_eq!(observed_request(&mut icons,&callback,|_|None,|_|Some(owner),||Some(1),|_|panic!()),Some(Observation::handled(true,false)));
        assert_eq!(icons[0].registration_id(),1);
        // ADD remains a new authoritative registration even when its owner
        // is not readable. Later unknown identity must not grant callbacks.
        assert_eq!(observed_request(&mut icons,&add,|_|None,|_|None,||panic!(),|old|assert_eq!(old.registration_id(),1)),Some(Observation::handled(true,true)));
        assert_eq!(icons[0].native_birth,None);assert_eq!(icons[0].registration_id(),0);
        assert_eq!(observed_request(&mut icons,&callback,|_|None,|_|panic!("cannot learn a new birth from MODIFY"),||panic!("no serial"),|_|panic!()),
            Some(Observation{changed:true,retired:false,handled:false}));
        assert_eq!(icons[0].native_birth,None);assert_eq!(icons[0].registration_id(),0);
        let add_callback=parse(&wire(ADD,7,NIF_MESSAGE.0,"Meter")).unwrap();
        assert_eq!(observed_request(&mut icons,&add_callback,|_|None,|_|Some(owner),||Some(2),|_|panic!()),Some(Observation::handled(true,false)));
        assert_eq!(icons[0].registration_id(),2);
    }
    #[test]
    fn guid_can_omit_its_known_window_but_cannot_move_it_without_re_add(){
        let owner=callback::NativeOwner{pid:3,thread:4,process_created:5,thread_created:6};
        let mut icons=vec![];
        let mut add=parse(&wire(ADD,7,NIF_GUID.0|NIF_MESSAGE.0,"Meter")).unwrap();add.guid=77;
        assert_eq!(observed_request(&mut icons,&add,|_|None,|_|Some(owner),||Some(1),|_|panic!()),Some(Observation::handled(true,false)));
        let mut change=parse(&wire(MODIFY,7,NIF_GUID.0|NIF_TIP.0,"Changed")).unwrap();change.guid=77;change.hwnd=0;
        assert_eq!(observed_request(&mut icons,&change,|_|None,|_|Some(owner),||panic!(),|_|panic!()),Some(Observation::handled(true,false)));
        assert_eq!((icons[0].hwnd,icons[0].registration_id()),(add.hwnd,1));
        change.hwnd=12;change.flags|=NIF_MESSAGE.0;
        assert_eq!(observed_request(&mut icons,&change,|_|panic!(),|_|panic!(),||panic!(),|old|assert_eq!(old.registration_id(),1)),
            Some(Observation{changed:true,retired:true,handled:false}));
        assert!(icons.is_empty());
        add.hwnd=12;
        assert_eq!(observed_request(&mut icons,&add,|_|None,|_|Some(owner),||Some(2),|_|panic!()),Some(Observation::handled(true,false)));
        assert_eq!((icons[0].hwnd,icons[0].registration_id()),(12,2));
    }
    #[test]
    fn exact_existing_mouse_sequence_is_preserved_once() {
        assert_eq!(callback_messages(Click::Left, 0), &[WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP]);
        assert_eq!(callback_messages(Click::Left, 4), &[WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT]);
        assert_eq!(callback_messages(Click::Double, 4), &[WM_MOUSEMOVE, WM_LBUTTONDBLCLK, WM_LBUTTONUP]);
        assert_eq!(callback_messages(Click::Right, 4), &[WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU]);
        assert_eq!(callback_messages(Click::Middle, 3), &[WM_MOUSEMOVE, WM_MBUTTONDOWN, WM_MBUTTONUP]);
    }
    #[test]
    fn rubbish_is_refused() {
        assert_eq!(parse(&[]), None);
        assert_eq!(parse(&[1; 40]), None);
        assert!(parse(&wire(ADD, 1, 0, "a")[..40]).is_some_and(|r| r.tip.is_empty()));
    }
}
