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
// Microsoft UIA action patterns may set focus by default. This private
// client explicitly disables AutoSetFocus and verifies the setting before
// supplying any action pattern. A provider with no such proof is read-only.
fn automation(action:bool)->windows::core::Result<(IUIAutomation,IUIAutomation2)>{unsafe{
    let u:IUIAutomation=CoCreateInstance(&CUIAutomation8,None,CLSCTX_INPROC_SERVER)?;
    let timed=u.cast::<IUIAutomation2>()?;
    timed.SetConnectionTimeout(900)?;timed.SetTransactionTimeout(900)?;
    let no_focus=timed.SetAutoSetFocus(false).is_ok()&&timed.AutoSetFocus().is_ok_and(|v|!v.as_bool());
    if action&&!no_focus{return Err(windows::core::Error::from(windows::Win32::Foundation::E_FAIL));}
    Ok((u,timed))
}}
// Zero exact matches is proved absence; error/duplicate/foreign identity
// never becomes a negative observation in the initial multi-root scan.
fn find_exact(u:&IUIAutomation,root:&IUIAutomationElement,bound:&TrustedRoot,id:&str,current:&impl Fn()->bool)->Result<Option<IUIAutomationElement>,()>{unsafe{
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
}}
fn voice_id(ears:bool)->&'static str{if ears{"user-panel-deafen"}else{"user-panel-mute"}}
fn locate(bound:&TrustedRoot,allowed:&impl Fn()->bool)->Option<Controls>{
    let v=bound.voice;let start=Instant::now();let current=||allowed()&&start.elapsed()<=PROOF_BUDGET&&bound.current();
    if !current(){return None;}
    unsafe{
        let(u,_)=automation(false).ok()?;
        let root=u.ElementFromHandle(util::hwnd(v.hwnd)).ok()?;
        if !bound.root_current(&root){return None;}
        let toggle=|ears:bool|->Result<Option<Toggle>,()>{
            let Some(element)=find_exact(&u,&root,bound,voice_id(ears),&current)?else{return Ok(None);};
            let pattern=element.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId).map_err(|_|())?;
            if !current(){return Err(());}
            Ok(Some(Toggle{element,pattern}))
        };
        let mic=toggle(false);let ears=toggle(true);
        let complete=mic.is_ok()&&ears.is_ok();let mic=mic.ok().flatten();let ears=ears.ok().flatten();
        // Optional call detection is NOT part of the voice-control proof.
        // Its absent/slow descendants must not discard both valid toggles.
        if !current()||!bound.root_current(&root)||!current(){return None;}
        Some(Controls{voice:v,bound:bound.clone(),automation:u,root,mic,ears,complete})
    }
}
fn state_pattern(p:&IUIAutomationTogglePattern)->Option<bool>{
    match unsafe{p.CurrentToggleState().ok()?}{ToggleState_On=>Some(true),ToggleState_Off=>Some(false),_=>None}
}
impl Controls{
    fn recognized(&self)->bool{self.mic.is_some()||self.ears.is_some()}
    fn sample(&self,allowed:&impl Fn()->bool)->Option<Voice>{self.sample_except(allowed,None)}
    fn sample_except(&self,allowed:&impl Fn()->bool,except:Option<bool>)->Option<Voice>{
        let start=Instant::now();let current=||allowed()&&start.elapsed()<=PROOF_BUDGET&&self.bound.root_current(&self.root);
        if !current(){return None;}
        let sample=|toggle:&Option<Toggle>,ears:bool|{
            let t=toggle.as_ref()?;
            if !current()||!self.bound.descendant(&t.element)||!unsafe{t.element.CurrentIsEnabled().ok()?.as_bool()}
                ||unsafe{t.element.CurrentAutomationId().ok()?.to_string()}!=voice_id(ears){return None;}
            let phase=state_pattern(&t.pattern)?;
            (self.bound.descendant(&t.element)&&current()).then_some(phase)
        };
        // An older retained automation object is not proof of the phase of
        // a control that may have been replaced by the renderer on click.
        // Observe the unrelated control, but leave the pending one to a
        // fresh exact root/target lookup.
        let mut v=self.voice;
        v.muted=if except==Some(false){None}else{sample(&self.mic,false)};
        v.deaf=if except==Some(true){None}else{sample(&self.ears,true)};
        // A slow/unreadable second control does not erase the other already
        // current exact read; a disappeared native root still retires both.
        self.bound.current().then_some(v)
    }
    fn observe_call(&mut self,allowed:&impl Fn()->bool){
        let start=Instant::now();let current=||allowed()&&start.elapsed()<=Duration::from_millis(950)&&self.bound.root_current(&self.root);
        if !current(){if allowed(){self.voice.call=false;}return;}
        // Only used by the existing "In calls" mode; a missing/slow call
        // affordance cannot retire the independently proved voice controls.
        let call=unsafe{
            ["disconnect","voice-disconnect"].into_iter().any(|id|{
                if !current(){return false;}
                let Ok(c)=self.automation.CreatePropertyCondition(UIA_AutomationIdPropertyId,&VARIANT::from(id))else{return false;};
                self.root.FindFirst(TreeScope_Descendants,&c).is_ok_and(|b|self.bound.descendant(&b)&&current())
            })||["Disconnect","Отключиться"].into_iter().any(|name|{
                if !current(){return false;}
                let Ok(c)=self.automation.CreatePropertyCondition(UIA_NamePropertyId,&VARIANT::from(name))else{return false;};
                self.root.FindFirst(TreeScope_Descendants,&c).is_ok_and(|b|self.bound.descendant(&b)&&b.CurrentControlType().is_ok_and(|t|t==UIA_ButtonControlTypeId)&&current())
            })
        };
        if allowed(){self.voice.call=call&&current();}
    }
}
/// Exact one-control action proof. Do not first re-scan the entire Discord
/// UI, another toggle or optional voice-disconnect affordances on click.
struct ActionTarget{bound:TrustedRoot,root:IUIAutomationElement,timed:IUIAutomation2,control:Toggle,ears:bool}
#[repr(i64)]
#[derive(Clone,Copy,Debug)]
enum BeforeNative{Queue=1,Root=2,Automation=3,Target=4,Phase=5,Retired=6}
fn trace_command(stage:i64,began:Instant,code:i64){trace_command_fields(stage,began,[code,0,0]);}
fn trace_command_fields(stage:i64,began:Instant,[code,exact,missing]:[i64;3]){
    // Opt-in numeric diagnostics only: never a device/account/title, voice
    // phase, clipboard, path or credentials.
    smooth_platform::shell_trace::note("discord.command",[stage,began.elapsed().as_millis().min(i64::MAX as u128)as i64,code,exact,missing]);
}
impl ActionTarget{
    fn locate(bound:&TrustedRoot,ears:bool,for_action:bool,allowed:&impl Fn()->bool)->Result<Self,BeforeNative>{
        let current=||allowed()&&bound.current();
        if !current(){return Err(BeforeNative::Root);}
        unsafe{
            let(u,timed)=automation(for_action).map_err(|_|BeforeNative::Automation)?;
            let root=u.ElementFromHandle(util::hwnd(bound.voice.hwnd)).map_err(|_|BeforeNative::Root)?;
            if !bound.root_current(&root)||!current(){return Err(BeforeNative::Root);}
            let element=find_exact(&u,&root,bound,voice_id(ears),&current).map_err(|_|BeforeNative::Target)?.ok_or(BeforeNative::Target)?;
            let pattern=element.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId).map_err(|_|BeforeNative::Target)?;
            if !current(){return Err(BeforeNative::Retired);}
            Ok(Self{bound:bound.clone(),root,timed,control:Toggle{element,pattern},ears})
        }
    }
    fn current(&self,allowed:&impl Fn()->bool)->bool{
        allowed()&&self.bound.root_current(&self.root)&&self.bound.descendant(&self.control.element)&&allowed()
    }
    fn read_phase(&self,allowed:&impl Fn()->bool)->Option<(bool,Instant)>{
        if !self.current(allowed)||unsafe{self.control.element.CurrentAutomationId().ok()?.to_string()}!=voice_id(self.ears){return None;}
        let value=state_pattern(&self.control.pattern)?;let measured=Instant::now();
        self.current(allowed).then_some((value,measured))
    }
    /// A native return value (even an HRESULT error) means the effect may
    /// have been attempted. Never fall back to another pattern or retry it.
    fn submit(&self,before:Voice,allowed:&impl Fn()->bool)->Result<i64,BeforeNative>{
        if !same_root(self.bound.voice,before)||!self.current(allowed){return Err(BeforeNative::Root);}
        unsafe{
            let e=&self.control.element;
            if !e.CurrentIsEnabled().map_err(|_|BeforeNative::Target)?.as_bool()||e.CurrentAutomationId().map_err(|_|BeforeNative::Target)?.to_string()!=voice_id(self.ears){return Err(BeforeNative::Target);}
            if self.timed.AutoSetFocus().map_err(|_|BeforeNative::Automation)?.as_bool(){return Err(BeforeNative::Automation);}
            if !self.current(allowed){return Err(BeforeNative::Retired);}
            // Make the actual phase the final slow UIA read. Only the cheap
            // retained native-process/window proof and deadline follow it;
            // do not leave a second full UIA walk between phase and Toggle.
            if state_pattern(&self.control.pattern)!=before.value(self.ears)||before.value(self.ears).is_none(){return Err(BeforeNative::Phase);}
            if !allowed()||!self.bound.current()||!allowed(){return Err(BeforeNative::Retired);}
            Ok(self.control.pattern.Toggle().map_or_else(|e|i64::from(e.code().0),|_|0))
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
const COMMAND_QUEUE_AGE:Duration=Duration::from_millis(1200);
const COMMAND_PROOF_AGE:Duration=Duration::from_millis(2500);
fn command_admitted(queued:Duration)->bool{queued<=COMMAND_QUEUE_AGE}
fn command_live(proof:Duration,authorized:bool)->bool{authorized&&proof<=COMMAND_PROOF_AGE}
fn defer_background(executing:bool,confirming:bool,queued:bool)->bool{!executing&&!confirming&&queued}
#[test]
fn a_queued_voice_click_interrupts_only_ordinary_background_reads(){
    assert!(defer_background(false,false,true));
    assert!(!defer_background(true,false,true));
    assert!(!defer_background(false,true,true));
    assert!(!defer_background(false,false,false));
}
#[test]
fn discord_queue_deadline_and_targeted_native_proof_are_independent_bounded_leases(){
    assert!(command_admitted(Duration::from_millis(1199)));
    assert!(!command_admitted(Duration::from_millis(1201)));
    assert!(command_live(Duration::from_millis(1800),true));
    assert!(!command_live(Duration::from_millis(2501),true));
    assert!(!command_live(Duration::from_millis(1),false));
}
#[derive(Clone,Copy,Debug)]
pub enum CommandNotice{BeforeNative,Unconfirmed}
// This is an observation deadline, not another action lease. A hidden
// renderer may acknowledge an accessibility invocation before publishing
// its new accessible tree. Never reactivate it to obtain a faster answer.
const CONFIRM_AGE:Duration=Duration::from_secs(5);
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
/// Evidence for the existing stage-12 trace row only, computed from the
/// already-required fresh read. "Unchanged" describes the provider's report,
/// not whether Discord actually applied the action or later published it.
#[derive(Default)]
struct UnconfirmedEvidence{unchanged:u8,unproved:u8}
impl UnconfirmedEvidence{
    fn record(&mut self,measured:Option<bool>,before:bool){
        match measured{
            Some(phase) if phase==before=>self.unchanged=self.unchanged.saturating_add(1),
            None=>self.unproved=self.unproved.saturating_add(1),
            Some(_)=>{},
        }
    }
    fn fields(&self,root_proved:bool)->[i64;3]{
        // Stage 12 code: 1 = original root no longer proved, 2 = no
        // fresh exact phase, 3 = at least one fresh same-phase read.
        // Counts separate mixed observations without exposing the phase,
        // requested control, window identity or intermediate trace rows.
        let code=if !root_proved{1}else if self.unchanged==0{2}else{3};
        [code,i64::from(self.unchanged),i64::from(self.unproved)]
    }
}
#[test]
fn unconfirmed_trace_distinguishes_same_phase_from_missing_proof_without_logging_phase(){
    let mut missing=UnconfirmedEvidence::default();
    missing.record(None,false);
    missing.record(None,true);
    assert_eq!(missing.fields(true),[2,0,2]);
    assert_eq!(missing.fields(false),[1,0,2]);

    // Muted and unmuted give the same receipt for equivalent evidence.
    for before in [false,true]{
        let mut same=UnconfirmedEvidence::default();
        same.record(Some(before),before);
        same.record(None,before);
        assert_eq!(same.fields(true),[3,1,1]);
        assert_eq!(same.fields(false),[1,1,1]);
    }
}
struct PendingToggle{request:Request,phase:UncertainPhase,until:Instant,bound:TrustedRoot,trace:UnconfirmedEvidence}
impl PendingToggle{
    fn observe(&self,allowed:&impl Fn()->bool)->Option<(bool,Instant)>{
        // Do not keep the pre-action element or pattern. React/Electron can
        // replace it, and its old same-phase CurrentToggleState may still
        // succeed. Each bounded check freshly binds the exact same trusted
        // native root, unique automation id and process. Read only.
        read_fresh_target(||ActionTarget::locate(&self.bound,self.phase.ears,false,allowed).ok(),|fresh|fresh.read_phase(allowed))
    }
    fn outcome(&self,phase:Option<bool>,now:Instant)->(Confirmation,bool){
        let root_proved=self.bound.current();
        (confirmation(root_proved,self.phase.before,phase,now<=self.until),root_proved)
    }
}
// The binding is owned by that one observation; callers cannot carry a
// provider proxy between checks or accidentally sample the old action target.
fn read_fresh_target<T,R>(bind:impl FnOnce()->Option<T>,read:impl FnOnce(&T)->Option<R>)->Option<R>{
    read(&bind()?)
}
#[test]
fn each_confirmation_observation_rebinds_even_if_the_old_object_remains_readable(){
    use std::cell::Cell;
    struct Element{phase:bool}
    let original=Element{phase:false};let published=Cell::new(Some(false));let bindings=Cell::new(0);
    let observe=||read_fresh_target(||{
        bindings.set(bindings.get()+1);published.get().map(|phase|Element{phase})
    },|element|Some(element.phase));
    assert_eq!(observe(),Some(false)); // accepted native call not yet reflected
    published.set(Some(true)); // renderer has replaced the accessible element
    assert!(!original.phase);assert_eq!(observe(),Some(true));
    published.set(None);assert_eq!(observe(),None); // no unique fresh target
    assert_eq!(bindings.get(),3);
}
// Do not begin more unrelated native work when time is needed for the
// required fresh target. UIA calls themselves are synchronous, so the
// short allowance is checked at each native boundary, not a cancellation
// guarantee for a provider already inside a COM call.
fn other_read_room(elapsed:Duration,remaining:Duration)->bool{
    elapsed<=Duration::from_millis(450)&&remaining>PROOF_BUDGET+Duration::from_millis(100)
}
#[test]
fn optional_confirmation_read_yields_to_the_fresh_target_deadline(){
    assert!(other_read_room(Duration::from_millis(0),Duration::from_secs(5)));
    assert!(!other_read_room(Duration::from_millis(451),Duration::from_secs(5)));
    assert!(!other_read_room(Duration::ZERO,Duration::from_millis(2100)));
    assert!(!other_read_room(Duration::ZERO,Duration::ZERO));
}
// Only a unique fresh target can supply the pending field, not a
// retained control's pre-action state or another icon's observation.
fn confirmation_field(ears:bool,matched:bool,read:Option<(bool,bool)>)->Option<bool>{
    read.filter(|(observed,_)|matched&&*observed==ears).map(|(_,actual)|actual)
}
#[test]
fn pending_confirmation_requires_a_fresh_matching_control_and_never_uses_old_samples(){
    assert_eq!(confirmation_field(false,true,Some((false,true))),Some(true));
    assert_eq!(confirmation_field(false,true,Some((false,false))),Some(false));
    assert_eq!(confirmation_field(false,true,Some((true,true))),None);
    assert_eq!(confirmation_field(false,false,Some((false,true))),None);
    assert_eq!(confirmation_field(true,true,None),None);
    assert_eq!(confirmation_field(true,true,Some((true,false))),Some(false));
    assert_eq!(confirmation(true,false,confirmation_field(false,true,Some((false,true))),true),Confirmation::Confirmed);
    assert_eq!(confirmation(true,false,confirmation_field(false,true,None),true),Confirmation::Pending);
    assert_eq!(confirmation(true,false,confirmation_field(false,true,None),false),Confirmation::Retired);
    // A native read had to finish its entire exact proof within the
    // observation deadline to produce Some. Delivery after that deadline
    // is not a second timeout; a missing/late native proof cannot confirm.
    assert_eq!(confirmation(true,false,confirmation_field(false,true,Some((false,true))),false),Confirmation::Confirmed);
    assert_eq!(confirmation(true,false,confirmation_field(false,false,Some((false,true))),false),Confirmation::Retired);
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
struct Flags{refresh:AtomicBool,command:AtomicBool,running:AtomicBool,calls:AtomicBool}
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
pub fn probe(link:&Link,command:Command,need_call:bool)->bool{
    let request=Request::new(command);let mut slot=WORKER.lock().unwrap_or_else(|e|e.into_inner());
    if let Some(w)=slot.as_ref().filter(|w|w.flags.running.load(Ordering::Acquire)){
        if !current(w.epoch){return false;}
        w.flags.calls.store(need_call,Ordering::Release);
        if !w.flags.admit(request){return matches!(request,Request::Refresh);}
        if w.tx.try_send(request).is_ok(){return true;}w.flags.done(request);return false;
    }
    let Ok(previous)=NEXT.fetch_update(Ordering::AcqRel,Ordering::Acquire,|n|n.checked_add(1))else{return false;};
    let epoch=previous+1;CURRENT.store(epoch,Ordering::Release);
    let flags=Arc::new(Flags::default());flags.running.store(true,Ordering::Release);flags.calls.store(need_call,Ordering::Release);let _=flags.admit(request);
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
    let mut last=None;let mut meter=None;let mut lease=Instant::now()+LEASE;let mut refresh_at=Instant::now();let mut call_at=Instant::now();
    let mut pending=None::<PendingToggle>;let mut quarantine=remembered_phases();
    while current(epoch)&&(Instant::now()<lease||pending.is_some()){
        let began=Instant::now();let requested=request.take();let refresh=matches!(requested,Some(Request::Refresh));
        let command=matches!(requested,Some(Request::Toggle{..}));
        if requested.is_some(){lease=began+LEASE;}
        if refresh{flags.done(Request::Refresh);}
        let mut notice=None;
        let mut rebound=false;
        // A queued explicit action has priority over costly optional or
        // unrelated observations. Its native write still requires a newly
        // resolved unique exact control on the already trusted same root.
        if !command&&pending.is_none()&&!flags.command.load(Ordering::Acquire)&&(refresh||began>=refresh_at){
            let allowed=||current(epoch)&&!flags.command.load(Ordering::Acquire)&&began.elapsed()<=PROOF_BUDGET;
            let old_call=controls.as_ref().map(|c|c.voice).filter(|v|v.call);
            let next=resolve(preferred.clone(),&allowed);
            // A newly queued user command is not evidence that the old
            // trusted root or controls vanished. Stop the ordinary scan at
            // the next native read boundary and keep its last real receipt.
            if !flags.command.load(Ordering::Acquire){
                (observed,controls,preferred)=next;
                rebound=controls.is_some();
                if let Some(c)=controls.as_mut(){c.voice.call=old_call.is_some_and(|v|same_root(v,c.voice));}
                refresh_at=Instant::now()+Duration::from_millis(if preferred.is_some(){1200}else{2500});
            }
        }
        if let Some(r@Request::Toggle{before,ears,issued})=requested{
            let queue=began.checked_duration_since(issued).filter(|age|command_admitted(*age));
            let allowed=||command_live(began.elapsed(),current(epoch));
            let phase=UncertainPhase::new(before,ears);
            let selected=(||->Result<(UncertainPhase,ActionTarget,i64),BeforeNative>{
                if queue.is_none(){return Err(BeforeNative::Queue);}
                let phase=phase.ok_or(BeforeNative::Phase)?;
                if pending.is_some()||quarantine[usize::from(ears)].is_some(){return Err(BeforeNative::Retired);}
                let root=preferred.as_ref().filter(|v|same_root(v.voice,before)&&v.current()).ok_or(BeforeNative::Root)?;
                let target=ActionTarget::locate(root,ears,true,&allowed)?;
                let hr=target.submit(before,&allowed)?;
                Ok((phase,target,hr))
            })();
            match selected{
                Ok((phase,target,hr))=>{
                    // Capture the uncertainty even if revoked while the
                    // sole native call returned. Never replay a second method.
                    trace_command(10,began,hr);remember_phase(phase);
                    let until=Instant::now()+CONFIRM_AGE;
                    // The single bounded read-only transaction must be able
                    // to finish/retire even when native preflight consumed
                    // part of the ordinary observation lease.
                    lease=lease.max(until+SAMPLE);
                    pending=Some(PendingToggle{request:r,phase,bound:target.bound,until,trace:UnconfirmedEvidence::default()});
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(stage)=>{trace_command(stage as i64,began,0);flags.done(r);notice=Some(CommandNotice::BeforeNative);}
            }
        }
        if defer_background(command,pending.is_some(),flags.command.load(Ordering::Acquire)){
            match rx.recv_timeout(SAMPLE){Ok(next)=>request=Some(next),Err(mpsc::RecvTimeoutError::Timeout)=>{},Err(_)=>break}
            continue;
        }
        // Observe an unrelated icon first, only when there is enough room
        // for the pending target's own bounded proof. The actual newly
        // bound target is then the final UIA read, so an optional later
        // provider stall cannot make its measured receipt expire in transit.
        let sample_at=Instant::now();let confirming=pending.is_some();
        let sample_allowed=||current(epoch)&&sample_at.elapsed()<=PROOF_BUDGET
            &&pending.as_ref().is_none_or(|p|other_read_room(sample_at.elapsed(),p.until.saturating_duration_since(Instant::now())))
            &&!defer_background(command,confirming,flags.command.load(Ordering::Acquire));
        let mut value=controls.as_ref().and_then(|c|match pending.as_ref(){
            Some(p)=>c.sample_except(&sample_allowed,Some(p.phase.ears)),None=>c.sample(&sample_allowed),
        }).or_else(||observed.filter(|v|live(*v)).map(unknown));
        if defer_background(command,confirming,flags.command.load(Ordering::Acquire)){
            // Do not publish a cooperatively cancelled read as an
            // unavailable control. The targeted user command wins next.
            match rx.recv_timeout(SAMPLE){Ok(next)=>request=Some(next),Err(mpsc::RecvTimeoutError::Timeout)=>{},Err(_)=>break}
            continue;
        }
        let read_at=Instant::now();
        let readback=pending.as_ref().and_then(|p|{
            let read_allowed=||current(epoch)&&read_at.elapsed()<=PROOF_BUDGET&&Instant::now()<=p.until;
            p.observe(&read_allowed).map(|(v,at)|(p.bound.voice,p.phase.ears,v,at))
        });
        // If a slow optional read aged out during the final target proof,
        // keep only current measurements. Do not age the fresh target with
        // the older icon's timestamp or drop its notification with that icon.
        let sample_fresh=!confirming||sample_at.elapsed()<=Duration::from_secs(2);
        if !sample_fresh{value=value.map(unknown);}
        let measured=pending.as_ref().and_then(|p|confirmation_field(p.phase.ears,
            readback.is_some_and(|(root,_,_,_)|p.phase.same_root(root)&&p.bound.current()),readback.map(|(_,ears,actual,_)|(ears,actual))));
        if let Some(p)=pending.as_ref(){
            // Never veto a freshly rebound phase with an old same-field
            // automation object, and never let a missing targeted read
            // inherit a stale phase. The unrelated icon stays independent.
            let root=p.bound.voice;
            if p.bound.current(){
                let mut next=value.filter(|v|same_root(*v,root)).unwrap_or_else(||unknown(root));
                if p.phase.ears{next.deaf=measured;}else{next.muted=measured;}value=Some(next);
            }else{value=None;}
        }
        for slot in &mut quarantine{
            if let Some(q)=*slot{
                // A proof for the other icon cannot retire this guard. A
                // normal sample may do so only following a fresh rebind.
                let fresh=rebound||readback.is_some_and(|(root,ears,_,_)|ears==q.ears&&q.same_root(root)&&measured.is_some());
                if q.resolved(value,fresh){clear_phase(q);*slot=None;}
                else{value=q.mask(value);}
            }
        }
        if let Some(p)=pending.as_mut(){
            let (outcome,root_proved)=p.outcome(measured,Instant::now());
            if smooth_platform::shell_trace::enabled(){p.trace.record(measured,p.phase.before);}
            match outcome{
                Confirmation::Confirmed=>{let p=pending.take().unwrap();trace_command(11,began,0);clear_phase(p.phase);flags.done(p.request);refresh_at=Instant::now();},
                Confirmation::Pending=>{value=p.phase.mask(value);},
                Confirmation::Retired=>{
                    let p=pending.take().unwrap();value=p.phase.mask(value);flags.done(p.request);
                    let col=usize::from(p.phase.ears);quarantine[col]=Some(p.phase);refresh_at=Instant::now();
                    trace_command_fields(12,began,p.trace.fields(root_proved));notice=Some(CommandNotice::Unconfirmed);
                },
            }
        }
        if !current(epoch){break;}
        // The confirmation's observation time is when CurrentToggleState
        // actually returned, not when a fresh provider lookup began.
        let seen=readback.map_or_else(||if sample_fresh{sample_at}else{Instant::now()},
            |(_,_,_,at)|if sample_fresh{at.min(sample_at)}else{at});
        if value!=last||requested.is_some()||notice.is_some(){link.send(Msg::Discord(epoch,seen,value,notice));last=value;}
        let reading=value.and_then(|v|v.instance.map(|b|(b,v.muted)));
        if refresh||meter!=reading{
            meter=reading;let l=link.clone();let e=LEVEL_EPOCH.fetch_add(1,Ordering::AcqRel)+1;
            if value.is_some_and(|v|v.muted==Some(false)){util::thread("Discord level",move||monitor_level(&l,value,e,epoch));}
        }
        if !value.is_some_and(|v|v.muted.is_some()||v.deaf.is_some())&&preferred.is_some(){refresh_at=refresh_at.min(Instant::now()+Duration::from_millis(450));}
        // In ordinary Widget/hover mode do not query unrelated call controls
        // at all. In-calls mode gets a separate bounded read-only cadence.
        if !flags.calls.load(Ordering::Acquire){if let Some(c)=controls.as_mut(){c.voice.call=false;}}
        else if pending.is_none()&&!flags.command.load(Ordering::Acquire)&&Instant::now()>=call_at{
            if let Some(c)=controls.as_mut(){c.observe_call(&||current(epoch)&&!flags.command.load(Ordering::Acquire));}
            call_at=Instant::now()+Duration::from_secs(3);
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
