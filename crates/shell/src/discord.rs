//! Only the two accessible Discord user-panel toggles are actionable.
use crate::jobs::{Link, Msg};
use smooth_platform::{util,wins,discord_owner::DiscordDesktopProcess};
use std::rc::Rc;
use std::{
    sync::{atomic::{AtomicBool,AtomicU64,Ordering}, mpsc, Arc, Mutex},
    time::{Duration, Instant},
};
use windows::{
    core::{BOOL,Interface},
    Win32::{
        Foundation::*,
        System::{Com::*, Variant::VARIANT},
        UI::{Accessibility::*, WindowsAndMessaging::*},
    },
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Voice {
    pub hwnd: isize,
    pub pid: u32,
    pub muted: Option<bool>,
    pub deaf: Option<bool>,
    pub call: bool,
    /// A successful native read from this particular window lifetime.
    pub instance: Option<wins::WindowBirth>,
}
impl Voice {
    pub fn value(self, ears: bool) -> Option<bool> {
        if ears {
            self.deaf
        } else {
            self.muted
        }
    }
}
fn discord_path(path: &str) -> bool {
    matches!(path.rsplit('\\').next().unwrap_or_default().to_ascii_lowercase().as_str(), "discord.exe" | "discordcanary.exe" | "discordptb.exe")
}
fn owner(h: HWND) -> Option<u32> {
    let pid = wins::pid(h);
    let path = util::process_path(pid)?;
    discord_path(&path).then_some(pid)
}
// A root may remain the authoritative Discord window while minimized or
// hidden in the tray. Never choose by foreground, title, or visibility.
fn candidate(h:HWND)->Option<Voice>{
    let mut buf=[0u16;64];let n=unsafe{GetClassNameW(h,&mut buf)};
    if n<=0||!matches!(String::from_utf16_lossy(&buf[..n as usize]).as_str(),"Chrome_WidgetWin_1"|"Zed::Window"){return None;}
    let pid=owner(h)?;let hwnd=util::id(h);let birth=wins::WindowBirth::capture(hwnd).filter(|b|b.pid()==pid)?;
    (birth.live()&&owner(h)==Some(pid)).then_some(Voice{hwnd,pid,muted:None,deaf:None,call:false,instance:Some(birth)})
}
fn windows()->Option<Vec<Voice>>{
    unsafe extern "system" fn add(h:HWND,l:LPARAM)->BOOL{
        unsafe{(*(l.0 as *mut Vec<HWND>)).push(h);}true.into()
    }
    let mut handles=Vec::new();unsafe{EnumWindows(Some(add),LPARAM(&mut handles as *mut _ as isize)).ok()?;}
    let mut candidates=Vec::new();
    for h in handles{if let Some(v)=candidate(h){candidates.push(v);if candidates.len()>8{return None;}}}
    Some(candidates)
}
fn same_root(a:Voice,b:Voice)->bool{a.hwnd==b.hwnd&&a.pid==b.pid&&a.instance.is_some()&&a.instance==b.instance}
fn live(v:Voice)->bool{v.instance.is_some_and(|p|p.pid()==v.pid&&p.live())&&owner(util::hwnd(v.hwnd))==Some(v.pid)}
fn unknown(v:Voice)->Voice{Voice{muted:None,deaf:None,call:false,..v}}
struct Toggle{element:IUIAutomationElement,pattern:IUIAutomationTogglePattern}
#[derive(Clone)]
struct TrustedRoot{voice:Voice,process:Rc<DiscordDesktopProcess>}
impl TrustedRoot{
    fn capture(v:Voice)->Option<Self>{let process=Rc::new(DiscordDesktopProcess::capture(v.pid)?);let root=Self{voice:v,process};root.current().then_some(root)}
    fn current(&self)->bool{self.process.live_for(self.voice.pid)&&live(self.voice)}
    fn root_current(&self,element:&IUIAutomationElement)->bool{unsafe{
        self.current()&&element.CurrentProcessId().ok().and_then(|p|u32::try_from(p).ok())==Some(self.voice.pid)
            &&element.CurrentNativeWindowHandle().ok()==Some(util::hwnd(self.voice.hwnd))&&self.current()
    }}
    fn descendant(&self,element:&IUIAutomationElement)->bool{unsafe{
        self.current()&&element.CurrentProcessId().ok().and_then(|p|u32::try_from(p).ok())==Some(self.voice.pid)
            &&element.CurrentNativeWindowHandle().is_ok_and(|h|h.0.is_null()||h==util::hwnd(self.voice.hwnd))&&self.current()
    }}
}
struct Controls {voice:Voice,bound:TrustedRoot,automation:IUIAutomation,root:IUIAutomationElement,mic:Option<Toggle>,ears:Option<Toggle>,complete:bool}
const PROOF_BUDGET:Duration=Duration::from_secs(2);
fn locate(bound:&TrustedRoot,allowed:&impl Fn()->bool)->Option<Controls>{
    let v=bound.voice;let start=Instant::now();let current=||allowed()&&start.elapsed()<=PROOF_BUDGET&&bound.current();
    if !current(){return None;}
    unsafe{
        // Bound native provider connection/transaction time on supported
        // Windows; if this provider has gone away, never activate its HWND.
        let u:IUIAutomation=CoCreateInstance(&CUIAutomation8,None,CLSCTX_INPROC_SERVER).ok()?;
        let timed=u.cast::<IUIAutomation2>().ok()?;
        timed.SetConnectionTimeout(900).ok()?;timed.SetTransactionTimeout(900).ok()?;
        let root=u.ElementFromHandle(util::hwnd(v.hwnd)).ok()?;
        if !bound.root_current(&root){return None;}
        let find=|id:&str|->Result<Option<IUIAutomationElement>,()>{
            if !current(){return Err(());}
            let cond=u.CreatePropertyCondition(UIA_AutomationIdPropertyId,&VARIANT::from(id)).map_err(|_|())?;
            let all=root.FindAll(TreeScope_Descendants,&cond).map_err(|_|())?;
            let element=match all.Length().map_err(|_|())?{
                0=>{if !current(){return Err(());}return Ok(None);},
                1=>all.GetElement(0).map_err(|_|())?,
                _=>return Err(()),
            };
            if element.CurrentAutomationId().map_err(|_|())?.to_string()!=id||!bound.descendant(&element)||!current(){return Err(());}
            Ok(Some(element))
        };
        let toggle=|id:&str|->Result<Option<Toggle>,()>{
            let Some(element)=find(id)?else{return Ok(None);};
            let pattern=element.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId).map_err(|_|())?;
            if !current(){return Err(());}
            Ok(Some(Toggle{element,pattern}))
        };
        let mic=toggle("user-panel-mute");let ears=toggle("user-panel-deafen");
        // Missing (zero exact matches) is different from an inaccessible or
        // duplicate provider. Initial multi-root selection must prove both
        // results on each candidate before granting any toggle authority.
        let complete=mic.is_ok()&&ears.is_ok();
        let mic=mic.ok().flatten();let ears=ears.ok().flatten();
        // Do not infer a call from a title. Retain the old exact IDs, with
        // the bounded existing localized disconnect-button fallback.
        let call=find("disconnect").is_ok_and(|v|v.is_some())||find("voice-disconnect").is_ok_and(|v|v.is_some())||["Disconnect","Отключиться"].iter().any(|name|{
            if !current(){return false;}
            let Ok(cond)=u.CreatePropertyCondition(UIA_NamePropertyId,&VARIANT::from(*name))else{return false;};
            root.FindFirst(TreeScope_Descendants,&cond).is_ok_and(|b|bound.descendant(&b)&&b.CurrentControlType().is_ok_and(|t|t==UIA_ButtonControlTypeId))
        });
        if !current()||!bound.root_current(&root){return None;}
        Some(Controls{voice:Voice{call,..v},bound:bound.clone(),automation:u,root,mic,ears,complete})
    }
}
fn state_pattern(p:&IUIAutomationTogglePattern)->Option<bool>{
    match unsafe{p.CurrentToggleState().ok()?}{ToggleState_On=>Some(true),ToggleState_Off=>Some(false),_=>None}
}
impl Controls{
    fn recognized(&self)->bool{self.mic.is_some()||self.ears.is_some()}
    fn sample(&self,allowed:&impl Fn()->bool)->Option<Voice>{
        let start=Instant::now();let current=||allowed()&&start.elapsed()<=PROOF_BUDGET&&self.bound.root_current(&self.root);
        if !current(){return None;}
        let sample=|toggle:&Option<Toggle>|{
            let t=toggle.as_ref()?;
            if !self.bound.descendant(&t.element)||!unsafe{t.element.CurrentIsEnabled().ok()?.as_bool()}{return None;}
            state_pattern(&t.pattern)
        };
        let mut v=self.voice;v.muted=sample(&self.mic);v.deaf=sample(&self.ears);
        current().then_some(v)
    }
    /// None means no mutation was attempted. Once the one native call is
    /// issued, even an error is uncertain until a read-only confirmation.
    fn press(&self,before:Voice,ears:bool,allowed:&impl Fn()->bool)->Option<bool>{
        let now=self.sample(allowed)?;
        if !same_root(before,now)||before.value(ears)?!=now.value(ears)?{return None;}
        let toggle=if ears{self.ears.as_ref()?}else{self.mic.as_ref()?};let id=if ears{"user-panel-deafen"}else{"user-panel-mute"};
        unsafe{
            if !allowed()||!self.bound.root_current(&self.root){return None;}
            let cond=self.automation.CreatePropertyCondition(UIA_AutomationIdPropertyId,&VARIANT::from(id)).ok()?;
            let all=self.root.FindAll(TreeScope_Descendants,&cond).ok()?;if all.Length().ok()?!=1{return None;}
            let current=all.GetElement(0).ok()?;
            if !self.automation.CompareElements(&toggle.element,&current).ok()?.as_bool()||!self.bound.descendant(&current)
                ||!current.CurrentIsEnabled().ok()?.as_bool()||current.CurrentAutomationId().ok()?.to_string()!=id{return None;}
            let pattern=current.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId).ok()?;
            if !allowed()||!self.bound.root_current(&self.root)||state_pattern(&pattern)!=before.value(ears)
                ||!allowed()||!self.bound.descendant(&current)||!self.bound.root_current(&self.root)||!allowed(){return None;}
            Some(pattern.Toggle().is_ok())
        }
    }

}
// Prefer only a previously proved exact root still alive. If no such root
// exists, accept one unique window exposing either exact control; never
// fall back to another window just because the old provider is offscreen.
fn choose_unique<T>(mut values:impl Iterator<Item=T>)->Option<T>{let first=values.next()?;values.next().is_none().then_some(first)}
fn unique_complete<T>(values:impl Iterator<Item=Result<Option<T>,()>>)->Result<Option<T>,()>{
    let mut found=None;
    for result in values{if let Some(value)=result?{if found.is_some(){return Err(());}found=Some(value);}}
    Ok(found)
}
fn resolve(preferred:Option<TrustedRoot>,allowed:&impl Fn()->bool)->(Option<Voice>,Option<Controls>,Option<TrustedRoot>){
    if let Some(root)=preferred.filter(|v|v.current()){
        let c=locate(&root,allowed);return (Some(unknown(root.voice)),c,Some(root));
    }
    let Some(candidates)=windows()else{return (None,None,None);};
    let started=Instant::now();let keep=||allowed()&&started.elapsed()<=PROOF_BUDGET;
    let sole=choose_unique(candidates.iter().copied());
    let found=unique_complete(candidates.into_iter().map(|v|{
        if !keep(){return Err(());}
        let root=TrustedRoot::capture(v).ok_or(())?;
        let c=locate(&root,&keep).ok_or(())?;
        if !c.complete||!keep(){return Err(());}
        Ok(c.recognized().then_some(c))
    }));
    if !keep(){return (None,None,None);}
    if let Ok(Some(c))=found{let v=c.voice;let root=c.bound.clone();(Some(unknown(v)),Some(c),Some(root))}else{(sole.map(unknown),None,None)}
}
#[test]
fn background_choice_requires_a_unique_complete_exact_candidate(){
    assert_eq!(choose_unique([7].into_iter()),Some(7));assert_eq!(choose_unique([7,9].into_iter()),None);
    assert_eq!(unique_complete([Ok(Some(7)),Ok(None)].into_iter()),Ok(Some(7)));
    assert_eq!(unique_complete([Ok(None),Ok(None::<u32>)].into_iter()),Ok(None));
    assert_eq!(unique_complete([Ok(Some(7)),Err(())].into_iter()),Err(()));
    assert_eq!(unique_complete([Err(()),Ok(Some(7))].into_iter()),Err(()));
    assert_eq!(unique_complete([Ok(Some(7)),Ok(Some(9))].into_iter()),Err(()));
    let v=Voice{hwnd:10,pid:3,muted:Some(false),deaf:Some(true),call:true,instance:None};
    assert!(!same_root(v,v));assert_eq!(unknown(v).muted,None);assert_eq!(unknown(v).deaf,None);assert!(!unknown(v).call);
}
/// Open a taskbar entry only for the exact observed native Discord window,
/// never a matching title, launcher name, or another instance in that app.
pub fn task_member(enabled: bool, has_controls: bool, target: (isize, u32), windows: impl Iterator<Item = (isize, u32)>) -> bool {
    enabled && has_controls && target.0 != 0 && target.1 != 0 && windows.filter(|window| *window == target).take(2).count() == 1
}

#[test]
fn task_menu_is_gated_and_never_uses_another_window_or_client() {
    let v = (123, 7);
    assert!(task_member(true, true, v, [(122, 7), v, (125, 9)].into_iter()));
    assert!(!task_member(false, true, v, [v].into_iter()));
    assert!(!task_member(true, false, v, [v].into_iter()));
    assert!(!task_member(true, true, v, [(123, 8), (124, 7)].into_iter()));
    assert!(!task_member(true, true, v, [v, v].into_iter()));
}

static LEVEL_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn monitor_level(link: &Link, voice: Option<Voice>, epoch: u64,observer:u64) {
    let Some(v) = voice.filter(|v| v.muted == Some(false)&&live(*v)) else { return };
    if !current(observer)||!current_level(epoch){return;}
    let meters = smooth_platform::audio::capture_meters(discord_path);
    // Each probe renews this bounded lease. Mute and disconnect supersede it.
    let mut previous = None;
    let mut hold = 0;
    for _ in 0..32 {
        if !current(observer)||LEVEL_EPOCH.load(Ordering::Acquire) != epoch {
            return;
        }
        if meters.iter().any(|m| unsafe { m.GetPeakValue() }.is_ok_and(|p| (0.025..=1.0).contains(&p))) {
            hold = 6;
        } else if hold > 0 {
            hold -= 1;
        }
        if previous != Some(hold > 0) {
            previous = Some(hold > 0);
            link.send(Msg::DiscordLevel(v.pid, epoch, hold > 0));
        }
        if meters.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}
pub fn current_level(epoch: u64) -> bool {
    LEVEL_EPOCH.load(Ordering::Acquire) == epoch
}

type Command=Option<(Voice,bool)>;
#[derive(Clone,Copy)]
enum Request{Refresh,Toggle{before:Voice,ears:bool,issued:Instant}}
impl Request{fn new(command:Command)->Self{command.map_or(Self::Refresh,|(before,ears)|Self::Toggle{before,ears,issued:Instant::now()})}}
const COMMAND_AGE:Duration=Duration::from_millis(1200);
const CONFIRM_AGE:Duration=Duration::from_millis(1800);
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Confirmation{Pending,Confirmed,Retired}
fn confirmation(same_root:bool,before:bool,read:Option<bool>,within:bool)->Confirmation{
    if same_root&&read==Some(!before){Confirmation::Confirmed}
    else if same_root&&within{Confirmation::Pending}else{Confirmation::Retired}
}
fn quarantine_releasable(same_root:bool,before:bool,read:Option<bool>,fresh:bool)->bool{
    fresh&&read.is_some_and(|phase|!same_root||phase!=before)
}
fn unknown_control(mut v:Voice,ears:bool)->Voice{if ears{v.deaf=None;}else{v.muted=None;}v}
/// Process-local two-control uncertainty receipt. A hidden/rebuilt UIA
/// observer cannot turn an already attempted same-phase Toggle into a new
/// authorization. No file, account, history or durable state is written.
#[derive(Clone,Copy,PartialEq,Eq)]
struct UncertainPhase{hwnd:isize,pid:u32,birth:wins::WindowBirth,ears:bool,before:bool}
impl UncertainPhase{
    fn new(v:Voice,ears:bool)->Option<Self>{Some(Self{hwnd:v.hwnd,pid:v.pid,birth:v.instance?,ears,before:v.value(ears)?})}
    fn same_root(&self,v:Voice)->bool{v.hwnd==self.hwnd&&v.pid==self.pid&&v.instance==Some(self.birth)}
    fn mask(&self,value:Option<Voice>)->Option<Voice>{value.map(|v|if self.same_root(v){unknown_control(v,self.ears)}else{v})}
    fn resolved(&self,value:Option<Voice>,fresh:bool)->bool{
        value.is_some_and(|v|quarantine_releasable(self.same_root(v),self.before,v.value(self.ears),fresh))
    }
}
static UNCERTAIN:Mutex<[Option<UncertainPhase>;2]>=Mutex::new([None,None]);
fn remembered_phases()->[Option<UncertainPhase>;2]{*UNCERTAIN.lock().unwrap_or_else(|e|e.into_inner())}
fn remember_phase(p:UncertainPhase){UNCERTAIN.lock().unwrap_or_else(|e|e.into_inner())[usize::from(p.ears)]=Some(p);}
fn clear_phase(p:UncertainPhase){
    let mut store=UNCERTAIN.lock().unwrap_or_else(|e|e.into_inner());let slot=&mut store[usize::from(p.ears)];
    if *slot==Some(p){*slot=None;}
}
struct PendingToggle{request:Request,phase:UncertainPhase,until:Instant}
impl PendingToggle{
    fn outcome(&self,value:Option<Voice>,now:Instant)->Confirmation{
        // Missing observations are not proof that the actual root changed.
        let same=value.is_none_or(|v|self.phase.same_root(v));
        confirmation(same,self.phase.before,value.and_then(|v|v.value(self.phase.ears)),now<=self.until)
    }
}
#[test]
fn async_toggle_requires_read_only_inverse_phase_and_never_replays(){
    use Confirmation::*;
    assert_eq!(confirmation(true,false,Some(false),true),Pending);
    assert_eq!(confirmation(true,false,None,true),Pending);
    assert_eq!(confirmation(true,false,Some(true),true),Confirmed);
    assert_eq!(confirmation(true,false,Some(false),false),Retired);
    assert_eq!(confirmation(true,false,None,false),Retired);
    assert_eq!(confirmation(false,false,Some(true),true),Retired);
    // Even a later fresh same-phase read cannot authorize a second
    // uncertain toggle on that root. Only a new phase or trusted root.
    assert!(!quarantine_releasable(true,false,Some(false),true));
    assert!(!quarantine_releasable(true,false,Some(true),false));
    assert!(!quarantine_releasable(true,false,None,true));
    assert!(quarantine_releasable(true,false,Some(true),true));
    assert!(quarantine_releasable(false,false,Some(false),true));
}

const LEASE:Duration=Duration::from_secs(7);
const SAMPLE:Duration=Duration::from_millis(200);
#[derive(Default)]
struct Flags{refresh:AtomicBool,command:AtomicBool,running:AtomicBool}
impl Flags{
    fn flag(&self,r:Request)->&AtomicBool{if matches!(r,Request::Refresh){&self.refresh}else{&self.command}}
    fn admit(&self,r:Request)->bool{self.flag(r).compare_exchange(false,true,Ordering::AcqRel,Ordering::Acquire).is_ok()}
    fn done(&self,r:Request){self.flag(r).store(false,Ordering::Release);}
}
struct Worker{epoch:u64,tx:mpsc::SyncSender<Request>,flags:Arc<Flags>}
static WORKER:Mutex<Option<Worker>>=Mutex::new(None);
static NEXT:AtomicU64=AtomicU64::new(0);
static CURRENT:AtomicU64=AtomicU64::new(0);
pub fn current(epoch:u64)->bool{epoch!=0&&CURRENT.load(Ordering::Acquire)==epoch}
pub fn stop(){CURRENT.store(0,Ordering::Release);LEVEL_EPOCH.fetch_add(1,Ordering::AcqRel);}
// Refresh wakes are coalesced; only one real state-changing command may be
// pending/executing. A hung old UIA provider never spawns parallel workers.
pub fn probe(link:&Link,command:Command)->bool{
    let request=Request::new(command);let mut slot=WORKER.lock().unwrap_or_else(|e|e.into_inner());
    if let Some(w)=slot.as_ref().filter(|w|w.flags.running.load(Ordering::Acquire)){
        if !current(w.epoch){return false;}
        if !w.flags.admit(request){return matches!(request,Request::Refresh);}
        if w.tx.try_send(request).is_ok(){return true;}w.flags.done(request);return false;
    }
    let Ok(previous)=NEXT.fetch_update(Ordering::AcqRel,Ordering::Acquire,|n|n.checked_add(1))else{return false;};
    let epoch=previous+1;CURRENT.store(epoch,Ordering::Release);
    let flags=Arc::new(Flags::default());flags.running.store(true,Ordering::Release);let _=flags.admit(request);
    let (tx,rx)=mpsc::sync_channel(2);let l=link.clone();let owner=flags.clone();
    // On Windows 10/11 the MTA thread holds only UI Automation handles;
    // no opening, foreground request, synthetic click or Discord credentials.
    let launched=std::thread::Builder::new().name("Discord controls".into()).stack_size(512*1024).spawn(move||{
        struct End(Arc<Flags>);impl Drop for End{fn drop(&mut self){self.0.running.store(false,Ordering::Release);}}
        let _end=End(owner.clone());let com=unsafe{CoInitializeEx(None,COINIT_MULTITHREADED)};
        if com.is_err(){return;}
        run(&l,epoch,&owner,rx,request);
        unsafe{CoUninitialize();}
    });
    if launched.is_err(){flags.running.store(false,Ordering::Release);let _=CURRENT.compare_exchange(epoch,0,Ordering::AcqRel,Ordering::Acquire);return false;}
    *slot=Some(Worker{epoch,tx,flags});true
}
fn run(link:&Link,epoch:u64,flags:&Flags,rx:mpsc::Receiver<Request>,initial:Request){
    let mut request=Some(initial);let mut controls=None::<Controls>;let mut preferred=None;let mut observed=None;
    let mut last=None;let mut meter=None;let mut lease=Instant::now()+LEASE;let mut refresh_at=Instant::now();
    let mut pending=None::<PendingToggle>;let mut quarantine=remembered_phases();
    while current(epoch)&&Instant::now()<lease{
        let began=Instant::now();let allowed=||current(epoch)&&began.elapsed()<=PROOF_BUDGET;
        let requested=request.take();let refresh=matches!(requested,Some(Request::Refresh));
        if requested.is_some(){lease=began+LEASE;}
        if refresh{flags.done(Request::Refresh);}
        let mut failed=false;
        let rebound=refresh||began>=refresh_at||matches!(requested,Some(Request::Toggle{..}));
        if rebound{
            (observed,controls,preferred)=resolve(preferred.take(),&allowed);
            refresh_at=Instant::now()+Duration::from_millis(if preferred.is_some(){1200}else{2500});
        }
        if let Some(r@Request::Toggle{before,ears,issued})=requested{
            let command_current=||allowed()&&issued.elapsed()<=COMMAND_AGE;
            // Exactly one explicit receipt. A native error after the call is
            // also an uncertain effect, not permission to send another.
            let phase=UncertainPhase::new(before,ears);
            let submitted=if phase.is_some()&&pending.is_none()&&quarantine[usize::from(ears)].is_none()&&command_current()
                &&preferred.as_ref().is_some_and(|v|same_root(v.voice,before)){
                controls.as_ref().and_then(|c|c.press(before,ears,&command_current))
            }else{None};
            if let (Some(_),Some(phase))=(submitted,phase){
                // Record even if stop/rebuild revoked the generation while
                // the one native call was returning. The next observer
                // inherits only this exact unresolved phase, never the action.
                remember_phase(phase);
                pending=Some(PendingToggle{request:r,phase,until:Instant::now()+CONFIRM_AGE});
                std::thread::sleep(Duration::from_millis(25));
            }else{flags.done(r);failed=true;}
        }
        let value=controls.as_ref().and_then(|c|c.sample(&allowed)).or_else(||observed.filter(|v|live(*v)).map(unknown));
        let mut value=if allowed(){value}else{observed.filter(|v|live(*v)).map(unknown)};
        // A timed-out/missing read must never immediately expose the old
        // same-phase cached toggle. Only a later genuinely fresh rebind and
        // actual state may clear this quarantine, without any native write.
        for slot in &mut quarantine{
            if let Some(q)=*slot{
                if q.resolved(value,controls.is_some()){clear_phase(q);*slot=None;}
                else{value=q.mask(value);}
            }
        }
        if let Some(p)=pending.as_ref(){
            match p.outcome(value,Instant::now()){
                Confirmation::Confirmed=>{let p=pending.take().unwrap();clear_phase(p.phase);flags.done(p.request);},
                Confirmation::Pending=>{value=p.phase.mask(value);},
                Confirmation::Retired=>{
                    let p=pending.take().unwrap();value=p.phase.mask(value);flags.done(p.request);
                    // New read-only proof on the next loop. No replay or
                    // automatic attempt to invert an unconfirmed state.
                    let col=usize::from(p.phase.ears);quarantine[col]=Some(p.phase);refresh_at=Instant::now();failed=true;
                },
            }
        }
        if !current(epoch){break;}
        // Refresh receipts renew freshness even if no state changed. Fast
        // background samples only repaint on a changed actual observation.
        if value!=last||requested.is_some()||failed{link.send(Msg::Discord(epoch,began,value,failed));last=value;}
        let reading=value.and_then(|v|v.instance.map(|b|(b,v.muted)));
        if refresh||meter!=reading{
            meter=reading;let l=link.clone();let e=LEVEL_EPOCH.fetch_add(1,Ordering::AcqRel)+1;
            if value.is_some_and(|v|v.muted==Some(false)){util::thread("Discord level",move||monitor_level(&l,value,e,epoch));}
        }
        if !value.is_some_and(|v|v.muted.is_some()||v.deaf.is_some())&&preferred.is_some(){
            refresh_at=refresh_at.min(Instant::now()+Duration::from_millis(450));
        }
        match rx.recv_timeout(SAMPLE){Ok(next)=>request=Some(next),Err(mpsc::RecvTimeoutError::Timeout)=>{},Err(_)=>break}
    }
}
#[test]
fn background_refresh_and_exact_commands_have_separate_coalesced_slots(){
    let flags=Flags::default();let v=Voice{hwnd:1,pid:2,muted:Some(false),deaf:Some(false),call:false,instance:None};
    let refresh=Request::Refresh;let toggle=Request::new(Some((v,false)));let next=Request::new(Some((v,true)));
    assert!(flags.admit(refresh)&&!flags.admit(refresh));assert!(flags.admit(toggle)&&!flags.admit(next));
    flags.done(refresh);assert!(flags.admit(refresh)&&!flags.admit(next));flags.done(toggle);assert!(flags.admit(next));
}
#[test]
#[ignore = "reads the two controls of a running Discord instance"]
fn live_voice() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let (_,controls,_)=resolve(None,&||true);
    let v=controls.unwrap().sample(&||true).unwrap();
    assert!(v.muted.is_some() && v.deaf.is_some());
}
