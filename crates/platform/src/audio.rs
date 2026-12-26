//! Volume, outputs, per-app volume, and the live levels behind the music animation.
#![allow(non_snake_case)] // for `IPolicyConfig`, whose names are not ours
use crate::util::{process_path, take};
use crate::Post;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::Duration;
use windows::core::*;
use windows::Win32::Devices::Properties::DEVPKEY_Device_FriendlyName;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;

#[path = "audio_route.rs"]
mod route;
#[path = "audio_spotify_session.rs"] mod spotify_session;
pub use spotify_session::{SpotifySessionMixer,SpotifySessionReading,SpotifySessionError};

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
    pub sessions: Vec<Session>,
    pub routing: bool,
    /// Report a failed user action once, even if the surrounding snapshot is delayed.
    pub route_error: Option<(u64, String)>,
}
impl Sound {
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
    ToggleMic,
    Refresh,
    Volume(f32),
    /// Change by hundredths.
    Step(i32),
    ToggleMute,
    Device(String),
    Session(String, f32),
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
        let _ = self.0.send(Cmd::Refresh);
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        let _ = self.0.send(Cmd::Refresh);
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        let _ = self.0.send(Cmd::Refresh);
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
        let _ = self.0.send(Cmd::Refresh);
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

fn enumerator() -> Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}
fn devices(e: &IMMDeviceEnumerator, flow: EDataFlow) -> Result<Vec<Device>> {
    unsafe {
        let c = e.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
        let mut out = vec![];
        for i in 0..c.GetCount()? {
            let d = c.Item(i)?;
            let p = d.OpenPropertyStore(STGM_READ)?;
            let key = PROPERTYKEY { fmtid: DEVPKEY_Device_FriendlyName.fmtid, pid: DEVPKEY_Device_FriendlyName.pid };
            let form = p.GetValue(&PKEY_AudioEndpoint_FormFactor).ok().and_then(|v| u32::try_from(&v).ok()).unwrap_or(1);
            out.push(Device { id: take(d.GetId()?), name: p.GetValue(&key)?.to_string(), headphones: matches!(form as i32, 3 | 5) });
        }
        Ok(out)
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
    out.sort_by_key(|s| (s.exe.is_empty(), !s.playing, s.exe.to_lowercase()));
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

/// Runs until the sender is dropped.
pub fn start(post: Post<Sound>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    let own = tx.clone();
    crate::util::thread("sound", move || unsafe {
        let Ok(e) = enumerator() else { return };
        let on_volume: IAudioEndpointVolumeCallback = Listener(own.clone()).into();
        let on_device: IMMNotificationClient = Listener(own.clone()).into();
        let _ = e.RegisterEndpointNotificationCallback(&on_device);
        let policy = route::Policy::open().ok();
        let mut route_serial = 0_u64;
        let mut route_error = None;
        let mut open: Option<(IMMDevice, IAudioEndpointVolume, String)> = None;
        let mut last = Sound::default();
        let mut watch = false;
        let mut next = Cmd::Refresh;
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
            let controls = if watch || matches!(next, Cmd::Session(..) | Cmd::SessionMute(..) | Cmd::Route(..)) {
                all_controls(&e, &outputs, &id)
            } else {
                vec![]
            };
            if let Some((_, v, _)) = &open {
                match &next {
                    Cmd::Volume(x) => {
                        let _ = v.SetMasterVolumeLevelScalar(x.clamp(0.0, 1.0), std::ptr::null());
                        let _ = v.SetMute(*x <= 0.001, std::ptr::null());
                    }
                    Cmd::Step(n) => {
                        let now = v.GetMasterVolumeLevelScalar().unwrap_or(0.0);
                        let x = ((now * 100.0).round() + *n as f32) / 100.0;
                        let _ = v.SetMasterVolumeLevelScalar(x.clamp(0.0, 1.0), std::ptr::null());
                        let _ = v.SetMute(x <= 0.001, std::ptr::null());
                    }
                    Cmd::ToggleMute => {
                        let m = v.GetMute().is_ok_and(|m| m.as_bool());
                        let _ = v.SetMute(!m, std::ptr::null());
                    }
                    _ => {}
                }
            }
            match &next {
                Cmd::Device(id) => {
                    if let Ok(p) = CoCreateInstance::<_, IPolicyConfig>(&POLICY, None, CLSCTX_ALL) {
                        let id = HSTRING::from(id);
                        for role in [eConsole, eMultimedia, eCommunications] {
                            let _ = p.SetDefaultEndpoint(PCWSTR(id.as_ptr()), role).ok();
                        }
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
                    route_error = route_app(policy.as_ref(), &controls, &outputs, exe, output.as_deref()).err().map(|error| (route_serial, error));
                }
                _ => {}
            }
            let mut now = Sound { device: id, devices: outputs, routing: policy.is_some(), route_error: route_error.clone(), ..Default::default() };
            if watch || matches!(next, Cmd::ToggleMic | Cmd::Mic(_)) {
                now.inputs = devices(&e, eCapture).unwrap_or_default();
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
            if now != last {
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
            // A dragged slider sends many values; only the latest matters.
            while let Ok(c) = rx.try_recv() {
                match (&next, &c) {
                    (_, Cmd::Refresh) => {}
                    (Cmd::Refresh, _) | (Cmd::Mic(_), Cmd::Mic(_)) | (Cmd::Volume(_), Cmd::Volume(_)) => next = c,
                    (Cmd::Session(a, _), Cmd::Session(b, _)) if a == b => next = c,
                    (Cmd::Step(a), Cmd::Step(b)) => next = Cmd::Step(a + b),
                    _ => {
                        kept = Some(c);
                        break;
                    }
                }
            }
        }
        let _ = e.UnregisterEndpointNotificationCallback(&on_device);
    });
    tx
}
pub const BANDS: usize = 5;
static LISTENING: AtomicU32 = AtomicU32::new(0);

/// Listen to what is being played and report how loud each band is, about 30 times a second.
/// Only the loudness leaves this function; the sound itself is thrown away.
pub fn listen(post: Post<[f32; BANDS]>) {
    let me = LISTENING.fetch_add(1, Relaxed) + 1;
    crate::util::thread("levels", move || {
        while LISTENING.load(Relaxed) == me {
            // The output may change or vanish; start over with whatever is there.
            let _ = capture(me, &post);
            if LISTENING.load(Relaxed) == me {
                // A disappeared or unsupported endpoint must leave the bars flat
                // while we wait to retry, not frozen at its last nonzero sample.
                post([0.0; BANDS]);
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    });
}
pub fn stop_listening() {
    LISTENING.fetch_add(1, Relaxed);
}

const N: usize = 1024;
fn capture(me: u32, post: &Post<[f32; BANDS]>) -> Result<()> {
    unsafe {
        let d = enumerator()?.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        let c: IAudioClient = d.Activate(CLSCTX_ALL, None)?;
        let f = c.GetMixFormat()?;
        let (channels, rate, bits) = ((*f).nChannels as usize, (*f).nSamplesPerSec as f32, (*f).wBitsPerSample);
        let r = c.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 2_000_000, 0, f, None);
        CoTaskMemFree(Some(f as _));
        r?;
        // The shared mix is always 32-bit float.
        if bits != 32 || channels == 0 {
            return Ok(());
        }
        let cap: IAudioCaptureClient = c.GetService()?;
        c.Start()?;
        let mut ring = vec![0f32; N];
        let mut at = 0;
        let mut out = [0f32; BANDS];
        let mut quiet = 0;
        while LISTENING.load(Relaxed) == me {
            std::thread::sleep(Duration::from_millis(33));
            let mut any = false;
            while cap.GetNextPacketSize()? > 0 {
                let (mut p, mut n, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                cap.GetBuffer(&mut p, &mut n, &mut flags, None, None)?;
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || p.is_null();
                for i in 0..n as usize {
                    let s = if silent { 0.0 } else { (0..channels).map(|k| *(p as *const f32).add(i * channels + k)).sum::<f32>() / channels as f32 };
                    ring[at] = s;
                    at = (at + 1) % N;
                }
                any |= n > 0 && !silent;
                cap.ReleaseBuffer(n)?;
            }
            let now = if any { bands(&ring, at, rate) } else { [0.0; BANDS] };
            for (o, n) in out.iter_mut().zip(now) {
                // Up at once, down gently.
                *o = if n > *o { *o + (n - *o) * 0.65 } else { *o * 0.80 + n * 0.20 };
            }
            quiet = if out.iter().all(|v| *v < 0.01) { quiet + 1 } else { 0 };
            if LISTENING.load(Relaxed) == me {
                if quiet < 4 {
                    post(out);
                } else if quiet == 4 {
                    // Send the exact idle value once before suppressing silent packets.
                    out = [0.0; BANDS];
                    post(out);
                }
            }
        }
        c.Stop()
    }
}

/// Loudness of five bands, 0–1, from the last `N` samples.
fn bands(ring: &[f32], at: usize, rate: f32) -> [f32; BANDS] {
    let mut re: Vec<f32> = (0..N).map(|i| ring[(at + i) % N] * (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos())).collect();
    let mut im = vec![0f32; N];
    fft(&mut re, &mut im);
    const EDGES: [f32; BANDS + 1] = [50.0, 160.0, 400.0, 1000.0, 3000.0, 10000.0];
    std::array::from_fn(|b| {
        let i = |hz: f32| ((hz * N as f32 / rate) as usize).clamp(1, N / 2 - 1);
        let (lo, hi) = (i(EDGES[b]), i(EDGES[b + 1]).max(i(EDGES[b]) + 1));
        let peak = (lo..hi).map(|k| re[k].hypot(im[k])).fold(0.0, f32::max) / (N as f32 / 4.0);
        // Music gets quieter towards the treble; lift it so that all bars dance.
        let db = 20.0 * (peak * (1.0 + b as f32 * 0.9)).max(1e-6).log10();
        ((db + 52.0) / 46.0).clamp(0.0, 1.0)
    })
}
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let (ws, wc) = (-std::f32::consts::TAU / len as f32).sin_cos();
        for s in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0f32, 0.0f32);
            for k in s..s + len / 2 {
                let m = k + len / 2;
                let (tr, ti) = (re[m] * cr - im[m] * ci, re[m] * ci + im[m] * cr);
                (re[m], im[m]) = (re[k] - tr, im[k] - ti);
                re[k] += tr;
                im[k] += ti;
                (cr, ci) = (cr * wc - ci * ws, cr * ws + ci * wc);
            }
        }
        len <<= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "read-only Windows 11 probe; requires at least one application with an audio session"]
    fn live_policy_reads_without_changing_routing() {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
        let policy = route::Policy::open().expect("Windows must expose the expected audio routing interface");
        let e = enumerator().unwrap();
        let outputs = devices(&e, eRender).unwrap();
        let queries: Vec<_> = all_controls(&e, &outputs, "")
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
    fn a_tone_lights_up_its_band() {
        for (hz, band) in [(90.0, 0), (250.0, 1), (700.0, 2), (2000.0, 3), (6000.0, 4)] {
            let ring: Vec<f32> = (0..N).map(|i| (std::f32::consts::TAU * hz * i as f32 / 48000.0).sin() * 0.5).collect();
            let b = bands(&ring, 0, 48000.0);
            let top = (0..BANDS).max_by(|x, y| b[*x].total_cmp(&b[*y])).unwrap();
            assert_eq!(top, band, "{hz} Hz: {b:?}");
        }
        assert_eq!(bands(&vec![0.0; N], 0, 48000.0), [0.0; BANDS]);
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
