//! The keys the shell answers instead of Windows. The hook has a thread to itself: whatever the
//! rest of the program does, typing stays immediate.
use crate::Post;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::{Relaxed, SeqCst}};
use windows::Win32::Foundation::*;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
#[path="keys_custom.rs"] mod custom;
pub use custom::{CustomEvent,configure_custom};
#[path="keys_lock_hint.rs"] mod lock_hint;
#[path="keys_volume.rs"] mod volume_pair;
pub use lock_hint::{Event as LockHintEvent,Kind as LockKind};
use smooth_core::custom_shortcuts::{Capture as CustomCapture,Decision as CustomDecision,Sample as CustomSample};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Key {
    /// One physically captured, explicitly configured medium-only chord.
    Custom(CustomEvent),
    /// The Windows key on its own.
    Win,
    /// Local physical Ctrl+Esc with the exact eligible foreground HWND/PID.
    /// Never encoded by the elevated helper.
    CtrlEsc(isize,u32),
    /// We let the real release pass because Windows refused a bare-Win mask. The PID is the
    /// foreground process at the time, so the medium UI can check that it actually is elevated.
    WinBlocked(u32),
    /// Win+1…9, counted from 0; with Shift: a new window.
    App(usize, bool),
    Quick,
    /// Physical local Win+X, exact captured foreground and monitor; never a helper frame.
    SystemTools(SystemToolsEvent),
    /// Win+N: the enabled Notifications tab.
    Notifications,
    /// Win+Ctrl+V: the per-app volume mixer.
    Sound,
    Tray,
    Search,
    /// Win+V: what was copied.
    Clips,
    /// Alt+Tab pressed; true goes backwards.
    Switch(u64, bool),
    /// Alt released: go to the chosen window.
    SwitchDone(u64),
    /// A key pressed while the switcher is open.
    SwitchKey(u64, u16),
    VolumeUp,
    VolumeDown,
    /// Optional feedback receipt for an already captured local physical
    /// up/down key. Never a helper/native pass-through action.
    VolumeCue(i32,crate::audio::VolumeCue),
    Mute,
    /// Passive local lock-key measurement. Never consumed or sent by the helper.
    LockHint(LockHintEvent),
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct SystemToolsEvent {pub hwnd:isize,pub pid:u32,pub at:u32,pub monitor:isize,pub revision:u64}

pub static WIN: AtomicBool = AtomicBool::new(false);
/// Games keep Windows combinations; only bare Win opens Smooth Start there.
pub static WIN_ALONE: AtomicBool = AtomicBool::new(false);
pub static ALT_TAB: AtomicBool = AtomicBool::new(false);
pub static VOLUME: AtomicBool = AtomicBool::new(false);
pub static CLIPS: AtomicBool = AtomicBool::new(false);
pub static NOTIFICATIONS: AtomicBool = AtomicBool::new(false);
pub static SOUND_G: AtomicBool = AtomicBool::new(false);
pub static SOUND: AtomicBool = AtomicBool::new(false);
pub static CTRL_ESCAPE: AtomicBool = AtomicBool::new(false);
// One atomic grants the local setting and its revision together. A delayed
// physical event cannot inherit a disable/re-enable or helper handover.
static SYSTEM_TOOLS_POLICY:AtomicU64=AtomicU64::new(0);
fn next_system_tools_policy(old:u64,on:bool)->Option<u64>{
    if old==u64::MAX||old&1==u64::from(on){return None;}
    Some((old&!1).checked_add(2).map(|rev|rev|u64::from(on)).unwrap_or(u64::MAX))
}
static SYSTEM_TOOLS_MONITORS:std::sync::Mutex<Vec<isize>>=std::sync::Mutex::new(Vec::new());
fn set_system_tools_policy(on:bool){
    let _=SYSTEM_TOOLS_POLICY.fetch_update(SeqCst,SeqCst,|old|next_system_tools_policy(old,on));
}
/// A disabled bar monitor must keep native Win+X, not swallow a shortcut
/// for a nonexistent Smooth input scene. Publish the exact live allowlist.
pub fn configure_system_tools(on:bool,monitors:&[isize]){
    let Ok(mut current)=SYSTEM_TOOLS_MONITORS.lock()else{set_system_tools_policy(false);return;};
    let wanted=if on{monitors}else{&[]};
    if current.as_slice()!=wanted {
        set_system_tools_policy(false);
        current.clear();current.extend_from_slice(wanted);
    }
    set_system_tools_policy(on&&!wanted.is_empty());
}
fn system_tools_monitor(e:SystemToolsEvent)->bool{
    SYSTEM_TOOLS_MONITORS.try_lock().is_ok_and(|list|list.contains(&e.monitor))
}
fn system_tools_revision()->Option<u64>{
    let policy=SYSTEM_TOOLS_POLICY.load(SeqCst);
    (policy!=u64::MAX&&policy&1!=0).then_some(policy)
}
// Keep an already swallowed X until its physical release even if the last
// local setting is revoked while it is held. No fresh capture during stop.
static SYSTEM_TOOLS_HELD:AtomicBool=AtomicBool::new(false);
/// Gesture capture belongs to the specific physical Alt+Tab sequence, not a
/// mutable UI-visible boolean. Never let delayed UI completion clear a new one.
static SWITCH_CAPTURE: smooth_core::switch_capture::SwitchCapture = smooth_core::switch_capture::SwitchCapture::new();
pub fn active_switch() -> u64 { SWITCH_CAPTURE.active() }
/// Includes completed physical gestures still queued for the UI.
pub fn latest_switch() -> u64 { SWITCH_CAPTURE.issued() }
fn switch_policy_allows() -> bool { ALT_TAB.load(SeqCst) && WANTED.load(SeqCst) }
pub fn switch_allowed(id: u64) -> bool { switch_policy_allows() && SWITCH_CAPTURE.eligible(id) }
fn start_switch_capture(expected: u64, back: bool) -> Option<Key> {
    if !switch_policy_allows() { return None; }
    let id = SWITCH_CAPTURE.start(expected)?;
    if switch_allowed(id) { Some(Key::Switch(id, back)) }
    else { SWITCH_CAPTURE.dismiss_through(id); None }
}
pub fn finish_switch(id: u64) { SWITCH_CAPTURE.dismiss_through(id); }
pub fn cancel_switching() { SWITCH_CAPTURE.dismiss_all(); }
static THREAD: AtomicU32 = AtomicU32::new(0);
static STARTING: AtomicBool = AtomicBool::new(false);
static WANTED: AtomicBool = AtomicBool::new(false);
// A UAC-approved helper must never turn synthetic input from a lower-integrity process into
// privileged input. Its callback observes physical gestures and ignores unrelated typing.
static PHYSICAL_ONLY: AtomicBool = AtomicBool::new(false);
/// When keys for a screenshot were pressed last, in milliseconds since the start of Windows; 0 for never.
static SNIP: AtomicU64 = AtomicU64::new(0);

/// Seconds since keys for a screenshot were pressed: Print Screen or Win+Shift+S.
pub fn since_snip() -> Option<u64> {
    let t = SNIP.load(Relaxed);
    (t != 0).then(|| unsafe { GetTickCount64() }.saturating_sub(t) / 1000)
}

/// What to do with one key event. No system calls, so it can be tested.
#[derive(Debug)]
struct Machine {
    win: bool,
    /// Actual async Win state for exact local Ctrl+Esc, even if this hook
    /// installed while a different application held Win.
    sampled_win: bool,
    /// A real Win press may be withheld from Windows by a downstream hook.
    /// Track it only until we observe the async state or a bounded grace
    /// expires. Its injected replay must not become a second gesture.
    win_by_hand: bool,
    win_async: bool,
    win_at: u32,
    /// A replacement was enabled when this physical Windows-key gesture began.
    win_armed: bool,
    /// A second Windows key or Shift was held; this is not a bare tap.
    win_modified: bool,
    /// Something else was pressed while Win was down, and Windows saw it.
    used: bool,
    /// Something was pressed and we kept it, so Windows thinks Win was pressed alone.
    kept: bool,
    alt: bool,
    shift: bool,
    ctrl: bool,
    // Physical side observations survive an unproved (for example UIPI
    // denied) zero from GetAsyncKeyState. Only physical events update them.
    physical_alt: [bool;3],
    physical_shift: [bool;3],
    // Volume-only positive physical Ctrl observations: a denied/late
    // async sample cannot authorize taking a modified media-key press.
    volume_ctrl: [bool;3],
    volume_press: [volume_pair::Press;3],
    /// Latest newly observed Shift side awaiting asynchronous acknowledgement.
    /// Used only while Alt was proven and its async sample is readable.
    shift_pending_at: Option<u32>,
    /// Positive physical context also covers Alt held before hook install.
    physical_alt_context: bool,
    alt_route: AltRoute,
    alt_kept: bool,
    down: [bool; 256],
    /// Keys whose press never got to Windows.
    eaten: [bool; 256],
    /// New opt-in chords own their exact target until its release, even if
    /// their policy or modifiers change during autorepeat.
    discrete: [bool; 256],
    native_discrete: [bool;256],
    native_discrete_seen: [bool;256],
    discrete_at: [u32;256],
    custom:CustomCapture,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum AltRoute { #[default] Idle, Native, Smooth }

fn alt_side(v:VIRTUAL_KEY)->Option<usize> {
    match v { VK_LMENU=>Some(0),VK_RMENU=>Some(1),VK_MENU=>Some(2),_=>None }
}
fn shift_side(v:VIRTUAL_KEY)->Option<usize> {
    match v { VK_LSHIFT=>Some(0),VK_RSHIFT=>Some(1),VK_SHIFT=>Some(2),_=>None }
}
fn ctrl_side(v:VIRTUAL_KEY)->Option<usize>{
    match v{VK_LCONTROL=>Some(0),VK_RCONTROL=>Some(1),VK_CONTROL=>Some(2),_=>None}
}
fn volume_key(v:VIRTUAL_KEY)->Option<(usize,Key)>{
    match v{VK_VOLUME_UP=>Some((0,Key::VolumeUp)),VK_VOLUME_DOWN=>Some((1,Key::VolumeDown)),VK_VOLUME_MUTE=>Some((2,Key::Mute)),_=>None}
}

/// Only a physical, consumed local down/repeat may decorate the existing
/// volume action with a sound receipt. This does not decide key ownership.
fn volume_cue_step(key:Key,swallowed:bool,down:bool,helper:bool,injected:bool)->Option<i32>{
    if !swallowed||!down||helper||injected{return None;}
    match key{Key::VolumeUp=>Some(2),Key::VolumeDown=>Some(-2),_=>None}
}


impl Default for Machine {
    fn default() -> Self {
        Self { win: false, sampled_win:false, win_by_hand: false, win_async: false, win_at: 0,
            win_armed: false, win_modified: false, used: false, kept: false, alt: false, shift: false, ctrl: false, physical_alt:[false;3], physical_shift:[false;3], volume_ctrl:[false;3], volume_press:[Default::default();3],
            shift_pending_at:None, physical_alt_context:false, alt_route:AltRoute::Idle, alt_kept: false, down: [false; 256], eaten: [false; 256], discrete: [false; 256], native_discrete:[false;256],
            native_discrete_seen:[false;256], discrete_at:[0;256],custom:CustomCapture::default() }
    }
}
#[derive(Debug, PartialEq, Default)]
struct Verdict {
    swallow: bool,
    /// Slip a meaningless key in, so that releasing Win or Alt does not count as pressing it alone.
    mask: bool,
    key: Option<Key>,
}
struct On {
    win: bool,
    win_alone: bool,
    alt_tab: bool,
    volume: bool,
    clips: bool,
    notifications: bool,
    sound: bool,
    sound_g: bool,
    /// Read-only eligible foreground proof for this physical Esc-down.
    ctrl_escape: Option<(isize,u32)>,
    system_tools:Option<SystemToolsEvent>,
    switching: u64,
}

/// The modifiers as Windows sees them.
struct Held {
    win: bool,
    alt: bool,
    l_alt: bool,
    r_alt: bool,
    shift: bool,
    ctrl: bool,
}

const DEFERRED_WIN_MS: u32 = 2000;

impl Machine {
    fn physical_win_pending(&self, now: u32) -> bool {
        self.win_by_hand && !self.win_async && now.wrapping_sub(self.win_at) < DEFERRED_WIN_MS
    }

    /// The medium hook also receives independent synthetic Win presses
    /// (e.g. remote desktop). A previously observed physical modifier whose
    /// release went elsewhere must not make all of those look like replay.
    /// A still-held key, imminent replay or injected up never ends it here.
    fn reconcile_injected_win_down(&mut self, now: u32, held: bool) {
        if self.win_by_hand && self.win_async && !held && now.wrapping_sub(self.win_at) >= DEFERRED_WIN_MS {
            self.win = false;
            self.win_by_hand = false;
            self.win_async = false;
            self.down[VK_LWIN.0 as usize] = false;
            self.down[VK_RWIN.0 as usize] = false;
        }
    }

    fn elevated_relevant(&self, vk: u16) -> bool {
        let i=vk as usize & 255;
        self.win || self.eaten[i] || self.discrete[i] || self.native_discrete[i] || matches!(VIRTUAL_KEY(vk),
            VK_LWIN | VK_RWIN | VK_MENU | VK_LMENU | VK_RMENU | VK_SHIFT | VK_LSHIFT | VK_RSHIFT | VK_CONTROL | VK_LCONTROL | VK_RCONTROL)
    }

    fn new_physical_win(&mut self, vk: VIRTUAL_KEY, l_held: bool, r_held: bool, now: u32, on: &On) {
        let (held, other) = if vk == VK_LWIN { (l_held, VK_RWIN) } else { (r_held, VK_LWIN) };
        if !held {
            let deferred = self.win && self.physical_win_pending(now);
            // A repeat of the same deferred physical press is not a new
            // gesture. Preserve a second physical Win as a modifier even
            // when neither side has reached the Windows async key state.
            if deferred && self.down[vk.0 as usize] && self.win_armed == on.win { return; }
            // A previous hook may have replaced the real release with an
            // injected one. Truly new presses must not inherit that gesture.
            self.down[vk.0 as usize] = false;
            self.eaten[vk.0 as usize] = false;
            if !l_held && !r_held && !(deferred && self.down[other.0 as usize]) {
                self.win = false;
                self.win_by_hand = false;
                self.win_async = false;
            }
        }
    }

    /// Some releases never arrive: after Win+L they go to the lock screen, and a program
    /// running as administrator keeps its keys to itself. Without this the letters typed next
    /// would be taken for shortcuts.
    #[cfg(test)]
    fn agree(&mut self, vk: u16, h: Held) { self.agree_at(vk, h, 0); }
    fn physical_alt_owned(&self)->bool {
        self.physical_alt_context || self.physical_alt.iter().any(|&v|v)
    }
    /// Synthetic/unrelated input must not borrow a physical Alt gesture or
    /// retire its capture. Keep the existing injected Win replay path.
    fn ignore_injected_alt_context(&self,vk:u16,injected:bool)->bool {
        injected && self.physical_alt_owned() && !matches!(VIRTUAL_KEY(vk),VK_LWIN|VK_RWIN)
            && volume_key(VIRTUAL_KEY(vk)).is_none() // pair any earlier media-key down; never fire while Alt owns context
    }
    /// Physical non-Alt records have actual Alt context even when async
    /// state is denied (UIPI). The second flag reports a fresh physical Alt
    /// down with no prior context, not a held repeat or a dual-Alt chord.
    fn agree_event(&mut self, vk:u16, mut h:Held, now:u32, down:bool, physical:bool, alt_context:bool)->(bool,bool) {
        let v=VIRTUAL_KEY(vk);
        let side=alt_side(v);
        let sampled=h.alt||h.l_alt||h.r_alt;
        if !physical {
            // For an injected Win replay, preserve the actual physical Alt
            // bookkeeping without using it to authorize any synthetic key.
            // Other injected events during physical Alt are passed unchanged.
            let keep=self.physical_alt_owned();
            let old=(self.alt,self.down[VK_LMENU.0 as usize],self.down[VK_RMENU.0 as usize],self.down[VK_MENU.0 as usize]);
            self.agree_at(vk,h,now);
            if keep {
                self.alt=old.0;self.down[VK_LMENU.0 as usize]=old.1;
                self.down[VK_RMENU.0 as usize]=old.2;self.down[VK_MENU.0 as usize]=old.3;
            }
            return (sampled||keep,false);
        }
        let restarted=down && !sampled && !alt_context && side.is_some()
            && self.physical_alt_owned() && self.physical_alt.iter().filter(|&&v|v).count()<=1;
        if restarted {
            // A real new Alt press without previous Alt context and
            // without a second observed side proves the old held gesture
            // is no longer continuous. Its selection must not be completed.
            self.physical_alt=[false;3];self.physical_alt_context=false;self.alt=false;
            for k in [VK_LMENU,VK_RMENU,VK_MENU]{self.down[k.0 as usize]=false;}
            self.missed_alt_release();
        }
        let context=side.is_none()&&alt_context;
        if context {self.physical_alt_context=true;}
        if side.is_none()&&!context&&!sampled {
            // A later real event with neither Alt context nor sampled Alt
            // proves that a previously missed physical release is over.
            self.physical_alt=[false;3];self.physical_alt_context=false;
        }
        let observed=self.physical_alt.iter().any(|&v|v);
        h.l_alt|=self.physical_alt[0];h.r_alt|=self.physical_alt[1];
        h.alt=sampled||context||observed;
        if shift_side(v).is_none() {
            if h.shift {
                self.shift_pending_at=None;
            } else if h.alt && self.physical_shift.iter().any(|&v|v)
                && (!sampled || self.shift_pending_at.is_some_and(|at|now.wrapping_sub(at)<2000)) {
                // In an elevated foreground there may be no async sample at
                // all. With a readable sample, reserve a short grace only
                // for a new physical press the OS has not acknowledged yet.
                h.shift=true;
            } else if sampled {
                self.physical_shift=[false;3];
                self.shift_pending_at=None;
            }
        }
        let alt=h.alt;
        self.agree_at(vk,h,now);
        (alt,restarted)
    }
    fn missed_alt_release(&mut self) {
        self.physical_alt_context=false;
        self.alt_kept=false;
        self.alt_route=AltRoute::Idle;
    }
    fn refuse_initial_switch(&mut self) {
        // This is the first physical Tab-down, not an already consumed
        // press. Pass it natively if the capture cannot actually be posted.
        self.eaten[VK_TAB.0 as usize]=false;
        self.alt_route=AltRoute::Native;
        self.alt_kept=false;
    }

    fn agree_at(&mut self, vk: u16, h: Held, now: u32) {
        // The hook observes the previous asynchronous state for the key of this very event.
        // The other modifiers, including those held before the hook started, can be sampled.
        let v = VIRTUAL_KEY(vk);
        // Sample the *other* Alt key on a modifier event and both sides on
        // everything else. A release of one side does not release the other.
        if v != VK_LMENU { self.down[VK_LMENU.0 as usize] = h.l_alt; }
        if v != VK_RMENU { self.down[VK_RMENU.0 as usize] = h.r_alt; }
        if v != VK_MENU { self.down[VK_MENU.0 as usize] = h.alt && !h.l_alt && !h.r_alt && !matches!(v, VK_LMENU | VK_RMENU); }
        if !matches!(v, VK_MENU | VK_LMENU | VK_RMENU) { self.alt = h.alt; }
        if !matches!(v, VK_SHIFT | VK_LSHIFT | VK_RSHIFT) { self.shift = h.shift; }
        if !matches!(v, VK_CONTROL | VK_LCONTROL | VK_RCONTROL) {
            self.ctrl = h.ctrl;
            if !h.ctrl {
                for k in [VK_CONTROL, VK_LCONTROL, VK_RCONTROL] { self.down[k.0 as usize] = false; }
            }
        }
        if !matches!(v, VK_LWIN | VK_RWIN) {
            self.sampled_win=h.win;
            if h.win {
                self.win_async |= self.win;
            } else if !(self.win && !self.used && self.physical_win_pending(now)) {
                // A native chord already used Win (e.g. Win+L), an observed
                // async press is gone, or the real press's grace expired.
                // Stop treating new letters as Win shortcuts immediately.
                // During a bounded unused-async physical observation retain
                // only the replay guard if that native chord was used.
                if !self.physical_win_pending(now) { self.win_by_hand = false; }
                self.win = false;
                self.win_async = false;
                self.down[VK_LWIN.0 as usize] = false;
                self.down[VK_RWIN.0 as usize] = false;
            }
        }
    }
    /// A release has to go where the press went. If Windows saw one and not the other, the key
    /// would stay down for every program.
    #[cfg(test)]
    fn step(&mut self, vk: u16, down: bool, on: &On) -> Verdict { self.step_at(vk, down, on, 0, false) }
    fn step_at(&mut self, vk: u16, down: bool, on: &On, now: u32, injected: bool) -> Verdict {
        if !injected {
            if let Some(side)=alt_side(VIRTUAL_KEY(vk)){
                self.physical_alt[side]=down;if down{self.physical_alt_context=true;}
            }
            if let Some(side)=shift_side(VIRTUAL_KEY(vk)){
                if down && !self.physical_shift[side]{self.shift_pending_at=Some(now);}
                self.physical_shift[side]=down;
                if !self.physical_shift.iter().any(|&v|v){self.shift_pending_at=None;}
            }
            if let Some(side)=ctrl_side(VIRTUAL_KEY(vk)){self.volume_ctrl[side]=down;}
        }
        // Unlike mutable shortcut policy, each physical/synthetic media
        // press owns its own native or Smooth route until matching up.
        if let Some((i,key))=volume_key(VIRTUAL_KEY(vk)){
            let plain=!self.win&&!self.sampled_win&&!self.alt&&!self.shift&&!self.ctrl
                &&!self.physical_alt_owned()&&!self.physical_shift.iter().any(|&v|v)
                &&!self.volume_ctrl.iter().any(|&v|v);
            if down&&self.win{self.used=true;} // a native Win+media chord is not bare Win
            return match self.volume_press[i].event(down,injected,on.volume&&plain,key!=Key::Mute){
                volume_pair::Decision::Pass=>Verdict::default(),
                volume_pair::Decision::Keep=>Verdict{swallow:true,..Default::default()},
                volume_pair::Decision::Fire=>Verdict{swallow:true,mask:false,key:Some(key)},
            };
        }
        let is_win = matches!(VIRTUAL_KEY(vk), VK_LWIN | VK_RWIN);
        if is_win && injected && self.win_by_hand {
            if self.win && self.win_async || self.physical_win_pending(now) {
                // A downstream app can replay the physical Win down/up.
                // Let Windows see it; neither replace nor end our gesture.
                return Verdict::default();
            }
            // An unobserved, expired physical press is not an unlimited
            // synthetic/remote Win lease. The helper filters injection above
            // this machine, and only the medium hook can see this case.
            self.win = false;
            self.win_by_hand = false;
            self.win_async = false;
            self.down[VK_LWIN.0 as usize] = false;
            self.down[VK_RWIN.0 as usize] = false;
        }
        if is_win && down && !self.win {
            self.win_by_hand = !injected;
            self.win_async = false;
            self.win_at = now;
        }
        // An independent synthetic X is native input, not a physical release
        // of a captured Win+X. It must not retire or inherit that capture.
        if injected&&vk==VK_X.0&&self.discrete[VK_X.0 as usize]{return Verdict::default();}
        let i = vk as usize & 255;
        let was = std::mem::replace(&mut self.down[i], down);
        if self.native_discrete[i] {
            if !down { self.native_discrete[i]=false; self.native_discrete_seen[i]=false; self.eaten[i]=false; }
            else { self.discrete_at[i]=now; self.used |= self.win; }
            return Verdict::default();
        }
        if self.discrete[i] {
            if !down { self.discrete[i] = false; self.eaten[i] = false; }
            else { self.discrete_at[i]=now; }
            return Verdict { swallow: true, ..Default::default() };
        }
        let mut out = self.decide(vk, down, was, on, injected);
        if matches!(out.key, Some(Key::Notifications | Key::Sound | Key::CtrlEsc(..) | Key::SystemTools(_))) {
            self.discrete[i] = true;
            self.discrete_at[i]=now;
        } else if down && !was && !out.swallow && self.discrete_chord(vk) {
            // A disabled or nonmatching new chord was delivered to Windows.
            // In particular, Ctrl-up must not turn its held V into Clips.
            self.native_discrete[i]=true;
            self.native_discrete_seen[i]=false;
            self.discrete_at[i]=now;
        }
        if !down {
            out.swallow = std::mem::take(&mut self.eaten[i]);
        } else if !out.swallow {
            self.eaten[i] = false;
        } else if !was {
            self.eaten[i] = true;
        }
        if is_win && !down && !self.win {
            self.win_by_hand = false;
            self.win_async = false;
        }
        out
    }
    fn discrete_chord(&self,vk:u16)->bool {
        self.win && (vk==VK_N.0 || vk==VK_G.0 || vk==VK_X.0 || vk==VK_V.0 && self.ctrl)
            || vk==VK_ESCAPE.0 && self.ctrl && !self.win
    }
    /// A target kept from Windows has no reliable async-down evidence of
    /// its own. Never expire it solely on a timer: a held key with slow
    /// repeat would leak into an unrelated app. If Windows actually sees
    /// this target down, however, that native press must get its release.
    /// A native-latched press can be retired after a confirmed down→up
    /// observation and a bounded gap, even if its up event was missed.
    fn reconcile_discrete_target(&mut self,vk:u16,now:u32,held:bool) {
        let i=vk as usize & 255;
        if self.discrete[i] && held {
            self.discrete[i]=false;self.eaten[i]=false;
            self.native_discrete[i]=true;self.native_discrete_seen[i]=true;
            self.discrete_at[i]=now;
        } else if self.native_discrete[i] {
            if held {self.native_discrete_seen[i]=true;}
            else if self.native_discrete_seen[i] && now.wrapping_sub(self.discrete_at[i])>=DEFERRED_WIN_MS {
                self.native_discrete[i]=false;self.native_discrete_seen[i]=false;self.down[i]=false;
            }
        } else if held && self.discrete_chord(vk) {
            // Hook installation or a different hook may have missed the
            // initial native target. Never take that key's autorepeat.
            self.native_discrete[i]=true;self.native_discrete_seen[i]=true;self.eaten[i]=false;
            self.discrete_at[i]=now;
        }
    }
    /// If Windows refused the marker, pass this initial target through
    /// instead of posting a second (Smooth) action. Never replay a key.
    fn refuse_discrete(&mut self, vk: u16) {
        let i=vk as usize & 255;
        self.discrete[i]=false;
        self.native_discrete[i]=true;self.native_discrete_seen[i]=false;
        self.eaten[i]=false;
        self.used=true;
    }
    fn decide(&mut self, vk: u16, down: bool, was: bool, on: &On, injected:bool) -> Verdict {
        let v = VIRTUAL_KEY(vk);
        let mut out = Verdict::default();
        match v {
            VK_LWIN | VK_RWIN => {
                if down {
                    if !was {
                        if self.win {
                            self.win_modified = true;
                        } else {
                            self.win_armed = on.win;
                            self.win_modified = self.shift;
                            self.used = self.alt || self.ctrl;
                            self.kept = false;
                        }
                        self.win = true;
                    }
                } else {
                    self.win = self.down[VK_LWIN.0 as usize] || self.down[VK_RWIN.0 as usize];
                    if was && !self.win && !self.used && (on.win && self.win_armed || self.kept) {
                        out.mask = true;
                        if !self.kept && !self.win_modified {
                            out.key = Some(Key::Win);
                        }
                    }
                }
                return out;
            }
            VK_LMENU | VK_RMENU | VK_MENU => {
                self.alt = [VK_LMENU, VK_RMENU, VK_MENU].into_iter().any(|k| self.down[k.0 as usize]);
                if !down && !self.alt {
                    self.alt_route=AltRoute::Idle;
                    self.physical_alt_context=false;
                    if on.switching != 0 {
                        out.key = Some(Key::SwitchDone(on.switching));
                    }
                    out.mask = std::mem::take(&mut self.alt_kept);
                }
                if self.win {
                    self.used = true;
                }
                return out;
            }
            VK_LSHIFT | VK_RSHIFT | VK_SHIFT => {
                self.shift = (injected && down) || self.physical_shift.iter().any(|&v|v);
                self.win_modified |= self.win && down;
                return out;
            }
            VK_LCONTROL | VK_RCONTROL | VK_CONTROL => {
                self.ctrl = [VK_LCONTROL, VK_RCONTROL, VK_CONTROL].into_iter().any(|k| self.down[k.0 as usize]);
                self.used |= self.win && down;
                return out;
            }
            _ => {}
        }
        if v==VK_TAB {
            let captured_press=was && self.eaten[vk as usize & 255];
            if captured_press {
                // Alt may have gone up, another modifier arrived or policy
                // changed before Tab-up. Pair the original captured press.
                let key=(down && self.alt && self.alt_route==AltRoute::Smooth
                    && !self.win && !self.sampled_win && on.alt_tab && on.switching!=0)
                    .then_some(Key::Switch(on.switching,self.shift));
                return Verdict{swallow:true,mask:false,key};
            }
            if self.alt && !self.win && !self.sampled_win {
                let fresh=down && self.alt_route==AltRoute::Idle;
                if fresh {
                    // A native first press or an already-held Tab stays
                    // native for this Alt gesture, even if policy changes.
                    self.alt_route=if on.alt_tab && !was {AltRoute::Smooth}else{AltRoute::Native};
                }
                if self.alt_route==AltRoute::Smooth {
                    self.alt_kept=true;
                    let key=(down && on.alt_tab && (fresh || on.switching!=0))
                        .then_some(Key::Switch(on.switching,self.shift));
                    return Verdict{swallow:true,mask:false,key};
                }
                // Do not let a native Tab fall through to SwitchKey.
                return out;
            }
        }
        if on.switching != 0 && self.alt && on.alt_tab {
            self.alt_kept = true;
            return Verdict { swallow: true, mask: false, key: down.then_some(Key::SwitchKey(on.switching, vk)) };
        }
        if v==VK_ESCAPE && down && !was && !injected && !self.win && !self.sampled_win
            && self.ctrl && !self.alt && !self.shift && on.win && !on.win_alone {
            if let Some((h,pid))=on.ctrl_escape.filter(|(h,p)|*h!=0 && *p!=0) {
                return Verdict {swallow:true,mask:false,key:Some(Key::CtrlEsc(h,pid))};
            }
        }
        if self.win {
            // No partial chord, repeat takeover, or new shortcut when
            // game/sole-Win policy owns the gesture. Both Win+N and
            // Win+Ctrl+V have distinct explicit opt-ins.
            if down && !was && on.win && self.win_armed && !self.win_modified
                && (!on.win_alone || on.sound_g && vk==VK_G.0) && !self.alt && !self.shift {
                let key = match (vk, self.ctrl) {
                    (0x58, false) if !injected&&self.win_by_hand => on.system_tools.map(Key::SystemTools),
                    (0x4e, false) if on.notifications => Some(Key::Notifications),
                    (0x47, false) if on.sound && on.sound_g => Some(Key::Sound),
                    (0x56, true) if on.sound && !on.sound_g => Some(Key::Sound),
                    _ => None,
                };
                if let Some(key)=key {
                    self.kept=true;
                    return Verdict {swallow:true,mask:true,key:Some(key)};
                }
            }
            if !self.alt && !self.ctrl {
                let k = match vk {
                    0x56 if on.clips && !self.shift => Some(Key::Clips),
                    _ if !on.win || on.win_alone => None,
                    0x31..=0x39 => Some(Key::App(vk as usize - 0x31, self.shift)),
                    0x41 if !self.shift => Some(Key::Quick),
                    0x42 if !self.shift => Some(Key::Tray),
                    // Win+Shift+S is a screenshot and stays with Windows.
                    0x53 | 0x51 if !self.shift => Some(Key::Search),
                    _ => None,
                };
                if let Some(k) = k {
                    self.kept = true;
                    // Mask at the initial captured chord as well as the
                    // ordered Win-up. Under load or a focus handover the
                    // latter may reach Windows without this hook.
                    return Verdict { swallow: true, mask: down && !was, key: (down && !was).then_some(k) };
                }
            }
            if down {
                self.used = true;
            }
        }
        out
    }
}

thread_local! {
    static STATE: RefCell<(Machine, Option<Post<Key>>)> = RefCell::new((Machine::default(), None));
}

const OURS: usize = 0x534d_4f4f;
const NOTHING: VIRTUAL_KEY = VIRTUAL_KEY(0xe8);

fn mask_key() -> bool {
    unsafe {
        let sent = SendInput(&[press(NOTHING, false), press(NOTHING, true)], size_of::<INPUT>() as i32);
        // Only release our own partially accepted marker, never replay a
        // chord, a physical modifier or another application's input.
        if sent == 1 { let _ = SendInput(&[press(NOTHING, true)], size_of::<INPUT>() as i32); }
        sent == 2
    }
}

fn masked_win_up(v: VIRTUAL_KEY) -> [INPUT; 3] {
    [press(NOTHING, false), press(NOTHING, true), press(v, true)]
}

fn apply_win_mask(verdict: &mut Verdict, accepted: u32) {
    if accepted == 3 {
        verdict.swallow = true;
    } else {
        // SendInput can be denied (for example by UIPI). Let the real release through, and
        // don't open our menu as well as Windows'. Never leave a physical modifier stuck.
        verdict.key = None;
    }
}

fn press(v: VIRTUAL_KEY, up: bool) -> INPUT {
    let mut flags = if up { KEYEVENTF_KEYUP } else { Default::default() };
    if matches!(v, VK_LWIN | VK_RWIN) { flags |= KEYEVENTF_EXTENDEDKEY; }
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: v, dwFlags: flags, dwExtraInfo: OURS, ..Default::default() } } }
}
fn native_start_chord() -> [INPUT; 4] {
    [press(VK_LCONTROL, false), press(VK_ESCAPE, false), press(VK_ESCAPE, true), press(VK_LCONTROL, true)]
}

fn native_start_cleanup(sent: u32) -> Vec<INPUT> {
    // A partial SendInput is not another request to open the menu. Only
    // release keys that this incomplete sequence successfully pressed.
    match sent {
        1 | 3 => vec![press(VK_LCONTROL, true)],
        2 => vec![press(VK_ESCAPE, true), press(VK_LCONTROL, true)],
        _ => vec![],
    }
}

/// Only examine a foreground process on a physically eligible Ctrl+Esc
/// down. Unknown, elevated, and native Start-host foregrounds stay native.
/// No focus change, input injection, process launch or helper request.
fn ctrl_escape_origin() -> Option<(isize,u32)> {
    unsafe {
        let front=GetForegroundWindow();
        if front.is_invalid(){return None;}
        let pid=crate::wins::pid(front);
        if !crate::elevated_input::medium_can_send_to(pid){return None;}
        let path=crate::util::process_path(pid)?;
        let exe=std::path::Path::new(&path).file_name()?.to_str()?;
        if exe.eq_ignore_ascii_case("StartMenuExperienceHost.exe") {return None;}
        (GetForegroundWindow()==front && crate::wins::pid(front)==pid).then_some((crate::util::id(front),pid))
    }
}
/// A delayed local Ctrl+Esc cannot open Smooth over an unrelated or now
/// unproved foreground. The native editor gate is checked separately by UI.
pub fn ctrl_escape_current(h:isize,pid:u32)->bool {ctrl_escape_origin()==Some((h,pid))}
/// Extra shortcuts stay local/medium and do not overtake a new fullscreen
/// app before the asynchronous shell game-policy update reaches the hook.
fn custom_origin()->Option<(isize,u32)>{
    let (h,pid)=ctrl_escape_origin()?;
    let root=crate::wins::root_owner(h);
    if root==0{return None;}
    let owner=crate::wins::pid(crate::util::hwnd(root));
    if owner!=pid&&!crate::elevated_input::medium_can_send_to(owner){return None;}
    if pid!=std::process::id()&&(crate::wins::fullscreen(h).is_some()||crate::wins::fullscreen(root).is_some()){return None;}
    (unsafe{let front=GetForegroundWindow();crate::util::id(front)==h&&crate::wins::pid(front)==pid}
        &&crate::wins::root_owner(h)==root&&crate::wins::pid(crate::util::hwnd(root))==owner).then_some((h,pid))
}
/// UI delivery is still this exact binding, physical event and medium
/// foreground; an old queued action never inherits a new map or app.
pub fn custom_current(e:CustomEvent)->bool{
    !PHYSICAL_ONLY.load(SeqCst)&&WANTED.load(SeqCst)&&custom::current(e)
        &&(unsafe{GetTickCount64()}as u32).wrapping_sub(e.at)<=1200
        &&custom_origin()==Some((e.hwnd,e.pid))
        &&custom::current(e)
}
// Fail closed also for the root-owner process; a lower/equal integrity
// observation alone is not consent to use the local feature in elevated UI.
fn system_tools_origin()->Option<(isize,u32)>{
    let (h,pid)=custom_origin()?;
    let root=crate::wins::root_owner(h);
    let root_pid=crate::wins::pid(crate::util::hwnd(root));
    if crate::wins::confirmed_elevated(pid)!=Some(false)||
        crate::wins::confirmed_elevated(root_pid)!=Some(false){return None;}
    (unsafe{let f=GetForegroundWindow();crate::util::id(f)==h&&crate::wins::pid(f)==pid}
        &&crate::wins::root_owner(h)==root&&crate::wins::pid(crate::util::hwnd(root))==root_pid).then_some((h,pid))
}
fn system_tools_hook_current(e:SystemToolsEvent)->bool{
    !PHYSICAL_ONLY.load(SeqCst)&&WANTED.load(SeqCst)&&system_tools_revision()==Some(e.revision)
        &&WIN.load(SeqCst)&&!WIN_ALONE.load(SeqCst)&&system_tools_monitor(e)
        &&unsafe{let h=GetForegroundWindow();crate::util::id(h)==e.hwnd&&crate::wins::pid(h)==e.pid}
        &&system_tools_revision()==Some(e.revision)
}
pub fn system_tools_current(e:SystemToolsEvent)->bool{
    system_tools_hook_current(e)&&(unsafe{GetTickCount64()}as u32).wrapping_sub(e.at)<=1200
        &&system_tools_origin()==Some((e.hwnd,e.pid))&&system_tools_hook_current(e)
}
fn custom_hook_current(e:CustomEvent)->bool{
    !PHYSICAL_ONLY.load(SeqCst)&&WANTED.load(SeqCst)&&custom::current(e)
        &&unsafe{let h=GetForegroundWindow();crate::util::id(h)==e.hwnd&&crate::wins::pid(h)==e.pid}
}

/// Open the real Windows menu only for an explicit click inside our own
/// foreground medium UI. Ctrl+Esc is Microsoft's documented native shortcut;
/// the button is not an arbitrary Windows input sender or an elevated RPC.
/// If focus/physical keys/UIPI prevent the operation, the UI tells the user
/// to press Ctrl+Esc themselves rather than retrying in another window.
pub fn open_native_start() -> bool {
    if !crate::elevated_input::medium_process() { return false; }
    unsafe {
        let front = GetForegroundWindow();
        if front.is_invalid() || crate::wins::pid(front) != GetCurrentProcessId()
            || (8..=254).any(|vk| GetAsyncKeyState(vk) < 0)
            || GetForegroundWindow() != front { return false; }
        let sent = SendInput(&native_start_chord(), size_of::<INPUT>() as i32);
        if sent == 4 { return true; }
        let cleanup = native_start_cleanup(sent);
        if !cleanup.is_empty() { let _ = SendInput(&cleanup, size_of::<INPUT>() as i32); }
        false
    }
}

fn native_desktop_chord() -> [INPUT; 4] {
    [press(VK_LWIN, false), press(VK_D, false), press(VK_D, true), press(VK_LWIN, true)]
}
fn native_desktop_cleanup(sent: u32) -> Vec<INPUT> {
    match sent {
        // A bare Win-down must be masked before its release if at all possible.
        1 => masked_win_up(VK_LWIN).to_vec(),
        2 => vec![press(VK_D, true), press(VK_LWIN, true)],
        3 => vec![press(VK_LWIN, true)],
        _ => vec![],
    }
}
fn desktop_cleanup_remaining(sent: u32, accepted: u32) -> Vec<INPUT> {
    // A partially accepted cleanup is not another Show Desktop request.
    // Only finish any outstanding key-ups; never replay D or Win-down.
    match (sent, accepted) {
        (1, 0 | 2) => vec![press(VK_LWIN, true)],
        (1, 1) => vec![press(NOTHING, true), press(VK_LWIN, true)],
        (2, 0) => vec![press(VK_D, true), press(VK_LWIN, true)],
        (2, 1) | (3, 0) => vec![press(VK_LWIN, true)],
        _ => vec![],
    }
}

/// Explicit corner-click equivalent of Windows+D. The old ShellDispatch
/// invocation returned success but did nothing in the real replacement shell.
/// Preserve Windows' own reversible desktop history, not a minimize list.
/// Never use elevation/RPC, retry a toggle automatically or alter held keys.
pub fn toggle_native_desktop(expected: isize) -> bool {
    unsafe {
        let front = GetForegroundWindow();
        if front.is_invalid() || crate::util::id(front) != expected
            || !crate::elevated_input::medium_can_send_to(crate::wins::pid(front))
            || (8..=254).any(|vk| GetAsyncKeyState(vk) < 0)
            || GetForegroundWindow() != front {
            crate::shell_trace::note("desktop.shortcut", [0, expected as i64, crate::util::id(front) as i64, 1, 0]);
            return false;
        }
        let sent = SendInput(&native_desktop_chord(), size_of::<INPUT>() as i32);
        let mut cleaned = 0u32;
        if sent != 4 {
            let cleanup = native_desktop_cleanup(sent);
            if !cleanup.is_empty() {
                cleaned = SendInput(&cleanup, size_of::<INPUT>() as i32);
                // If the lone-Win mask itself was wholly rejected, allow one
                // bounded cleanup-only retry in the same permitted foreground.
                // Never replay the D press. If this also fails, the emergency
                // Win-up avoids leaving our injected modifier held.
                if sent == 1 && cleaned == 0 && GetForegroundWindow() == front
                    && crate::elevated_input::medium_can_send_to(crate::wins::pid(front)) {
                    cleaned = SendInput(&cleanup, size_of::<INPUT>() as i32);
                }
                let remaining = desktop_cleanup_remaining(sent, cleaned);
                if !remaining.is_empty() { let _ = SendInput(&remaining, size_of::<INPUT>() as i32); }
            }
        }
        crate::shell_trace::note("desktop.shortcut", [sent as i64, expected as i64, crate::util::id(front) as i64, 0, cleaned as i64]);
        sent == 4
    }
}

/// Press Ctrl+V for the user.
pub fn paste() {
    unsafe {
        SendInput(&[press(VK_CONTROL, false), press(VK_V, false), press(VK_V, true), press(VK_CONTROL, true)], size_of::<INPUT>() as i32);
    }
}
/// Is something held down that would turn Ctrl+V into something else, or Enter, which would repeat?
pub fn busy() -> bool {
    [VK_LWIN, VK_RWIN, VK_SHIFT, VK_CONTROL, VK_MENU, VK_RETURN, VK_V].iter().any(|k| unsafe { GetAsyncKeyState(k.0 as i32) } < 0)
}

// This option never starts a hook or changes a key verdict. Keep only the
// two ephemeral physical lock-key samples on the existing local hook thread.
static LOCK_HINT_POLICY:AtomicU64=AtomicU64::new(0);
thread_local!{static LOCK_HINTS:RefCell<lock_hint::Observer>=RefCell::new(Default::default());}
pub fn configure_lock_hint(on:bool){
    let _=LOCK_HINT_POLICY.fetch_update(SeqCst,SeqCst,|old|lock_hint::next_revision(old,on));
}
fn lock_hint_revision()->Option<u64>{
    if PHYSICAL_ONLY.load(SeqCst)||!WANTED.load(SeqCst)||THREAD.load(SeqCst)==0{return None;}
    lock_hint::active_revision(LOCK_HINT_POLICY.load(SeqCst))
}
pub fn lock_hint_valid(revision:u64)->bool{lock_hint_revision()==Some(revision)}
fn lock_hint_origin()->Option<lock_hint::Origin>{
    unsafe {
        let h=GetForegroundWindow();if h.is_invalid(){return None;}
        let mut pid=0;let thread=GetWindowThreadProcessId(h,Some(&mut pid));
        let mut again_pid=0;
        (pid!=0&&thread!=0&&GetForegroundWindow()==h&&GetWindowThreadProcessId(h,Some(&mut again_pid))==thread&&again_pid==pid)
            .then_some(lock_hint::Origin{hwnd:crate::util::id(h),pid,thread})
    }
}
pub fn lock_hint_current(e:LockHintEvent)->bool{
    lock_hint_valid(e.sample.revision)&&lock_hint::fresh(unsafe{GetTickCount64()}as u32,e.sample.at,1000)
        &&lock_hint_origin()==Some(e.sample.origin)
        // Expensive medium/fullscreen checks belong at local UI dispatch,
        // not inside the low-level hook. Unproved/elevated foregrounds stay silent.
        &&system_tools_origin()==Some((e.sample.origin.hwnd,e.sample.origin.pid))
        &&lock_hint_origin()==Some(e.sample.origin)&&lock_hint_valid(e.sample.revision)
}
// Sample the documented low toggle bit, not !old or the asynchronous
// "pressed recently" bit. The release sees the earlier passed press, if
// Windows made that queue state available. Missing/unchanged is no notice.
fn lock_hint_sample(k:&KBDLLHOOKSTRUCT,w:WPARAM,eligible:bool)->Option<(LockKind,Option<lock_hint::Sample>,bool,bool)>{
    let v=VIRTUAL_KEY(k.vkCode as u16);
    let kind=match v {VK_CAPITAL=>LockKind::Caps,VK_NUMLOCK=>LockKind::Num,_=>return None};
    let revision=lock_hint_revision()?;
    let down=matches!(w.0 as u32,WM_KEYDOWN|WM_SYSKEYDOWN);
    let injected=k.flags.0&(LLKHF_INJECTED.0|LLKHF_LOWER_IL_INJECTED.0)!=0||k.dwExtraInfo==OURS;
    let sample=(eligible&&!injected).then_some(revision).and_then(|revision|{
        let origin=lock_hint_origin()?;
        let on=unsafe{GetKeyState(v.0 as i32)}&1!=0;
        (lock_hint_valid(revision)&&lock_hint_origin()==Some(origin)).then_some(lock_hint::Sample{origin,revision,at:k.time,on})
    });
    let first=sample.is_some()&&down&&unsafe{GetAsyncKeyState(v.0 as i32)}>=0;
    Some((kind,sample,down,first))
}
fn lock_hint_passed(sample:Option<(LockKind,Option<lock_hint::Sample>,bool,bool)>,passed:bool){
    let Some((kind,sample,down,first))=sample else{return;};
    let e=LOCK_HINTS.with_borrow_mut(|o|o.observe(kind,sample.filter(|s|passed&&lock_hint_valid(s.revision)),down,first));
    if let Some(e)=e {STATE.with_borrow(|(_,post)|{if let Some(p)=post.as_ref(){p(Key::LockHint(e));}});}
}

unsafe extern "system" fn hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 {
            let k = &*(l.0 as *const KBDLLHOOKSTRUCT);
            let privileged = PHYSICAL_ONLY.load(Relaxed);
            let injected = k.flags.0 & (LLKHF_INJECTED.0 | LLKHF_LOWER_IL_INJECTED.0) != 0;
            let vk = VIRTUAL_KEY(k.vkCode as u16);
            let vk = if vk == VK_MENU { if k.flags.contains(LLKHF_EXTENDED) { VK_RMENU } else { VK_LMENU } } else { vk };
            let is_win = matches!(vk, VK_LWIN | VK_RWIN);
            if is_win && crate::shell_trace::enabled() {
                crate::shell_trace::note("win.event", [vk.0 as i64, w.0 as i64, injected as i64, (k.dwExtraInfo == OURS) as i64, 0]);
                crate::shell_trace::focused("win.origin");
            }
            if !privileged&&injected&&k.dwExtraInfo==OURS{
                STATE.with_borrow_mut(|(m,_)|{m.custom.modifier(vk.0,false,true);});
            }
            if k.dwExtraInfo != OURS && !(privileged && injected) {
                let down = matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
                let mut on = On {
                    win: WIN.load(Relaxed),
                    win_alone: WIN_ALONE.load(Relaxed),
                    alt_tab: switch_policy_allows(),
                    volume: VOLUME.load(Relaxed),
                    clips: CLIPS.load(Relaxed),
                    notifications: WANTED.load(SeqCst) && NOTIFICATIONS.load(SeqCst),
                    sound_g: SOUND_G.load(SeqCst),
                    sound: WANTED.load(SeqCst) && SOUND.load(SeqCst),
                    ctrl_escape:None,
                    system_tools:None,
                    switching: active_switch(),
                };
                let mut verdict = STATE.with_borrow_mut(|(m, post)| {
                    if privileged && !m.elevated_relevant(vk.0) { return Verdict::default(); }
                    if m.ignore_injected_alt_context(vk.0,injected){
                        if !privileged{m.custom.modifier(vk.0,down,injected);}
                        return Verdict::default();
                    }
                    let held = |v: VIRTUAL_KEY| GetAsyncKeyState(v.0 as i32) < 0;
                    let v = vk;
                    let (l_win, r_win) = (held(VK_LWIN), held(VK_RWIN));
                    if down && is_win {
                        if injected { m.reconcile_injected_win_down(k.time, l_win || r_win); }
                        else { m.new_physical_win(v, l_win, r_win, k.time, &on); }
                    }
                    if v == VK_SNAPSHOT || down && v == VK_S && held(VK_SHIFT) && (l_win || r_win) {
                        SNIP.store(GetTickCount64(), Relaxed);
                    }
                    let (l_alt, r_alt) = (held(VK_LMENU), held(VK_RMENU));
                    let sampled_alt = held(VK_MENU) || l_alt || r_alt;
                    let (alt,restarted)=m.agree_event(v.0, Held { win:l_win||r_win,alt:sampled_alt,l_alt,r_alt,
                        shift:held(VK_SHIFT),ctrl:held(VK_CONTROL) }, k.time,down,!injected,k.flags.contains(LLKHF_ALTDOWN));
                    if restarted {
                        // Do not complete/select the ambiguous old chord.
                        // A subsequent real Tab owns a fresh serial.
                        SWITCH_CAPTURE.dismiss_through(on.switching);
                        on.switching=0;
                    } else if !alt && (down || alt_side(v).is_none()) {
                        // We missed an Alt-up (e.g. on the secure desktop).
                        // Complete the exact old gesture, before a new Alt-down
                        // can inherit it. The missing key release already went
                        // to Windows, so no later unrelated Alt needs its mask.
                        m.missed_alt_release();
                        let id = on.switching;
                        if SWITCH_CAPTURE.release(id) && switch_allowed(id) {
                            if let Some(p) = post.as_ref() { p(Key::SwitchDone(id)); }
                        }
                        on.switching = 0;
                    }
                    if down && v==VK_TAB && alt && held(v) && m.alt_route==AltRoute::Idle {
                        // This press already reached Windows before our
                        // hook observed it; never take only its repeat.
                        m.alt_route=AltRoute::Native;
                    }
                    if down && !injected && matches!(v,VK_N|VK_V|VK_G|VK_X|VK_ESCAPE) {
                        m.reconcile_discrete_target(v.0,k.time,held(v));
                    }
                    if down {
                        if let Some((i,_))=volume_key(v){
                            if held(v){m.volume_press[i].observe_native_down(injected);}
                        }
                    }
                    if down && !injected && !privileged && v==VK_ESCAPE && on.win&&!on.win_alone
                        && m.ctrl&&!m.win&&!l_win&&!r_win&&!m.alt&&!m.shift&&!m.down[v.0 as usize]
                        && !m.native_discrete[v.0 as usize] && !m.discrete[v.0 as usize]
                        && WANTED.load(SeqCst) && CTRL_ESCAPE.load(SeqCst) {
                        let origin=ctrl_escape_origin();
                        if WANTED.load(SeqCst)&&CTRL_ESCAPE.load(SeqCst){on.ctrl_escape=origin;}
                    }
                    if down&&!injected&&!privileged&&v==VK_X&&on.win&&!on.win_alone
                        &&m.win&&m.win_by_hand&&m.win_armed&&!m.win_modified&&!m.shift&&!m.alt&&!m.ctrl
                        &&!m.down[v.0 as usize]&&!m.native_discrete[v.0 as usize]&&!m.discrete[v.0 as usize]
                        &&WANTED.load(SeqCst)&&post.is_some(){
                        if let Some(revision)=system_tools_revision().filter(|_|WIN.load(SeqCst)) {
                        if let Some((hwnd,pid))=system_tools_origin(){
                            let mut point=POINT::default();
                            if GetCursorPos(&mut point).is_ok(){
                                let e=SystemToolsEvent{hwnd,pid,at:k.time,monitor:crate::util::monitor_at(point.x,point.y),revision};
                                if e.monitor!=0&&system_tools_hook_current(e){on.system_tools=Some(e);}
                            }
                        }}
                    }
                    if !privileged{
                        let sample=CustomSample{ctrl:held(VK_CONTROL),shift:held(VK_SHIFT),
                            alt:sampled_alt||k.flags.contains(LLKHF_ALTDOWN)||m.alt,
                            win:l_win||r_win||m.win||m.sampled_win,target_down:held(v),
                            competing:on.switching!=0};
                        let decision=m.custom.event(v.0,down,injected,sample,|chord|{
                            if !WANTED.load(SeqCst)||post.is_none(){return None;}
                            custom::candidate(chord,k.time,custom_origin)
                        });
                        custom::set_held(m.custom.has_capture());
                        match decision{
                            CustomDecision::Pass=>{},
                            CustomDecision::Keep=>{
                                m.kept|=m.win;
                                return Verdict{swallow:true,..Default::default()};
                            }
                            CustomDecision::Fire(event)=>return Verdict{swallow:true,mask:false,key:Some(Key::Custom(event))},
                        }
                    }
                    let out=m.step_at(v.0, down, &on, k.time, injected);
                    if !privileged&&v==VK_X{SYSTEM_TOOLS_HELD.store(m.discrete[VK_X.0 as usize],SeqCst);}
                    out
                });
                if let Some(Key::Custom(event))=verdict.key{
                    if !custom_hook_current(event){
                        STATE.with_borrow_mut(|(m,_)|{
                            m.custom.refuse_initial(vk.0);custom::set_held(m.custom.has_capture());
                        });
                        verdict=Verdict::default();
                    }
                }
                if let Some(Key::SystemTools(e))=verdict.key {
                    if !system_tools_hook_current(e){
                        STATE.with_borrow_mut(|(m,_)|m.refuse_discrete(vk.0));
                        verdict=Verdict::default();
                    }
                }
                // The editor/opt-out can revoke our local capture while the
                // hook is checking foreground evidence or before it posts.
                // An initial not-yet-consumed Esc can still pass natively;
                // no already swallowed key is replayed.
                if matches!(verdict.key,Some(Key::CtrlEsc(..))) && (!WANTED.load(SeqCst)||!CTRL_ESCAPE.load(SeqCst)) {
                    STATE.with_borrow_mut(|(m,_)|m.refuse_discrete(vk.0));
                    verdict=Verdict::default();
                }
                if verdict.mask {
                    let vk = VIRTUAL_KEY(k.vkCode as u16);
                    if !down && matches!(vk, VK_LWIN | VK_RWIN) {
                        // Windows must receive the marker *before* the Win release. One batch
                        // has that ordering; sending just the marker while passing the original
                        // release does not guarantee it during rapid taps or focus changes.
                        let n = SendInput(&masked_win_up(vk), size_of::<INPUT>() as i32);
                        let failed_bare = n != 3 && verdict.key == Some(Key::Win);
                        if crate::shell_trace::enabled() {
                            crate::shell_trace::note("win.mask", [n as i64, GetLastError().0 as i64, failed_bare as i64, 0, 0]);
                        }
                        if n == 1 { SendInput(&[press(NOTHING, true)], size_of::<INPUT>() as i32); }
                        apply_win_mask(&mut verdict, n);
                        if failed_bare && !privileged {
                            let mut pid = 0;
                            GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
                            if pid != 0 { verdict.key = Some(Key::WinBlocked(pid)); }
                        }
                    } else {
                        let marked=mask_key();
                        if !marked && matches!(verdict.key, Some(Key::Notifications | Key::Sound | Key::SystemTools(_))) {
                            STATE.with_borrow_mut(|(m,_)|m.refuse_discrete(vk.0));
                            verdict=Verdict::default();
                        }
                    }
                }
                let initial_failed=STATE.with_borrow(|(_, post)| {
                    if let (Some(key), Some(p)) = (verdict.key, post.as_ref()) {
                        // The hook owns the physical capture before posting.
                        // Physical last-Alt release clears only its matching ID.
                        let message = match key {
                            Key::Switch(expected, back) => start_switch_capture(expected, back),
                            Key::SwitchDone(id) => (SWITCH_CAPTURE.release(id) && switch_allowed(id)).then_some(key),
                            Key::SwitchKey(id, _) => (active_switch() == id && switch_allowed(id)).then_some(key),
                            _ => Some(volume_cue_step(key,verdict.swallow,down,privileged,injected)
                                .and_then(|step|crate::audio::capture_volume_cue(step,k.time).map(|receipt|Key::VolumeCue(step,receipt)))
                                .unwrap_or(key)),
                        };
                        let failed=matches!(key,Key::Switch(0,_)) && message.is_none();
                        if let Some(message) = message { p(message); }
                        failed
                    } else { matches!(verdict.key,Some(Key::Switch(0,_))) }
                });
                if initial_failed {
                    STATE.with_borrow_mut(|(m,_)|m.refuse_initial_switch());
                    verdict=Verdict::default();
                }
                if is_win && crate::shell_trace::enabled() {
                    crate::shell_trace::note("win.verdict", [verdict.swallow as i64, verdict.mask as i64, matches!(verdict.key, Some(Key::Win)) as i64, matches!(verdict.key, Some(Key::WinBlocked(_))) as i64, on.win as i64]);
                }
                if !privileged&&vk==VK_X {
                    SYSTEM_TOOLS_HELD.store(STATE.with_borrow(|(m,_)|m.discrete[VK_X.0 as usize]),SeqCst);
                }
                // When the last configured local hook was disabled during a
                // captured chord, let its actual release finish before unhooking.
                if !privileged&&!WANTED.load(SeqCst)&&!custom::held()&&!SYSTEM_TOOLS_HELD.load(SeqCst){PostQuitMessage(0);}
                if verdict.swallow {
                    lock_hint_passed(lock_hint_sample(k,w,false),false);
                    return LRESULT(1);
                }
            }
            // No lock observation influences this result or extends hook
            // lifetime. A downstream hook may still reject this physical key.
            let sample=lock_hint_sample(k,w,true);
            let passed=CallNextHookEx(None,code,w,l);
            lock_hint_passed(sample,passed.0==0);
            return passed;
        }
        CallNextHookEx(None, code, w, l)
    }
}

/// Install the hook. Does nothing if it is already there.
pub fn start(post: Post<Key>) {
    WANTED.store(true, SeqCst);
    if STARTING.swap(true, SeqCst) {
        return;
    }
    struct Starting;
    impl Drop for Starting {
        fn drop(&mut self) { STARTING.store(false, SeqCst); }
    }
    // This also resets STARTING if creating the worker fails or its start is cancelled.
    let starting = Starting;
    if THREAD.load(SeqCst) != 0 { return; }
    let (tx, rx) = std::sync::mpsc::channel();
    crate::util::thread("keys", move || unsafe {
        if !WANTED.load(SeqCst) {
            drop(starting);
            return;
        }
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        STATE.set((Machine::default(), Some(post)));
        custom::set_held(false);
        SYSTEM_TOOLS_HELD.store(false,SeqCst);
        let mut m = MSG::default();
        // PostThreadMessage(WM_QUIT) must work even if disable follows installation immediately.
        let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE);
        let Ok(h) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), None, 0) else {
            crate::shell_trace::note("keys.install", [0, GetLastError().0 as i64, 0, 0, 0]);
            let _ = tx.send(());
            return;
        };
        THREAD.store(GetCurrentThreadId(), SeqCst);
        crate::shell_trace::note("keys.install", [1, GetCurrentThreadId() as i64, 0, 0, 0]);
        drop(starting);
        let _ = tx.send(());
        if WANTED.load(SeqCst) {
            while GetMessageW(&mut m, None, 0, 0).0 > 0 {}
        }
        let _ = UnhookWindowsHookEx(h);
        custom::set_held(false);
        SYSTEM_TOOLS_HELD.store(false,SeqCst);
        THREAD.store(0, SeqCst);
    });
    let _ = rx.recv_timeout(std::time::Duration::from_secs(2));
}

/// Called only by the authenticated, narrowly scoped elevated helper. The flags begin disabled
/// until the verified medium parent takes ownership of configuration after the ready handshake.
pub fn start_elevated(post: Post<Key>) -> bool {
    PHYSICAL_ONLY.store(true, SeqCst);
    WIN.store(false, Relaxed);
    CLIPS.store(false, Relaxed);
    NOTIFICATIONS.store(false, SeqCst);
    SOUND_G.store(false, SeqCst);
    SOUND.store(false, SeqCst);
    CTRL_ESCAPE.store(false,SeqCst);
    configure_system_tools(false,&[]);
    configure_lock_hint(false);
    ALT_TAB.store(false, Relaxed);
    VOLUME.store(false, Relaxed);
    start(post);
    THREAD.load(SeqCst) != 0
}

/// Retrying a failed initial installation is safe; don't periodically tear down a live hook.
pub fn needs_start() -> bool {
    WANTED.load(SeqCst) && THREAD.load(SeqCst) == 0 && !STARTING.load(SeqCst)
}
/// Runtime policy changes revoke new custom capture immediately. If its
/// old physical target is still held (and all other hooks are disabled), let
/// the matching real release run on the hook thread before exiting.
pub fn stop_when_custom_idle(){
    configure_lock_hint(false);
    WANTED.store(false,SeqCst);
    cancel_switching();
    if !custom::held()&&!SYSTEM_TOOLS_HELD.load(SeqCst){stop();}
}
/// Remove the hook entirely, for example during shutdown or handover.
pub fn stop() {
    configure_custom(smooth_core::custom_shortcuts::Map::EMPTY);
    configure_system_tools(false,&[]);
    configure_lock_hint(false);
    SYSTEM_TOOLS_HELD.store(false,SeqCst);
    WANTED.store(false, SeqCst);
    cancel_switching();
    let t = THREAD.load(SeqCst);
    if t != 0 {
        unsafe {
            let _ = PostThreadMessageW(t, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        for _ in 0..50 {
            if THREAD.load(SeqCst) == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ALL: On = On { win: true, win_alone: false, alt_tab: true, volume: true, clips: true, notifications: false, sound: false, sound_g:false, ctrl_escape:None, system_tools:None,switching: 0 };
    #[test]
    fn game_bar_replacement_is_exclusive_and_repeat_safe(){
        for alone in [false,true]{
            let on=On{sound_g:true,win_alone:alone,..EXTRA};
            let mut m=Machine::default();
            m.step(VK_LWIN.0,true,&on);
            assert_eq!(m.step(VK_G.0,true,&on).key,Some(Key::Sound));
            assert_eq!(m.step(VK_G.0,true,&on).key,None);
            assert!(m.step(VK_G.0,false,&on).swallow);
            m.step(VK_LCONTROL.0,true,&on);
            assert_eq!(m.step(VK_V.0,true,&on).key,None);
        }
        let mut m=Machine::default();
        m.step(VK_LWIN.0,true,&EXTRA);
        assert!(!m.step(VK_G.0,true,&EXTRA).swallow);
    }
    const EXTRA: On = On { notifications:true, sound:true, ..ALL };
    fn run(m: &mut Machine, on: &On, keys: &[(u16, bool)]) -> Vec<Verdict> {
        keys.iter().map(|k| m.step(k.0, k.1, on)).collect()
    }
    const LWIN: u16 = VK_LWIN.0;
    const ALT: u16 = VK_LMENU.0;
    const TAB: u16 = VK_TAB.0;

    #[test]
    fn only_a_consumed_noninjected_local_volume_down_or_repeat_can_cue(){
        assert_eq!(volume_cue_step(Key::VolumeUp,true,true,false,false),Some(2));
        assert_eq!(volume_cue_step(Key::VolumeDown,true,true,false,false),Some(-2));
        for key in [Key::VolumeUp,Key::VolumeDown]{
            assert_eq!(volume_cue_step(key,false,true,false,false),None);
            assert_eq!(volume_cue_step(key,true,false,false,false),None);
            assert_eq!(volume_cue_step(key,true,true,true,false),None);
            assert_eq!(volume_cue_step(key,true,true,false,true),None);
        }
        for key in [Key::Mute,Key::Win,Key::Quick]{assert_eq!(volume_cue_step(key,true,true,false,false),None);}
    }

    #[test]
    fn modified_media_keys_are_native_and_pair_across_policy_or_modifier_changes(){
        let off=On{volume:false,..ALL};
        for (vk,key) in [(VK_VOLUME_UP.0,Key::VolumeUp),(VK_VOLUME_DOWN.0,Key::VolumeDown),(VK_VOLUME_MUTE.0,Key::Mute)]{
            for modifier in [VK_LCONTROL,VK_RCONTROL,VK_CONTROL,VK_LSHIFT,VK_RSHIFT,VK_SHIFT,VK_LMENU,VK_RMENU,VK_MENU,VK_LWIN,VK_RWIN]{
                let mut m=Machine::default();
                m.step(modifier.0,true,&ALL);
                assert_eq!(m.step(vk,true,&ALL),Verdict::default(),"{modifier:?}");
                assert_eq!(m.step(modifier.0,false,&ALL).key,None);
                assert_eq!(m.step(vk,true,&ALL),Verdict::default());
                assert_eq!(m.step(vk,false,&ALL),Verdict::default());
                assert_eq!(m.step(vk,true,&ALL).key,Some(key));
                m.step(modifier.0,true,&ALL);
                assert_eq!(m.step(vk,true,&ALL),Verdict{swallow:true,..Default::default()});
                assert_eq!(m.step(vk,false,&off),Verdict{swallow:true,..Default::default()});
                m.step(modifier.0,false,&ALL);
            }
        }
    }
    #[test]
    fn media_keys_use_positive_modifier_samples_and_dont_steal_existing_native_down(){
        let vk=VK_VOLUME_UP.0;
        for context in [Held{win:true,..no_modifiers()},Held{alt:true,..no_modifiers()},Held{shift:true,..no_modifiers()},Held{ctrl:true,..no_modifiers()}]{
            let mut m=Machine::default();m.agree(vk,context);
            assert_eq!(m.step(vk,true,&ALL),Verdict::default());
            m.agree(vk,no_modifiers());assert_eq!(m.step(vk,false,&ALL),Verdict::default());
        }
        let mut m=Machine::default();m.volume_press[0].observe_native_down(false);
        assert_eq!(m.step(vk,true,&ALL),Verdict::default());assert_eq!(m.step(vk,false,&ALL),Verdict::default());
        assert_eq!(m.step(vk,true,&ALL).key,Some(Key::VolumeUp));
        assert_eq!(m.step_at(vk,false,&ALL,0,true),Verdict::default());
        assert!(m.step(vk,false,&ALL).swallow);
        // A positive physical Ctrl press followed by an unacknowledged/denied async sample is still not plain.
        m.step(VK_LCONTROL.0,true,&ALL);m.agree(vk,no_modifiers());
        assert_eq!(m.step(vk,true,&ALL),Verdict::default());assert_eq!(m.step(vk,false,&ALL),Verdict::default());
        m.step(VK_LCONTROL.0,false,&ALL);
        assert_eq!(m.step(vk,true,&ALL).key,Some(Key::VolumeUp));
    }

    #[test]
    fn system_tools_policy_revokes_old_capture_without_refreshing_equal_settings(){
        let first=next_system_tools_policy(0,true).unwrap();
        assert_eq!(first,3);
        assert_eq!(next_system_tools_policy(first,true),None);
        let off=next_system_tools_policy(first,false).unwrap();
        let again=next_system_tools_policy(off,true).unwrap();
        assert_ne!(again,first);assert_eq!(again&1,1);
        assert_eq!(next_system_tools_policy(u64::MAX-1,true),Some(u64::MAX));
        assert_eq!(next_system_tools_policy(u64::MAX,true),None);
    }
    #[test]
    fn win_x_capture_is_one_shot_physical_and_native_when_ineligible(){
        let event=SystemToolsEvent{hwnd:31,pid:27,at:1,monitor:2,revision:3};
        let on=On{system_tools:Some(event),..ALL};
        let x=VK_X.0;
        let chord=[(LWIN,true),(x,true),(x,true),(x,false),(LWIN,false)];
        for native in [ALL,On{win:false,..on},On{win_alone:true,..on}] {
            assert!(run(&mut Machine::default(),&native,&chord).iter().all(|v|*v==Verdict::default()));
        }
        let actual=run(&mut Machine::default(),&on,&chord);
        assert_eq!(actual[1],Verdict{swallow:true,mask:true,key:Some(Key::SystemTools(event))});
        assert!(actual[2].swallow&&actual[3].swallow&&actual[2..].iter().all(|v|v.key.is_none()));
        for modifier in [VK_LSHIFT.0,VK_LMENU.0,VK_LCONTROL.0,VK_RWIN.0]{
            let a=run(&mut Machine::default(),&on,&[(LWIN,true),(modifier,true),(x,true),(x,false)]);
            assert_eq!(a[2],Verdict::default());
        }
        let mut m=Machine::default();m.step(LWIN,true,&on);
        assert_eq!(m.step_at(x,true,&on,1,true),Verdict::default());
        let mut m=Machine::default();m.step_at(LWIN,true,&on,1,true);
        assert_eq!(m.step(x,true,&on),Verdict::default());
        let mut m=Machine::default();m.step(LWIN,true,&on);m.step(x,true,&on);
        assert_eq!(m.step_at(x,false,&on,2,true),Verdict::default());
        assert!(m.step(x,true,&on).swallow);
        assert!(m.step(x,false,&on).swallow);
        // A disabled, refused or native press cannot become Smooth on repeat.
        for refused in [false,true] {
            let mut m=Machine::default();m.step(LWIN,true,&on);
            if refused {assert_eq!(m.step(x,true,&on).key,Some(Key::SystemTools(event)));m.refuse_discrete(x);}
            else {assert_eq!(m.step(x,true,&ALL),Verdict::default());}
            assert_eq!(m.step(x,true,&on),Verdict::default());
            assert_eq!(m.step(x,false,&on),Verdict::default());
        }
        let mut m=Machine::default();m.step(LWIN,true,&on);m.step(x,true,&on);
        assert!(m.step(x,true,&ALL).swallow);
        assert!(m.step(x,false,&ALL).swallow);
    }
    #[test]
    fn new_discrete_chords_are_opt_in_and_keep_native_modifier_variants() {
        let n=VK_N.0; let v=VK_V.0; let c=VK_LCONTROL.0;
        let note=[(LWIN,true),(n,true),(n,false),(LWIN,false)];
        let mixer=[(LWIN,true),(c,true),(v,true),(v,false),(c,false),(LWIN,false)];
        for on in [ALL,On { win:false,..EXTRA },On { win_alone:true,..EXTRA }] {
            for chord in [&note[..],&mixer[..]] {
                assert!(run(&mut Machine::default(),&on,chord).iter().all(|v|*v==Verdict::default()));
            }
        }
        let a=run(&mut Machine::default(),&EXTRA,&note);
        assert_eq!(a[1],Verdict {swallow:true,mask:true,key:Some(Key::Notifications)});
        assert!(a[2].swallow); assert_eq!(a[3].key,None);
        let a=run(&mut Machine::default(),&EXTRA,&mixer);
        assert_eq!(a[2],Verdict {swallow:true,mask:true,key:Some(Key::Sound)});
        assert!(a[3].swallow); assert_eq!(a[5],Verdict::default());
        for modifier in [VK_LSHIFT.0,VK_LMENU.0,VK_RWIN.0,c] {
            let a=run(&mut Machine::default(),&EXTRA,&[(LWIN,true),(modifier,true),(n,true),(n,false)]);
            assert_eq!(a[2],Verdict::default());
        }
        for modifier in [VK_LSHIFT.0,VK_LMENU.0,VK_RWIN.0] {
            let a=run(&mut Machine::default(),&EXTRA,&[(LWIN,true),(c,true),(modifier,true),(v,true),(v,false)]);
            assert_eq!(a[3],Verdict::default());
        }
        let clip=run(&mut Machine::default(),&EXTRA,&[(LWIN,true),(v,true),(v,false),(LWIN,false)]);
        assert_eq!(clip[1].key,Some(Key::Clips));
    }
    #[test]
    fn new_discrete_target_is_one_shot_across_optout_and_modifier_release() {
        let n=VK_N.0; let v=VK_V.0; let c=VK_LCONTROL.0;
        for (target,modified,key) in [(n,false,Key::Notifications),(v,true,Key::Sound)] {
            let mut m=Machine::default();
            m.step(LWIN,true,&EXTRA);
            if modified {m.step(c,true,&EXTRA);}
            assert_eq!(m.step(target,true,&EXTRA).key,Some(key));
            assert_eq!(m.step(target,true,&ALL),Verdict {swallow:true,..Default::default()});
            if modified {m.step(c,false,&ALL);}
            m.step(LWIN,false,&ALL);
            assert!(m.step(target,true,&ALL).swallow);
            assert!(m.step(target,false,&ALL).swallow);
            assert_eq!(m.step(target,true,&EXTRA),Verdict::default());
            assert_eq!(m.step(target,false,&EXTRA),Verdict::default());
        }
        let mut m=Machine::default();m.step(LWIN,true,&ALL);
        assert_eq!(m.step(n,true,&ALL),Verdict::default());
        assert_eq!(m.step(n,true,&EXTRA),Verdict::default(),"enabling does not take a native repeat");
        assert_eq!(m.step(n,false,&EXTRA),Verdict::default());
    }
    #[test]
    fn refused_new_marker_releases_only_its_exact_native_target() {
        let mut m=Machine::default();let n=VK_N.0;
        m.step(LWIN,true,&EXTRA);
        assert_eq!(m.step(n,true,&EXTRA).key,Some(Key::Notifications));
        m.refuse_discrete(n);
        assert_eq!(m.step(n,true,&EXTRA),Verdict::default());
        assert_eq!(m.step(n,false,&EXTRA),Verdict::default());
        assert_eq!(m.step(LWIN,false,&EXTRA),Verdict::default());
    }
    #[test]
    fn native_mixer_target_never_becomes_clips_on_ctrl_release() {
        let v=VK_V.0;let c=VK_LCONTROL.0;
        for refused in [false,true] {
            let mut m=Machine::default();m.step(LWIN,true,&ALL);m.step(c,true,&ALL);
            let first=m.step(v,true,if refused{&EXTRA}else{&ALL});
            if refused {assert_eq!(first.key,Some(Key::Sound));m.refuse_discrete(v);}
            else {assert_eq!(first,Verdict::default());}
            m.step(c,false,&ALL);
            assert_eq!(m.step(v,true,&ALL),Verdict::default());
            assert_eq!(m.step(v,false,&ALL),Verdict::default());
            assert_eq!(m.step(v,true,&ALL).key,Some(Key::Clips),"a fresh press can still invoke clipboard");
        }
    }
    #[test]
    fn discrete_reconciliation_requires_real_async_proof_not_just_time() {
        let n=VK_N.0; let v=VK_V.0;let c=VK_LCONTROL.0;
        let mut m=Machine::default();
        m.step_at(LWIN,true,&EXTRA,1,false);m.step_at(n,true,&EXTRA,2,false);m.step_at(LWIN,false,&EXTRA,3,false);
        m.reconcile_discrete_target(n,20_000,false);
        assert!(m.step_at(n,true,&EXTRA,20_000,false).swallow,"slow held captured repeat cannot leak");
        m.reconcile_discrete_target(n,21_000,true);
        assert_eq!(m.step_at(n,true,&EXTRA,21_000,false),Verdict::default(),"OS has a real native down");
        assert_eq!(m.step_at(n,false,&EXTRA,21_001,false),Verdict::default());
        let mut m=Machine::default();m.step_at(LWIN,true,&ALL,1,false);m.step_at(c,true,&ALL,2,false);
        m.step_at(v,true,&ALL,3,false);m.reconcile_discrete_target(v,5,true);m.step_at(v,true,&ALL,5,false);
        // Missing native V-up: it was truly async down and now truly up.
        m.reconcile_discrete_target(v,2500,false);
        assert_eq!(m.step_at(v,true,&EXTRA,2500,false).key,Some(Key::Sound));
        let mut m=Machine::default();m.step_at(LWIN,true,&EXTRA,1,false);
        m.reconcile_discrete_target(n,2,true);
        assert_eq!(m.step_at(n,true,&EXTRA,2,false),Verdict::default(),"hook missed initial native target");
        assert_eq!(m.step_at(n,false,&EXTRA,3,false),Verdict::default());
    }
    #[test]
    fn helper_observes_only_the_native_latched_target_until_up() {
        let v=VK_V.0;let c=VK_LCONTROL.0;let n=VK_N.0;
        let mut m=Machine::default();m.step(LWIN,true,&ALL);m.step(c,true,&ALL);
        assert_eq!(m.step(v,true,&ALL),Verdict::default());
        m.step(c,false,&ALL);m.step(LWIN,false,&ALL);
        assert!(m.elevated_relevant(v));assert!(!m.elevated_relevant(n));
        assert_eq!(m.step(v,false,&ALL),Verdict::default());
        assert!(!m.elevated_relevant(v));
        m.step(LWIN,true,&EXTRA);m.step(c,true,&EXTRA);
        assert_eq!(m.step(v,true,&EXTRA).key,Some(Key::Sound));
    }
    #[test]
    fn local_ctrl_escape_requires_exact_eligible_physical_press() {
        let c=VK_LCONTROL.0;let esc=VK_ESCAPE.0;
        let on=On {ctrl_escape:Some((42,10)),..EXTRA};
        let mut m=Machine::default();m.step(c,true,&on);
        assert_eq!(m.step(esc,true,&on),Verdict{swallow:true,mask:false,key:Some(Key::CtrlEsc(42,10))});
        // Changing policy and modifiers never changes the consumed Esc
        // into the native Start fallback halfway through this target press.
        m.step(c,false,&ALL);
        assert_eq!(m.step(esc,true,&ALL),Verdict{swallow:true,..Default::default()});
        assert_eq!(m.step(esc,false,&ALL),Verdict{swallow:true,..Default::default()});
        m.step(c,true,&ALL);
        assert_eq!(m.step(esc,true,&ALL),Verdict::default());
        assert_eq!(m.step(esc,true,&on),Verdict::default(),"no repeat takeover on reenable");
        assert_eq!(m.step(esc,false,&on),Verdict::default());
        assert_eq!(m.step(esc,true,&on).key,Some(Key::CtrlEsc(42,10)));
        for off in [ALL,On{win:false,..on},On{win_alone:true,..on},On{ctrl_escape:Some((0,10)),..on}] {
            let a=run(&mut Machine::default(),&off,&[(c,true),(esc,true),(esc,false)]);
            assert!(a.iter().all(|v|*v==Verdict::default()));
        }
        for modifier in [VK_LSHIFT.0,VK_LMENU.0,VK_LWIN.0,VK_RWIN.0] {
            let a=run(&mut Machine::default(),&on,&[(c,true),(modifier,true),(esc,true),(esc,false)]);
            assert_eq!(a[2],Verdict::default());assert_eq!(a[3],Verdict::default());
        }
        let mut m=Machine::default();m.step(c,true,&on);
        assert_eq!(m.step_at(esc,true,&on,1,true),Verdict::default(),"synthetic Ctrl+Esc stays native");
        assert_eq!(m.step_at(esc,false,&on,2,true),Verdict::default());
        let mut m=Machine::default();
        m.agree(esc,Held{win:true,ctrl:true,..no_modifiers()});
        assert_eq!(m.step(esc,true,&on),Verdict::default(),"Win held before hook start must not be captured");
    }
    #[test]
    fn local_ctrl_escape_revoked_before_initial_dispatch_remains_native() {
        let c=VK_LCONTROL.0;let esc=VK_ESCAPE.0;let on=On{ctrl_escape:Some((42,10)),..EXTRA};
        let mut m=Machine::default();m.step(c,true,&on);
        assert_eq!(m.step(esc,true,&on).key,Some(Key::CtrlEsc(42,10)));
        // Hook hasn't returned a swallowed initial Esc yet; the editor
        // published its manual-fallback revocation during origin proof.
        m.refuse_discrete(esc);
        assert_eq!(m.step(esc,true,&on),Verdict::default());
        assert_eq!(m.step(esc,false,&on),Verdict::default());
        assert_eq!(m.step(esc,true,&ALL),Verdict::default());
        assert_eq!(m.step(esc,false,&ALL),Verdict::default());
    }
    #[test]
    fn fullscreen_games_keep_combinations_but_bare_win_opens_smooth() {
        let game = On { win: true, win_alone: true, alt_tab: false, volume: false, clips: false, ..ALL };
        let mut m = Machine::default();
        let combination = run(&mut m, &game, &[(LWIN, true), (b'1' as u16, true), (b'1' as u16, false), (LWIN, false)]);
        assert!(combination.iter().all(|v| !v.mask && !v.swallow && v.key.is_none()));
        let bare = run(&mut m, &game, &[(LWIN, true), (LWIN, false)]);
        assert_eq!(bare[1], Verdict { swallow: false, mask: true, key: Some(Key::Win) });
    }
    #[test]
    fn win_alone_opens_start_and_hides_it_from_windows() {
        let v = run(&mut Machine::default(), &ALL, &[(LWIN, true), (LWIN, true), (LWIN, false)]);
        assert_eq!(v[2], Verdict { swallow: false, mask: true, key: Some(Key::Win) });
        assert!(v.iter().all(|v| !v.swallow));
    }
    #[test]
    fn masked_release_is_one_ordered_batch_or_fails_open() {
        for k in [VK_LWIN, VK_RWIN] {
            let batch = masked_win_up(k);
            for (i, (key, flags)) in [(NOTHING, KEYBD_EVENT_FLAGS(0)), (NOTHING, KEYEVENTF_KEYUP), (k, KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY)].into_iter().enumerate() {
                assert_eq!(batch[i].r#type, INPUT_KEYBOARD);
                let input = unsafe { batch[i].Anonymous.ki };
                assert_eq!((input.wVk, input.dwFlags, input.dwExtraInfo), (key, flags, OURS));
            }
            for n in 0..=3 {
                let mut v = Verdict { key: Some(Key::Win), mask: true, ..Default::default() };
                apply_win_mask(&mut v, n);
                assert_eq!((v.swallow, v.key), (n == 3, (n == 3).then_some(Key::Win)));
            }
        }
    }
    #[test]
    fn elevated_hook_tracks_only_modifiers_and_active_win_gestures() {
        let mut m = Machine::default();
        assert!(!m.elevated_relevant(VK_W.0));
        assert!(!m.elevated_relevant(VK_RETURN.0));
        assert!(m.elevated_relevant(VK_LCONTROL.0));
        assert!(m.elevated_relevant(LWIN));
        m.step(LWIN, true, &ALL);
        assert!(m.elevated_relevant(VK_E.0), "must pass real native Win chords correctly");
        let v = m.step(VK_2.0, true, &ALL);
        assert!(v.swallow);
        m.step(LWIN, false, &ALL);
        assert!(m.elevated_relevant(VK_2.0), "consume the matching release of our swallowed chord");
        m.step(VK_2.0, false, &ALL);
        assert!(!m.elevated_relevant(VK_2.0));
    }

    #[test]
    fn a_new_physical_win_clears_a_release_hidden_by_the_other_hook() {
        let mut m = Machine::default();
        let off = On { win: false, ..ALL };
        m.step(LWIN, true, &off);
        // The elevated owner swallowed the real release; tagged replacement input bypassed us.
        m.new_physical_win(VK_LWIN, false, false, 1, &ALL);
        assert_eq!(m.step(LWIN, true, &ALL), Verdict::default());
        let v = m.step(LWIN, false, &ALL);
        assert_eq!(v.key, Some(Key::Win));
        assert!(v.mask);
        m.step(LWIN, true, &ALL);
        m.new_physical_win(VK_LWIN, true, false, 2, &ALL); // actual repeat, not a new tap
        assert_eq!(m.step(LWIN, true, &ALL), Verdict::default());
        assert_eq!(m.step(LWIN, false, &ALL).key, Some(Key::Win));
    }
    #[test]
    fn rapid_fullscreen_taps_and_mixed_shortcuts_keep_their_destination() {
        let game = On { win_alone: true, alt_tab: false, volume: false, clips: false, ..ALL };
        let mut m = Machine::default();
        for k in [LWIN, VK_RWIN.0].into_iter().cycle().take(64) {
            assert_eq!(m.step(k, true, &game), Verdict::default());
            assert_eq!(m.step(k, true, &game), Verdict::default(), "held Win never toggles Start");
            let mut v = m.step(k, false, &game);
            assert!(v.mask);
            apply_win_mask(&mut v, 3);
            assert_eq!((v.key, v.swallow), (Some(Key::Win), true));
            for chord in [VK_E.0, VK_R.0, VK_L.0, VK_TAB.0] {
                assert!(run(&mut m, &game, &[(k, true), (chord, true), (chord, false), (k, false)]).iter().all(|v| *v == Verdict::default()));
            }
        }
    }
    #[test]
    fn both_win_keys_and_modifier_only_gestures_are_not_bare_taps() {
        const RWIN: u16 = VK_RWIN.0;
        const SHIFT: u16 = VK_LSHIFT.0;
        for keys in [
            [(LWIN, true), (RWIN, true), (LWIN, false), (RWIN, false)],
            [(LWIN, true), (RWIN, true), (RWIN, false), (LWIN, false)],
            [(LWIN, true), (SHIFT, true), (SHIFT, false), (LWIN, false)],
            [(SHIFT, true), (RWIN, true), (SHIFT, false), (RWIN, false)],
        ] {
            let v = run(&mut Machine::default(), &ALL, &keys);
            assert!(v.iter().all(|v| v.key.is_none()));
            assert!(v.last().unwrap().mask);
        }
        let v = run(&mut Machine::default(), &ALL, &[(LWIN, true), (SHIFT, true), (VK_2.0, true), (VK_2.0, false), (LWIN, false)]);
        assert_eq!(v[2].key, Some(Key::App(1, true)));
        assert!(v[4].mask && v[4].key.is_none());
    }
    #[test]
    fn native_ctrl_esc_and_unpaired_or_reconfigured_win_release_stay_native() {
        let off = On { win: false, ..ALL };
        let mut m = Machine::default();
        assert_eq!(m.step(LWIN, false, &ALL), Verdict::default());
        m.step(LWIN, true, &off);
        assert_eq!(m.step(LWIN, false, &ALL), Verdict::default());
        m.step(LWIN, true, &ALL);
        assert_eq!(m.step(LWIN, false, &off), Verdict::default());
        for shift in [false, true] {
            let ctrl = VK_LCONTROL.0;
            let mut m = Machine::default();
            let mut seq = vec![(ctrl, true)];
            if shift { seq.push((VK_LSHIFT.0, true)); }
            seq.extend([(VK_ESCAPE.0, true), (VK_ESCAPE.0, false), (ctrl, false)]);
            assert!(run(&mut m, &ALL, &seq).iter().all(|v| *v == Verdict::default()));
        }
    }
    #[test]
    fn desktop_button_uses_fixed_windows_d_and_only_cleans_partial_releases() {
        let tuple = |v: &INPUT| unsafe {
            let k = v.Anonymous.ki;
            (k.wVk, k.dwFlags, k.dwExtraInfo)
        };
        assert_eq!(native_desktop_chord().iter().map(tuple).collect::<Vec<_>>(), [
            (VK_LWIN, KEYEVENTF_EXTENDEDKEY, OURS), (VK_D, Default::default(), OURS),
            (VK_D, KEYEVENTF_KEYUP, OURS), (VK_LWIN, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP, OURS),
        ]);
        assert!(native_desktop_cleanup(0).is_empty());
        assert!(native_desktop_cleanup(4).is_empty());
        assert_eq!(native_desktop_cleanup(1).iter().map(tuple).collect::<Vec<_>>(), masked_win_up(VK_LWIN).iter().map(tuple).collect::<Vec<_>>());
        assert_eq!(native_desktop_cleanup(2).iter().map(tuple).collect::<Vec<_>>(), [
            tuple(&press(VK_D, true)), tuple(&press(VK_LWIN, true)),
        ]);
        assert_eq!(native_desktop_cleanup(3).iter().map(tuple).collect::<Vec<_>>(), [tuple(&press(VK_LWIN, true))]);
        for sent in 0..=4 {
            for accepted in 0..=4 {
                assert!(desktop_cleanup_remaining(sent, accepted).iter().all(|v| {
                    let (_, flags, tag) = tuple(v);
                    flags.contains(KEYEVENTF_KEYUP) && tag == OURS
                }));
            }
        }
        assert_eq!(desktop_cleanup_remaining(1, 1).iter().map(tuple).collect::<Vec<_>>(), [
            tuple(&press(NOTHING, true)), tuple(&press(VK_LWIN, true)),
        ]);
    }

    #[test]
    fn native_start_button_is_ctrl_escape_and_partial_input_only_releases_keys() {
        let tuple = |k: &INPUT| unsafe {
            let k = k.Anonymous.ki;
            (k.wVk, k.dwFlags & KEYEVENTF_KEYUP != Default::default(), k.dwExtraInfo)
        };
        assert_eq!(native_start_chord().iter().map(tuple).collect::<Vec<_>>(),
            [(VK_LCONTROL, false, OURS), (VK_ESCAPE, false, OURS),
             (VK_ESCAPE, true, OURS), (VK_LCONTROL, true, OURS)]);
        assert!(native_start_cleanup(0).is_empty());
        assert!(native_start_cleanup(4).is_empty());
        assert_eq!(native_start_cleanup(1).iter().map(tuple).collect::<Vec<_>>(), [(VK_LCONTROL, true, OURS)]);
        assert_eq!(native_start_cleanup(2).iter().map(tuple).collect::<Vec<_>>(), [(VK_ESCAPE, true, OURS), (VK_LCONTROL, true, OURS)]);
        assert_eq!(native_start_cleanup(3).iter().map(tuple).collect::<Vec<_>>(), [(VK_LCONTROL, true, OURS)]);
    }

    #[test]
    fn windows_shortcuts_stay_with_windows() {
        // Win+E, Win+Shift+S
        for keys in [&[(LWIN, true), (0x45, true), (0x45, false), (LWIN, false)][..], &[(LWIN, true), (VK_LSHIFT.0, true), (0x53, true), (0x53, false), (VK_LSHIFT.0, false), (LWIN, false)]] {
            assert!(run(&mut Machine::default(), &ALL, keys).iter().all(|v| *v == Verdict::default()));
        }
    }
    #[test]
    fn numbered_apps() {
        let v = run(&mut Machine::default(), &ALL, &[(LWIN, true), (0x33, true), (0x33, true), (0x33, false), (LWIN, false)]);
        assert_eq!(v[1], Verdict { swallow: true, mask: true, key: Some(Key::App(2, false)) });
        assert_eq!(v[2], Verdict { swallow: true, ..Default::default() }, "holding the key does not repeat");
        assert_eq!(v[4], Verdict { swallow: false, mask: true, key: None }, "start must not open afterwards");
    }
    #[test]
    fn what_was_copied() {
        const V: u16 = 0x56;
        let press = [(LWIN, true), (V, true), (V, true), (V, false), (LWIN, false)];
        // With and without the Windows key itself; neither opens the Start menu of Windows afterwards.
        for on in [ALL, On { win: false, ..ALL }] {
            let v = run(&mut Machine::default(), &on, &press);
            assert_eq!(v[1], Verdict { swallow: true, mask: true, key: Some(Key::Clips) });
            assert_eq!((v[2].key, v[2].swallow, v[3].swallow), (None, true, true));
            assert_eq!(v[4], Verdict { swallow: false, mask: true, key: None });
        }
        // Otherwise the list of Windows opens, and Win+Shift+V is somebody else's.
        for (on, keys) in [(On { clips: false, ..ALL }, &press[..]), (ALL, &[(LWIN, true), (VK_LSHIFT.0, true), (V, true), (V, false)])] {
            assert!(run(&mut Machine::default(), &on, keys).iter().all(|v| *v == Verdict::default()));
        }
        // Nothing else is touched when only this is on.
        let v = run(&mut Machine::default(), &On { win: false, ..ALL }, &[(LWIN, true), (0x33, true), (0x33, false), (LWIN, false)]);
        assert!(v.iter().all(|v| *v == Verdict::default()));
    }
    #[test]
    fn alt_tab() {
        let mut m = Machine::default();
        let v = run(&mut m, &ALL, &[(ALT, true), (TAB, true)]);
        assert_eq!(v[1].key, Some(Key::Switch(0, false)));
        let on = On { switching: 1, ..ALL };
        let v = run(&mut m, &on, &[(TAB, false), (0x31, true), (ALT, false)]);
        assert_eq!(v[1], Verdict { swallow: true, mask: false, key: Some(Key::SwitchKey(1, 0x31)) });
        assert_eq!(v[2], Verdict { swallow: false, mask: true, key: Some(Key::SwitchDone(1)) });
    }
    /// Simulate the real hook entry with all asynchronous states zero, as
    /// documented when UIPI blocks access to the elevated foreground.
    fn zero_async(m:&mut Machine,v:u16,down:bool,context:bool,on:&On)->Verdict {
        let (alt,restarted)=m.agree_event(v,no_modifiers(),10,down,true,context);
        if !restarted && !alt && (down||alt_side(VIRTUAL_KEY(v)).is_none()){m.missed_alt_release();}
        m.step_at(v,down,on,10,false)
    }
    #[test]
    fn elevated_zero_async_repeated_tab_and_second_real_chord_keep_exact_capture() {
        let mut m=Machine::default();
        let capture=smooth_core::switch_capture::SwitchCapture::new();
        zero_async(&mut m,ALT,true,false,&ALL);
        assert_eq!(zero_async(&mut m,TAB,true,true,&ALL),Verdict{swallow:true,mask:false,key:Some(Key::Switch(0,false))});
        let a=capture.start(0).unwrap();
        let on_a=On{switching:a,..ALL};
        assert_eq!(zero_async(&mut m,TAB,true,true,&on_a).key,Some(Key::Switch(a,false)));
        assert!(zero_async(&mut m,TAB,false,true,&on_a).swallow);
        assert_eq!(zero_async(&mut m,TAB,true,true,&on_a).key,Some(Key::Switch(a,false)));
        assert!(zero_async(&mut m,TAB,false,true,&on_a).swallow);
        assert_eq!(zero_async(&mut m,ALT,false,false,&on_a).key,Some(Key::SwitchDone(a)));
        assert!(capture.release(a));
        zero_async(&mut m,ALT,true,false,&ALL);
        assert_eq!(zero_async(&mut m,TAB,true,true,&ALL).key,Some(Key::Switch(0,false)));
        let b=capture.start(0).unwrap(); assert!(b>a);
        let on_b=On{switching:b,..ALL};
        assert_eq!(zero_async(&mut m,ALT,false,false,&on_b).key,Some(Key::SwitchDone(b)));
        assert!(zero_async(&mut m,TAB,true,false,&ALL).swallow,"still-held Tab cannot leak after Alt-up");
        assert!(zero_async(&mut m,TAB,false,false,&ALL).swallow);
        assert!(capture.release(b));
    }
    #[test]
    fn elevated_context_alone_captures_alt_held_before_hook_and_dual_alt_shift_remain_physical() {
        let mut m=Machine::default();
        assert_eq!(zero_async(&mut m,TAB,true,true,&ALL).key,Some(Key::Switch(0,false)));
        let on=On{switching:12,..ALL};
        assert_eq!(zero_async(&mut m,ALT,false,false,&on).key,Some(Key::SwitchDone(12)));
        zero_async(&mut m,TAB,false,false,&ALL);
        let mut m=Machine::default();
        zero_async(&mut m,VK_LSHIFT.0,true,false,&ALL);
        zero_async(&mut m,ALT,true,false,&ALL);
        zero_async(&mut m,VK_RMENU.0,true,true,&ALL);
        assert_eq!(zero_async(&mut m,TAB,true,true,&ALL).key,Some(Key::Switch(0,true)));
        assert!(zero_async(&mut m,TAB,false,true,&on).swallow);
        assert_eq!(zero_async(&mut m,ALT,false,true,&on),Verdict::default());
        assert!(m.alt);
        zero_async(&mut m,VK_LSHIFT.0,false,true,&on);
        assert_eq!(zero_async(&mut m,TAB,true,true,&on).key,Some(Key::Switch(12,false)));
        assert!(zero_async(&mut m,TAB,false,true,&on).swallow);
        assert_eq!(zero_async(&mut m,VK_RMENU.0,false,false,&on).key,Some(Key::SwitchDone(12)));
    }
    fn sampled_alt_tab(m:&mut Machine,now:u32,on:&On,shift:bool)->Option<Key>{
        let held=||Held{alt:true,l_alt:true,shift,..no_modifiers()};
        let _=m.agree_event(TAB,held(),now,true,true,true);
        let key=m.step_at(TAB,true,on,now,false).key;
        let _=m.agree_event(TAB,held(),now,false,true,true);
        m.step_at(TAB,false,on,now,false);
        key
    }
    #[test]
    fn alt_shift_tab_accepts_a_late_sample_then_retires_an_unproved_press(){
        let mut m=Machine::default();
        m.step_at(ALT,true,&ALL,0,false);
        let active=On{switching:7,..ALL};
        assert_eq!(sampled_alt_tab(&mut m,1,&ALL,true),Some(Key::Switch(0,true)), "Shift already held at install");
        assert_eq!(sampled_alt_tab(&mut m,2,&active,false),Some(Key::Switch(7,false)));
        // Acknowledge neither the physical press nor its release; the
        // physical down survives only a bounded readable negative.
        m.step_at(VK_LSHIFT.0,true,&active,u32::MAX-10,false);
        assert_eq!(sampled_alt_tab(&mut m,10,&active,false),Some(Key::Switch(7,true)));
        assert_eq!(sampled_alt_tab(&mut m,1989,&active,false),Some(Key::Switch(7,false)));
        assert_eq!(zero_async(&mut m,TAB,true,true,&active).key,Some(Key::Switch(7,false)), "does not leak into a denied sample");
    }
    #[test]
    fn shift_acknowledgement_and_each_physical_side_reconcile_independently(){
        let mut m=Machine::default();
        m.step_at(ALT,true,&ALL,0,false);
        m.step_at(VK_LSHIFT.0,true,&ALL,1,false);
        assert_eq!(sampled_alt_tab(&mut m,2,&ALL,true),Some(Key::Switch(0,true)));
        let active=On{switching:7,..ALL};
        assert_eq!(sampled_alt_tab(&mut m,3,&active,false),Some(Key::Switch(7,false)), "an acknowledged press has no grace after missed release");
        m.step_at(VK_LSHIFT.0,true,&active,4,false);
        m.step_at(VK_RSHIFT.0,true,&active,5,false);
        m.step_at(VK_RSHIFT.0,false,&active,6,false);
        assert!(m.shift, "the other physical side still holds");
        assert_eq!(sampled_alt_tab(&mut m,7,&active,false),Some(Key::Switch(7,true)));
        m.step_at(VK_LSHIFT.0,false,&active,8,false);
        assert_eq!(sampled_alt_tab(&mut m,9,&active,false),Some(Key::Switch(7,false)));
    }
    #[test]
    fn alt_tab_initial_native_or_captured_route_does_not_change_mid_gesture() {
        let off=On{alt_tab:false,..ALL};
        let mut m=Machine::default();
        zero_async(&mut m,ALT,true,false,&off);
        assert_eq!(zero_async(&mut m,TAB,true,true,&off),Verdict::default());
        assert_eq!(zero_async(&mut m,TAB,true,true,&ALL),Verdict::default());
        assert_eq!(zero_async(&mut m,TAB,false,true,&ALL),Verdict::default());
        assert_eq!(zero_async(&mut m,TAB,true,true,&ALL),Verdict::default());
        zero_async(&mut m,TAB,false,true,&ALL);
        assert_eq!(zero_async(&mut m,ALT,false,false,&ALL),Verdict::default());
        zero_async(&mut m,ALT,true,false,&ALL);
        assert_eq!(zero_async(&mut m,TAB,true,true,&ALL).key,Some(Key::Switch(0,false)));
        let on=On{switching:7,..ALL};
        assert_eq!(zero_async(&mut m,TAB,true,true,&off),Verdict{swallow:true,..Default::default()});
        assert!(zero_async(&mut m,TAB,false,true,&off).swallow);
        assert_eq!(zero_async(&mut m,TAB,true,true,&ALL),Verdict{swallow:true,..Default::default()});
        assert!(zero_async(&mut m,TAB,false,true,&ALL).swallow);
        assert_eq!(zero_async(&mut m,ALT,false,false,&on).key,Some(Key::SwitchDone(7)));
    }
    #[test]
    fn context_absence_proves_missed_release_and_injected_flag_does_not_prove_alt() {
        let mut m=Machine::default();
        zero_async(&mut m,ALT,true,false,&ALL);
        zero_async(&mut m,TAB,true,true,&ALL);
        zero_async(&mut m,TAB,false,true,&ALL);
        let on=On{switching:4,..ALL};
        assert_eq!(zero_async(&mut m,0x41,true,false,&on),Verdict::default());
        assert!(!m.alt && !m.alt_kept && m.alt_route==AltRoute::Idle);
        zero_async(&mut m,ALT,true,false,&ALL);
        assert_eq!(zero_async(&mut m,TAB,true,true,&ALL).key,Some(Key::Switch(0,false)));
        let mut m=Machine::default();
        assert_eq!(m.agree_event(TAB,no_modifiers(),10,true,false,true),(false,false));
        assert_eq!(m.step_at(TAB,true,&ALL,10,true),Verdict::default());
        let mut m=Machine::default();
        assert_eq!(zero_async(&mut m,TAB,true,false,&ALL),Verdict::default());
    }

    #[test]
    fn missing_same_side_release_then_real_new_down_retires_old_without_selection() {
        let mut m=Machine::default();
        let capture=smooth_core::switch_capture::SwitchCapture::new();
        zero_async(&mut m,ALT,true,false,&ALL);
        assert_eq!(zero_async(&mut m,TAB,true,true,&ALL).key,Some(Key::Switch(0,false)));
        let a=capture.start(0).unwrap();
        let on_a=On{switching:a,..ALL};
        zero_async(&mut m,TAB,false,true,&on_a);
        // No intervening ordinary event or Alt-up; new same-side physical
        // Alt-down has no previous Alt context. A held repeat does have it.
        assert_eq!(m.agree_event(ALT,no_modifiers(),11,true,true,true),(true,false));
        m.step_at(ALT,true,&on_a,11,false);
        assert_eq!(m.agree_event(ALT,no_modifiers(),12,true,true,false),(false,true));
        capture.dismiss_through(a);
        assert!(!capture.eligible(a));
        assert_eq!(m.step_at(ALT,true,&ALL,12,false),Verdict::default());
        assert_eq!(zero_async(&mut m,TAB,true,true,&ALL).key,Some(Key::Switch(0,false)));
        let b=capture.start(0).unwrap();assert!(b>a);
        // A second physically observed Alt side is never retired by a
        // zero sample on a down event for the first.
        let mut dual=Machine::default();
        zero_async(&mut dual,ALT,true,false,&ALL);
        zero_async(&mut dual,VK_RMENU.0,true,true,&ALL);
        assert_eq!(dual.agree_event(ALT,no_modifiers(),10,true,true,false),(true,false));
        // Same missed release, but the next real chord uses the other Alt.
        let mut opposite=Machine::default();
        zero_async(&mut opposite,ALT,true,false,&ALL);
        zero_async(&mut opposite,TAB,true,true,&ALL);
        zero_async(&mut opposite,TAB,false,true,&on_a);
        assert_eq!(opposite.agree_event(VK_RMENU.0,no_modifiers(),10,true,true,false),(false,true));
        assert_eq!(opposite.step_at(VK_RMENU.0,true,&ALL,10,false),Verdict::default());
        assert_eq!(zero_async(&mut opposite,TAB,true,true,&ALL).key,Some(Key::Switch(0,false)));
        let on_new=On{switching:19,..ALL};
        assert_eq!(zero_async(&mut opposite,VK_RMENU.0,false,false,&on_new).key,Some(Key::SwitchDone(19)));
    }
    #[test]
    fn injected_alt_events_do_not_borrow_or_finish_physical_context() {
        let mut m=Machine::default();
        zero_async(&mut m,ALT,true,false,&ALL);
        assert!(m.ignore_injected_alt_context(TAB,true));
        assert!(m.ignore_injected_alt_context(ALT,true));
        assert!(!m.ignore_injected_alt_context(LWIN,true),"preserve the existing Win replay path");
        assert_eq!(zero_async(&mut m,TAB,true,true,&ALL).key,Some(Key::Switch(0,false)));
        let on=On{switching:3,..ALL};
        // Context-only capture when hook starts after physical Alt-down.
        let mut context=Machine::default();
        zero_async(&mut context,TAB,true,true,&ALL);
        assert!(context.ignore_injected_alt_context(0x41,true));
        assert!(context.ignore_injected_alt_context(ALT,true));
        assert_eq!(zero_async(&mut m,ALT,false,false,&on).key,Some(Key::SwitchDone(3)));
    }
    #[test]
    fn refused_initial_capture_passes_native_repeat_and_release_without_mask() {
        let mut m=Machine::default();
        zero_async(&mut m,ALT,true,false,&ALL);
        assert_eq!(zero_async(&mut m,TAB,true,true,&ALL).key,Some(Key::Switch(0,false)));
        m.refuse_initial_switch(); // capture failed before the actual down was consumed
        assert_eq!(zero_async(&mut m,TAB,true,true,&ALL),Verdict::default());
        assert_eq!(zero_async(&mut m,TAB,false,true,&ALL),Verdict::default());
        assert_eq!(zero_async(&mut m,ALT,false,false,&ALL),Verdict::default());
    }

    #[test]
    fn both_physical_alt_keys_finish_on_last_release_only() {
        let mut m = Machine::default();
        let on = On { switching: 17, ..ALL };
        run(&mut m, &ALL, &[(ALT, true), (TAB, true), (TAB, false)]);
        m.step(VK_RMENU.0, true, &on);
        assert_eq!(m.step(ALT, false, &on), Verdict::default());
        assert!(m.alt);
        assert_eq!(m.step(VK_RMENU.0, false, &on), Verdict { swallow: false, mask: true, key: Some(Key::SwitchDone(17)) });
        // Other physical Alt held before the hook installed must be sampled too.
        let mut m = Machine::default();
        m.agree(ALT, Held { win: false, alt: true, l_alt: true, r_alt: true, shift: false, ctrl: false });
        m.step(ALT, false, &on);
        assert!(m.alt);
    }
    #[test]
    fn rapid_switcher_release_events_are_tagged_with_their_exact_capture() {
        let mut m=Machine::default();
        let capture=smooth_core::switch_capture::SwitchCapture::new();
        m.step(ALT,true,&ALL);
        assert_eq!(m.step(TAB,true,&ALL).key,Some(Key::Switch(0,false)));
        let a=capture.start(0).unwrap(); let on_a=On{switching:a,..ALL};
        m.step(TAB,false,&on_a);
        assert_eq!(m.step(ALT,false,&on_a).key,Some(Key::SwitchDone(a)));
        assert!(capture.release(a)); // physical A completion, not yet consumed by UI
        m.step(ALT,true,&ALL);
        assert_eq!(m.step(TAB,true,&ALL).key,Some(Key::Switch(0,false)));
        let b=capture.start(0).unwrap(); let on_b=On{switching:b,..ALL};
        m.step(TAB,false,&on_b);
        capture.dismiss_through(a); // old UI completion must not clear B
        assert_eq!(capture.active(),b);
        assert_eq!(m.step(ALT,false,&on_b).key,Some(Key::SwitchDone(b)));
        assert!(capture.release(b));
    }
    #[test]
    fn releases_follow_their_presses() {
        const CTRL: u16 = VK_LCONTROL.0;
        const W: u16 = 0x57;
        let mut m = Machine::default();
        // AltGr is Ctrl and Alt together; W was held before.
        run(&mut m, &ALL, &[(W, true), (CTRL, true), (VK_RMENU.0, true), (TAB, true)]);
        let on = On { switching: 1, ..ALL };
        let v = run(&mut m, &on, &[(W, true), (W, false), (CTRL, false), (TAB, false), (0x31, true), (VK_RMENU.0, false)]);
        assert!(v[0].swallow, "repeats belong to the switcher");
        assert!(!v[1].swallow && !v[2].swallow, "Windows saw these go down");
        assert!(v[3].swallow, "and this one it did not");
        assert!(run(&mut m, &ALL, &[(0x31, false)])[0].swallow, "even when the switcher is gone");
        // Win+3, and Win is let go first: what repeats now is typed.
        let v = run(&mut m, &ALL, &[(LWIN, true), (0x33, true), (LWIN, false), (0x33, true), (0x33, false)]);
        assert!(v[1].swallow && !v[3].swallow && !v[4].swallow);
    }
    #[test]
    fn a_release_that_never_came() {
        let mut m = Machine::default();
        // Win+L; Win is let go on the lock screen.
        run(&mut m, &ALL, &[(LWIN, true), (0x4C, true)]);
        m.agree(0x41, Held { win: false, alt: false, l_alt: false, r_alt: false, shift: false, ctrl: false });
        assert_eq!(m.step(0x41, true, &ALL), Verdict::default(), "just the letter a");
    }
    fn no_modifiers() -> Held { Held { win: false, alt: false, l_alt: false, r_alt: false, shift: false, ctrl: false } }

    #[test]
    fn deferred_real_win_uses_early_marker_and_ignores_injected_replay() {
        let mut m = Machine::default();
        let v = VK_V.0;
        assert_eq!(m.step_at(LWIN, true, &ALL, 100, false), Verdict::default());
        m.agree_at(v, no_modifiers(), 200);
        assert_eq!(m.step_at(v, true, &ALL, 200, false), Verdict { swallow: true, mask: true, key: Some(Key::Clips) });
        assert_eq!(m.step_at(v, true, &ALL, 210, false), Verdict { swallow: true, ..Default::default() });
        assert_eq!(m.step_at(LWIN, true, &ALL, 220, true), Verdict::default());
        assert_eq!(m.step_at(LWIN, false, &ALL, 230, true), Verdict::default());
        m.agree_at(v, no_modifiers(), 240);
        assert!(m.step_at(v, false, &ALL, 240, false).swallow);
        assert_eq!(m.step_at(LWIN, false, &ALL, 250, false), Verdict { mask: true, ..Default::default() });
        assert_eq!(m.step_at(v, true, &ALL, 260, false), Verdict::default());
        // A genuine independent injected Win in the medium hook still
        // follows the old policy after the physical press has finished.
        m.step_at(LWIN, true, &ALL, 300, true);
        assert_eq!(m.step_at(LWIN, false, &ALL, 310, true).key, Some(Key::Win));
    }

    #[test]
    fn native_chord_and_expired_or_observed_lost_win_leave_typing_native() {
        let mut m = Machine::default();
        m.step_at(LWIN, true, &ALL, 100, false);
        m.agree_at(VK_E.0, no_modifiers(), 200);
        assert_eq!(m.step_at(VK_E.0, true, &ALL, 200, false), Verdict::default());
        // Even if Windows has not seen the replay before the native letter
        // is released, it cannot turn that replay into a new Smooth Start.
        m.agree_at(VK_E.0, no_modifiers(), 250);
        assert_eq!(m.step_at(VK_E.0, false, &ALL, 250, false), Verdict::default());
        assert_eq!(m.step_at(LWIN, true, &ALL, 260, true), Verdict::default());
        assert_eq!(m.step_at(LWIN, false, &ALL, 270, true), Verdict::default());
        assert_eq!(m.step_at(LWIN, false, &ALL, 280, false), Verdict::default());
        // An unobserved physical modifier has a strict wrapping clock bound.
        m.step_at(LWIN, true, &ALL, u32::MAX - 100, false);
        m.agree_at(VK_V.0, no_modifiers(), 2000);
        assert_eq!(m.step_at(VK_V.0, true, &ALL, 2000, false), Verdict::default());
        assert_eq!(m.step_at(LWIN, false, &ALL, 2010, false), Verdict::default());
        m.step_at(LWIN, true, &ALL, 3000, false);
        m.agree_at(VK_E.0, Held { win: true, ..no_modifiers() }, 3001);
        m.agree_at(VK_V.0, no_modifiers(), 3002);
        assert_eq!(m.step_at(VK_V.0, true, &ALL, 3002, false), Verdict::default());
    }

    #[test]
    fn independent_injected_win_after_observed_lost_release_is_not_replay_forever() {
        let observed = || {
            let mut m = Machine::default();
            m.step_at(LWIN, true, &ALL, 100, false);
            m.agree_at(VK_W.0, Held { win: true, ..no_modifiers() }, 110);
            m.step_at(VK_W.0, false, &ALL, 110, false);
            assert!(m.win && m.win_async && m.win_by_hand);
            m
        };
        // If a real modifier is still held, even an old injected down/up is
        // only replay; the actual physical up retains the original action.
        let mut held = observed();
        held.reconcile_injected_win_down(2500, true);
        assert_eq!(held.step_at(LWIN, true, &ALL, 2500, true), Verdict::default());
        assert_eq!(held.step_at(LWIN, false, &ALL, 2510, true), Verdict::default());
        assert_eq!(held.step_at(LWIN, false, &ALL, 2520, false).key, Some(Key::Win));
        // An early injected replay with the async state temporarily clear
        // cannot cancel the current physical tap either.
        let mut soon = observed();
        soon.reconcile_injected_win_down(200, false);
        assert_eq!(soon.step_at(LWIN, true, &ALL, 200, true), Verdict::default());
        assert_eq!(soon.step_at(LWIN, false, &ALL, 210, true), Verdict::default());
        assert_eq!(soon.step_at(LWIN, false, &ALL, 220, false).key, Some(Key::Win));
        // No non-Win arrived to reconcile the old observed lost release.
        // A later independent synthetic press can now follow the medium
        // hook's ordinary policy; it must not inherit the stale gesture.
        let mut lost = observed();
        lost.reconcile_injected_win_down(2500, false);
        assert_eq!(lost.step_at(LWIN, true, &ALL, 2500, true), Verdict::default());
        assert_eq!(lost.step_at(LWIN, false, &ALL, 2510, true), Verdict { mask: true, key: Some(Key::Win), swallow: false });
    }

    #[test]
    fn deferred_repeat_and_other_physical_win_are_not_new_bare_gestures() {
        let mut m = Machine::default();
        m.new_physical_win(VK_LWIN, false, false, 100, &ALL);
        m.step_at(LWIN, true, &ALL, 100, false);
        m.new_physical_win(VK_LWIN, false, false, 120, &ALL);
        assert_eq!(m.step_at(LWIN, true, &ALL, 120, false), Verdict::default());
        m.new_physical_win(VK_RWIN, false, false, 150, &ALL);
        m.step_at(VK_RWIN.0, true, &ALL, 150, false);
        assert_eq!(m.step_at(LWIN, false, &ALL, 180, false), Verdict::default());
        assert_eq!(m.step_at(VK_RWIN.0, false, &ALL, 200, false), Verdict { mask: true, ..Default::default() });
    }

    #[test]
    fn everything_off_changes_nothing() {
        let off = On { win: false, win_alone: false, alt_tab: false, volume: false, clips: false, ..ALL };
        let v = run(&mut Machine::default(), &off, &[(LWIN, true), (0x31, true), (0x56, true), (LWIN, false), (ALT, true), (TAB, true), (ALT, false), (VK_VOLUME_UP.0, true)]);
        assert!(v.iter().all(|v| *v == Verdict::default()));
    }
}
