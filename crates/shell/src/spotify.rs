//! Local Spotify Desktop integration. Only inspect the player controls and the queue.
//! UI Automation objects stay on the background MTA thread.
use smooth_core::i18n::tr;
use crate::spotify_volume::{Source,Mode,Scope,ProviderKey};
#[path="spotify_progress.rs"] pub(crate) mod progress;
use smooth_platform::{util, wins};
use std::time::Duration;
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::Dwm::{DwmGetWindowAttribute,DWMWA_CLOAKED},
        System::{Com::*, Ole::*, Variant::{VARIANT,VT_I4}},
        UI::{Accessibility::*, WindowsAndMessaging::*},
    },
};
#[path = "spotify_art.rs"]
mod art;
#[path="spotify_paging.rs"] pub(crate) mod paging;
#[path = "spotify_native_actions.rs"]
mod native_actions;
pub use native_actions::DesktopActions;
use native_actions::{Entry,Footer,Row,footer_phase};
type Element = IUIAutomationElement;

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Read,
    /// Existing configured account, player proof only. Never a library/UIA
    /// command or rendered mutation.
    Player(crate::spotify_web::Ticket),
    Transport(smooth_platform::media::Cmd),
    Device(ConnectAction, String),
    Select(usize,usize,String),
    MoreCollection(paging::Receipt),
    Queue,
    Shuffle,
    Repeat,
    History,
    Page(usize, bool),
    Browse(String),
    Pick(String),
    Like,
    Play(usize, String),
}
/// Only actions supported by the already configured Spotify playback API.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectRows {
    Collection(String), // legacy synthetic/unpaged rows
    PagedCollection { uri:String, position:usize, revision:u64 },
    Queue { history:bool },
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum RepeatMode {Off,Context,Track}
impl RepeatMode {
    pub fn from_web(v:&str)->Option<Self>{match v{"off"=>Some(Self::Off),"context"=>Some(Self::Context),"track"=>Some(Self::Track),_=>None}}
    pub fn next_web(self)->&'static str{match self{Self::Off=>"context",Self::Context=>"track",Self::Track=>"off"}}
}
#[derive(Clone, Debug, PartialEq)]
pub enum ConnectAction {
    /// A mutation from the exact track and phase actually displayed.
    Transport(smooth_platform::media::Cmd, String, bool),
    Select(ConnectRows, usize, String),
    Shuffle(String,bool),
    Repeat(String,RepeatMode),
    Like(String, bool),
}
#[derive(Clone, Debug, PartialEq)]
pub struct ConnectPlayer {
    pub id:String,
    pub name:String,
    pub computer:bool,
    pub title:String,
    pub artist:String,
    pub uri:Option<String>,
    /// Public, allowlisted artwork of the exact current Connect item.
    pub artwork:Option<String>,
    pub playing:bool,
    pub liked:Option<bool>,
    pub progress:Option<(u64,u64)>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
pub web:bool,pub playing:bool,pub ids:std::collections::HashMap<(usize,usize),String>,
    pub art: std::collections::HashMap<(usize, usize), String>,
    pub library: Vec<(String, String)>,
    pub tracks: Vec<(String, String)>,
    pub heading: String,
    pub collection:Option<String>,
    pub collection_paging:Option<paging::Paging>,
    pub collection_positions:Vec<usize>,
    pub history: bool,
    pub items: Vec<(String, String)>,
    pub status: String,
    pub native_target: Option<DesktopReceipt>,
    pub native_actions:DesktopActions,
    pub player_issue: Option<crate::spotify_reads::PlayerIssue>,
    pub shuffle: bool,
    pub repeat: bool,
    /// A known Web repeat phase, not inferred from the old active dot.
    pub repeat_mode:Option<RepeatMode>,
    pub liked: bool,
    pub ready: bool,
    pub library_label: String,
    /// Absolute player-volume control, only when the current Spotify Connect device supports it.
    pub volume: Option<(Source, u8)>,
    /// Native UI Automation reports volume but current Spotify Desktop can ignore RangeValue writes
    /// despite advertising a writable range. Do not present that readback as an editable control.
    pub read_only_volume: Option<u8>,
    /// Only actual measurements of Spotify itself. A cached report has its
    /// original time and read-only stale marking, never a write lease.
    pub read_only_volume_at:Option<std::time::Instant>,
    pub volume_report_stale:bool,
    pub provider:Option<ProviderKey>,
    pub auth:Option<crate::spotify_web::Ticket>,
    /// Fresh me/player proof, never inferred from a native GSMTC session.
    pub connect:Option<ConnectPlayer>,
    /// A successful player observation distinguishes remote/unknown from a
    /// transient Web failure. Only fresh proof can change provider identity.
    pub player_observed_at:Option<std::time::Instant>,
    /// Original completion of the GET carrying this track's actual progress.
    /// Display only; never renews transport/volume freshness.
    pub player_progress_stamp:Option<progress::Stamp>,
    pub volume_observed_at:Option<std::time::Instant>,
    pub volume_failure_serial:u64,
    /// The UI's exact authorized view; set when publishing its control scope.
    pub control_view:u64,
    pub transient_player:bool,
}
impl Snapshot {
    // Move display rows only. A new view still needs its own device, queue and provider.
    pub fn take_library(&mut self, old: &mut Self) {
        if !self.web || !old.web || self.auth.is_none() || self.auth != old.auth { return; }
        self.library = std::mem::take(&mut old.library);
        self.tracks = std::mem::take(&mut old.tracks);
        self.heading = std::mem::take(&mut old.heading);
        self.collection = old.collection.take();
        self.collection_paging=old.collection_paging.take();
        self.collection_positions=std::mem::take(&mut old.collection_positions);
        self.ids = std::mem::take(&mut old.ids);
        self.art = std::mem::take(&mut old.art);
        self.ids.retain(|(col,_),_| *col < 2);
        self.art.retain(|(col,_),_| *col < 2);
        self.ready = !self.library.is_empty();
    }
    // Collection-only navigation cannot erase/rebind the independent actual
    // player, queue, transport or volume evidence.
    pub fn apply_collection(&mut self,mut rows:Self){
        if !self.web||!rows.web||self.auth.is_none()||self.auth!=rows.auth{return;}
        let saved_queue=std::mem::take(&mut self.ids);let saved_art=std::mem::take(&mut self.art);
        self.take_library(&mut rows);
        self.ids.extend(saved_queue.into_iter().filter(|(k,_)|k.0==2));
        self.art.extend(saved_art.into_iter().filter(|(k,_)|k.0==2));
        self.status=rows.status;
    }
    pub fn more_collection(&self)->Option<paging::Receipt>{
        self.collection_paging.as_ref()?.receipt(self.collection.as_deref()?)
    }
    pub fn collection_replaced(&self,next:&Self)->bool{
        self.collection!=next.collection||self.collection_paging.as_ref().map(|p|p.selection)!=next.collection_paging.as_ref().map(|p|p.selection)
            ||self.collection.is_none()&&self.heading!=next.heading
    }
    fn collection_receipt(&self,row:usize)->Option<ConnectRows>{
        let uri=self.collection.clone()?;
        if let Some(p)=&self.collection_paging{Some(ConnectRows::PagedCollection{uri,position:*self.collection_positions.get(row)?,revision:p.revision})}
        else{Some(ConnectRows::Collection(uri))}
    }

    pub fn fresh_player(&self,now:std::time::Instant)->bool{
        self.web&&self.player_observed_at.is_some_and(|seen|fresh_observation(seen,now,Duration::from_secs(20)))
    }
    pub fn transient_deadline(&self)->Option<std::time::Instant>{
        if self.transient_player{self.player_observed_at.map(|seen|seen+Duration::from_secs(20))}else{None}
    }
    pub fn volume_deadline(&self)->Option<std::time::Instant>{
        Some(self.volume_observed_at?.min(self.player_observed_at?)+Duration::from_secs(20))
    }
    fn same_player_phase(&self,other:&Self)->bool{
        self.connect.as_ref().zip(other.connect.as_ref()).is_some_and(|(a,b)|
            a.id==b.id&&a.name==b.name&&a.computer==b.computer&&a.uri==b.uri&&a.title==b.title&&a.artist==b.artist&&a.artwork==b.artwork&&a.playing==b.playing)
            &&self.playing==other.playing&&self.shuffle==other.shuffle&&self.repeat_mode==other.repeat_mode
    }
    /// A post-write GET is the same actual player endpoint, so it can
    /// renew the player proof only when the exact already rendered device,
    /// track and action phase are unchanged. Never borrow stale transport.
    pub fn renew_player_from_volume(&mut self,proof:&Self)->bool{
        let same_volume=self.volume.as_ref().zip(proof.volume.as_ref()).is_some_and(|((Source::Web(a,_),_),(Source::Web(b,_),_))|a==b);
        if !self.web||!proof.web||self.transient_player||proof.transient_player||proof.player_issue.is_some()||!same_volume||!self.same_player_phase(proof)
            ||proof.player_observed_at.is_none()||proof.player_observed_at<=self.player_observed_at{return false;}
        self.player_observed_at=proof.player_observed_at;
        self.player_progress_stamp=proof.player_progress_stamp;
        if let (Some(a),Some(b))=(&mut self.connect,&proof.connect){a.progress=b.progress;}
        true
    }
    pub fn preserve_measured_volume(&mut self,old:&Self){
        // The progress receipt is separately attached to its exact actual
        // GET, not a local animation or unrelated library/volume freshness.
        if self.web&&old.web&&!self.transient_player&&!old.transient_player&&self.player_issue.is_none()
            &&self.auth==old.auth&&self.provider==old.provider&&self.volume_failure_serial==old.volume_failure_serial
            &&self.same_player_phase(old)&&old.player_progress_stamp.zip(self.player_progress_stamp)
                .is_some_and(|(prior,incoming)|prior.requested>incoming.requested){
            self.player_progress_stamp=old.player_progress_stamp;
            if let (Some(a),Some(b))=(&mut self.connect,&old.connect){a.progress=b.progress;}
        }
        // A slow full library result may complete after a newer exact
        // same-player post-volume observation. Don't rewind its age or
        // measured progress, but keep unrelated new/denied player state.
        if self.auth==old.auth&&self.provider==old.provider&&self.volume_failure_serial==old.volume_failure_serial
            &&self.volume.is_some()&&old.volume.is_some()&&self.player_issue.is_none(){
            self.renew_player_from_volume(old);
        }
        if let (Some((Source::Web(id,epoch),level)),Some((Source::Web(prior,prior_epoch),actual)))=(&mut self.volume,&old.volume){
            if id.as_str()==prior.as_str()&&self.auth==old.auth&&self.provider==old.provider&&self.volume_failure_serial==old.volume_failure_serial{
                *epoch=*prior_epoch;
                if old.volume_observed_at>self.volume_observed_at{
                    *level=*actual;self.volume_observed_at=old.volume_observed_at;
                }
            }
        }
        let same_identity=self.web==old.web&&self.auth==old.auth&&self.provider==old.provider&&
            if self.web{
                self.auth.is_some()&&self.connect.as_ref().zip(old.connect.as_ref()).is_some_and(|(a,b)|a.id==b.id)
            }else{
                self.native_target.is_some()&&self.native_target==old.native_target
            };
        // Unsupported or temporarily absent values do not become 0%. Keep
        // only an exact, aged last-known measurement, never a new slider.
        if same_identity&&old.read_only_volume.is_some()&&old.read_only_volume_at.is_some_and(|t|fresh_observation(t,std::time::Instant::now(),Duration::from_secs(20)))
            &&(self.read_only_volume.is_none()||old.read_only_volume_at>self.read_only_volume_at){
            let missing=self.read_only_volume.is_none();
            self.read_only_volume=old.read_only_volume;
            self.read_only_volume_at=old.read_only_volume_at;
            self.volume_report_stale=missing||old.volume_report_stale||self.transient_player;
        }
    }
    pub fn apply_player(&mut self,mut player:Self){
        player.preserve_measured_volume(self);
        if self.auth!=player.auth||!self.web{*self=Default::default();}
        self.web=player.web;self.auth=player.auth;self.provider=player.provider;
        self.player_issue=player.player_issue;
        self.connect=player.connect;self.volume=player.volume;self.read_only_volume=player.read_only_volume;
        self.read_only_volume_at=player.read_only_volume_at;self.volume_report_stale=player.volume_report_stale;
        self.player_observed_at=player.player_observed_at;self.player_progress_stamp=player.player_progress_stamp;
        self.volume_observed_at=player.volume_observed_at;self.volume_failure_serial=player.volume_failure_serial;
        self.transient_player=player.transient_player;
        self.playing=player.playing;self.liked=player.liked;self.shuffle=player.shuffle;self.repeat=player.repeat;self.repeat_mode=player.repeat_mode;
        self.library_label=player.library_label;
    }
    fn apply_web_volume_denial(&mut self,auth:crate::spotify_web::Ticket) {
        if self.connect.as_ref().is_some_and(|d|web_volume_denied(auth,&d.id)) {
            self.volume=None;self.volume_observed_at=None;
        }
    }
    pub fn web_action_ready(&self,now:std::time::Instant)->bool{
        self.web&&!self.transient_player&&self.fresh_player(now)&&self.auth.is_some_and(|auth|
            crate::spotify_web::rate_proof_current(auth,self.player_observed_at,now))
    }
    /// Do not convert an actual but pre-limit observation into new
    /// transport or volume authority. Keep it as stale display data only.
    pub(crate) fn apply_rate_policy(&mut self,auth:crate::spotify_web::Ticket)->bool{
        let stale=!crate::spotify_web::rate_proof_current(auth,self.player_observed_at,std::time::Instant::now());
        if stale{self.retire_rate_controls();}
        stale
    }
    fn retire_rate_controls(&mut self){
        use crate::spotify_reads::PlayerIssue;
        self.volume=None;self.volume_observed_at=None;
        self.volume_report_stale=self.read_only_volume.is_some();
        self.transient_player=true;
        if !matches!(self.player_issue,Some(PlayerIssue::Denied(_))){
            self.player_issue=Some(PlayerIssue::RateLimited);
        }
    }
    pub fn visible_status(&self) -> Option<&str> {
        use crate::spotify_reads::{Denial, PlayerIssue};
        let rate_held=self.web&&self.auth.is_some_and(|auth|crate::spotify_web::rate_remaining(auth).is_some());
        let issue=if rate_held&&!matches!(self.player_issue,Some(PlayerIssue::Denied(_))){
            Some(PlayerIssue::RateLimited)
        }else{self.player_issue};
        issue.map(|issue| tr(match issue {
            PlayerIssue::Denied(Denial::Unauthorized) => "Spotify playback authorization failed (HTTP 401)",
            PlayerIssue::Denied(Denial::Forbidden) => "Spotify playback access denied (HTTP 403)",
            PlayerIssue::Unavailable => "Spotify player temporarily unavailable",
            PlayerIssue::RateLimited => "Spotify rate limit. Retry later.",
        })).or_else(|| (!self.status.is_empty()).then_some(self.status.as_str()))
    }
    pub fn connect_selected(&self,native:bool)->Option<&ConnectPlayer>{
        self.connect.as_ref().filter(|d| {
            self.web && self.provider.is_some_and(|p|p.web)
                && (!native || (d.computer && self.web_action_ready(std::time::Instant::now()) && !d.title.trim().is_empty()))
        })
    }
    fn native_command_ready(&self,cmd:&Command)->bool{
        if matches!(cmd,Command::Read){return true;}
        if self.native_target.is_none(){return false;}
        if let Some(slot)=footer_slot(cmd){return self.native_actions.footer[slot].is_some();}
        match cmd {
            Command::Pick(label)=>self.native_actions.pick(label).is_some(),
            Command::Play(index,title)=>self.native_actions.play(*index,title).is_some(),
            Command::Device(..)|Command::Transport(..)|Command::Player(..)|Command::Select(..)|Command::MoreCollection(_)=>false,
            _=>true,
        }
    }
    /// The current local footer is drawn from GSMTC, not a possibly older
    /// accessibility queue. Never let a click on one song change another.
    pub fn native_footer_displayed(&self,cmd:&Command,track:Option<&smooth_platform::media::Track>)->bool{
        self.web||footer_slot(cmd).is_none_or(|slot|track.is_some_and(|t|
            smooth_platform::media::spotify_source(&t.app)&&self.native_actions.footer_matches(slot,&t.title,&t.artist)))
    }
    /// Preserve library navigation while cached rows refresh, but never render
    /// an unbound Web mutation. Native-over-remote footer controls stay native.
    pub fn rendered_command(&self,cmd:Command,native:bool)->Option<Command>{
        if !self.web {
            return (!matches!(cmd,Command::MoreCollection(_))&&self.native_command_ready(&cmd)).then_some(cmd);
        }
        if let Command::MoreCollection(r)=&cmd{return (self.more_collection().as_ref()==Some(r)).then_some(cmd);}
        if matches!(cmd,Command::Read|Command::Queue|Command::History|Command::Browse(_)|Command::Select(0,..)) {
            return Some(cmd);
        }
        // Cached readback is a bounded volume-only continuity aid, not new
        // authority to start/skip/like from an unavailable Web player.
        if !self.web_action_ready(std::time::Instant::now()){return None;}
        let d=self.connect.as_ref().filter(|_|self.provider.is_some_and(|p|p.web))?;
        let action=match cmd {
            Command::Select(1,row,id)=>ConnectAction::Select(self.collection_receipt(row)?,row,id),
            Command::Select(2,row,id)=>ConnectAction::Select(ConnectRows::Queue{history:self.history},row,id),
            Command::Transport(c) if self.connect_selected(native).is_some()=>ConnectAction::Transport(c,d.uri.as_ref().filter(|uri|!uri.is_empty())?.clone(),d.playing),
            Command::Shuffle if self.connect_selected(native).is_some()=>ConnectAction::Shuffle(d.uri.as_ref().filter(|uri|!uri.is_empty())?.clone(),self.shuffle),
            Command::Repeat if self.connect_selected(native).is_some()=>ConnectAction::Repeat(d.uri.as_ref().filter(|uri|!uri.is_empty())?.clone(),self.repeat_mode?),
            Command::Like if self.connect_selected(native).is_some()=>ConnectAction::Like(d.uri.clone()?,d.liked?),
            _=>return None,
        };
        Some(Command::Device(action,d.id.clone()))
    }
    pub fn current_command(&self,cmd:&Command,native:bool)->bool{
        if !self.web{
            return self.native_command_ready(cmd);
        }
        match cmd {
            Command::Device(action,id)=>self.web_action_ready(std::time::Instant::now())&&self.connect.as_ref().is_some_and(|d|d.id==*id && self.provider.is_some_and(|p|p.web) && match action {
                ConnectAction::Select(rows,row,id)=>match rows{
                    ConnectRows::Collection(uri)=>self.collection_paging.is_none()&&self.collection.as_ref()==Some(uri)&&self.ids.get(&(1,*row))==Some(id),
                    ConnectRows::PagedCollection{..}=>self.collection_receipt(*row).as_ref()==Some(rows)&&self.ids.get(&(1,*row))==Some(id),
                    ConnectRows::Queue{history}=>self.history==*history&&self.ids.get(&(2,*row))==Some(id),
                },
                ConnectAction::Like(uri,liked)=>self.connect_selected(native).is_some() && d.uri.as_ref()==Some(uri) && d.liked==Some(*liked),
                ConnectAction::Transport(control,uri,playing)=>self.connect_selected(native).is_some()&&!uri.is_empty()&&d.uri.as_ref()==Some(uri)&&
                    (!matches!(control,smooth_platform::media::Cmd::Toggle)||d.playing==*playing),
                ConnectAction::Shuffle(uri,on)=>self.connect_selected(native).is_some()&&!uri.is_empty()&&d.uri.as_ref()==Some(uri)&&self.shuffle==*on,
                ConnectAction::Repeat(uri,mode)=>self.connect_selected(native).is_some()&&!uri.is_empty()&&d.uri.as_ref()==Some(uri)&&self.repeat_mode==Some(*mode),
            }),
            Command::MoreCollection(r)=>self.more_collection().as_ref()==Some(r),
            Command::Read|Command::Queue|Command::History|Command::Browse(_)|Command::Select(0,..)=>true,
            _=>false,
        }
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct DesktopReceipt { hwnd:isize, birth:wins::WindowBirth }
struct DesktopWindow {
    receipt:DesktopReceipt,
    process:std::rc::Rc<smooth_platform::audio::SpotifyDesktopProcess>,
}
impl DesktopWindow {
    fn hwnd(&self)->HWND {util::hwnd(self.receipt.hwnd)}
    fn current(&self, allowed:&impl Fn()->bool)->bool{
        allowed()&&self.process.live_for(self.receipt.birth.pid())&&self.receipt.birth.live()
            &&visible_desktop(self.hwnd())&&allowed()
    }
    fn element_current(&self, el:&Element, allowed:&impl Fn()->bool)->Result<()> {
        // UIA can stall between pattern acquisition and invocation. Check
        // the element still identifies the actual owner before re-proving
        // the same HWND, process/thread lifetime and authorization.
        let pid=unsafe{el.CurrentProcessId().ok().and_then(|p|u32::try_from(p).ok())};
        if pid!=Some(self.receipt.birth.pid())||!self.current(allowed){return Err(desktop_changed());}
        Ok(())
    }
}
fn desktop_effect_current<T:Eq>(clicked:bool,rendered:Option<T>,current:Option<T>,allowed:bool)->bool{
    clicked&&allowed&&rendered.is_some()&&rendered==current
}
#[test]
fn old_or_automatic_spotify_desktop_requests_can_only_read(){
    let old=(1,2,3);
    assert!(desktop_effect_current(true,Some(old),Some(old),true));
    assert!(!desktop_effect_current(false,Some(old),Some(old),true));
    assert!(!desktop_effect_current(true,Some(old),Some((1,2,4)),true)); // recycled window/PID
    assert!(!desktop_effect_current(true,Some(old),None,true));
    assert!(!desktop_effect_current(true,Some(old),Some(old),false)); // view/account revoked
}
#[test]
fn desktop_ack_means_ui_accepted_the_request_not_that_playback_was_observed(){
    let effect=DesktopEffect::default();
    assert!(effect.call(||Err(desktop_changed())).is_err());
    assert!(effect.started.get()&&!effect.acknowledged.get());
    assert!(effect.call(||Ok(())).is_ok());
    assert!(effect.acknowledged.get());
}
fn desktop_changed()->Error {Error::new(E_ACCESSDENIED, tr("Spotify Desktop changed. Refresh and try again."))}
fn visible_desktop(h:HWND)->bool{
    unsafe{
        if !IsWindowVisible(h).as_bool()||IsIconic(h).as_bool()||IsHungAppWindow(h).as_bool()||GetWindowTextLengthW(h)==0
            ||GetAncestor(h,GA_ROOTOWNER)!=h{return false;}
        // A window on another virtual desktop can retain WS_VISIBLE.
        // Failure to prove no DWM cloak is not permission to inspect it.
        let mut cloaked=0u32;
        DwmGetWindowAttribute(h,DWMWA_CLOAKED,(&mut cloaked as *mut u32).cast(),size_of::<u32>() as u32).is_ok()&&cloaked==0
    }
}
fn window(previous:Option<&DesktopWindow>,allowed:&impl Fn()->bool) -> Option<DesktopWindow> {
    unsafe extern "system" fn add(h: HWND, l: LPARAM) -> BOOL {
        if visible_desktop(h) {
            let found=unsafe{&mut *(l.0 as *mut Vec<HWND>)};
            if found.len()>=1024{return false.into();}
            found.push(h);
        }
        true.into()
    }
    if !allowed(){return None;}
    let mut v: Vec<HWND> = vec![];
    unsafe { EnumWindows(Some(add), LPARAM(&mut v as *mut _ as isize)).ok()? };
    let mut result=None;
    for h in v {
        if !allowed(){return None;}
        let pid=wins::pid(h);
        if !util::process_path(pid).is_some_and(|p|p.rsplit('\x5c').next().is_some_and(|name|name.eq_ignore_ascii_case("Spotify.exe"))){continue;}
        let birth=wins::WindowBirth::capture(util::id(h)).filter(|b|b.pid()==pid)?;
        let process=previous.filter(|d|d.receipt.birth==birth&&d.process.live_for(pid))
            .map(|d|d.process.clone())
            .or_else(||smooth_platform::audio::SpotifyDesktopProcess::capture(pid).map(std::rc::Rc::new));
        let Some(process)=process else {continue;};
        let candidate=DesktopWindow{receipt:DesktopReceipt{hwnd:util::id(h),birth},process};
        if !candidate.current(allowed) || result.is_some() {return None;}
        result=Some(candidate);
    }
    result
}

fn find(u: &IUIAutomation, el: &Element, prop: UIA_PROPERTY_ID, value: &str) -> Option<Element> {
    unsafe { el.FindFirst(TreeScope_Descendants, &u.CreatePropertyCondition(prop, &VARIANT::from(value)).ok()?).ok() }
}
#[derive(Default)]
struct DesktopEffect { started:std::cell::Cell<bool>, acknowledged:std::cell::Cell<bool> }
impl DesktopEffect {
    fn call(&self, invoke: impl FnOnce()->Result<()>)->Result<()>{
        self.started.set(true);
        let result=invoke();
        if result.is_ok(){self.acknowledged.set(true);}
        result
    }
}
fn press(desk:&DesktopWindow, el: &Element, allowed:&impl Fn()->bool,effect:&DesktopEffect) -> Result<()> {
    press_proved(desk,el,allowed,effect,||true)
}
fn press_proved(desk:&DesktopWindow,el:&Element,allowed:&impl Fn()->bool,effect:&DesktopEffect,semantic:impl Fn()->bool)->Result<()> {
    unsafe {
        if let Ok(b) = el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
            if !desk.current(allowed)||!semantic(){return Err(desktop_changed());}
            desk.element_current(el,allowed)?;
            return effect.call(||b.Invoke());
        }
        let toggle=el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)?;
        if !desk.current(allowed)||!semantic(){return Err(desktop_changed());}
        desk.element_current(el,allowed)?;
        effect.call(||toggle.Toggle())
    }
}
fn name(e: &Element) -> String {
    unsafe { e.CurrentName().unwrap_or_default().to_string() }
}
fn list(u: &IUIAutomation, el: &Element, kind: UIA_CONTROLTYPE_ID) -> Result<IUIAutomationElementArray> {
    unsafe { el.FindAll(TreeScope_Descendants, &u.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(kind.0))?) }
}
fn play_name(label: &str) -> Option<&str> {
    ["Play ", "Pause ", "Воспроизвести ", "Приостановить "].iter().find_map(|prefix| label.strip_prefix(prefix))
}
fn footer_slot(cmd:&Command)->Option<usize>{match cmd{
    Command::Shuffle=>Some(0),Command::Repeat=>Some(1),Command::Like=>Some(2),_=>None,
}}
fn footer_candidate(label:&str)->Option<usize>{
    let label=label.to_lowercase();
    if label.contains("shuffle")||label.contains("перемеш"){Some(0)}
    else if label.contains("repeat")||label.contains("повтор"){Some(1)}
    else if label.contains("liked songs")||label.contains("понравившиеся")||matches!(label.as_str(),"add to playlist"|"add to library"|"add to other playlist"){Some(2)}
    else{None}
}
/// Runtime IDs aren't Spotify track URIs. They bind the live accessibility
/// elements used by the inspected Desktop, and are never persisted or logged.
struct RuntimeArray(*mut SAFEARRAY);
impl Drop for RuntimeArray{
    fn drop(&mut self){unsafe{let _=SafeArrayDestroy(self.0);}}
}
fn native_id(desk:&DesktopWindow,el:&Element)->Option<Vec<i32>>{
    unsafe{
        if u32::try_from(el.CurrentProcessId().ok()?).ok()?!=desk.receipt.birth.pid(){return None;}
        let array=el.GetRuntimeId().ok()?;
        if array.is_null(){return None;}
        let array=RuntimeArray(array);
        let a=array.0;
        if SafeArrayGetDim(a)!=1||SafeArrayGetElemsize(a)!=4||SafeArrayGetVartype(a).ok()?!=VT_I4{return None;}
        let lo=SafeArrayGetLBound(a,1).ok()?;
        let hi=SafeArrayGetUBound(a,1).ok()?;
        if !(1..=64).contains(&(i64::from(hi)-i64::from(lo)+1)){return None;}
        let mut out=Vec::new();
        for i in lo..=hi{
            let mut value=0i32;
            SafeArrayGetElement(a,&i,(&mut value as *mut i32).cast()).ok()?;
            out.push(value);
        }
        Some(out)
    }
}
fn unique_property(u:&IUIAutomation,root:&Element,prop:UIA_PROPERTY_ID,names:&[&str])->Option<Element>{
    unsafe{
        let mut found=None;
        for value in names{
            let all=root.FindAll(TreeScope_Descendants,&u.CreatePropertyCondition(prop,&VARIANT::from(*value)).ok()?).ok()?;
            match all.Length().ok()?{
                0=>{},1 if found.is_none()=>found=Some(all.GetElement(0).ok()?),_=>return None,
            }
        }
        found
    }
}
fn native_row_artist(u:&IUIAutomation,row:&Element)->Option<String>{
    unsafe{
        let artists=list(u,row,UIA_HyperlinkControlTypeId).ok()?;
        let len=artists.Length().ok()?;
        if !(1..=16).contains(&len){return None;}
        let mut names=Vec::new();
        for i in 0..len{
            let label=artists.GetElement(i).ok()?.CurrentName().ok()?.to_string();
            if label.trim().is_empty(){return None;}
            names.push(label);
        }
        Some(names.join(", "))
    }
}
fn explicit_play(label:&str)->bool{label.starts_with("Play ")||label.starts_with("Воспроизвести ")}
fn pick_stamp(desk:&DesktopWindow,context:&[i32],b:&Element)->Option<Row>{
    let phase=unsafe{b.CurrentName().ok()?.to_string()};
    // A Pause row is not a request to start another song.
    if !explicit_play(&phase){return None;}
    let (title,artist)=play_name(&phase)?.split_once(" by ")?;
    if title.trim().is_empty()||artist.trim().is_empty(){return None;}
    let id=native_id(desk,b)?;
    Some(Row{context:context.to_vec(),item:id.clone(),button:id,title:title.into(),artist:artist.into(),phase})
}
/// Re-enumerate the actual selected grid and its unique named action just
/// before Invoke, not a cached COM object from an earlier scrolling page.
fn exact_button(desk:&DesktopWindow,b:&Element,id:&[i32],phase:&str)->bool{
    native_id(desk,b).is_some_and(|actual|actual==id)&&unsafe{b.CurrentName().is_ok_and(|s|s.to_string()==phase)}
}
fn live_pick(desk:&DesktopWindow,u:&IUIAutomation,root:&Element,prior:&Row,label:&str)->Option<Row>{
    unsafe{
        let grids=list(u,root,UIA_DataGridControlTypeId).ok()?;
        let len=grids.Length().ok()?;
        if !(1..=14).contains(&len){return None;}
        let mut found=None;
        for i in 0..len {
            let grid=grids.GetElement(i).ok()?;
            if native_id(desk,&grid).as_ref()!=Some(&prior.context){continue;}
            if found.is_some(){return None;}
            let controls=list(u,&grid,UIA_ButtonControlTypeId).ok()?;
            let n=controls.Length().ok()?;
            if !(1..=480).contains(&n){return None;}
            let mut seen=false;
            for j in 0..n{
                let b=controls.GetElement(j).ok()?;
                if play_name(&b.CurrentName().ok()?.to_string())!=Some(label){continue;}
                if seen{return None;}
                seen=true;
                found=Some(pick_stamp(desk,&prior.context,&b)?);
            }
            if !seen{return None;}
        }
        found
    }
}
fn current_song(desk:&DesktopWindow,u:&IUIAutomation,root:&Element)->Option<Row>{
    let q=unique_property(u,root,UIA_AutomationIdPropertyId,&["queue-panel"])?;
    let now=unique_property(u,&q,UIA_NamePropertyId,&["Now playing","Сейчас играет"])?;
    unsafe{
        let rows=list(u,&now,UIA_TreeItemControlTypeId).ok()?;
        if rows.Length().ok()?!=1{return None;}
        let row=rows.GetElement(0).ok()?;
        let title=row.CurrentName().ok()?.to_string();
        if title.trim().is_empty(){return None;}
        Some(Row{context:native_id(desk,&now)?,item:native_id(desk,&row)?,button:vec![],title,
            artist:native_row_artist(u,&row)?,phase:"current".into()})
    }
}
fn footer_stamp(desk:&DesktopWindow,b:&Element,song:&Row,slot:usize)->Option<Footer>{
    let label=unsafe{b.CurrentName().ok()?.to_string()};
    footer_phase(slot,&label).then_some(())?;
    Some(Footer{song:song.clone(),control:native_id(desk,b)?,phase:label})
}
fn live_footer(desk:&DesktopWindow,u:&IUIAutomation,root:&Element,slot:usize)->Option<Footer>{
    let song=current_song(desk,u,root)?;
    let bar=unique_property(u,root,UIA_NamePropertyId,&["Now playing bar","Панель воспроизведения","Pasek odtwarzania"])?;
    unsafe{
        let controls=bar.FindAll(TreeScope_Descendants,&u.CreateTrueCondition().ok()?).ok()?;
        let n=controls.Length().ok()?;
        if !(1..=256).contains(&n){return None;}
        let mut found=None;
        for i in 0..n{
            let b=controls.GetElement(i).ok()?;
            if ![UIA_ButtonControlTypeId,UIA_CheckBoxControlTypeId].contains(&b.CurrentControlType().ok()?)
                ||footer_candidate(&b.CurrentName().ok()?.to_string())!=Some(slot){continue;}
            if found.is_some(){return None;}
            found=Some(footer_stamp(desk,&b,&song,slot)?);
        }
        // The current track may advance while Chromium enumerates controls.
        // Reconfirm the song after that slow scan.
        if current_song(desk,u,root).as_ref()!=Some(&song){return None;}
        found
    }
}
fn queue_stamp(desk:&DesktopWindow,u:&IUIAutomation,context:&[i32],row:&Element,title:&str,artist:&str)->Option<(Row,Element)>{
    unsafe{
        if title.trim().is_empty()||artist.trim().is_empty(){return None;}
        let controls=list(u,row,UIA_ButtonControlTypeId).ok()?;
        let n=controls.Length().ok()?;
        if !(1..=32).contains(&n){return None;}
        let mut found=None;
        for i in 0..n{
            let b=controls.GetElement(i).ok()?;
            let phase=b.CurrentName().ok()?.to_string();
            if !explicit_play(&phase){continue;}
            if found.is_some(){return None;}
            let stamp=Row{context:context.to_vec(),item:native_id(desk,row)?,button:native_id(desk,&b)?,title:title.into(),artist:artist.into(),phase};
            found=Some((stamp,b));
        }
        found
    }
}
fn current_queue(u:&IUIAutomation,root:&Element,history:bool)->Option<Element>{
    unsafe{
        let tabs=list(u,root,UIA_TabItemControlTypeId).ok()?;
        let n=tabs.Length().ok()?;
        if !(1..=256).contains(&n){return None;}
        let mut selected=None;
        for i in 0..n{
            let tab=tabs.GetElement(i).ok()?;
            let is_history=match tab.CurrentName().ok()?.to_string().as_str(){
                "Recently played"|"Недавно прослушано"|"Недавно прослушанные"=>true,
                "Queue"|"Очередь"=>false,_=>continue,
            };
            let on=tab.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId).ok()?.CurrentIsSelected().ok()?.as_bool();
            if on{
                if selected.is_some(){return None;}
                selected=Some(is_history);
            }
        }
        if selected!=Some(history){return None;}
    }
    if history{
        unique_property(u,root,UIA_AutomationIdPropertyId,&["history-panel"])
    }else{unique_property(u,root,UIA_AutomationIdPropertyId,&["queue-panel"])}
}
fn live_queue_row(desk:&DesktopWindow,u:&IUIAutomation,root:&Element,history:bool,index:usize)->Option<Row>{
    let q=current_queue(u,root,history)?;
    unsafe{
        let rows=list(u,&q,UIA_TreeItemControlTypeId).ok()?;
        let n=rows.Length().ok()?;
        let skip=usize::from(!history&&unique_property(u,&q,UIA_NamePropertyId,&["Now playing","Сейчас играет"]).is_some());
        // When the Now-playing group exists, verify its one observed row
        // really precedes the queue before treating the first row as skipped.
        if skip==1&&current_song(desk,u,root)?.item!=native_id(desk,&rows.GetElement(0).ok()?)?{return None;}
        if n>0{
            let i=i32::try_from(index.checked_add(skip)?).ok()?;
            if i>=n.min(51){return None;}
            let row=rows.GetElement(i).ok()?;
            return queue_stamp(desk,u,&native_id(desk,&q)?,&row,&row.CurrentName().ok()?.to_string(),&native_row_artist(u,&row)?).map(|(stamp,_)|stamp);
        }
        if !history{return None;}
        let buttons=list(u,&q,UIA_ButtonControlTypeId).ok()?;
        let n=buttons.Length().ok()?;
        if !(1..=180).contains(&n){return None;}
        let mut pos=0;
        for i in 0..n{
            let b=buttons.GetElement(i).ok()?;
            if play_name(&b.CurrentName().ok()?.to_string()).is_none(){continue;}
            if pos==index{return pick_stamp(desk,&native_id(desk,&q)?,&b);}
            pos+=1;
        }
        None
    }
}
fn invoke_tab(desk:&DesktopWindow,el:&Element,allowed:&impl Fn()->bool,effect:&DesktopEffect)->Result<()>{
    unsafe {
        if let Ok(tab)=el.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId){
            desk.element_current(el,allowed)?;
            return effect.call(||tab.Select());
        }
    }
    // Never replay Invoke/Select after an uncertain error.
    press(desk,el,allowed,effect)
}
fn player_bar(u: &IUIAutomation, root: &Element) -> Option<Element> {
    ["Now playing bar", "Панель воспроизведения", "Сейчас играет", "Pasek odtwarzania"].iter().find_map(|n| find(u, root, UIA_NamePropertyId, n))
}
fn internal_volume_slider(label:&str,id:&str)->bool {
    let label=label.trim().to_lowercase();
    let id=id.trim().to_ascii_lowercase();
    // A name match must not be overridden by a known seek / mute control ID.
    let other=|s:&str|["seek","progress","position","mute","перемот","прогресс","pozycja","postęp"]
        .iter().any(|word|s.contains(word));
    if other(&label)||other(&id){return false;}
    matches!(label.as_str(),"volume"|"volume slider"|"volume control"|"change volume"|"громкость"|"регулятор громкости"|"głośność"|"regulacja głośności")
        || matches!(id.as_str(),"volume"|"volume-bar"|"volume-slider"|"volume-control"|"control-volume"|"playback-volume")
}
fn unique_volume_slot(matching:impl IntoIterator<Item=bool>)->Option<usize>{
    let mut found=None;
    for (i,yes) in matching.into_iter().enumerate(){
        if yes {
            if found.is_some(){return None;}
            found=Some(i);
        }
    }
    found
}
fn native_volume_percent(min:f64,max:f64,actual:f64)->Option<u8>{
    let span=max-min;
    if !min.is_finite()||!max.is_finite()||!actual.is_finite()||!span.is_finite()||span<=0.0
        ||actual<min||actual>max{return None;}
    Some(((actual-min)/span*100.0).round() as u8)
}
/// Read just the unique actual Spotify slider on the proved window. Not
/// Windows mixer gain, a guessed default, or an optimistic SetValue.
fn volume_value(desk:&DesktopWindow,u:&IUIAutomation,bar:&Element,allowed:&impl Fn()->bool)->Option<u8>{
    desk.element_current(bar,allowed).ok()?;
    let sliders=list(u,bar,UIA_SliderControlTypeId).ok()?;
    unsafe {
        let count=sliders.Length().ok()?;
        if !(1..=64).contains(&count){return None;}
        let mut entries=Vec::with_capacity(count as usize);
        let mut matching=Vec::with_capacity(count as usize);
        for i in 0..count {
            if !desk.current(allowed){return None;}
            let slider=sliders.GetElement(i).ok()?;
            let label=slider.CurrentName().ok()?.to_string();
            let id=slider.CurrentAutomationId().ok()?.to_string();
            matching.push(internal_volume_slider(&label,&id));
            entries.push(slider);
        }
        let slider=entries.get(unique_volume_slot(matching)?)?;
        desk.element_current(slider,allowed).ok()?;
        let range=slider.GetCurrentPatternAs::<IUIAutomationRangeValuePattern>(UIA_RangeValuePatternId).ok()?;
        let reading=native_volume_percent(range.CurrentMinimum().ok()?,range.CurrentMaximum().ok()?,range.CurrentValue().ok()?)?;
        desk.element_current(slider,allowed).ok()?;
        Some(reading)
    }
}
#[test]
fn native_volume_must_be_the_unique_internal_slider_and_a_valid_measured_scalar(){
    assert!(internal_volume_slider("Volume",""));
    assert!(internal_volume_slider("Change volume",""));
    assert!(!internal_volume_slider("Change volume","playback-progressbar"));
    assert!(!internal_volume_slider("Change volume now",""));
    assert!(internal_volume_slider("Громкость",""));
    assert!(internal_volume_slider("Głośność","volume-bar"));
    assert!(internal_volume_slider("","volume-slider"));
    assert!(!internal_volume_slider("Volume","playback-progressbar"));
    assert!(!internal_volume_slider("Playback position","volume"));
    assert!(!internal_volume_slider("Muted volume","volume-bar"));
    assert!(!internal_volume_slider("unrelated slider",""));
    assert_eq!(unique_volume_slot([false,true,false]),Some(1));
    assert_eq!(unique_volume_slot([true,true]),None);
    assert_eq!(unique_volume_slot([false,false]),None);
    assert_eq!(native_volume_percent(0.0,1.0,0.0),Some(0));
    assert_eq!(native_volume_percent(0.0,100.0,29.0),Some(29));
    assert_eq!(native_volume_percent(0.0,1.0,0.5),Some(50));
    for v in [-0.01,1.01,f64::NAN,f64::INFINITY]{
        assert_eq!(native_volume_percent(0.0,1.0,v),None);
    }
    assert_eq!(native_volume_percent(1.0,1.0,1.0),None);
}
// Native RangeValue is read-only. Playback continues to use exact GSMTC
// separately when Spotify's window is unavailable or minimized.
fn read(cmd:&Command,desk:Option<&DesktopWindow>,allowed:&impl Fn()->bool,effect:&DesktopEffect,prior:Option<&DesktopActions>)->Result<Snapshot>{
    let mut snap=Snapshot::default();
    let Some(desk)=desk.filter(|d|d.current(allowed)) else {
        if effect.started.get(){return Err(desktop_changed());}
        snap.status=tr("Spotify Desktop queue unavailable").into();
        return Ok(snap);
    };
    let h=desk.hwnd();
    unsafe {
        let u: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let root = u.ElementFromHandle(h)?;
        desk.element_current(&root,allowed)?;
        let bar = player_bar(&u, &root);
        let Some(bar) = bar else {
            if effect.started.get(){return Err(desktop_changed());}
            snap.status = tr("Spotify Desktop queue unavailable").into();
            return Ok(snap);
        };
        snap.native_target=Some(desk.receipt);
        snap.read_only_volume = volume_value(desk,&u,&bar,allowed);
        snap.read_only_volume_at=snap.read_only_volume.map(|_|std::time::Instant::now());
        let controls = bar.FindAll(TreeScope_Descendants, &u.CreateTrueCondition()?)?;
        snap.ready = true;
        let mut queue = None;
        let mut footer_controls:[Option<Element>;3]=[None,None,None];
        let mut footer_count=[0u32;3];
        for i in 0..controls.Length()? {
            let el = controls.GetElement(i)?;
            if ![UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId].contains(&el.CurrentControlType()?) {
                continue;
            }
            let label = name(&el).to_lowercase();
            let kind = if label == "queue" || label == "очередь" {
                queue = Some(el.clone());
                Command::Queue
            } else if label.contains("shuffle") || label.contains("перемеш") {
                snap.shuffle = label.starts_with("disable") || label.contains("отключ");
                Command::Shuffle
            } else if label.contains("repeat") || label.contains("повтор") {
                snap.repeat = label.starts_with("disable")
                    || label.contains("one")
                    || label.contains("отключ")
                    || el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId).and_then(|t| t.CurrentToggleState()).is_ok_and(|v| v == ToggleState_On);
                Command::Repeat
            } else if label.contains("liked songs") || label.contains("понравившиеся") || label == "add to playlist" || label == "add to library" || label == "add to other playlist" {
                snap.library_label = name(&el);
                snap.liked = label.starts_with("remove") || label.starts_with("удал") || label.contains("playlist");
                Command::Like
            } else {
                continue;
            };
            if let Some(slot)=footer_slot(&kind){
                footer_count[slot]+=1;
                footer_controls[slot]=Some(el);
            }
        }
        let panel = || find(&u, &root, UIA_AutomationIdPropertyId, "queue-panel");
        if controls.Length()?<=256{
            if let Some(song)=current_song(desk,&u,&root){
                for slot in 0..3{
                    if footer_count[slot]==1{
                        snap.native_actions.footer[slot]=footer_controls[slot].as_ref().and_then(|b|footer_stamp(desk,b,&song,slot));
                    }
                }
            }
        }
        if let Some(slot)=footer_slot(cmd){
            let expected=prior.and_then(|p|p.footer[slot].as_ref()).ok_or_else(desktop_changed)?;
            let el=footer_controls[slot].as_ref().filter(|_|snap.native_actions.footer[slot].as_ref()==Some(expected)).ok_or_else(desktop_changed)?;
            press_proved(desk,el,allowed,effect,||live_footer(desk,&u,&root,slot).as_ref()==Some(expected)&&exact_button(desk,el,&expected.control,&expected.phase))?;
            std::thread::sleep(Duration::from_millis(320));
            return read(&Command::Read,Some(desk),allowed,effect,None);
        }
        let mut covers = art::Covers::default();
        let bottom = bar.CurrentBoundingRectangle().map_or(0, |r| r.top);
        let grids = list(&u, &root, UIA_DataGridControlTypeId)?;
        for gi in 0..grids.Length()?.min(14) {
            let grid = grids.GetElement(gi)?;
            let heading = name(&grid);
            let library = matches!(heading.as_str(), "Your Library" | "Моя медиатека" | "Медиатека");
            if !library
                && (!snap.tracks.is_empty()
                    || heading.is_empty()
                    || matches!(heading.as_str(), "Now playing" | "Next up" | "Сейчас играет" | "Recently played" | "Недавно прослушано")
                    || list(&u, &grid, UIA_TreeItemControlTypeId)?.Length()? > 0)
            {
                continue;
            }
            let buttons = list(&u, &grid, UIA_ButtonControlTypeId)?;
            let grid_identity=if !library&&buttons.Length()?<=480&&grids.Length()?<=14{native_id(desk,&grid)}else{None};
            let mut previous = None;
            let mut edge = None;
            for i in 0..buttons.Length()?.min(480) {
                let b = buttons.GetElement(i)?;
                let label = name(&b);
                let Some(full) = play_name(&label) else {
                    previous = Some(b);
                    continue;
                };
                if let Command::Page(col, down) = cmd {
                    if *col == usize::from(!library) && (*down || edge.is_none()) {
                        edge = Some(b.clone());
                    }
                }
                let (title, artist) = full.split_once(" by ").unwrap_or((full, ""));
                if library {
                    if let Command::Browse(wanted) = cmd {
                        if wanted == full {
                            if let Some(el) = &previous {
                                press(desk,el,allowed,effect)?;
                                for _ in 0..10 {
                                    std::thread::sleep(Duration::from_millis(160));
                                    if !desk.current(allowed){return Err(desktop_changed());}
                                    if find(&u, &root, UIA_NamePropertyId, full).is_some_and(|v| v.CurrentControlType().ok() == Some(UIA_DataGridControlTypeId)) {
                                        break;
                                    }
                                }
                                return read(&Command::Read,Some(desk),allowed,effect,None);
                            }
                        }
                    }
                    if let Ok(r) = b.CurrentBoundingRectangle() {
                        covers.add(0, snap.library.len(), r);
                    }
                    snap.library.push((full.to_owned(), String::new()));
                } else {
                    let proof=if snap.native_actions.tracks.len()<128{
                        grid_identity.as_deref().and_then(|id|pick_stamp(desk,id,&b))
                    }else{None};
                    if let Command::Pick(wanted) = cmd {
                        if wanted == full {
                            let expected=prior.and_then(|p|p.pick(wanted)).filter(|old|Some(*old)==proof.as_ref()).ok_or_else(desktop_changed)?;
                            press_proved(desk,&b,allowed,effect,||live_pick(desk,&u,&root,expected,wanted).as_ref()==Some(expected)&&exact_button(desk,&b,&expected.button,&expected.phase))?;
                            std::thread::sleep(Duration::from_millis(350));
                            return read(&Command::Read,Some(desk),allowed,effect,None);
                        }
                    }
                    snap.native_actions.tracks.push(Entry{label:full.into(),target:proof});
                    snap.heading = heading.clone();
                    if let Ok(r) = b.CurrentBoundingRectangle() {
                        covers.add(1, snap.tracks.len(), r);
                    }
                    snap.tracks.push((title.into(), artist.into()));
                }
            }
            if let Some(b) = edge {
                if let Ok(scroll) = b.GetCurrentPatternAs::<IUIAutomationScrollItemPattern>(UIA_ScrollItemPatternId) {
                    desk.element_current(&b,allowed)?;
                    effect.call(||scroll.ScrollIntoView())?;
                    std::thread::sleep(Duration::from_millis(400));
                    return read(&Command::Read,Some(desk),allowed,effect,None);
                }
            }
        }
        let mut q = panel();
        if q.is_none() && matches!(cmd, Command::Queue | Command::History) {
            if let Some(el) = queue {
                press(desk,&el,allowed,effect)?;
            }
            for _ in 0..5 {
                std::thread::sleep(Duration::from_millis(180));
                if !desk.current(allowed){return Err(desktop_changed());}
                q = panel();
                if q.is_some() {
                    break;
                }
            }
        }
        let Some(q) = q else {
            covers.finish(h,bottom,&mut snap,||desk.current(allowed));
            snap.status = tr("Show the queue in Spotify to load upcoming tracks").into();
            return Ok(snap);
        };
        let tabs = list(&u, &root, UIA_TabItemControlTypeId)?;
        for i in 0..tabs.Length()? {
            let tab = tabs.GetElement(i)?;
            if !matches!(name(&tab).as_str(), "Recently played" | "Queue" | "Очередь" | "Недавно прослушано" | "Недавно прослушанные") {
                continue;
            }
            let history = matches!(name(&tab).as_str(), "Recently played" | "Недавно прослушано" | "Недавно прослушанные");
            let selected = tab.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId).and_then(|v| v.CurrentIsSelected()).is_ok_and(|b| b.as_bool());
            if selected {
                snap.history = history
            }
            if !selected && matches!((cmd, history), (Command::History, true) | (Command::Queue, false)) {
                invoke_tab(desk,&tab,allowed,effect)?;
                for _ in 0..10 {
                    std::thread::sleep(Duration::from_millis(160));
                    if !desk.current(allowed){return Err(desktop_changed());}
                    if tab.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId).and_then(|v| v.CurrentIsSelected()).is_ok_and(|b| b.as_bool()) {
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(150));
                return read(&Command::Read,Some(desk),allowed,effect,None);
            }
        }
        let q = if snap.history { find(&u, &root, UIA_AutomationIdPropertyId, "history-panel").unwrap_or(q) } else { q };
        let rows = list(&u, &q, UIA_TreeItemControlTypeId)?;
        // The first tree item belongs to the separate 'Now playing' grid.
        let now = ["Now playing", "Сейчас играет"].iter().find_map(|n| find(&u, &q, UIA_NamePropertyId, n));
        let skip = if now.is_some() && !snap.history { 1 } else { 0 };
        snap.native_actions.history=snap.history;
        let queue_identity=current_queue(&u,&root,snap.history).and_then(|v|native_id(desk,&v))
            .filter(|id|native_id(desk,&q).as_ref()==Some(id))
            .filter(|_|skip==0||current_song(desk,&u,&root).is_some_and(|song|rows.GetElement(0).ok().and_then(|row|native_id(desk,&row)).as_ref()==Some(&song.item)));
        for i in skip..rows.Length()?.min(51) {
            let row = rows.GetElement(i)?;
            let title = name(&row);
            let strict_artist=native_row_artist(&u,&row);
            let proof=queue_identity.as_deref().zip(strict_artist.as_deref()).and_then(|(id,artist)|queue_stamp(desk,&u,id,&row,&title,artist));
            let artist=if let Some(artist)=strict_artist{artist}else{
                let artists=list(&u,&row,UIA_HyperlinkControlTypeId)?;
                (0..artists.Length()?).filter_map(|j|artists.GetElement(j).ok().map(|e|name(&e))).collect::<Vec<_>>().join(", ")
            };
            if let Command::Play(index,wanted)=cmd{
                if *index==snap.items.len()&&wanted==&title{
                    let expected=prior.filter(|p|p.history==snap.history).and_then(|p|p.play(*index,wanted)).ok_or_else(desktop_changed)?;
                    let (stamp,b)=proof.as_ref().filter(|(stamp,_)|stamp==expected).ok_or_else(desktop_changed)?;
                    press_proved(desk,b,allowed,effect,||live_queue_row(desk,&u,&root,snap.history,*index).as_ref()==Some(stamp)&&exact_button(desk,b,&stamp.button,&stamp.phase))?;
                    std::thread::sleep(Duration::from_millis(450));
                    return read(&Command::Read,Some(desk),allowed,effect,None);
                }
            }
            if let Ok(r) = row.CurrentBoundingRectangle() {
                covers.add(2, snap.items.len(), r);
            }
            snap.native_actions.queue.push(Entry{label:title.clone(),target:proof.map(|(stamp,_)|stamp)});
            snap.items.push((title, artist));
        }
        if snap.history && snap.items.is_empty() {
            let buttons = list(&u, &q, UIA_ButtonControlTypeId)?;
            for i in 0..buttons.Length()?.min(180) {
                let b = buttons.GetElement(i)?;
                let s = name(&b);
                let Some(full) = play_name(&s) else { continue };
                let (title, artist) = full.split_once(" by ").unwrap_or((full, ""));
                let proof=if buttons.Length()?<=180{queue_identity.as_deref().and_then(|id|pick_stamp(desk,id,&b))}else{None};
                if let Command::Play(n, wanted) = cmd {
                    if *n == snap.items.len() && wanted == title {
                        let expected=prior.filter(|p|p.history==snap.history).and_then(|p|p.play(*n,wanted)).filter(|old|Some(*old)==proof.as_ref()).ok_or_else(desktop_changed)?;
                        press_proved(desk,&b,allowed,effect,||live_queue_row(desk,&u,&root,true,*n).as_ref()==Some(expected)&&exact_button(desk,&b,&expected.button,&expected.phase))?;
                        std::thread::sleep(Duration::from_millis(350));
                        return read(&Command::Read,Some(desk),allowed,effect,None);
                    }
                }
                snap.native_actions.queue.push(Entry{label:title.into(),target:proof});
                snap.items.push((title.into(), artist.into()));
            }
        }
        if matches!(cmd, Command::Play(..)) {
            snap.status = tr("Queue changed. Select the track again.").into();
        } else if snap.items.is_empty() {
            snap.status = tr("No upcoming tracks").into();
        }
        covers.finish(h,bottom,&mut snap,||desk.current(allowed));
    }
    if !desk.current(allowed){return Err(desktop_changed());}
    Ok(snap)
}
#[path="spotify_volume_queue.rs"] mod volume_queue;
use volume_queue::Latest;
#[derive(Clone)]
struct VolumeRequest { id:u64, source:Source, percent:u8, view:u64, auth:Option<crate::spotify_web::Ticket>,provider:ProviderKey,until:Option<std::time::Instant> }
impl VolumeRequest{
    fn superseded_by(&self,next:Option<&Self>)->bool{
        next.is_some_and(|next|next.id>self.id&&next.view==self.view&&next.auth==self.auth&&next.source==self.source&&next.provider==self.provider)
    }
    fn superseded(&self)->bool{self.superseded_by(WEB_VOLUME.lock().unwrap().pending())}
    fn current(&self)->bool{
        view_epoch()==self.view&&self.auth.is_some()&&self.until.is_some_and(|t|std::time::Instant::now()<t)&&accepts(&self.source)&&!crate::spotify_web::login_pending()&&crate::spotify_web::connection()==self.auth
    }
}
use std::sync::{Mutex,OnceLock,mpsc::{Sender,channel},atomic::{AtomicU64, Ordering::SeqCst}};
static CONTROL:Scope=Scope::new();
static VIEW:AtomicU64=AtomicU64::new(1);
static WEB_VOLUME:Mutex<Latest<VolumeRequest>>=Mutex::new(Latest::new());
// A failed exact Web volume write invalidates only this view's transient
// cached player proof until a new current device observation arrives.
static WEB_FAILURE:Mutex<(u64,u64)>=Mutex::new((0,0)); // exact view, monotonic rejection serial
static WEB_DENIED:Mutex<crate::spotify_volume::Denied<crate::spotify_web::Ticket>>=
    Mutex::new(crate::spotify_volume::Denied::new());
pub fn web_volume_denied(auth:crate::spotify_web::Ticket,device:&str)->bool{
    WEB_DENIED.lock().unwrap().blocks(auth,device)
}
// The saturation guard may block an unobserved device; only an actually
// observed device rejection can be labeled HTTP 403 by the UI.
pub fn exact_web_volume_denial(auth:crate::spotify_web::Ticket,device:&str)->bool{
    WEB_DENIED.lock().unwrap().exact(auth,device)
}
fn volume_failure()->(u64,u64){*WEB_FAILURE.lock().unwrap()}
pub fn current_volume_proof(s:&Snapshot)->bool{
    let (view,serial)=volume_failure();
    (!s.transient_player||s.transient_deadline().is_some_and(|t|std::time::Instant::now()<t))&&
        (!s.web||view!=view_epoch()||s.volume_failure_serial==serial)
}
// One rendered Web mutation at a time. A slow automatic collection read can
// yield at its next safe read boundary, but an in-flight write is never replayed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionTicket { pub view:u64, id:u64, auth:Option<crate::spotify_web::Ticket>, until:std::time::Instant }
#[cfg(test)]
impl ActionTicket {pub(crate) fn fixture()->Self{Self{view:view_epoch(),id:1,auth:None,until:std::time::Instant::now()+Duration::from_secs(12)}}}
#[derive(Default)]
struct ActionSlot { serial:u64, active:Option<ActionTicket> }
impl ActionSlot {
    fn start(&mut self,view:u64,auth:Option<crate::spotify_web::Ticket>,now:std::time::Instant)->Option<ActionTicket>{
        if self.waiting(view){return None;}
        self.serial=self.serial.checked_add(1)?;
        let t=ActionTicket{view,id:self.serial,auth,until:now+Duration::from_secs(12)};
        self.active=Some(t);Some(t)
    }
    fn waiting(&self,view:u64)->bool{self.active.is_some_and(|t|t.view==view)}
    fn current(&self,t:ActionTicket,now:std::time::Instant)->bool{self.active==Some(t)&&now<t.until}
    fn finish(&mut self,t:ActionTicket){if self.active==Some(t){self.active=None;}}
}
static ACTION_SLOT:Mutex<ActionSlot>=Mutex::new(ActionSlot{serial:0,active:None});
fn action_waiting(view:u64)->bool{ACTION_SLOT.lock().unwrap().waiting(view)}
fn action_current(t:ActionTicket)->bool{
    view_epoch()==t.view&&t.auth.is_some()&&crate::spotify_web::connection()==t.auth&&!crate::spotify_web::login_pending()
        &&ACTION_SLOT.lock().unwrap().current(t,std::time::Instant::now())
}
fn action_done(link:&crate::jobs::Link,t:ActionTicket,note:Option<String>){
    ACTION_SLOT.lock().unwrap().finish(t);
    if view_epoch()==t.view{link.send(crate::jobs::Msg::SpotifyActionDone(t,note));}
}
#[derive(Default)]
struct ReadSlots{automatic:Option<u64>,manual:Option<u64>}
impl ReadSlots{
    fn slot(&mut self,manual:bool)->&mut Option<u64>{if manual{&mut self.manual}else{&mut self.automatic}}
    fn admit(&mut self,view:u64,manual:bool)->bool{
        let slot=self.slot(manual);
        if slot.is_some_and(|queued|queued>=view){return false;}
        *slot=Some(view);true
    }
    fn finish(&mut self,view:u64,manual:bool){
        let slot=self.slot(manual);if *slot==Some(view){*slot=None;}
    }
}
static READING:Mutex<ReadSlots>=Mutex::new(ReadSlots{automatic:None,manual:None});

#[test]
fn explicit_refresh_is_not_discarded_by_a_queued_automatic_read(){
    let mut reads=ReadSlots::default();
    assert!(reads.admit(1,false));
    assert!(reads.admit(1,true));
    assert!(!reads.admit(1,false));
    assert!(!reads.admit(1,true));
    assert!(reads.admit(2,true));
    reads.finish(1,true);
    assert!(!reads.admit(2,true));
    assert!(!reads.admit(1,true));
    reads.finish(1,false);
    assert!(!reads.admit(2,true));
    reads.finish(2,true);
    assert!(reads.admit(2,true));
}
#[path="spotify_refresh_policy.rs"] mod refresh_policy;
pub(crate) use refresh_policy::{Cadence,PLAYER_MS};
use refresh_policy::PlayerDemand;
type PlayerLease=PlayerDemand<crate::spotify_web::Ticket>;
static PLAYER_READING:Mutex<Option<PlayerLease>>=Mutex::new(None);
struct PlayerSlot(PlayerLease);
impl Drop for PlayerSlot{fn drop(&mut self){let mut pending=PLAYER_READING.lock().unwrap();if *pending==Some(self.0){*pending=None;}}}
fn priority_player(automatic:bool,player:bool,view:u64,auth:Option<crate::spotify_web::Ticket>)->bool {
    refresh_policy::yield_library(automatic,player,auth.map(|auth|PlayerDemand{view,auth}),*PLAYER_READING.lock().unwrap())
}
pub fn view_epoch()->u64 {VIEW.load(SeqCst)}
pub fn reset_view() {let _=rotate_view(None);}
pub fn rotate_view(source:Option<&Source>)->(u64,Option<Source>){
    let view=VIEW.fetch_add(1,SeqCst)+1;
    let next=source.and_then(|s|CONTROL.remint(s));
    if next.is_none(){CONTROL.set(Mode::Off,true);}
    (view,next)
}
pub fn fresh_observation(seen:std::time::Instant,now:std::time::Instant,max:Duration)->bool{
    now.checked_duration_since(seen).is_some_and(|age|age<max)
}
pub fn control_mode(mode:Mode,reset:bool)->u64 {CONTROL.set(mode,reset)}
pub fn accepts(source:&Source)->bool {CONTROL.accepts(source)}
// Only actual measured same-view/account player evidence may bridge a short
// read failure. The worker's fresh GET before every write remains mandatory.
#[derive(Clone)]
struct RecentPlayer {
    view:u64,auth:crate::spotify_web::Ticket,seen:std::time::Instant,failure:u64,
    connect:Option<ConnectPlayer>,reported:Option<u8>,reported_at:Option<std::time::Instant>,
    playing:bool,liked:bool,shuffle:bool,repeat:bool,
}
impl RecentPlayer{
    fn capture(view:u64,auth:crate::spotify_web::Ticket,failure:u64,seen:std::time::Instant,s:&Snapshot)->Self{
        Self{view,auth,seen,failure,connect:s.connect.clone(),reported:s.read_only_volume,
            reported_at:s.read_only_volume_at,playing:s.playing,liked:s.liked,shuffle:s.shuffle,repeat:s.repeat}
    }
    fn reusable(&self,view:u64,auth:crate::spotify_web::Ticket,failure:u64,now:std::time::Instant)->bool{
        cached_player_current(self.view==view&&self.auth==auth,self.failure==failure,self.seen,now)
    }
    fn restore(&self,s:&mut Snapshot){
        s.connect=self.connect.clone();s.volume=None;
        s.read_only_volume=self.reported;s.read_only_volume_at=self.reported_at;
        s.volume_report_stale=true;s.player_observed_at=Some(self.seen);
        s.player_progress_stamp=None; // cached measured position only, never restart an elapsed estimate
        s.volume_observed_at=None;
        s.playing=self.playing;s.liked=self.liked;s.shuffle=self.shuffle;s.repeat=self.repeat;
        s.transient_player=true;
        s.library_label=tr(if self.liked{"Remove from Liked Songs"}else{"Save to Liked Songs"}).into();
    }
}
fn cached_player_current(scope:bool,unchanged_failure:bool,seen:std::time::Instant,now:std::time::Instant)->bool{
    scope&&unchanged_failure&&fresh_observation(seen,now,Duration::from_secs(20))
}
#[test]
fn exact_spotify_report_survives_only_read_only_with_its_original_age(){
    let now=std::time::Instant::now();
    let auth=crate::spotify_web::fixture_ticket();
    let device=ConnectPlayer{id:"source-A".into(),name:"Exact".into(),computer:true,title:"Song".into(),
        artist:"Artist".into(),uri:Some("spotify:track:one".into()),artwork:None,playing:true,liked:None,progress:None};
    let prior=Snapshot{web:true,auth:Some(auth),provider:Some(ProviderKey{web:true,view:4,revision:2}),
        connect:Some(device.clone()),read_only_volume:Some(29),read_only_volume_at:Some(now),
        volume:Some((Source::Web("source-A".into(),5),29)),volume_observed_at:Some(now),
        player_observed_at:Some(now),..Default::default()};
    let mut next=Snapshot{web:true,auth:Some(auth),provider:prior.provider,connect:Some(device),
        player_observed_at:Some(now),..Default::default()};
    next.preserve_measured_volume(&prior);
    assert_eq!(next.read_only_volume,Some(29));assert_eq!(next.read_only_volume_at,Some(now));
    assert!(next.volume_report_stale&&next.volume.is_none());
    for mut changed in [Snapshot{auth:None,..next.clone()},Snapshot{provider:None,..next.clone()},
        Snapshot{connect:None,..next.clone()}]{
        changed.read_only_volume=None;changed.read_only_volume_at=None;
        changed.preserve_measured_volume(&prior);
        assert!(changed.read_only_volume.is_none());
    }
    let recent=RecentPlayer::capture(4,auth,0,now,&prior);
    let mut transient=Snapshot::default();
    recent.restore(&mut transient);
    assert!(transient.volume.is_none()&&transient.transient_player&&transient.volume_report_stale);
    assert_eq!(transient.read_only_volume_at,Some(now));
}

#[test]
fn transient_volume_cache_expires_and_cannot_rebind_after_rejection(){
    let t=std::time::Instant::now();
    assert!(cached_player_current(true,true,t,t+Duration::from_secs(19)));
    assert!(!cached_player_current(true,true,t,t+Duration::from_secs(20)));
    assert!(!cached_player_current(true,true,t,t+Duration::from_secs(21)));
    assert!(!cached_player_current(false,true,t,t));
    assert!(!cached_player_current(true,false,t,t));
}
fn bind_player(snap:&mut Snapshot,epoch:u64,connection:Option<crate::spotify_web::Ticket>,revision:&mut u64,last_device:&mut Option<(String,bool)>){
    let device=snap.connect.as_ref().map(|d|(d.id.clone(),d.computer));
    if *last_device!=device{
        *last_device=device;*revision=revision.saturating_add(1);CONTROL.set(Mode::Off,true);
    }
    snap.provider=Some(ProviderKey{web:connection.is_some(),view:epoch,revision:*revision});
    snap.auth=connection;
    if (snap.volume.is_none()||snap.transient_player)&&CONTROL.current()&3==Mode::Web as u64{CONTROL.set(Mode::Off,true);}
}
pub(crate) type Navigation=paging::Navigation<crate::spotify_web::Ticket>;
static NAVIGATION:Mutex<paging::NavSlot<crate::spotify_web::Ticket>>=Mutex::new(paging::NavSlot::new());
struct NavGuard(Navigation);
impl Drop for NavGuard{fn drop(&mut self){NAVIGATION.lock().unwrap().finish(&self.0);}}
fn navigation_current(n:&Navigation)->bool{NAVIGATION.lock().unwrap().current(n)}
pub(crate) fn navigation_latest(n:&Navigation)->bool{NAVIGATION.lock().unwrap().latest(n)}
fn navigation_waiting(view:u64,auth:Option<crate::spotify_web::Ticket>)->bool{auth.is_some_and(|a|NAVIGATION.lock().unwrap().waiting(view,a))}
struct ManualRead(Option<crate::spotify_web::Ticket>);
type CommandJob=(u64,Option<ProviderKey>,Command,Option<ActionTicket>,Option<ManualRead>,Option<Navigation>);
fn worker(link:&crate::jobs::Link)->&'static Sender<CommandJob> {
    static TX:OnceLock<Sender<CommandJob>>=OnceLock::new();
    TX.get_or_init(||{
        let(tx,rx)=channel::<CommandJob>();let link=link.clone();
        util::thread("spotify",move||{
            let mut web=crate::spotify_web::Library::default();
            let mut last_connection=None;let mut revision=0u64;let mut last_device:Option<(String,bool)>=None;
            let mut desktop:Option<DesktopWindow>=None;
            let mut desktop_published:Option<DesktopReceipt>=None;
            let mut desktop_actions=DesktopActions::default();
            let mut recent:Option<RecentPlayer>=None;
            let mut bootstrap=refresh_policy::Bootstrap::new();
            for (epoch,expected,cmd,action,manual,nav) in rx {
                let manual_refresh=manual.is_some();
                let _nav_guard=nav.clone().map(NavGuard);
                if nav.as_ref().is_some_and(|n|!navigation_current(n)){continue;}
                if matches!(cmd,Command::Read){READING.lock().unwrap().finish(epoch,manual_refresh);}
                let player_only=matches!(cmd,Command::Player(_));
                // Hold the single slot for the entire actual call, even when
                // visible demand revokes it or a library command runs first.
                let _player_slot=if let Command::Player(auth)=&cmd{Some(PlayerSlot(PlayerDemand{view:epoch,auth:*auth}))}else{None};
                if view_epoch()!=epoch {if let Some(t)=action{action_done(&link,t,None);}continue;}
                let automatic=!manual_refresh&&expected.is_none()&&action.is_none()&&matches!(cmd,Command::Read|Command::Queue|Command::Player(_));
                if automatic&&action_waiting(epoch){continue;}
                if let Some(t)=action{if !action_current(t){action_done(&link,t,Some(tr("Spotify command expired. Try again.").into()));continue;}}
                let connection=crate::spotify_web::connection();
                if manual.is_some_and(|read|read.0!=connection){continue;}
                // Explicit Web Refresh can page the catalogue now. Yield at
                // the same read boundaries to a newer transport/navigation
                // intent; never publish its dropped copy over that intent.
                let yield_read=automatic||(manual_refresh&&connection.is_some());
                let action_waits=||yield_read&&action_waiting(epoch);
                let nav_waits=||yield_read&&!player_only&&navigation_waiting(epoch,connection);
                if action_waits(){continue;}
                if nav_waits(){continue;}
                if nav.as_ref().is_some_and(|n|Some(n.auth)!=connection){continue;}
                if let Command::Player(ticket)=&cmd{if connection!=Some(*ticket)||crate::spotify_web::login_pending(){continue;}}
                if last_connection!=Some(connection){
                    let changed=last_connection.is_some();
                    revision=revision.saturating_add(1);last_connection=Some(connection);
                    // Cleared account-specific cached lists/queue/player, even
                    // when both the old and new providers are Web.
                    web=Default::default();last_device=None;recent=None;desktop=None;desktop_published=None;desktop_actions=DesktopActions::default();
                    if changed||connection.is_some(){CONTROL.set(Mode::Off,true);}
                }
                // A failed library permission never ends an otherwise
                // valid player. Don't send another automatic library request.
                let player_read=player_only || (automatic && !web.automatic_full_read());
                if !player_read && expected.is_none() && matches!(cmd,Command::Read|Command::Queue) {
                    if let Some(ticket)=connection {web.adopt_preload(ticket);}
                }
                let cold=automatic&&!player_read&&web.library_bootstrap_needed();
                let boot_deadline=bootstrap.begin(connection.map(|auth|PlayerDemand{view:epoch,auth}),cold,std::time::Instant::now());
                let boot_expired=||boot_deadline.is_some_and(|until|std::time::Instant::now()>=until);
                let priority_waits=||boot_deadline.is_none()&&priority_player(automatic,player_only,epoch,connection);
                if priority_waits(){
                    if cold&&connection.is_some(){crate::spotify_web::maintain_library();}
                    continue;
                }
                let provider=ProviderKey{web:connection.is_some(),view:epoch,revision};
                // Rebind a previously rendered library only after the worker
                // verifies the same account. Do not wait for every playlist page.
                if !player_read && expected.is_none() && matches!(cmd,Command::Queue) {
                    if let Some(ticket)=connection {
                        link.send(crate::jobs::Msg::SpotifyReady(provider,ticket,web.cached_library(ticket)));
                    }
                }
                // A queued command belongs to the provider actually rendered at
                // the user's click, never a provider selected later by a file.
                let moved=crate::spotify_volume::provider_moved(expected,provider);
                if let Some(n)=&nav{
                    let Some(ticket)=connection.filter(|t|*t==n.auth&&!moved)else{continue;};
                    if crate::spotify_web::login_pending(){continue;}
                    let nav_live=||view_epoch()==epoch&&crate::spotify_web::connection()==Some(ticket)&&navigation_current(n);
                    if !nav_live(){continue;}
                    let (mut rows,terminal)=web.navigate(ticket,&cmd,nav_live);rows.provider=Some(provider);
                    if nav_live(){
                        if rows.status.is_empty(){NAVIGATION.lock().unwrap().complete(n);}
                        else{NAVIGATION.lock().unwrap().failed(n,terminal,std::time::Instant::now());}
                        link.send(crate::jobs::Msg::SpotifyCollection(n.clone(),rows));
                    }
                    continue;
                }
                if let Some(t)=action{if moved||connection.is_none(){action_done(&link,t,Some(tr("Playback moved to another device. Try again.").into()));continue;}}
                let cmd=if moved{Command::Read}else{cmd};
                let allowed=||view_epoch()==epoch&&crate::spotify_web::connection()==connection
                    &&!action_waits()&&!boot_expired()&&!priority_waits()&&!nav_waits()&&action.is_none_or(action_current);
                let failure=volume_failure();
                let read_only=matches!(cmd,Command::Player(_)|Command::Read|Command::Queue|Command::History|Command::Browse(_)|Command::Select(0,..));
                let mut snap=if let Some(ticket)=connection{
                    if matches!(cmd,Command::Page(..)|Command::MoreCollection(_)){continue;}
                    if player_read{web.player_only(ticket,allowed)}
                    else{web.snapshot(ticket,&cmd,manual_refresh&&!moved,allowed,|mut proof|{
                        if !allowed()||volume_failure()!=failure{return;}
                        let Some(seen)=proof.player_observed_at else{return;};
                        proof.apply_web_volume_denial(ticket);
                        proof.volume_failure_serial=failure.1;
                        if proof.apply_rate_policy(ticket){recent=None;}
                        else{recent=Some(RecentPlayer::capture(epoch,ticket,failure.1,seen,&proof));}
                        bind_player(&mut proof,epoch,Some(ticket),&mut revision,&mut last_device);
                        link.send(crate::jobs::Msg::SpotifyEarly(epoch,proof));
                    })}
                }else{
                    web=Default::default();
                    let local_current=||allowed()&&!crate::spotify_web::login_pending();
                    let selected=window(desktop.as_ref(),&local_current);
                    let exact=selected.as_ref().map(|d|d.receipt);
                    let effectful=!matches!(cmd,Command::Read);
                    let can_effect=desktop_effect_current(expected.is_some()&&!moved&&!automatic,
                        desktop_published,exact,local_current());
                    // The initial automatic Queue is inspection only. An
                    // explicit stale action can refresh read-only, never run
                    // against the next visible Spotify process or window.
                    let query=if effectful&&!can_effect{&Command::Read}else{&cmd};
                    let effect=DesktopEffect::default();
                    let mut native=read(query,selected.as_ref(),&local_current,&effect,can_effect.then_some(&desktop_actions))
                        .unwrap_or_else(|_|Snapshot{status:tr(if effect.acknowledged.get(){
                            "Spotify Desktop accepted the action; refresh to see the result."
                        }else if effect.started.get(){
                            "Spotify Desktop did not confirm the action."
                        }else{
                            "Spotify Desktop changed. Refresh and try again."
                        }).into(),..Default::default()});
                    if effectful&&!automatic&&!can_effect{native.status=tr("Spotify Desktop changed. Refresh and try again.").into();}
                    if effect.started.get()||desktop_published!=native.native_target||desktop_actions!=native.native_actions{
                        revision=revision.saturating_add(1);
                        desktop_published=native.native_target;
                    }
                    desktop_actions=native.native_actions.clone();
                    desktop=selected;
                    native
                };
                if view_epoch()!=epoch||crate::spotify_web::connection()!=connection{
                    if let Some(t)=action{action_done(&link,t,Some(tr("Playback moved to another device. Try again.").into()));}continue;
                }
                // A cancelled catalogue read cannot wipe a newer visible
                // player's proof or cached rows just when the user presses Next.
                if yield_read&&(action_waits()||boot_expired()||priority_waits()||nav_waits()){
                    // A very large/slow first collection can finish via the
                    // existing exact-account collection preloader. It never
                    // binds a player or grants write authority. It is already
                    // single-flight and rate/denial scoped. Later full reads
                    // may adopt only its independently completed rows.
                    if cold&&connection.is_some()&&!action_waiting(epoch){crate::spotify_web::maintain_library();}
                    continue;
                }
                if let Some(ticket)=connection{
                    let current_failure=volume_failure();
                    snap.volume_failure_serial=current_failure.1;
                    if snap.apply_rate_policy(ticket){
                        recent=None;
                    }else if let Some(seen)=snap.player_observed_at {
                        snap.apply_web_volume_denial(ticket);
                        if failure==current_failure{
                            recent=Some(RecentPlayer::capture(epoch,ticket,current_failure.1,seen,&snap));
                        }else{
                            // A rejection while reading cannot re-arm a stale
                            // capability. The exact prior scalar can be shown
                            // by the UI only as last-known, without a write.
                            snap.volume=None;snap.volume_observed_at=None;
                            snap.read_only_volume=None;snap.read_only_volume_at=None;recent=None;
                        }
                    }else if read_only&&snap.player_issue.is_some_and(|issue|issue.can_reuse_previous()){
                        if let Some(p)=recent.as_ref().filter(|p|p.reusable(epoch,ticket,current_failure.1,std::time::Instant::now())){
                            p.restore(&mut snap);
                        }
                    }else{
                        // Explicit authorization loss, unknown source, or
                        // failed action cannot restore a previous device.
                        recent=None;snap.volume=None;
                    }
                }
                bind_player(&mut snap,epoch,connection,&mut revision,&mut last_device);
                if moved{snap.status=tr(if connection.is_some(){"Playback moved to another device. Try again."}
                    else{"Spotify Desktop changed. Refresh and try again."}).into();}
                let note=action.and_then(|_|(!snap.status.is_empty()).then(||snap.status.clone()));
                if view_epoch()==epoch&&crate::spotify_web::connection()==connection{
                    link.send(if player_read{crate::jobs::Msg::SpotifyPlayer(epoch,snap)}else{crate::jobs::Msg::Spotify(epoch,snap)});
                }
                if let Some(t)=action{action_done(&link,t,note);}
            }
        });
        tx
    })
}
pub fn request_player(link:&crate::jobs::Link){
    let Some(ticket)=crate::spotify_web::connection() else{return;};
    let view=view_epoch();
    if crate::spotify_web::login_pending()||action_waiting(view){return;}
    let lease=PlayerDemand{view,auth:ticket};
    {let mut pending=PLAYER_READING.lock().unwrap();if pending.is_some(){return;}*pending=Some(lease);}
    if worker(link).send((view,None,Command::Player(ticket),None,None,None)).is_err(){drop(PlayerSlot(lease));}
}
fn request_from(link:&crate::jobs::Link,cmd:Command,expected:Option<ProviderKey>,manual_refresh:bool){
    // All Device writes must pass through the exact, bounded action slot.
    if matches!(cmd,Command::Device(..)){return;}
    let view=view_epoch();
    if expected.is_none()&&action_waiting(view){return;}
    let nav=if expected.is_some_and(|p|p.web&&p.view==view)&&matches!(&cmd,Command::Select(0,..)|Command::Browse(_)|Command::MoreCollection(_)){
        let Some(auth)=crate::spotify_web::connection().filter(|_|!crate::spotify_web::login_pending())else{return;};
        let more=if let Command::MoreCollection(r)=&cmd{Some(r.clone())}else{None};
        let Some(nav)=NAVIGATION.lock().unwrap().begin(view,auth,more)else{return;};Some(nav)
    }else{if matches!(cmd,Command::MoreCollection(_)){return;}None};
    let read=matches!(cmd,Command::Read);
    if read&&!READING.lock().unwrap().admit(view,manual_refresh){return;}
    let manual=manual_refresh.then(||ManualRead(crate::spotify_web::connection()));
    if worker(link).send((view,expected,cmd,None,manual,nav.clone())).is_err(){
        if read{READING.lock().unwrap().finish(view,manual_refresh);}
        if let Some(n)=nav{drop(NavGuard(n));}
    }
}
pub fn request_action(link:&crate::jobs::Link,cmd:Command,provider:ProviderKey)->Option<ActionTicket>{
    let view=view_epoch();
    if !matches!(cmd,Command::Device(..))||!provider.web||provider.view!=view||crate::spotify_web::login_pending(){return None;}
    let auth=crate::spotify_web::connection()?;
    let action=ACTION_SLOT.lock().unwrap().start(view,Some(auth),std::time::Instant::now())?;
    if worker(link).send((view,Some(provider),cmd,Some(action),None,None)).is_err(){
        ACTION_SLOT.lock().unwrap().finish(action);return None;
    }
    Some(action)
}
/// Only background refresh/navigation may auto-select the currently connected
/// provider. User commands have the exact rendered provider at enqueue.
pub fn request(link:&crate::jobs::Link,cmd:Command){
    debug_assert!(matches!(cmd,Command::Read|Command::Queue));
    request_from(link,cmd,None,false);
}
pub fn request_bound(link:&crate::jobs::Link,cmd:Command,provider:Option<ProviderKey>){
    if provider.is_none()&&!matches!(cmd,Command::Read){return;}
    let manual_refresh=matches!(cmd,Command::Read);
    request_from(link,cmd,provider,manual_refresh);
}
fn web_volume_worker(link:&crate::jobs::Link)->&'static Sender<()>{
    static TX:OnceLock<Sender<()>>=OnceLock::new();
    TX.get_or_init(||{
        let(tx,rx)=channel();let link=link.clone();
        util::thread("spotify Connect volume",move||{
            // Independent from slow playlist/queue pagination, but the
            // exact authorized account shares one server Retry-After gate.
            // Neither auth nor rate mutex remains locked over HTTP.
            let mut web=crate::spotify_web::Library::default();
            let mut last=None;
            for () in rx{
                loop{
                    let req=WEB_VOLUME.lock().unwrap().take();
                    let Some(req)=req else{break;};
                    if last!=req.auth{web=Default::default();last=req.auth;}
                    let mut result=match (&req.source,req.auth){
                        (Source::Web(device,_),Some(ticket)) if req.current()&&!web_volume_denied(ticket,device)=>
                            web.set_volume(ticket,device,req.percent,||req.current()&&!web_volume_denied(ticket,device),||req.superseded()),
                        _=>Err(tr("Playback moved to another device. Try again.").into()),
                    };
                    // The server denied this exact authorized request.
                    // Even if its panel closed while HTTP was in flight,
                    // that is still same-account/device deny evidence.
                    if matches!(&result,Err(crate::spotify_web::VolumeError::Denied)){
                        if let (Source::Web(device,_),Some(auth))=(&req.source,req.auth){
                            crate::spotify_web::with_current_connection(auth,||
                                WEB_DENIED.lock().unwrap().hold(auth,device));
                        }
                    }
                    // A newer explicit target should not be lost because its
                    // predecessor's transport/readback timed out. Exact 403,
                    // 429, authentication/device/capability loss still retire
                    // authority and never re-arm a queued gesture.
                    if result.is_err(){
                        // Classifying a transient stale failure and retiring
                        // its control epoch are one decision with admission
                        // of a newer same-source gesture. Never hold the
                        // queue mutex across HTTP or while sending UI events.
                        let queue=WEB_VOLUME.lock().unwrap();
                        if req.superseded_by(queue.pending())&&result.as_ref().is_err_and(|e|!e.must_retire()){
                            result=Ok(crate::spotify_web::VolumeOutcome::Superseded);
                        }else{
                            let mut failure=WEB_FAILURE.lock().unwrap();
                            if req.current()&&CONTROL.revoke(&req.source){
                                *failure=(req.view,failure.1.saturating_add(1));
                            }
                        }
                    }
                    link.send(crate::jobs::Msg::SpotifyVolume(req.view,req.id,req.source,req.percent,req.auth,req.provider,result.map_err(crate::spotify_web::VolumeError::message)));
                }
            }
        });tx
    })
}
pub fn request_volume(link:&crate::jobs::Link,source:Source,percent:u8,view:u64,auth:Option<crate::spotify_web::Ticket>,provider:ProviderKey,until:Option<std::time::Instant>)->Option<u64> {
    static NEXT:AtomicU64=AtomicU64::new(1);let id=NEXT.fetch_add(1,SeqCst);
    let req=VolumeRequest{id,source:source.clone(),percent:percent.min(100),view,auth,provider,until};
    let wake={let mut queue=WEB_VOLUME.lock().unwrap();if !req.current(){return None;}queue.submit(req)};
    let failed=if wake&&web_volume_worker(link).send(()).is_err(){WEB_VOLUME.lock().unwrap().failed_wake();true}else{false};
    if failed{CONTROL.revoke(&source);link.send(crate::jobs::Msg::SpotifyVolume(view,id,source,percent,auth,provider,Err(tr("Playback moved to another device. Try again.").into())));}
    Some(id)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Playback {
    Native(bool),
    Web(bool),
    Unavailable,
}
impl Playback {
    pub fn playing(self) -> bool {
        matches!(self, Self::Native(true) | Self::Web(true))
    }
}
pub fn playback(native: Option<bool>, web: bool, web_playing: bool) -> Playback {
    match native {
        Some(playing) => Playback::Native(playing),
        None if web => Playback::Web(web_playing),
        None => Playback::Unavailable,
    }
}

#[test]
fn native_transport_state_takes_priority_and_web_is_a_fallback() {
    assert_eq!(playback(Some(false), true, true), Playback::Native(false));
    assert_eq!(playback(Some(true), true, false), Playback::Native(true));
    assert_eq!(playback(None, true, true), Playback::Web(true));
    assert_eq!(playback(None, true, false), Playback::Web(false));
    assert_eq!(playback(None, false, true), Playback::Unavailable);
}


#[test]
fn collection_only_append_preserves_player_queue_and_auth_and_exact_selection(){
    let auth=crate::spotify_web::fixture_ticket();let provider=ProviderKey{web:true,view:5,revision:7};let now=std::time::Instant::now();
    let first=paging::Paging::first(paging::Span::checked(0,50,0,50,100,Some(50)).unwrap()).unwrap();
    let mut q=Snapshot{web:true,auth:Some(auth),provider:Some(provider),collection:Some("playlist:A".into()),heading:"Same label".into(),collection_paging:Some(first.clone()),
        library:vec![("A".into(),"".into())],items:vec![("Queue item".into(),"".into())],player_observed_at:Some(now),volume:Some((Source::Web("pc".into(),9),23)),..Default::default()};
    q.ids.insert((2,0),"queue:exact".into());q.art.insert((2,0),"cover:exact".into());
    let next=first.append(paging::Span::checked(50,50,50,50,100,None).unwrap()).unwrap();
    let mut rows=Snapshot{web:true,auth:Some(auth),provider:Some(provider),collection:Some("playlist:A".into()),heading:"Same label".into(),collection_paging:Some(next),library:q.library.clone(),tracks:vec![("Track".into(),"".into())],collection_positions:vec![52],..Default::default()};
    rows.ids.insert((1,0),"track:exact".into());assert!(!q.collection_replaced(&rows));q.apply_collection(rows);
    assert_eq!(q.items[0].0,"Queue item");assert_eq!(q.ids.get(&(2,0)).map(String::as_str),Some("queue:exact"));assert_eq!(q.art.get(&(2,0)).map(String::as_str),Some("cover:exact"));assert_eq!(q.volume.as_ref().unwrap().1,23);assert_eq!(q.player_observed_at,Some(now));
    let row=q.collection_receipt(0).unwrap();assert!(matches!(row,ConnectRows::PagedCollection{position:52,..}));
    let mut same_name=q.clone();same_name.collection=Some("playlist:B".into());assert!(q.collection_replaced(&same_name));
}
#[test]
fn later_exact_progress_receipt_survives_slow_library_without_volume_or_other_device_authority(){
    let t=std::time::Instant::now();let later=t+Duration::from_secs(2);let provider=ProviderKey{web:true,view:7,revision:4};
    let device=ConnectPlayer{id:"a".into(),name:"Spotify Desktop".into(),computer:true,title:"Song".into(),artist:"A".into(),uri:Some("spotify:track:one".into()),artwork:None,playing:true,liked:None,progress:Some((1500,10000))};
    let old=Snapshot{web:true,provider:Some(provider),auth:Some(crate::spotify_web::fixture_ticket()),playing:true,connect:Some(device),
        player_observed_at:Some(t),player_progress_stamp:progress::Stamp::new(t,t),..Default::default()};
    let mut actual=old.clone();actual.player_observed_at=Some(later);actual.player_progress_stamp=progress::Stamp::new(later,later);actual.connect.as_mut().unwrap().progress=Some((3500,10000));
    let mut stale=old.clone();stale.preserve_measured_volume(&actual);
    assert_eq!(stale.connect.as_ref().unwrap().progress,Some((3500,10000)));
    assert_eq!(stale.player_progress_stamp,actual.player_progress_stamp);
    assert_eq!(stale.player_observed_at,Some(t),"presentation cannot renew transport or volume authority");
    let mut different=old.clone();different.connect.as_mut().unwrap().id="different".into();different.preserve_measured_volume(&actual);
    assert_eq!(different.player_progress_stamp,old.player_progress_stamp);
    let mut paused=old.clone();paused.connect.as_mut().unwrap().playing=false;paused.playing=false;paused.preserve_measured_volume(&actual);
    assert_eq!(paused.player_progress_stamp,old.player_progress_stamp);
}
#[test]
fn exact_post_volume_player_receipt_can_refresh_age_without_borrowing_another_phase(){
    let t=std::time::Instant::now();let newer=t+Duration::from_secs(2);
    let provider=ProviderKey{web:true,view:7,revision:4};
    let device=ConnectPlayer{id:"pc".into(),name:"Spotify Desktop".into(),computer:true,title:"Song".into(),artist:"A".into(),uri:Some("track:a".into()),artwork:None,playing:true,liked:Some(true),progress:Some((1500,10000))};
    let old=Snapshot{web:true,provider:Some(provider),auth:Some(crate::spotify_web::fixture_ticket()),playing:true,connect:Some(device),
        volume:Some((Source::Web("pc".into(),5),55)),player_observed_at:Some(t),volume_observed_at:Some(t),..Default::default()};
    let mut actual=old.clone();actual.player_observed_at=Some(newer);actual.volume_observed_at=Some(newer);actual.volume=Some((Source::Web("pc".into(),0),15));
    actual.connect.as_mut().unwrap().progress=Some((3500,10000));actual.connect.as_mut().unwrap().liked=None;
    let mut current=old.clone();assert!(current.renew_player_from_volume(&actual));
    assert_eq!(current.player_observed_at,Some(newer));assert_eq!(current.connect.as_ref().unwrap().progress,Some((3500,10000)));
    assert_eq!(current.connect.as_ref().unwrap().liked,Some(true));
    let mut late=old.clone();actual.provider=old.provider;actual.auth=old.auth;
    late.preserve_measured_volume(&actual);assert_eq!(late.player_observed_at,Some(newer));
    assert!(matches!(late.volume,Some((Source::Web(_,0),15))));
    for different in ["track:b","track:c"]{let mut phase=actual.clone();phase.connect.as_mut().unwrap().uri=Some(different.into());
        assert!(!old.clone().renew_player_from_volume(&phase));}
    let mut phase=actual.clone();phase.shuffle=true;assert!(!old.clone().renew_player_from_volume(&phase));
    phase=actual.clone();phase.transient_player=true;assert!(!old.clone().renew_player_from_volume(&phase));
    phase=actual.clone();phase.volume=None;assert!(!old.clone().renew_player_from_volume(&phase));
}
#[test]
fn delayed_player_read_does_not_replace_newer_measured_volume(){
    let t=std::time::Instant::now();
    let provider=ProviderKey{web:true,view:7,revision:4};
    let old=Snapshot{web:true,provider:Some(provider),volume:Some((Source::Web("pc".into(),9),61)),volume_observed_at:Some(t+Duration::from_secs(2)),..Default::default()};
    let mut late=Snapshot{web:true,provider:Some(provider),volume:Some((Source::Web("pc".into(),0),10)),volume_observed_at:Some(t),..Default::default()};
    late.preserve_measured_volume(&old);
    assert_eq!(late.volume,old.volume);
    late.provider=Some(ProviderKey{view:8,..provider});late.volume=Some((Source::Web("pc".into(),0),20));late.volume_observed_at=Some(t);
    late.preserve_measured_volume(&old);
    assert_eq!(late.volume,Some((Source::Web("pc".into(),0),20)));
    late.provider=Some(provider);late.volume=Some((Source::Web("different".into(),0),30));
    late.preserve_measured_volume(&old);
    assert_eq!(late.volume,Some((Source::Web("different".into(),0),30)));
}
#[test]
fn rendered_connect_actions_never_borrow_native_session_or_retarget(){
    let mut q=Snapshot{web:true,provider:Some(ProviderKey{web:true,view:7,revision:4}),
        auth:Some(crate::spotify_web::fixture_ticket()),player_observed_at:Some(std::time::Instant::now()),..Default::default()};
    let c=smooth_platform::media::Cmd::Toggle;
    assert!(q.rendered_command(Command::Transport(c),false).is_none());
    assert!(q.rendered_command(Command::Select(1,0,"X".into()),false).is_none());
    assert_eq!(q.rendered_command(Command::Queue,false),Some(Command::Queue));
    q.connect=Some(ConnectPlayer{id:"A".into(),name:"PC".into(),computer:true,title:"Web".into(),artist:"Artist".into(),uri:Some("track".into()),artwork:None,playing:false,liked:Some(false),progress:None});
    let action=q.rendered_command(Command::Transport(c),true).unwrap();
    assert_eq!(action,Command::Device(ConnectAction::Transport(c,"track".into(),false),"A".into()));
    q.connect.as_mut().unwrap().playing=true;assert!(!q.current_command(&action,true));
    q.connect.as_mut().unwrap().playing=false;
    q.connect.as_mut().unwrap().uri=Some("new-track".into());assert!(!q.current_command(&action,true));
    q.connect.as_mut().unwrap().uri=Some("track".into());
    assert!(q.current_command(&action,true));
    let shuffle=q.rendered_command(Command::Shuffle,true).unwrap();
    q.repeat_mode=Some(RepeatMode::Context);
    let repeat=q.rendered_command(Command::Repeat,true).unwrap();
    q.shuffle=true;q.repeat_mode=Some(RepeatMode::Track);assert!(!q.current_command(&shuffle,true)&&!q.current_command(&repeat,true));
    q.shuffle=false;q.repeat_mode=Some(RepeatMode::Context);assert!(q.current_command(&shuffle,true)&&q.current_command(&repeat,true));
    q.repeat_mode=None;assert!(q.rendered_command(Command::Repeat,true).is_none());
    q.transient_player=true;
    assert!(!q.current_command(&action,true));
    assert!(q.rendered_command(Command::Transport(c),true).is_none());
    q.transient_player=false;
    assert!(!q.current_command(&Command::Transport(c),true));
    q.collection=Some("spotify:playlist:A".into());
    q.ids.insert((1,1),"same-track".into());
    let row=q.rendered_command(Command::Select(1,1,"same-track".into()),true).unwrap();
    assert!(q.current_command(&row,true));
    q.collection=Some("spotify:playlist:B".into());
    assert!(!q.current_command(&row,true)); // same URI/index, different playlist
    q.collection=Some(String::new());
    let liked=q.rendered_command(Command::Select(1,1,"same-track".into()),true).unwrap();
    assert!(q.current_command(&liked,true)); // explicit Liked Songs, not missing
    q.collection=None;assert!(!q.current_command(&liked,true));
    q.ids.insert((2,0),"same-track".into());
    let queue=q.rendered_command(Command::Select(2,0,"same-track".into()),true).unwrap();
    assert!(q.current_command(&queue,true));
    q.history=true;
    assert!(!q.current_command(&queue,true));
    let like=q.rendered_command(Command::Like,true).unwrap();
    q.connect.as_mut().unwrap().uri=Some("different song".into());
    assert!(!q.current_command(&like,true));
    q.connect.as_mut().unwrap().id="B".into();
    assert!(!q.current_command(&action,true));
    q.connect.as_mut().unwrap().computer=false;
    assert!(q.connect_selected(true).is_none());
    assert!(q.rendered_command(Command::Transport(c),true).is_none());
    assert!(q.rendered_command(Command::Transport(c),false).is_some());
    // An aged/stale display cannot remain a writable action lease.
    q.player_observed_at=Some(std::time::Instant::now()-Duration::from_secs(21));
    assert!(q.rendered_command(Command::Transport(c),false).is_none());
    q.player_observed_at=Some(std::time::Instant::now());
    q.read_only_volume=Some(29);
    q.retire_rate_controls();
    assert!(q.volume.is_none()&&q.volume_report_stale&&q.transient_player);
    assert_eq!(q.read_only_volume,Some(29));
    assert!(q.rendered_command(Command::Transport(c),false).is_none());
    q.connect=None;
    assert!(!q.current_command(&action,false));
}
#[test]
fn separate_player_issue_never_replaces_the_library_status_or_rows() {
    use crate::spotify_reads::{Denial, PlayerIssue};
    let mut snap=Snapshot { web:true,status:"Protected collection".into(),
        library:vec![("A cached playlist".into(),"".into())], ..Default::default() };
    snap.apply_player(Snapshot { web:true, player_issue:Some(PlayerIssue::Denied(Denial::Forbidden)), ..Default::default() });
    assert_eq!(snap.status,"Protected collection");
    assert_eq!(snap.library[0].0,"A cached playlist");
    assert_eq!(snap.player_issue,Some(PlayerIssue::Denied(Denial::Forbidden)));
    snap.apply_player(Snapshot { web:true, ..Default::default() });
    assert_eq!(snap.visible_status(),Some("Protected collection"));
}

#[test]
fn empty_or_transient_connect_computer_cannot_mask_an_exact_native_track() {
    let mut snap = Snapshot {
        web: true, provider: Some(ProviderKey { web: true, view: 4, revision: 1 }),
        auth:Some(crate::spotify_web::fixture_ticket()),player_observed_at:Some(std::time::Instant::now()),
        connect: Some(ConnectPlayer {
            id: "connect-computer".into(), name: "Desktop".into(), computer: true,
            title: "  ".into(), artist: String::new(), uri: None, artwork: None,
            playing: false, liked: None, progress: None,
        }), ..Default::default()
    };
    assert!(snap.connect_selected(true).is_none());
    assert!(snap.connect_selected(false).is_some());
    snap.connect.as_mut().unwrap().title = "Real title".into();
    assert!(snap.connect_selected(true).is_some()); // known Web playback is preserved
    snap.transient_player = true;
    assert!(snap.connect_selected(true).is_none());
    assert!(snap.connect_selected(false).is_some());
    snap.transient_player = false;
    snap.connect.as_mut().unwrap().computer = false;
    assert!(snap.connect_selected(true).is_none()); // remote is not native
}

pub fn preview() -> Snapshot {
    // Offscreen demos can inspect a proved window, but never mutate it.
    read(&Command::Read,window(None,&||true).as_ref(),&||true,&DesktopEffect::default(),None).unwrap_or_default()
}
#[test]
#[ignore = "requires a running Spotify desktop client"]
fn live_queue() {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
    let q = read(&Command::Read,window(None,&||true).as_ref(),&||true,&DesktopEffect::default(),None).unwrap();
    for col in 0..3 {
        println!("art {col}: {}", q.art.keys().filter(|k| k.0 == col).count());
    }
    println!("{} library, {} tracks, {} rows, status {}", q.library.len(), q.tracks.len(), q.items.len(), q.status);
    assert!(q.ready && !q.items.is_empty());
}

#[test]
fn exact_warm_observation_is_bounded(){
    let t=std::time::Instant::now();let limit=Duration::from_secs(4);
    assert!(fresh_observation(t,t+Duration::from_secs(3),limit));
    assert!(!fresh_observation(t,t+limit,limit));
    assert!(!fresh_observation(t+limit,t,limit));

}
#[test]
fn warm_snapshot_keeps_measured_player_but_not_old_library_actions(){
    let t=std::time::Instant::now();
    let mut previous=Snapshot{web:true,player_observed_at:Some(t),volume_observed_at:Some(t),
        provider:Some(ProviderKey{web:true,view:7,revision:9}),volume:Some((Source::Web("exact-device".into(),5),32)),
        library:vec![("Old collection".into(),String::new())],collection:Some("old-collection".into()),ready:true,
        connect:Some(ConnectPlayer{id:"exact-device".into(),name:"Player".into(),computer:true,title:"Song".into(),artist:"Artist".into(),uri:Some("spotify:track:one".into()),artwork:None,playing:true,liked:None,progress:None}),
        ..Default::default()};
    previous.ids.insert((1,0),"spotify:track:other".into());
    assert!(previous.fresh_player(t+Duration::from_secs(19)));
    assert!(!previous.fresh_player(t+Duration::from_secs(20)));
    let mut warm=Snapshot::default();warm.apply_player(previous);
    assert_eq!(warm.connect.as_ref().map(|d|d.title.as_str()),Some("Song"));
    assert_eq!(warm.volume.as_ref().map(|(_,v)|*v),Some(32));
    assert_eq!(warm.player_observed_at,Some(t));
    assert!(warm.library.is_empty()&&warm.ids.is_empty()&&warm.collection.is_none()&&!warm.ready);
}

#[test]
fn action_slot_serializes_one_rendered_mutation_and_expires_without_replay(){
    let now=std::time::Instant::now();let mut slot=ActionSlot::default();
    let one=slot.start(7,None,now).unwrap();
    assert!(slot.waiting(7)&&slot.current(one,now));
    assert!(slot.start(7,None,now+Duration::from_secs(20)).is_none()); // no retry of uncertain write
    assert!(!slot.current(one,now+Duration::from_secs(12)));
    let two=slot.start(8,None,now).unwrap(); // a retired view cannot block a new view
    slot.finish(one);assert!(slot.current(two,now));
    slot.finish(two);assert!(!slot.waiting(8));
    assert_ne!(slot.start(8,None,now).unwrap(),two);
}
