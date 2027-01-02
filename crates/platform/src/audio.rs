//! Volume, outputs, per-app volume, and the live levels behind the music animation.
#![allow(non_snake_case)] // for `IPolicyConfig`, whose names are not ours
use crate::util::{process_path, take};
use crate::Post;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::Duration;
use windows::core::*;
use windows::Win32::Devices::Properties::DEVPKEY_Device_FriendlyName;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::Win32::System::Com::*;

#[path = "audio_visualizer.rs"]
mod visualizer;

#[path = "audio_route.rs"]
mod route;
#[path = "audio_spotify_session.rs"] mod spotify_session;
#[path = "audio_mixer_order.rs"] mod mixer_order;
pub use spotify_session::SpotifyDesktopProcess;

#[path="volume_feedback_policy.rs"] mod feedback_policy;
#[path="volume_feedback.rs"] mod feedback;
pub use feedback::Receipt as VolumeCue;
pub fn configure_volume_feedback(on:bool){feedback::configure(on);}
pub(crate) fn capture_volume_cue(steps:i32,at:u32)->Option<VolumeCue>{feedback::capture(steps,at)}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndpointKind { Output, Input }
impl EndpointKind {
    fn flow(self) -> EDataFlow {
        match self { Self::Output => eRender, Self::Input => eCapture }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub headphones: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    /// Program path, or empty for system sounds.
    pub exe: String,
    pub volume: f32,
    pub muted: bool,
    pub playing: bool,
    /// Preferred Windows playback endpoint. None follows the system default.
    pub output: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Sound {
    pub inputs: Vec<Device>,
    pub input: String,
    pub mic: f32,
    pub mic_muted: bool,
    pub volume: f32,
    pub muted: bool,
    /// Id of the output in use; empty when there is none.
    pub device: String,
    pub devices: Vec<Device>,
    /// A failed row or enumeration makes only that flow read-only.
    pub incomplete_outputs: bool,
    pub incomplete_inputs: bool,
    pub sessions: Vec<Session>,
    pub routing: bool,
    /// Report a failed user action once, even if the surrounding snapshot is delayed.
    pub route_error: Option<(u64, String)>,
}
/// Names are presentation only; an empty or ambiguous endpoint ID never
/// identifies a selectable endpoint.
pub fn unique_device<'a>(devices: &'a [Device], id: &str) -> Option<&'a Device> {
    if id.is_empty() { return None; }
    let mut matching = devices.iter().filter(|d| d.id == id);
    let device = matching.next()?;
    matching.next().is_none().then_some(device)
}
impl Sound {
    pub fn endpoints(&self, kind: EndpointKind) -> &[Device] {
        match kind { EndpointKind::Output => &self.devices, EndpointKind::Input => &self.inputs }
    }
    pub fn endpoints_incomplete(&self, kind: EndpointKind) -> bool {
        match kind { EndpointKind::Output => self.incomplete_outputs, EndpointKind::Input => self.incomplete_inputs }
    }
    pub fn selected_endpoint(&self, kind: EndpointKind) -> &str {
        match kind { EndpointKind::Output => &self.device, EndpointKind::Input => &self.input }
    }
    pub fn endpoint(&self, kind: EndpointKind, id: &str) -> Option<&Device> {
        unique_device(self.endpoints(kind), id)
    }
    /// Notice delivery is independent of a slider's locally owned volume value.
    /// Preserve the last route serial even when the rest of the incoming snapshot
    /// must be deferred during dragging, and show a repeated failure only once per
    /// action (the next action's fresh serial can notify again).
    pub fn accept_route_notice(&mut self, incoming: &Self) -> Option<String> {
        let notice = incoming.route_error.as_ref().filter(|error| self.route_error.as_ref() != Some(*error)).map(|(_, message)| message.clone());
        self.route_error = incoming.route_error.clone();
        notice
    }
}
#[derive(Clone, Debug)]
pub enum Cmd {
    Mic(f32),
    // Reconcile capture after a held preview without another volume/mute write.
    MicReadback,
    ToggleMic,
    Refresh,
    Volume(f32),
    /// Reconcile the released master slider even if a held drag suppressed the
    /// previous identical readback. This command never writes endpoint state.
    VolumeReadback,
    /// Change by hundredths.
    Step(i32),
    /// A physical locally consumed key may carry an optional Windows
    /// master-volume cue. A stale receipt only loses the cue, not the step.
    StepCue(i32,VolumeCue,String),
    ToggleMute,
    Device(EndpointKind, String),
    Session(String, f32),
    /// Read-only mixer snapshot obligation. The exact executable only scopes
    /// adjacent queue coalescing; this is never an audio gain target.
    SessionReadback(String),
    SessionMute(String, bool),
    Route(String, Option<String>),
    /// Keep the per-app list fresh; only while someone is looking at it.
    Watch(bool),
}

#[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: IUnknown {
    fn a(&self) -> HRESULT;
    fn b(&self) -> HRESULT;
    fn c(&self) -> HRESULT;
    fn d(&self) -> HRESULT;
    fn e(&self) -> HRESULT;
    fn f(&self) -> HRESULT;
    fn g(&self) -> HRESULT;
    fn h(&self) -> HRESULT;
    fn i(&self) -> HRESULT;
    fn j(&self) -> HRESULT;
    fn SetDefaultEndpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
}
const POLICY: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

#[implement(IAudioEndpointVolumeCallback, IMMNotificationClient)]
struct Listener(Sender<Cmd>);
impl IAudioEndpointVolumeCallback_Impl for Listener_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        let _ = self.0.send(Cmd::Refresh);
        Ok(())
    }
}
impl IMMNotificationClient_Impl for Listener_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        feedback::endpoint_changed();
        let _ = self.0.send(Cmd::Refresh);
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        feedback::endpoint_changed();
        let _ = self.0.send(Cmd::Refresh);
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        feedback::endpoint_changed();
        let _ = self.0.send(Cmd::Refresh);
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
        feedback::endpoint_changed();
        let _ = self.0.send(Cmd::Refresh);
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

/// Session meters expose peak levels only, never microphone samples.
pub fn capture_meters(matches: impl Fn(&str) -> bool) -> Vec<IAudioMeterInformation> {
    let mut meters = Vec::new();
    unsafe {
        let Ok(devices) = enumerator().and_then(|e| e.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)) else { return meters };
        for i in 0..devices.GetCount().unwrap_or(0) {
            let Ok(device) = devices.Item(i) else { continue };
            let Ok(manager) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
            let Ok(sessions) = manager.GetSessionEnumerator() else { continue };
            for j in 0..sessions.GetCount().unwrap_or(0) {
                let Ok(control) = sessions.GetSession(j).and_then(|s| s.cast::<IAudioSessionControl2>()) else { continue };
                if control.GetState().ok() != Some(AudioSessionStateActive) { continue; }
                let Some(path) = control.GetProcessId().ok().and_then(process_path) else { continue };
                if matches(&path) {
                    if let Ok(meter) = control.cast::<IAudioMeterInformation>() { meters.push(meter); }
                }
            }
        }
    }
    meters
}
fn enumerator() -> Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}
// One unavailable endpoint must not erase the other devices from a snapshot.
// A partial list is presentation only: retain the previous complete scan
// requirement for native endpoint choices and per-app audio commands.
#[derive(Default)]
struct EndpointScan {
    rows: Vec<Device>,
    complete: bool,
}
impl EndpointScan {
    fn from_rows<E>(rows: impl IntoIterator<Item = std::result::Result<Device, E>>) -> Self {
        let mut scan = Self { rows: vec![], complete: true };
        for row in rows {
            match row {
                Ok(row) => scan.rows.push(row),
                Err(_) => scan.complete = false,
            }
        }
        scan
    }

    fn complete_rows(&self) -> &[Device] {
        if self.complete { &self.rows } else { &[] }
    }
}

fn devices(e: &IMMDeviceEnumerator, flow: EDataFlow) -> Result<EndpointScan> {
    unsafe {
        let c = e.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
        let rows = (0..c.GetCount()?).map(|i| -> Result<Device> {
            let d = c.Item(i)?;
            let p = d.OpenPropertyStore(STGM_READ)?;
            let key = PROPERTYKEY { fmtid: DEVPKEY_Device_FriendlyName.fmtid, pid: DEVPKEY_Device_FriendlyName.pid };
            let form = p.GetValue(&PKEY_AudioEndpoint_FormFactor).ok().and_then(|v| u32::try_from(&v).ok()).unwrap_or(1);
            Ok(Device { id: take(d.GetId()?), name: p.GetValue(&key)?.to_string(), headphones: matches!(form as i32, 3 | 5) })
        });
        Ok(EndpointScan::from_rows(rows))
    }
}

type Control = (IAudioSessionControl2, ISimpleAudioVolume, String, u32);
fn controls(d: &IMMDevice) -> Result<Vec<Control>> {
    unsafe {
        let m: IAudioSessionManager2 = d.Activate(CLSCTX_ALL, None)?;
        let l = m.GetSessionEnumerator()?;
        let mut out = vec![];
        for i in 0..l.GetCount()? {
            let Ok(c) = l.GetSession(i).and_then(|s| s.cast::<IAudioSessionControl2>()) else { continue };
            if !c.GetState().is_ok_and(|state| state != AudioSessionStateExpired) {
                continue;
            }
            let system = c.IsSystemSoundsSession().0 == 0;
            let pid = c.GetProcessId().unwrap_or_default();
            let exe = if system { String::new() } else { process_path(pid).unwrap_or_default() };
            if exe.is_empty() && !system {
                continue;
            }
            let Ok(v) = c.cast() else { continue };
            out.push((c, v, exe, pid));
        }
        Ok(out)
    }
}
fn all_controls(e: &IMMDeviceEnumerator, outputs: &[Device], default: &str) -> Vec<Control> {
    let mut sorted: Vec<_> = outputs.iter().collect();
    sorted.sort_by_key(|d| d.id != default);
    sorted
        .into_iter()
        .filter_map(|d| unsafe { e.GetDevice(&HSTRING::from(&d.id)).ok() })
        .flat_map(|d| controls(&d).unwrap_or_default())
        .collect()
}

fn sessions(controls: &[Control], policy: Option<&route::Policy>) -> Vec<Session> {
    let mut out: Vec<Session> = vec![];
    for (c, v, exe, pid) in controls {
        unsafe {
            let playing = c.GetState().is_ok_and(|s| s == AudioSessionStateActive);
            if let Some(existing) = out.iter_mut().find(|o| o.exe.eq_ignore_ascii_case(exe)) {
                if !existing.playing && playing {
                    existing.volume = v.GetMasterVolume().unwrap_or(1.0);
                    existing.muted = v.GetMute().is_ok_and(|m| m.as_bool());
                }
                existing.playing |= playing;
                continue;
            }
            let output = policy.filter(|_| *pid != 0 && !exe.is_empty()).and_then(|p| p.preferred(*pid).ok().flatten());
            out.push(Session {
                exe: exe.clone(),
                volume: v.GetMasterVolume().unwrap_or(1.0),
                muted: v.GetMute().is_ok_and(|m| m.as_bool()),
                playing,
                output,
            });
        }
    }
    // A row is grouped by complete executable path, not display name.
    let own = mixer_order::own_path(std::process::id(),
        controls.iter().map(|(_, _, exe, pid)| (*pid, exe.as_str())));
    out.sort_by_cached_key(|s| mixer_order::key(&s.exe, s.playing, own));
    out
}

fn route_app(policy: Option<&route::Policy>, controls: &[Control], outputs: &[Device], exe: &str, id: Option<&str>) -> std::result::Result<(), String> {
    let policy = policy.ok_or(smooth_core::i18n::tr("This Windows build does not expose per-app audio routing."))?;
    if id.is_some_and(|id| !outputs.iter().any(|d| d.id == id)) {
        return Err(smooth_core::i18n::tr("That output is no longer available.").into());
    }
    if exe.is_empty() {
        return Err(smooth_core::i18n::tr("System sounds use the Windows default output.").into());
    }
    let mut pids: Vec<_> = controls
        .iter()
        .filter(|(_, _, path, _)| path.eq_ignore_ascii_case(exe))
        .map(|(_, _, _, pid)| *pid)
        .filter(|&pid| pid != 0 && process_path(pid).is_some_and(|path| path.eq_ignore_ascii_case(exe)))
        .collect();
    pids.sort_unstable();
    pids.dedup();
    if pids.is_empty() {
        return Err(smooth_core::i18n::tr("The app is no longer in the mixer. Play sound in it, then try again.").into());
    }
    policy.change(&pids, id).map_err(|failure| smooth_core::i18n::tr(failure.message_key()).into())
}

/// Keep the shell's temporary master-slider display and native write in sync.
pub fn master_volume_target(value: f32) -> Option<(f32, bool)> {
    if !value.is_finite() { return None; }
    let level = value.clamp(0.0, 1.0);
    Some((level, level <= 0.001))
}

fn sound_snapshot_due(previous: &Sound, current: &Sound, force_volume_readback: bool) -> bool {
    previous != current || force_volume_readback
}

// Readback is an obligation on the current contiguous master-slider segment,
// not a barrier between rapid keyboard/UIA absolute values. Never merge
// across any existing non-master command (including ToggleMute).
fn merge_master_volume(next: &mut Cmd, incoming: &Cmd, force: &mut bool) -> bool {
    match (&*next, incoming) {
        (Cmd::Volume(_) | Cmd::VolumeReadback, Cmd::VolumeReadback) => {
            *force = true;
            true
        }
        (Cmd::Volume(_) | Cmd::VolumeReadback, Cmd::Volume(level)) => {
            *force |= matches!(next, Cmd::VolumeReadback);
            *next = Cmd::Volume(*level);
            true
        }
        _ => false,
    }
}

fn volume_readback_requested(cmd: &Cmd) -> bool {
    matches!(cmd, Cmd::VolumeReadback | Cmd::MicReadback | Cmd::SessionReadback(_))
}

// Preserve microphone slider coalescing across its own readback marker, but
// never across mute, endpoint, watch or another source. A standalone marker
// remains a read: replacing it requires an explicitly queued absolute edit.
fn merge_mic_volume(next: &mut Cmd, incoming: &Cmd, force: &mut bool) -> bool {
    match (&*next, incoming) {
        (Cmd::Mic(_) | Cmd::MicReadback, Cmd::MicReadback) => {
            *force = true;
            true
        }
        (Cmd::Mic(_) | Cmd::MicReadback, Cmd::Mic(level)) => {
            *force |= matches!(next, Cmd::MicReadback);
            *next = Cmd::Mic(*level);
            true
        }
        _ => false,
    }
}

fn mic_sample_requested(watch: bool, cmd: &Cmd) -> bool {
    watch || matches!(cmd, Cmd::ToggleMic | Cmd::Mic(_))
}

// Keep the pre-existing same-executable absolute-edit coalescing across
// that app's own readback marker (keyboard/UIA edits can enqueue both).
// A readback is not a setter, and no marker permits merging through a
// different app, master/microphone edit, mute or route command.
fn merge_session_volume(next: &mut Cmd, incoming: Cmd, force: &mut bool) -> std::result::Result<(), Cmd> {
    let same = match (&*next, &incoming) {
        (Cmd::Session(a, _) | Cmd::SessionReadback(a),
         Cmd::Session(b, _) | Cmd::SessionReadback(b)) => a == b,
        _ => false,
    };
    if !same { return Err(incoming); }
    *force |= volume_readback_requested(next) || volume_readback_requested(&incoming);
    if matches!(&incoming, Cmd::Session(..)) { *next = incoming; }
    Ok(())
}

/// Runs until the sender is dropped.
pub fn start(post: Post<Sound>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    let own = tx.clone();
    crate::util::thread("sound", move || unsafe {
        let Ok(e) = enumerator() else { return };
        let on_volume: IAudioEndpointVolumeCallback = Listener(own.clone()).into();
        let on_device: IMMNotificationClient = Listener(own.clone()).into();
        let cue_notified=e.RegisterEndpointNotificationCallback(&on_device).is_ok();
        let policy = route::Policy::open().ok();
        let mut route_serial = 0_u64;
        let mut route_error = None;
        let mut open: Option<(IMMDevice, IAudioEndpointVolume, String)> = None;
        let mut last = Sound::default();
        let mut watch = false;
        let mut next = Cmd::Refresh;
        let mut force_volume_readback = false;
        let mut cues=feedback::CueQueue::default();
        // Taken from the queue, but not yet its turn.
        let mut kept = None;
        loop {
            let current = e.GetDefaultAudioEndpoint(eRender, eMultimedia).ok();
            let id = current.as_ref().and_then(|d| d.GetId().ok()).map(take).unwrap_or_default();
            if open.as_ref().map_or("", |o| o.2.as_str()) != id {
                if let Some(o) = open.take() {
                    let _ = o.1.UnregisterControlChangeNotify(&on_volume);
                }
                if let Some(d) = current {
                    if let Ok(v) = d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                        let _ = v.RegisterControlChangeNotify(&on_volume);
                        open = Some((d, v, id.clone()));
                    }
                }
            }
            if let Cmd::Watch(w) = &next {
                watch = *w;
            }
            let outputs = devices(&e, eRender).unwrap_or_default();
            let complete_outputs = outputs.complete_rows();
            let controls = if watch || matches!(next, Cmd::Session(..) | Cmd::SessionMute(..) | Cmd::Route(..)) {
                all_controls(&e, complete_outputs, &id)
            } else {
                vec![]
            };
            if let Some((_, v, _)) = &open {
                match &next {
                    Cmd::Volume(x) => {
                        if let Some((level, mute)) = master_volume_target(*x) {
                            feedback::begin_adjustment();
                            let _ = v.SetMasterVolumeLevelScalar(level, std::ptr::null());
                            let _ = v.SetMute(mute, std::ptr::null());
                        }
                    }
                    Cmd::Step(n)|Cmd::StepCue(n,..) => {
                        let adjustment=feedback::begin_adjustment();
                        let prior=v.GetMasterVolumeLevelScalar().ok();
                        let x=((prior.unwrap_or(0.0)*100.0).round()+*n as f32)/100.0;
                        let cue=if let Cmd::StepCue(_,receipt,wanted)=&next{
                            let epoch=feedback::endpoint_epoch();
                            (cue_notified&&receipt.matches(*n)&&wanted==&id&&feedback::roles_current(&e,&id))
                                .then(||(*receipt,epoch,v.GetMute().is_ok_and(|m|!m.as_bool())))
                        }else{None};
                        // Exactly the previous master-volume step, including
                        // its normal mute/unmute behavior. Never Spotify/app gain.
                        let accepted=v.SetMasterVolumeLevelScalar(x.clamp(0.0,1.0),std::ptr::null()).is_ok();
                        let mute_ok=v.SetMute(x<=0.001,std::ptr::null()).is_ok();
                        if let Some((receipt,epoch,was_unmuted))=cue{
                            cues.offer(&e,v,&id,epoch,adjustment,receipt,*n,prior,x.clamp(0.0,1.0),accepted&&mute_ok,was_unmuted);
                        }
                    }
                    Cmd::ToggleMute => {
                        feedback::begin_adjustment();
                        let m = v.GetMute().is_ok_and(|m| m.as_bool());
                        let _ = v.SetMute(!m, std::ptr::null());
                    }
                    _ => {}
                }
            }
            match &next {
                Cmd::Device(kind, id) => {
                    // Policy acquisition and earlier role writes may block.
                    // Reprove the exact active flow/ID immediately before
                    // each existing role setter; never substitute a name or
                    // another endpoint after disappearance.
                    if let Ok(p) = CoCreateInstance::<_, IPolicyConfig>(&POLICY, None, CLSCTX_ALL) {
                        let native_id = HSTRING::from(id);
                        for role in [eConsole, eMultimedia, eCommunications] {
                            if !devices(&e, kind.flow()).ok().is_some_and(|live| unique_device(live.complete_rows(), id).is_some()) {
                                break;
                            }
                            let _ = p.SetDefaultEndpoint(PCWSTR(native_id.as_ptr()), role).ok();
                        }
                        // The normal refresh callback will read the actual
                        // default; never optimistically claim a different one.
                    }
                }
                Cmd::Session(exe, x) => {
                    for (_, s, _, _) in controls.iter().filter(|c| c.2.eq_ignore_ascii_case(exe)) {
                        let _ = s.SetMasterVolume(x.clamp(0.0, 1.0), std::ptr::null());
                        let _ = s.SetMute(false, std::ptr::null());
                    }
                }
                Cmd::SessionMute(exe, m) => {
                    for (_, s, _, _) in controls.iter().filter(|c| c.2.eq_ignore_ascii_case(exe)) {
                        let _ = s.SetMute(*m, std::ptr::null());
                    }
                }
                Cmd::Route(exe, output) => {
                    route_serial = route_serial.wrapping_add(1);
                    route_error = route_app(policy.as_ref(), &controls, complete_outputs, exe, output.as_deref()).err().map(|error| (route_serial, error));
                }
                _ => {}
            }
            let mut now = Sound { device: id, devices: outputs.rows, incomplete_outputs: !outputs.complete,
                routing: policy.is_some(), route_error: route_error.clone(), ..Default::default() };
            let sample_mic = mic_sample_requested(watch, &next);
            if sample_mic {
                let inputs = devices(&e, eCapture).unwrap_or_default();
                now.incomplete_inputs = !inputs.complete;
                now.inputs = inputs.rows;
                if let Ok(d) = e.GetDefaultAudioEndpoint(eCapture, eMultimedia) {
                    now.input = d.GetId().ok().map(take).unwrap_or_default();
                    if let Ok(v) = d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                        match next {
                            Cmd::Mic(x) => {
                                let _ = v.SetMasterVolumeLevelScalar(x, std::ptr::null());
                            }
                            Cmd::ToggleMic => {
                                if let Ok(m) = v.GetMute() {
                                    let _ = v.SetMute(!m.as_bool(), std::ptr::null());
                                }
                            }
                            _ => {}
                        }
                        now.mic = v.GetMasterVolumeLevelScalar().unwrap_or_default();
                        now.mic_muted = v.GetMute().is_ok_and(|m| m.as_bool());
                    }
                }
            }
            if let Some((_, v, _)) = &open {
                now.volume = v.GetMasterVolumeLevelScalar().unwrap_or(0.0);
                now.muted = v.GetMute().is_ok_and(|m| m.as_bool());
            }
            if watch {
                now.sessions = sessions(&controls, policy.as_ref());
            }
            // A trailing microphone marker must not open the capture
            // endpoint or force an empty mic snapshot after the mixer closes.
            let force_snapshot = force_volume_readback && (sample_mic || !matches!(next, Cmd::MicReadback));
            if sound_snapshot_due(&last, &now, force_snapshot) {
                last = now.clone();
                post(now);
            }
            next = match kept.take() {
                Some(c) => c,
                None => match if watch { rx.recv_timeout(Duration::from_millis(900)) } else { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) } {
                    Ok(c) => c,
                    Err(RecvTimeoutError::Timeout) => Cmd::Refresh,
                    Err(_) => break,
                },
            };
            force_volume_readback = volume_readback_requested(&next);
            // A dragged slider sends many values; only the latest matters.
            while let Ok(c) = rx.try_recv() {
                if merge_master_volume(&mut next, &c, &mut force_volume_readback) ||
                    merge_mic_volume(&mut next, &c, &mut force_volume_readback) { continue; }
                let c = match merge_session_volume(&mut next, c, &mut force_volume_readback) {
                    Ok(()) => continue,
                    Err(c) => c,
                };
                match (&next, &c) {
                    (_, Cmd::Refresh) => {}
                    (Cmd::Refresh, _) => {
                        force_volume_readback |= volume_readback_requested(&c);
                        next = c;
                    },
                    (Cmd::Step(a), Cmd::Step(b)) => next = Cmd::Step(a + b),
                    (Cmd::StepCue(a,old,id),Cmd::StepCue(b,new,next_id)) if id==next_id&&old.same_group(*new) =>
                        next=Cmd::StepCue(a.saturating_add(*b),*new,next_id.clone()),
                    _ => {
                        kept = Some(c);
                        break;
                    }
                }
            }
        }
        feedback::endpoint_changed();
        let _ = e.UnregisterEndpointNotificationCallback(&on_device);
    });
    tx
}
pub const BANDS: usize = visualizer::BANDS;
static LISTENING: AtomicU64 = AtomicU64::new(0);
fn next_listener() -> Option<u64> {
    // Never wrap a capture authorization. Saturation is the fail-closed stop
    // marker; an old generation cannot be accepted by a later listener.
    let next=LISTENING.fetch_update(SeqCst,SeqCst,|n|n.checked_add(1)).ok()?.checked_add(1)?;
    (next != u64::MAX).then_some(next)
}
fn listening(me:u64)->bool { visualizer::live_generation(me,LISTENING.load(SeqCst)) }

/// Visualize the existing default multimedia render endpoint only. No raw
/// samples leave this worker, and no search for a different/louder output.
pub fn listen(post: Post<[f32; BANDS]>) { listen_for(String::new(),post); }
pub fn listen_for(app:String,post: Post<[f32; BANDS]>) {
    let Some(me)=next_listener() else { return; };
    crate::util::thread("levels", move || {
        let mut flat=true;
        while listening(me) {
            let _=capture(me,&app,&post,&mut flat);
            if !listening(me) {break;}
            // A disappeared, changed, or unsupported endpoint is not another
            // device to probe. Clear once, then retry the current default.
            if !flat {post([0.;BANDS]);flat=true;}
            std::thread::sleep(Duration::from_millis(500));
        }
    });
}
pub fn stop_listening() { let _=next_listener(); }

/// GetMixFormat's allocation and every started client/obtained nonempty
/// buffer have an exact lifetime, including format rejection, cancellation,
/// and errors. A malformed/cancelled packet is released unread with zero.
struct MixAllocation(*mut WAVEFORMATEX);
impl Drop for MixAllocation {
    fn drop(&mut self) { if !self.0.is_null() {unsafe{CoTaskMemFree(Some(self.0 as _));}} }
}
struct Started<'a>(&'a IAudioClient);
impl Drop for Started<'_> { fn drop(&mut self) { let _=unsafe{self.0.Stop()}; } }
struct Packet<'a> { client:&'a IAudioCaptureClient, frames:u32, released:bool }
impl Packet<'_> {
    fn consume(mut self)->Result<()> {
        self.released=true;
        unsafe{self.client.ReleaseBuffer(self.frames)}
    }
}
impl Drop for Packet<'_> {
    fn drop(&mut self) { if !self.released {let _=unsafe{self.client.ReleaseBuffer(0)};} }
}

/// The pointer must be the OS-owned GetMixFormat allocation (or a full
/// synthetic fixture). Read the packed base first; only the declared exact
/// extensible shape permits accessing its additional 22 bytes.
unsafe fn inspect_mix(f:*const WAVEFORMATEX)->Option<visualizer::Format> {
    if f.is_null(){return None;}
    let base=unsafe{std::ptr::read_unaligned(f)};
    let extension=if base.wFormatTag==visualizer::EXTENSIBLE && base.cbSize==visualizer::EXTENSION_BYTES {
        let extended=unsafe{std::ptr::read_unaligned(f.cast::<WAVEFORMATEXTENSIBLE>())};
        let subtype=extended.SubFormat;
        let samples=extended.Samples;
        Some((unsafe{samples.wValidBitsPerSample},subtype==KSDATAFORMAT_SUBTYPE_IEEE_FLOAT))
    } else {None};
    visualizer::Format::validate(visualizer::Mix{tag:base.wFormatTag,extra:base.cbSize,channels:base.nChannels,
        rate:base.nSamplesPerSec,bits:base.wBitsPerSample,align:base.nBlockAlign,byte_rate:base.nAvgBytesPerSec,extension})
}
fn default_is_current(e:&IMMDeviceEnumerator, here:&str, me:u64)->bool {
    let before=LISTENING.load(SeqCst);
    if here.is_empty() || !visualizer::live_generation(me,before){return false;}
    let id=unsafe{e.GetDefaultAudioEndpoint(eRender,eMultimedia).and_then(|d|d.GetId()).ok().map(take)};
    visualizer::endpoint_matches(me,before,LISTENING.load(SeqCst),here,id.as_deref())
}

// Resolve an explicitly routed player on the audio thread. Hold the exact
// live session while the endpoint is in use, never switching to an unrelated
// loud endpoint simply because the player happens to be quiet.
fn matches_player(app:&str,exe:&str)->bool {
    let Some(stem)=std::path::Path::new(exe).file_stem().and_then(|s|s.to_str()) else{return false;};
    if stem.len()<3{return false;}
    let id=app.rsplit(['\\','/']).next().unwrap_or_default();
    id.eq_ignore_ascii_case(stem) || id.eq_ignore_ascii_case(&format!("{stem}.exe"))
        || id.split(['.','!','_']).any(|s|s.eq_ignore_ascii_case(stem))
        || (stem.eq_ignore_ascii_case("spotify") && crate::media::spotify_source(app))
}
#[test]
fn routed_player_matches_an_executable_or_a_package_component(){
    assert!(matches_player("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify",r"C:\Apps\Spotify.exe"));
    assert!(matches_player("foo.exe",r"C:\Apps\Foo.exe"));
    assert!(!matches_player("foobar.exe",r"C:\Apps\Foo.exe"));
    assert!(!matches_player("spotify.exe",""));
}
fn player_output(e:&IMMDeviceEnumerator,app:&str,usual:&str)->Option<(IMMDevice,IAudioSessionControl2)>{
    if app.is_empty(){return None;}
    unsafe {
        let all=e.EnumAudioEndpoints(eRender,DEVICE_STATE_ACTIVE).ok()?;
        let count=all.GetCount().ok()?;
        if count<2{return None;}
        let mut chosen=None;
        for i in 0..count.min(64) {
            let Ok(d)=all.Item(i) else{continue};
            let Ok(rows)=controls(&d) else{continue};
            if let Some((c,_,_,_))=rows.into_iter().find(|(c,_,exe,_)|matches_player(app,exe) && c.GetState().ok()==Some(AudioSessionStateActive)){
                if take(d.GetId().ok()?)==usual || chosen.is_some(){return None;}
                chosen=Some((d,c));
            }
        }
        chosen
    }
}
fn capture(me:u64,app:&str,post:&Post<[f32;BANDS]>,flat:&mut bool)->Result<()> {
    use visualizer::{Dance,Ring,N,SILENCE};
    unsafe {
        if !listening(me){return Ok(());}
        let e=enumerator()?;
        let usual=e.GetDefaultAudioEndpoint(eRender,eMultimedia)?;
        let here=take(usual.GetId()?);
        let route=player_output(&e,app,&here);
        let endpoint=route.as_ref().map_or(&usual,|(d,_)|d);
        let current=||default_is_current(&e,&here,me) && route.as_ref().is_none_or(|(_,s)|s.GetState().ok()==Some(AudioSessionStateActive));
        if !current(){return Ok(());}
        let c:IAudioClient=endpoint.Activate(CLSCTX_ALL,None)?;
        let mix=MixAllocation(c.GetMixFormat()?);
        let Some(format)=inspect_mix(mix.0) else{return Ok(());};
        // Validate the actual sample layout before even initializing a client.
        if !current(){return Ok(());}
        c.Initialize(AUDCLNT_SHAREMODE_SHARED,AUDCLNT_STREAMFLAGS_LOOPBACK,2_000_000,0,mix.0,None)?;
        drop(mix);
        let capacity=c.GetBufferSize()?;
        if !format.valid_capacity(capacity) || !current(){return Ok(());}
        let cap:IAudioCaptureClient=c.GetService()?;
        if !current(){return Ok(());}
        c.Start()?;
        let _started=Started(&c);
        let mut ring=Ring::default();
        let mut dance=Dance::default();
        let mut checked=std::time::Instant::now();
        while listening(me) {
            if route.is_none() && checked.elapsed()>=Duration::from_secs(3) {
                checked=std::time::Instant::now();
                if player_output(&e,app,&here).is_some(){return Ok(());}
            }
            std::thread::sleep(Duration::from_millis(33));
            // A default endpoint change is not permission to keep listening to
            // the old endpoint. Reprove before processing each batch.
            if !current(){return Ok(());}
            let mut any=false;
            let mut drained=false;
            // A lost/stuck device cannot turn packet draining into an unbounded
            // loop. Each packet contributes at most the last FFT window.
            for _ in 0..64 {
                if !listening(me){return Ok(());}
                let expected=cap.GetNextPacketSize()?;
                if expected==0 {drained=true;break;}
                if format.packet_bytes(expected,capacity).is_none() || !current(){return Ok(());}
                let (mut p,mut n,mut flags)=(std::ptr::null_mut(),0u32,0u32);
                cap.GetBuffer(&mut p,&mut n,&mut flags,None,None)?;
                // AUDCLNT_S_BUFFER_EMPTY carries no usable buffer; releasing
                // a zero-size packet is optional, not a dereference authority.
                if n==0 {drained=true;break;}
                let packet=Packet{client:&cap,frames:n,released:false};
                // GetBuffer can race a default-device change or a stop. A
                // valid packet layout is not authority from a stale capture.
                if n!=expected || format.packet_bytes(n,capacity).is_none()
                    || !current(){return Ok(());}
                if flags&AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32!=0 {ring.clear();}
                let silent=flags&AUDCLNT_BUFFERFLAGS_SILENT.0 as u32!=0;
                if !silent && p.is_null(){return Ok(());}
                let frames=n as usize;
                for i in frames.saturating_sub(N)..frames {
                    if !listening(me){return Ok(());}
                    let mean=if silent {0.0} else {
                        // Bounds were proved from the validated nBlockAlign
                        // and the OS packet frame count. A byte pointer need
                        // not be aligned for f32; use unaligned reads.
                        let offset=i*format.block_align;
                        visualizer::frame_mean((0..format.channels).map(|k|
                            std::ptr::read_unaligned(p.add(offset+k*4).cast::<f32>())),format.channels)
                    };
                    ring.push(mean);
                }
                any|=!silent;
                // Consume the whole OS packet; discard its prefix deliberately
                // when it is longer than the FFT window, never partial release.
                packet.consume()?;
            }
            if !drained || !current(){return Ok(());}
            let db=if any{ring.spectrum(format.rate)}else{[SILENCE;BANDS]};
            if let Some(levels)=dance.step(db) {
                if !current(){return Ok(());}
                *flat=levels==[0.;BANDS];
                post(levels);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn master_slider_release_republishes_actual_volume_after_a_held_preview() {
        let last = Sound { device: "fixture".into(), volume: 0.48, ..Default::default() };
        let observed = last.clone();
        let held_preview = Sound { volume: 0.5, ..last.clone() };
        assert_ne!(held_preview, observed);
        // Ordinary refresh deduplicates a read that was discarded during drag.
        assert!(!sound_snapshot_due(&last, &observed, false));
        assert!(sound_snapshot_due(&last, &observed, true));
        assert!(sound_snapshot_due(&held_preview, &observed, false));
    }

    #[test]
    fn app_slider_release_republishes_same_native_gain_without_crossing_command_barriers() {
        let mut last = Sound { device: "fixture".into(), ..Default::default() };
        last.sessions.push(Session { exe: "fixture.exe".into(), volume: 0.4,
            muted: true, playing: true, output: None });
        let mut preview = last.clone();
        (preview.sessions[0].volume, preview.sessions[0].muted) = (0.75, false);
        assert_ne!(last, preview);
        assert!(!sound_snapshot_due(&last, &last, false));
        assert!(sound_snapshot_due(&last, &last, true));

        let value = |x| Cmd::Session("fixture.exe".into(), x);
        let release = || Cmd::SessionReadback("fixture.exe".into());
        let mut next = value(0.1);
        let mut force = false;
        // Keyboard/UIA repeat may enqueue an absolute value followed by
        // each release marker. Still keep only the latest same-app value.
        assert!(merge_session_volume(&mut next, release(), &mut force).is_ok());
        assert!(merge_session_volume(&mut next, value(0.4), &mut force).is_ok());
        assert!(merge_session_volume(&mut next, release(), &mut force).is_ok());
        assert!(merge_session_volume(&mut next, value(0.75), &mut force).is_ok());
        assert!(matches!(&next, Cmd::Session(exe, v) if exe == "fixture.exe" && *v == 0.75));
        assert!(force);
        assert!(sound_snapshot_due(&last, &last, force));

        // A standalone/deferred release must post even if the native
        // observation is unchanged. An adjacent same-app edit can take
        // over its queue slot, retaining that obligation.
        let mut next = release();
        let mut force = volume_readback_requested(&next);
        assert!(force);
        assert!(merge_session_volume(&mut next, release(), &mut force).is_ok());
        assert!(matches!(&next, Cmd::SessionReadback(exe) if exe == "fixture.exe"));
        assert!(merge_session_volume(&mut next, value(0.3), &mut force).is_ok());
        assert!(matches!(&next, Cmd::Session(exe, v) if exe == "fixture.exe" && *v == 0.3));
        assert!(force);

        for barrier in [Cmd::Session("fixture.exe.other".into(), 0.75),
            Cmd::SessionReadback("fixture.exe.other".into()),
            Cmd::Session("Fixture.exe".into(), 0.75),
            Cmd::SessionReadback("Fixture.exe".into()),
            Cmd::SessionMute("fixture.exe".into(), true), Cmd::Route("fixture.exe".into(), None),
            Cmd::Volume(0.5), Cmd::VolumeReadback, Cmd::ToggleMute, Cmd::Step(1),
            Cmd::Mic(0.5), Cmd::ToggleMic, Cmd::Watch(false),
            Cmd::Device(EndpointKind::Output, "output".into())] {
            for mut pending in [value(0.2), release()] {
                let mut force = false;
                let incoming = merge_session_volume(&mut pending, barrier.clone(), &mut force);
                assert!(incoming.is_err());
                assert!(!force);
                assert!(!merge_master_volume(&mut pending, &barrier, &mut force));
                assert!(!force);
            }
        }
        // A master readback and master absolute value cannot absorb an
        // app-scoped readback, nor can a different app or a mute/route.
        for mut pending in [Cmd::VolumeReadback, Cmd::Volume(0.4), Cmd::Mic(0.5),
            Cmd::Session("other.exe".into(), 0.75), Cmd::SessionReadback("other.exe".into()),
            Cmd::SessionMute("fixture.exe".into(), true), Cmd::Route("fixture.exe".into(), None)] {
            let mut force = false;
            assert!(!merge_master_volume(&mut pending, &release(), &mut force));
            assert!(merge_session_volume(&mut pending, release(), &mut force).is_err());
            assert!(!force);
        }
    }

    #[test]
    fn master_slider_readback_coalesces_only_contiguous_absolute_edits() {
        let mut next = Cmd::Volume(0.1);
        let mut force = false;
        assert!(merge_master_volume(&mut next, &Cmd::VolumeReadback, &mut force));
        assert!(force);
        assert!(merge_master_volume(&mut next, &Cmd::Volume(0.7), &mut force));
        assert!(merge_master_volume(&mut next, &Cmd::VolumeReadback, &mut force));
        assert!(matches!(next, Cmd::Volume(x) if x == 0.7));
        assert!(force);
        assert!(!merge_master_volume(&mut next, &Cmd::ToggleMute, &mut force));
        assert!(!merge_master_volume(&mut next, &Cmd::Step(1), &mut force));
        assert!(!merge_master_volume(&mut next, &Cmd::Mic(0.5), &mut force));

        let mut next = Cmd::VolumeReadback;
        let mut force = true;
        assert!(merge_master_volume(&mut next, &Cmd::Volume(0.3), &mut force));
        assert!(matches!(next, Cmd::Volume(x) if x == 0.3));
        assert!(force);
        let mut next = Cmd::ToggleMute;
        let mut force = false;
        assert!(!merge_master_volume(&mut next, &Cmd::VolumeReadback, &mut force));
        assert!(!force);
    }

    #[test]
    fn mic_readback_republishes_actual_value_and_does_not_cross_mute_or_watch() {
        let actual = Sound { input: "fixture".into(), mic: 0.4, mic_muted: true, ..Default::default() };
        let held_preview = Sound { mic: 0.75, ..actual.clone() };
        assert_ne!(held_preview, actual);
        // Same driver read while held was already recorded by the worker.
        assert!(!sound_snapshot_due(&actual, &actual, false));
        let mut next = Cmd::Mic(0.75);
        let mut force = false;
        assert!(merge_mic_volume(&mut next, &Cmd::MicReadback, &mut force));
        assert!(sound_snapshot_due(&actual, &actual, force));
        assert!(merge_mic_volume(&mut next, &Cmd::Mic(0.6), &mut force));
        assert!(merge_mic_volume(&mut next, &Cmd::MicReadback, &mut force));
        assert!(matches!(next, Cmd::Mic(v) if v == 0.6));
        assert!(force);

        let mut next = Cmd::MicReadback;
        let mut force = volume_readback_requested(&next);
        assert!(force);
        assert!(merge_mic_volume(&mut next, &Cmd::MicReadback, &mut force));
        assert!(matches!(next, Cmd::MicReadback));
        assert!(mic_sample_requested(true, &next));
        assert!(!mic_sample_requested(false, &next));
        assert!(merge_mic_volume(&mut next, &Cmd::Mic(0.2), &mut force));
        assert!(matches!(next, Cmd::Mic(v) if v == 0.2));
        assert!(force);
        assert!(mic_sample_requested(false, &next));
        assert!(mic_sample_requested(false, &Cmd::ToggleMic));

        for barrier in [Cmd::ToggleMic, Cmd::Watch(false), Cmd::Watch(true),
            Cmd::Device(EndpointKind::Input, "replacement".into()), Cmd::Volume(0.5),
            Cmd::VolumeReadback, Cmd::ToggleMute, Cmd::Step(1), Cmd::Session("app".into(), 0.75),
            Cmd::SessionReadback("app".into()), Cmd::Route("app".into(), None)] {
            let mut next = Cmd::Mic(0.75);
            let mut force = false;
            assert!(!merge_mic_volume(&mut next, &barrier, &mut force));
            assert!(matches!(next, Cmd::Mic(v) if v == 0.75));
            assert!(!force);
            let mut next = barrier;
            assert!(!merge_mic_volume(&mut next, &Cmd::MicReadback, &mut force));
            assert!(!force);
            assert!(!merge_master_volume(&mut next, &Cmd::MicReadback, &mut force));
            assert!(merge_session_volume(&mut next, Cmd::MicReadback, &mut force).is_err());
            assert!(!force);
        }
    }

    #[test]
    fn endpoint_scan_preserves_healthy_rows_without_partial_write_authority() {
        let d = |id: &str| Device { id: id.into(), name: "same friendly name".into(), headphones: false };
        let before = d("speaker-before");
        let after = d("speaker-after");
        let rows = [Ok(before.clone()), Err("endpoint went away during enumeration"), Ok(after.clone())];
        let scan = EndpointScan::from_rows(rows.clone());
        assert_eq!(scan.rows, [before.clone(), after.clone()]);
        assert!(scan.complete_rows().is_empty());
        assert!(unique_device(scan.complete_rows(), "speaker-after").is_none());
        // The old first-failure collection erased both healthy endpoints.
        assert!(rows.into_iter().collect::<std::result::Result<Vec<_>, _>>().unwrap_or_default().is_empty());

        let complete = EndpointScan::from_rows([Ok::<_, ()>(before), Ok(after)]);
        assert_eq!(complete.complete_rows(), complete.rows.as_slice());
        assert!(unique_device(complete.complete_rows(), "speaker-after").is_some());
        assert!(EndpointScan::default().complete_rows().is_empty());
    }

    #[test]
    fn endpoint_choice_is_exact_unique_and_flow_bound() {
        let d = |id: &str| Device { id: id.into(), name: "same friendly name".into(), headphones: false };
        let mut sound = Sound { devices: vec![d("speaker-a"), d("speaker-b")], inputs: vec![d("mic-a")],
            device: "speaker-b".into(), input: "mic-a".into(), ..Default::default() };
        assert_eq!(sound.selected_endpoint(EndpointKind::Output), "speaker-b");
        assert_eq!(sound.endpoint(EndpointKind::Output, "speaker-a").map(|d|d.id.as_str()), Some("speaker-a"));
        assert!(sound.endpoint(EndpointKind::Input, "speaker-a").is_none());
        assert!(sound.endpoint(EndpointKind::Output, "same friendly name").is_none());
        assert!(sound.endpoint(EndpointKind::Output, "").is_none());
        sound.devices.push(d("speaker-a"));
        assert!(sound.endpoint(EndpointKind::Output, "speaker-a").is_none());
        assert!(sound.endpoint(EndpointKind::Output, "speaker-b").is_some());
        sound.inputs.clear();
        assert!(sound.endpoint(EndpointKind::Input, "mic-a").is_none());
    }
    #[test]
    #[ignore = "read-only Windows 11 probe; requires at least one application with an audio session"]
    fn live_policy_reads_without_changing_routing() {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
        let policy = route::Policy::open().expect("Windows must expose the expected audio routing interface");
        let e = enumerator().unwrap();
        let outputs = devices(&e, eRender).unwrap();
        let queries: Vec<_> = all_controls(&e, outputs.complete_rows(), "")
            .into_iter()
            .filter(|(_, _, exe, pid)| !exe.is_empty() && *pid > 0)
            .map(|(_, _, _, pid)| policy.preferred(pid))
            .collect();
        println!("lookups: {}, rejected: {:?}", queries.len(), queries.iter().filter_map(|r| r.as_ref().err().map(|error| error.code())).collect::<Vec<_>>());
        assert!(queries.iter().any(|r| r.as_ref().is_ok_and(|id| id.as_ref().is_none_or(|s| !s.is_empty()))));
    }

    #[test]
    #[ignore = "inspect local Windows audio devices"]
    fn live_devices() {
        let (tx, rx) = std::sync::mpsc::channel();
        let control = super::start(std::sync::Arc::new(move |sound| {
            let _ = tx.send(sound);
        }));
        control.send(super::Cmd::Watch(true)).unwrap();
        for _ in 0..4 {
            let s = rx.recv_timeout(std::time::Duration::from_secs(4)).unwrap();
            if !s.inputs.is_empty() {
                println!(
                    "outputs {} inputs {} sessions {} explorer {} system {}",
                    s.devices.len(),
                    s.inputs.len(),
                    s.sessions.len(),
                    s.sessions.iter().any(|a| a.exe.to_ascii_lowercase().ends_with("explorer.exe")),
                    s.sessions.iter().any(|a| a.exe.is_empty())
                );
                assert!(!s.input.is_empty() && !s.device.is_empty());
                return;
            }
        }
        panic!("no active input");
    }
    #[test]
    fn native_mix_adapter_distinguishes_float_from_pcm_and_short_extensions() {
        assert_eq!((size_of::<WAVEFORMATEX>(),size_of::<WAVEFORMATEXTENSIBLE>()),(18,40));
        let basic=WAVEFORMATEX{wFormatTag:visualizer::IEEE_FLOAT,nChannels:2,nSamplesPerSec:48000,nAvgBytesPerSec:384000,nBlockAlign:8,wBitsPerSample:32,cbSize:0};
        unsafe{
            assert!(inspect_mix(std::ptr::null()).is_none());
            assert!(inspect_mix(&basic).is_some());
            let pcm=WAVEFORMATEX{wFormatTag:1,..basic};
            assert!(inspect_mix(&pcm).is_none(),"32-bit PCM is not float");
            let short=WAVEFORMATEX{wFormatTag:visualizer::EXTENSIBLE,cbSize:21,..basic};
            assert!(inspect_mix(&short).is_none(),"do not access an unproved extension");
            let ext=WAVEFORMATEXTENSIBLE{Format:WAVEFORMATEX{wFormatTag:visualizer::EXTENSIBLE,cbSize:22,..basic},
                Samples:WAVEFORMATEXTENSIBLE_0{wValidBitsPerSample:32},dwChannelMask:3,SubFormat:KSDATAFORMAT_SUBTYPE_IEEE_FLOAT};
            assert!(inspect_mix(std::ptr::addr_of!(ext).cast()).is_some());
            let wrong=WAVEFORMATEXTENSIBLE{SubFormat:GUID::zeroed(),..ext};
            assert!(inspect_mix(std::ptr::addr_of!(wrong).cast()).is_none());
        }
    }
}

#[cfg(test)]
mod route_notice_tests {
    use super::Sound;
    #[test]
    fn notice_survives_a_deferred_slider_snapshot_without_duplicates() {
        let mut shown = Sound { volume: 0.7, ..Default::default() };
        let mut incoming = Sound { volume: 0.2, route_error: Some((7, "fixture warning".into())), ..Default::default() };
        assert_eq!(shown.accept_route_notice(&incoming).as_deref(), Some("fixture warning"));
        assert_eq!(shown.volume, 0.7);
        assert_eq!(shown.route_error, incoming.route_error);
        assert_eq!(shown.accept_route_notice(&incoming), None);
        incoming.route_error = Some((8, "fixture warning".into()));
        assert_eq!(shown.accept_route_notice(&incoming).as_deref(), Some("fixture warning"));
        incoming.route_error = None;
        assert_eq!(shown.accept_route_notice(&incoming), None);
        assert!(shown.route_error.is_none());
        assert_eq!(shown.volume, 0.7);
    }
}

#[implement(IAudioEndpointVolumeCallback, IMMNotificationClient, IAudioSessionNotification, IAudioSessionEvents)]
struct MicListener(Box<dyn Fn()+Send+Sync>);
impl IAudioEndpointVolumeCallback_Impl for MicListener_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        self.0();
        Ok(())
    }
}
impl IMMNotificationClient_Impl for MicListener_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        self.0();
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        self.0();
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
        self.0();
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}
impl IAudioSessionNotification_Impl for MicListener_Impl {
    fn OnSessionCreated(&self, _: Ref<IAudioSessionControl>) -> Result<()> {
        self.0();
        Ok(())
    }
}
impl IAudioSessionEvents_Impl for MicListener_Impl {
    fn OnStateChanged(&self, _: AudioSessionState) -> Result<()> {
        self.0();
        Ok(())
    }
    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Result<()> {
        self.0();
        Ok(())
    }
    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Result<()> {
        Ok(())
    }
}

/// Tracks which programs use a microphone.
pub struct Ears {
    e: IMMDeviceEnumerator,
    listener: ComObject<MicListener>,
    /// Our event subscriptions. Must be kept alive, and renewed on each call to `recording`.
    held: Vec<(IAudioSessionManager2, Vec<Control>)>,
}
impl Ears {
    /// `changed` is called on other threads and must return at once. After it, ask `recording` again.
    pub fn new(changed: impl Fn() + Send + Sync + 'static) -> Result<Ears> {
        let ears = Ears { e: enumerator()?, listener: ComObject::new(MicListener(Box::new(changed))), held: vec![] };
        unsafe { ears.e.RegisterEndpointNotificationCallback(&ears.listener.to_interface::<IMMNotificationClient>())? };
        Ok(ears)
    }
    /// Register before reading so we don't miss any events.
    pub fn recording(&mut self) -> Vec<String> {
        let (on_new, on_state): (IAudioSessionNotification, IAudioSessionEvents) = (self.listener.to_interface(), self.listener.to_interface());
        let mut out = vec![];
        unsafe {
            for (m, list) in self.held.drain(..) {
                let _ = m.UnregisterSessionNotification(&on_new);
                list.iter().for_each(|c| drop(c.0.UnregisterAudioSessionNotification(&on_state)));
            }
            let Ok(all) = self.e.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) else { return out };
            for d in (0..all.GetCount().unwrap_or(0)).filter_map(|i| all.Item(i).ok()) {
                let Ok(m) = d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
                let _ = m.RegisterSessionNotification(&on_new);
                // Looks unused, but Windows only reports new sessions after we've counted the existing ones...
                let _ = m.GetSessionEnumerator().and_then(|l| l.GetCount());
                let list = controls(&d).unwrap_or_default();
                list.iter().for_each(|c| drop(c.0.RegisterAudioSessionNotification(&on_state)));
                out.extend(list.iter().filter_map(|(c,_,exe,pid)|{
                    if *pid==0 || exe.is_empty() || c.GetState().ok()!=Some(AudioSessionStateActive)
                        || c.GetProcessId().ok()!=Some(*pid) || process_path(*pid).as_ref()!=Some(exe){return None;}
                    Some(exe.clone())
                }));
                self.held.push((m, list));
            }
        }
        out.sort();
        out.dedup();
        out
    }
}

impl Drop for Ears {
    fn drop(&mut self){
        unsafe {
            let _=self.e.UnregisterEndpointNotificationCallback(&self.listener.to_interface::<IMMNotificationClient>());
            let changed=self.listener.to_interface::<IAudioSessionEvents>();
            for (manager,rows) in self.held.drain(..){
                let _=manager.UnregisterSessionNotification(&self.listener.to_interface::<IAudioSessionNotification>());
                for row in rows {let _=row.0.UnregisterAudioSessionNotification(&changed);}
            }
        }
    }
}
