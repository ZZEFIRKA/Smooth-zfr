//! Optional, existing Windows master-volume key feedback. No media/session
//! volume, synthesized key, downloaded sound, foreground change or poll.
use super::feedback_policy as policy;
use crate::{elevated_input,util,wins};
use std::time::Instant;
use std::sync::atomic::{AtomicU64,Ordering::SeqCst};
use std::sync::mpsc::{sync_channel,SyncSender};
use windows::core::w;
use windows::UI::Notifications::{ToastNotificationManager,ToastNotificationMode};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::{SHQueryUserNotificationState,QUNS_ACCEPTS_NOTIFICATIONS};
use windows::Win32::UI::WindowsAndMessaging::*;

static POLICY:policy::Policy=policy::Policy::new();
static ENDPOINT_EPOCH:AtomicU64=AtomicU64::new(0);
static ADJUSTMENT_EPOCH:AtomicU64=AtomicU64::new(0);
pub(super) fn begin_adjustment()->u64{
    ADJUSTMENT_EPOCH.fetch_update(SeqCst,SeqCst,|n|n.checked_add(1)).map_or(u64::MAX,|n|n+1)
}
fn adjustment_current(epoch:u64)->bool{policy::same_epoch(epoch,ADJUSTMENT_EPOCH.load(SeqCst))}
pub(super) fn endpoint_epoch()->u64{ENDPOINT_EPOCH.load(SeqCst)}
pub(super) fn endpoint_changed(){
    let _=ENDPOINT_EPOCH.fetch_update(SeqCst,SeqCst,|n|n.checked_add(1));
}
fn endpoint_current(epoch:u64)->bool{policy::same_epoch(epoch,endpoint_epoch())}

pub(super) fn configure(on:bool){POLICY.configure(on);}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
struct Foreground{hwnd:isize,thread:u32,pid:u32,birth:u64}
impl Foreground{
    // Bounded local identity evidence, not a path or title. In the hook
    // this runs only after the existing physical volume-key policy accepted.
    fn read()->Option<Self>{unsafe{
        let h=GetForegroundWindow();
        if h.is_invalid(){return None;}
        let mut pid=0;let thread=GetWindowThreadProcessId(h,Some(&mut pid));
        if pid==0||thread==0{return None;}
        let p=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,false,pid).ok()?;
        let (mut birth,mut exit,mut kernel,mut user)=(FILETIME::default(),FILETIME::default(),FILETIME::default(),FILETIME::default());
        let ok=GetProcessTimes(p,&mut birth,&mut exit,&mut kernel,&mut user).is_ok();
        let _=CloseHandle(p);
        if !ok{return None;}
        let birth=(u64::from(birth.dwHighDateTime)<<32)|u64::from(birth.dwLowDateTime);
        let mut again=0;let t=GetWindowThreadProcessId(h,Some(&mut again));
        (birth!=0&&thread==t&&pid==again&&GetForegroundWindow()==h)
            .then_some(Self{hwnd:util::id(h),thread,pid,birth})
    }}
    fn normal(self)->bool{unsafe{
        if Self::read()!=Some(self)||!elevated_input::medium_feedback_peer(self.pid){return false;}
        let h=util::hwnd(self.hwnd);
        if !IsWindowVisible(h).as_bool()||IsIconic(h).as_bool()||wins::fullscreen(self.hwnd).is_some(){return false;}
        let mut r=RECT::default();
        let m=MonitorFromWindow(h,MONITOR_DEFAULTTONULL);
        let mut screen=MONITORINFO{cbSize:size_of::<MONITORINFO>() as u32,..Default::default()};
        if GetWindowRect(h,&mut r).is_err()||!GetMonitorInfoW(m,&mut screen).as_bool(){return false;}
        let b=screen.rcMonitor;
        // Ambiguous monitor-covering borderless/framed windows both stay
        // silent. A known normal window may be maximized inside work area.
        let uncovered=r.right>r.left&&r.bottom>r.top&&b.right>b.left&&b.bottom>b.top
            &&(r.left> b.left.saturating_add(2)||r.top>b.top.saturating_add(2)
                ||r.right<b.right.saturating_sub(2)||r.bottom<b.bottom.saturating_sub(2));
        uncovered&&Self::read()==Some(self)
    }}
}

/// Only the existing local consumed non-injected volume key hook can
/// construct this receipt. It is not encoded by the elevated helper.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Receipt { generation:u64,sent:Instant,at:u32,front:Foreground,direction:i32 }
impl Receipt {
    pub fn valid(self)->bool {
        POLICY.current(self.generation)&&policy::fresh(self.sent,Instant::now())
            &&policy::fresh_tick(self.at,unsafe{GetTickCount64()} as u32)
    }
    pub(super) fn matches(self,steps:i32)->bool {self.valid()&&steps.signum()==self.direction}
    pub(super) fn same_group(self,next:Self)->bool {
        self.generation==next.generation&&self.front==next.front&&self.direction==next.direction
    }
}
pub(super) fn capture(steps:i32,at:u32)->Option<Receipt>{
    let generation=POLICY.token()?;
    if !matches!(steps,-2|2)||!policy::fresh_tick(at,unsafe{GetTickCount64()} as u32){return None;}
    let sent=Instant::now();
    let front=Foreground::read()?;
    let receipt=Receipt{generation,sent,at,front,direction:steps.signum()};
    receipt.valid().then_some(receipt)
}

fn default_id(e:&IMMDeviceEnumerator,role:ERole)->Option<String>{unsafe{
    let d=e.GetDefaultAudioEndpoint(eRender,role).ok()?;
    if d.GetState().ok()?!=DEVICE_STATE_ACTIVE{return None;}
    let id=util::take(d.GetId().ok()?);
    (!id.is_empty()).then_some(id)
}}
pub(super) fn roles_current(e:&IMMDeviceEnumerator,id:&str)->bool{
    // PlaySound(SND_SYSTEM) obeys the user's system-sound mixer and routes to
    // eConsole; the existing master control is eMultimedia. Never cue if
    // these exact active endpoint IDs differ. No device switching or fallback.
    policy::same_endpoint(id,default_id(e,eConsole).as_deref(),default_id(e,eMultimedia).as_deref())
}
fn quiet_allows()->bool{
    // Focus Assist/DND and presentation/lock/fullscreen state must both
    // actually be available. Unknown is silent, not a guessed permission.
    (unsafe{SHQueryUserNotificationState().is_ok_and(|s|s==QUNS_ACCEPTS_NOTIFICATIONS)})
        &&ToastNotificationManager::GetDefault().and_then(|m|m.NotificationMode()).is_ok_and(|m|m==ToastNotificationMode::Unrestricted)
}
#[derive(Clone,Debug)]
struct Pending {
    id:String,epoch:u64,adjustment:u64,receipt:Receipt,steps:i32,before:f32,requested:f32,after:f32,
}
impl Pending {
    fn current(&self)->bool{self.receipt.matches(self.steps)&&endpoint_current(self.epoch)&&adjustment_current(self.adjustment)}
}

/// The master-volume thread must not wait on DND, notification mode or
/// a slow system sound. Lazily start one event-driven optional worker only
/// after an actual accepted measurement. No unbounded queue or retry.
#[derive(Default)]
pub(super) struct CueQueue(Option<SyncSender<Pending>>);
impl CueQueue{
    pub(super) fn offer(&mut self,e:&IMMDeviceEnumerator,v:&IAudioEndpointVolume,id:&str,epoch:u64,adjustment:u64,
        receipt:Receipt,steps:i32,before:Option<f32>,requested:f32,accepted:bool,was_unmuted:bool)
    {
        if !accepted||!was_unmuted||!receipt.matches(steps)||!endpoint_current(epoch)||!adjustment_current(adjustment){return;}
        let after=unsafe{v.GetMasterVolumeLevelScalar().ok()};
        let muted=unsafe{v.GetMute().ok().map(|m|m.as_bool())};
        if !policy::changed(before,requested,after,muted,accepted)||!roles_current(e,id)
            ||!receipt.matches(steps)||!endpoint_current(epoch)||!adjustment_current(adjustment){return;}
        let (Some(before),Some(after))=(before,after)else{return;};
        let pending=Pending{id:id.to_owned(),epoch,adjustment,receipt,steps,before,requested,after};
        if self.0.is_none(){
            let (send,recv)=sync_channel::<Pending>(1);
            crate::util::thread("volume cue",move||{
                let Ok(e)=super::enumerator() else{return;};
                let mut last=None;
                while let Ok(p)=recv.recv(){play(&e,p,&mut last);}
            });
            self.0=Some(send);
        }
        // Busy/disconnected: silent. No retry, fallback, or delayed queue.
        if let Some(send)=&self.0{let _=send.try_send(pending);}
    }
}

fn play(e:&IMMDeviceEnumerator,p:Pending,last:&mut Option<Instant>){
    if !p.current()||!policy::due(*last,Instant::now())||!p.receipt.front.normal()||!roles_current(e,&p.id)
        ||!quiet_allows(){return;}
    // Open only the exact current multimedia endpoint again after the
    // original accepted change/readback. Any delivered device notification
    // invalidates its generation even if the same ID later reappears.
    let v=(||->Option<IAudioEndpointVolume>{unsafe{
        let d=e.GetDefaultAudioEndpoint(eRender,eMultimedia).ok()?;
        if d.GetState().ok()?!=DEVICE_STATE_ACTIVE||util::take(d.GetId().ok()?)!=p.id{return None;}
        d.Activate(CLSCTX_ALL,None).ok()
    }})();
    let Some(v)=v else{return;};
    if !p.current()||!p.receipt.front.normal()||!quiet_allows()||!roles_current(e,&p.id){return;}
    let after=unsafe{v.GetMasterVolumeLevelScalar().ok()};
    let muted=unsafe{v.GetMute().ok().map(|m|m.as_bool())};
    if !policy::readback_unchanged(p.after,after)
        ||!policy::changed(Some(p.before),p.requested,after,muted,true)
        ||Foreground::read()!=Some(p.receipt.front)||!roles_current(e,&p.id)
        ||!p.current()||!policy::due(*last,Instant::now()){return;}
    // Device role/foreground changes after the last proof aren't atomic
    // with PlaySound; never synthesize a replacement or reroute.
    *last=Some(Instant::now()); // also bound repeated failures/missing alias.
    unsafe{let _=PlaySoundW(w!("SystemDefault"),None,SND_ALIAS|SND_ASYNC|SND_SYSTEM|SND_NODEFAULT|SND_NOSTOP);}
}
