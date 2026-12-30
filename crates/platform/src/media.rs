//! What is playing, from whichever app plays it.
use crate::image::{self, Pixels};
use crate::Post;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, atomic::Ordering};
use std::time::Instant;
use windows_future::{AsyncStatus, IAsyncOperation};
use windows::core::*;
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::*;
use windows::Storage::Streams::*;

type Session = GlobalSystemMediaTransportControlsSession;
type Manager = GlobalSystemMediaTransportControlsSessionManager;

#[path = "media_refresh.rs"]
mod refresh;
#[path="media_progress.rs"]
mod progress;
#[path = "media_deadline.rs"]
mod deadline;
#[path="media_pill.rs"]
mod pill;
pub use pill::{PillButton,PillTicket,retire as retire_pill_hover,current as pill_hover_current};
use deadline::{ART_RESERVE, COMMAND_BUDGET, COVER_LIMIT, Chunks, Phase, SampleProof, WaitError};
pub use progress::ProgressObservation;
pub use refresh::{Consumer, RefreshGate, RefreshLease, RefreshTarget, transient_previous, transport_source, visible_consumer};
use refresh::{ArtworkRetry, SongEvidence, ToggleMode, retry_explicit, toggle_mode};

/// The selected session serial is independent from the display demand lease.
/// It allows the UI to distinguish a same-session transient from replacement.
#[derive(Clone, Debug)]
pub struct Update {
    pub source: u64,
    pub track: Option<Track>,
    pub transient: bool,
}
impl Update {
    fn missing(source: u64, transient: bool) -> Self {
        Self { source, track: None, transient }
    }
}
#[derive(Clone, Debug)]
pub enum MediaEvent {
    Observed(Update),
    Refreshed(RefreshLease, Update),
    // Native proof expired/replaced. Not a song-change signal for an
    // unrelated provider/library worker and never a transport fallback.
    Invalidated { source:u64, lease:Option<RefreshLease> },
}

#[derive(Clone, Debug)]
pub struct Track {
    pub app: String,
    pub title: String,
    pub artist: String,
    pub cover: Option<Arc<Pixels>>,
    pub playing: bool,
    /// Seconds at the moment `at`.
    pub position: f64,
    pub duration: f64,
    pub at: Instant,
    /// Optional passive timeline evidence; not the existing seek/control lease.
    pub pill_progress:Option<ProgressObservation>,
    pub can_next: bool,
    pub can_prev: bool,
    pub can_toggle:bool,
    /// Explicit Play (true) or Pause (false) from the already-read native
    /// capability and known phase. A toggle-only player lends no receipt.
    pub pill_explicit_play:Option<bool>,
    pub can_seek: bool,
    /// How many apps offer something to play.
    pub sources: usize,
}
impl Track {
    pub fn now(&self) -> f64 {
        let p = self.position + if self.playing { self.at.elapsed().as_secs_f64() } else { 0.0 };
        if self.duration > 0.0 {
            p.min(self.duration)
        } else {
            p
        }
    }
}
impl PartialEq for Track {
    fn eq(&self, o: &Self) -> bool {
        let same_cover = match (&self.cover, &o.cover) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        same_cover
            && (&self.app, &self.title, &self.artist, self.playing, self.duration, self.can_next, self.can_prev, self.can_toggle,self.pill_explicit_play,self.can_seek, self.sources)
                == (&o.app, &o.title, &o.artist, o.playing, o.duration, o.can_next, o.can_prev,o.can_toggle,o.pill_explicit_play,o.can_seek, o.sources)
            && (self.now() - o.now()).abs() < 1.5
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    /// Sessions came or went; look again.
    Sessions,
    /// Something about the current one changed.
    Changed,
    /// Title or cover changed.
    Song,
    Toggle,
    Next,
    Prev,
    Seek(f64),
    /// Follow the next app that has something to play.
    Other,
    Players,
    Preview(u64, Button),
    /// Supplemental metadata only, for the current composed consumer.
    Refresh(RefreshLease),
    /// Existing transport, bound at render time to one selected session.
    Bound(u64, TransportAction),
    /// The explicitly clicked, currently rendered non-Spotify hover only.
    Pill(PillTicket),
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TransportAction { Toggle, Next, Prev, Seek(f64) }
impl Cmd {
    pub fn bind(self, source:u64)->Self {
        match self {
            Self::Toggle=>Self::Bound(source,TransportAction::Toggle),
            Self::Next=>Self::Bound(source,TransportAction::Next),
            Self::Prev=>Self::Bound(source,TransportAction::Prev),
            Self::Seek(t)=>Self::Bound(source,TransportAction::Seek(t)),
            cmd=>cmd,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Button {
    Previous,
    Play,
    Pause,
    Next,
}

/// Window previews need only the transport state, even for players that are not current.
#[derive(Clone, Debug, PartialEq)]
pub struct Player {
    pub key: u64,
    pub app: String,
    pub playing: bool,
    pub can_play_pause: bool,
    pub can_prev: bool,
    pub can_next: bool,
}

struct Transport {
    key: u64,
    app: String,
    session: Session,
    token: i64,
}
impl Transport {
    fn new(key: u64, session: Session, tx: &Sender<Cmd>) -> Result<Self> {
        let app = session.SourceAppUserModelId()?.to_string();
        let tx = tx.clone();
        let token = session.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
            let _ = tx.send(Cmd::Players);
            Ok(())
        }))?;
        Ok(Self { key, app, session, token })
    }

    fn state(&self) -> Result<Player> {
        let info = self.session.GetPlaybackInfo()?;
        let c = info.Controls()?;
        let playing = info.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
        Ok(Player {
            key: self.key,
            app: self.app.clone(),
            playing,
            can_play_pause: c.IsPlayPauseToggleEnabled()? || if playing { c.IsPauseEnabled()? } else { c.IsPlayEnabled()? },
            can_prev: c.IsPreviousEnabled()?,
            can_next: c.IsNextEnabled()?,
        })
    }

    fn press(&self, button: Button, live: impl Fn()->bool) -> Result<()> {
        if !live(){return Ok(());}
        let s = &self.session;
        let info = s.GetPlaybackInfo()?;
        let c = info.Controls()?;
        let playing = info.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
        match button {
            Button::Previous if c.IsPreviousEnabled()? && live() => {
                s.TrySkipPreviousAsync()?;
            }
            Button::Next if c.IsNextEnabled()? && live() => {
                s.TrySkipNextAsync()?;
            }
            Button::Pause if playing && c.IsPauseEnabled()? && live() => {
                s.TryPauseAsync()?;
            }
            Button::Play if !playing && c.IsPlayEnabled()? && live() => {
                s.TryPlayAsync()?;
            }
            Button::Play | Button::Pause if playing == (button == Button::Pause) && c.IsPlayPauseToggleEnabled()? && live() => {
                s.TryTogglePlayPauseAsync()?;
            }
            _ => {}
        }
        Ok(())
    }
}
impl Drop for Transport {
    fn drop(&mut self) {
        let _ = self.session.RemovePlaybackInfoChanged(self.token);
    }
}

const TICKS: f64 = 1e7;

// Keep one monotonic budget for the command, not a fresh timeout for each
// thumbnail chunk or fallback. WinRT Cancel is best-effort; neither a late
// result nor a timed-out mutation is evidence to retry. Synchronous COM
// methods cannot be preempted here: reject late results on their return.
fn within(until: Instant, live: &impl Fn()->bool) -> bool {
    live() && Instant::now() < until
}
fn answer<T: RuntimeType + 'static>(
    ask: impl FnOnce()->Result<IAsyncOperation<T>>, until: Instant, live: &impl Fn()->bool,
) -> Result<T> {
    use windows::Win32::Foundation::{E_ABORT, E_FAIL};
    if !within(until, live) {return Err(Error::from_hresult(E_ABORT));}
    let operation=ask()?;
    deadline::wait(
        || operation.Status().map(|status| match status {
            AsyncStatus::Started => Phase::Pending,
            AsyncStatus::Completed => Phase::Completed,
            _ => Phase::Failed,
        }),
        || operation.GetResults(),
        || {let _=operation.Cancel();},
        || live().then(||until.checked_duration_since(Instant::now())).flatten().filter(|d|!d.is_zero()),
        std::thread::sleep,
    ).map_err(|why| match why {
        WaitError::Stopped => Error::from_hresult(E_ABORT),
        WaitError::Failed => Error::from_hresult(E_FAIL),
        WaitError::Provider(e) => e,
    })
}

fn cover(r: &IRandomAccessStreamReference, until: Instant, live: &impl Fn()->bool) -> Option<Pixels> {
    let stream = answer(||r.OpenReadAsync(),until,live).ok()?;
    if !within(until,live){return None;}
    let mut chunks=Chunks::new(stream.Size().ok(),COVER_LIMIT)?;
    if !within(until,live){return None;}
    let input=stream.GetInputStreamAt(0).ok()?;
    if !within(until,live){return None;}
    let rd=DataReader::CreateDataReader(&input).ok()?;
    if !within(until,live){return None;}
    // Partial reads are legal; only an actual zero-byte EOF completes the
    // image. Some providers report Size=0 or cannot determine it up front.
    rd.SetInputStreamOptions(InputStreamOptions::Partial).ok()?;
    let mut bytes=Vec::new();
    while let Some(want)=chunks.next() {
        let got=answer(||rd.LoadAsync(want),until,live).ok()?;
        chunks.accept(got)?;
        if !within(until,live)||rd.UnconsumedBufferLength().ok()?!=got{return None;}
        if got==0 {break;}
        let start=bytes.len();
        let count=got as usize;
        let next=start.checked_add(count)?;
        if next>bytes.capacity() {
            let reserve=bytes.capacity().saturating_mul(2).max(next).min(COVER_LIMIT);
            bytes.try_reserve_exact(reserve.checked_sub(start)?).ok()?;
        }
        bytes.resize(next,0);
        if !within(until,live){return None;}
        rd.ReadBytes(&mut bytes[start..]).ok()?;
        if !within(until,live){return None;}
    }
    if !chunks.done()||!within(until,live){return None;}
    let art=image::decode_bounded_scaled(&bytes,400,8_000_000).ok()?;
    within(until,live).then_some(art)
}

struct Watch {
    session: Session,
    tokens: [Option<i64>; 3],
}
impl Watch {
    fn new(session: Session) -> Self {
        Self { session, tokens: [None; 3] }
    }
    // A provider can expose metadata even when one event registration fails.
    // Retry only missing callbacks, never duplicate a successful token.
    fn subscribe(&mut self, tx: &Sender<Cmd>, live: impl Fn() -> bool) {
        let send = |c: Cmd| {
            let tx = tx.clone();
            move || {
                let _ = tx.send(c);
                Ok(())
            }
        };
        if self.tokens[0].is_none() && live() {
            let a = send(Cmd::Song);
            self.tokens[0] = self.session.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| a())).ok();
        }
        if self.tokens[1].is_none() && live() {
            let b = send(Cmd::Changed);
            self.tokens[1] = self.session.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| b())).ok();
        }
        if self.tokens[2].is_none() && live() {
            let c = send(Cmd::Changed);
            self.tokens[2] = self.session.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| c())).ok();
        }
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        if let Some(t) = self.tokens[0] { let _ = self.session.RemoveMediaPropertiesChanged(t); }
        if let Some(t) = self.tokens[1] { let _ = self.session.RemovePlaybackInfoChanged(t); }
        if let Some(t) = self.tokens[2] { let _ = self.session.RemoveTimelinePropertiesChanged(t); }
    }
}

fn name(s: &Session) -> String {
    s.SourceAppUserModelId().map(|h| h.to_string()).unwrap_or_default()
}
fn pill_session(s:&Session)->bool{
    let id=name(s);
    !id.trim().is_empty()&&!spotify_source(&id)
}
fn eligible(live: Vec<Session>, spotify_only: bool) -> Vec<Session> {
    live.into_iter().filter(|s| !spotify_only || spotify_source(&name(s))).collect()
}
fn selected(m: &Manager, all: &[Session], picked: Option<&str>, spotify_only: bool) -> Option<Session> {
    picked.filter(|_| !spotify_only)
        .and_then(|p| all.iter().find(|s| name(s) == p).cloned())
        .or_else(|| m.GetCurrentSession().ok().filter(|s| all.iter().any(|a| a == s)))
        .or_else(|| all.first().cloned())
}
fn same_session(watch: &Option<Watch>, chosen: &Option<Session>) -> bool {
    match (watch, chosen) {
        (None,None) => true,
        (Some(w),Some(c)) => w.session == *c,
        _ => false,
    }
}
#[derive(Clone, Default, PartialEq, Eq)]
struct SongKey {
    title: String,
    artist: String,
    album: String,
    album_artist: String,
    number: i32,
}
#[derive(Clone, Default)]
struct Song {
    key: SongKey,
    cover: Option<Arc<Pixels>>,
    artwork: ArtworkRetry,
    evidence: SongEvidence,
    present: bool,
}

impl Song {
    fn retire(&mut self, live: impl Fn(RefreshLease) -> bool) -> bool {
        let (metadata, artwork) = self.evidence.retired(live);
        if metadata {
            *self = Self::default();
        } else if artwork {
            self.cover = None;
            self.evidence.clear_artwork();
            self.artwork = ArtworkRetry::default();
        }
        metadata || artwork
    }
}

fn retire_sample(source:&mut u64,song:&mut Song,last:&mut Option<Track>,watch:&mut Option<Watch>,replaced:bool)->Update {
    let (next,drop_watch)=deadline::retired_source(*source,replaced);
    *source=next;
    *song=Default::default();
    *last=None;
    if drop_watch{*watch=None;}
    Update::missing(next,false)
}

fn invalidate_event(post:&Post<MediaEvent>,current:&impl Fn()->bool,source:&mut u64,song:&mut Song,
    last:&mut Option<Track>,watch:&mut Option<Watch>,replaced:bool)
{
    if !current()||watch.is_none(){return;}
    let update=retire_sample(source,song,last,watch,replaced);
    if current(){post(MediaEvent::Invalidated{source:update.source,lease:None});}
}

// Build the read on a local copy. A missing thumbnail must not suppress
// metadata, nor erase a known image for this exact still-live track.
fn sample_song(s: &Session, song: &mut Song, event: bool, lease: Option<RefreshLease>, until: Instant, live: &impl Fn() -> bool) -> bool {
    let Ok(p)=answer(||s.TryGetMediaPropertiesAsync(),until,live) else { song.present=false; return false; };
    if !within(until,live) { return false; }
    let key=SongKey {
        title: p.Title().map(|t|t.to_string()).unwrap_or_default(),
        artist: p.Artist().map(|t|t.to_string()).unwrap_or_default(),
        album: p.AlbumTitle().map(|t|t.to_string()).unwrap_or_default(),
        album_artist: p.AlbumArtist().map(|t|t.to_string()).unwrap_or_default(),
        number: p.TrackNumber().unwrap_or_default(),
    };
    if key.title.trim().is_empty() || !within(until,live) { song.present=false; return false; }
    let changed = song.key != key;
    if changed { *song = Song { key, ..Default::default() }; }
    song.present = true;
    song.evidence.metadata(lease, changed);
    if let Some(art_until)=until.checked_sub(ART_RESERVE) {
        if within(art_until,live) && song.artwork.due(Instant::now(), song.cover.is_some(), event) {
            let art=p.Thumbnail().ok().and_then(|t| cover(&t,art_until,live));
            if !within(until,live) { return false; }
            // Leave time for the title/control result and exact session
            // reproof. Artwork timeout alone never erases proved metadata.
            let art=art.filter(|_|within(art_until,live));
            song.artwork.complete(Instant::now(),art.is_some());
            if let Some(art)=art {
                let changed=song.cover.as_deref()!=Some(&art);
                if changed { song.cover=Some(Arc::new(art)); }
                song.evidence.artwork(lease,changed);
            }
        }
    }
    within(until,live)
}

fn subscribe_manager(m:&Manager, tokens:&mut [Option<i64>;2], own:&Sender<Cmd>, live:impl Fn()->bool) {
    if tokens[0].is_none() && live() {
        let send=own.clone();
        tokens[0]=m.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
            let _=send.send(Cmd::Sessions); Ok(())
        })).ok();
    }
    if tokens[1].is_none() && live() {
        let send=own.clone();
        tokens[1]=m.SessionsChanged(&TypedEventHandler::new(move |_, _| {
            let _=send.send(Cmd::Sessions); Ok(())
        })).ok();
    }
}

fn read(s: &Session, song: &Song, sources: usize, live:impl Fn()->bool) -> Result<Track> {
    let require=||if live(){Ok(())}else{Err(Error::from_hresult(windows::Win32::Foundation::E_ACCESSDENIED))};
    require()?;
    if !song.present { return Err(Error::from_hresult(windows::Win32::Foundation::E_FAIL)); }
    let app=s.SourceAppUserModelId()?.to_string();
    require()?;
    let started=Instant::now();
    let i = s.GetPlaybackInfo().ok();
    require()?;
    let c = i.as_ref().and_then(|i|i.Controls().ok());
    let phase = i.as_ref().and_then(|i|i.PlaybackStatus().ok());
    // Spotify can expose exact background metadata before the player
    // publishes controls; show it now but never manufacture transport.
    if !spotify_source(&app) && (c.is_none() || phase.is_none()) {
        return Err(Error::from_hresult(windows::Win32::Foundation::E_FAIL));
    }
    let c = c.filter(|_| phase.is_some());
    require()?;
    let playing = phase == Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing);
    // Some desktop providers expose metadata/transport before publishing a
    // timeline (especially when minimized). Missing optional timing must not
    // suppress the actual title and controls; no timeline means no seek bar.
    let timeline=(||->Result<(f64,f64,Option<ProgressObservation>)> {
        let t=s.GetTimelineProperties()?;
        let end=t.EndTime()?.Duration as f64/TICKS;
        let start=t.StartTime()?.Duration as f64/TICKS;
        let duration=(end-start).max(0.0);
        let stamp=t.LastUpdatedTime()?.UniversalTime as f64/TICKS-11_644_473_600.0;
        let raw=t.Position()?.Duration as f64/TICKS;
        let sampled=Instant::now();
        let now=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0,|d|d.as_secs_f64());
        let age=if playing&&stamp>1e9{(now-stamp).clamp(0.0,6.0*3600.0)}else{0.0};
        // GSMTC Position is relative to the provider timeline, current as
        // of LastUpdatedTime. The same already-read PlaybackInfo may report
        // an optional actual rate. Do not guess its rate or seek capability.
        let known_phase=matches!(phase,Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing|GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused));
        let progress=if PILL_PROGRESS.load(Ordering::Relaxed)&&known_phase&&stamp>1e9{
            let rate=if playing{i.as_ref().and_then(|v|v.PlaybackRate().ok()).and_then(|r|r.Value().ok())}else{None};
            ProgressObservation::native(raw-start,duration,now-stamp,playing,rate,started,sampled)
        }else{None};
        // Existing Home/Spotify seek behavior remains exactly as before.
        Ok(((raw+age).max(0.0),duration,progress))
    })().ok();
    let (position,duration,pill_progress)=timeline.unwrap_or((0.0,0.0,None));
    require()?;
    // These are the same three native capability getters the existing
    // can_toggle expression used. Retain the explicit receipt separately.
    let (toggle,play,pause)=c.as_ref().map_or((false,false,false),|c|(
        c.IsPlayPauseToggleEnabled().unwrap_or(false),c.IsPlayEnabled().unwrap_or(false),c.IsPauseEnabled().unwrap_or(false)));
    let pill_explicit_play=match phase{
        Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing) if pause=>Some(false),
        Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused
            |GlobalSystemMediaTransportControlsSessionPlaybackStatus::Stopped) if play=>Some(true),
        _=>None,
    };
    let track=Track {
        app,
        title: song.key.title.clone(),
        artist: song.key.artist.clone(),
        cover: song.cover.clone(),
        playing,
        position,duration,
        at: Instant::now(),
        pill_progress,
        can_next: c.as_ref().is_some_and(|c|c.IsNextEnabled().unwrap_or(false)),
        can_prev: c.as_ref().is_some_and(|c|c.IsPreviousEnabled().unwrap_or(false)),
        can_toggle:toggle_mode(playing,toggle,play,pause).is_some(),
        pill_explicit_play,
        can_seek: timeline.is_some() && duration > 0.0 && c.as_ref().is_some_and(|c|c.IsPlaybackPositionEnabled().unwrap_or(false)),
        sources,
    };
    require()?;
    Ok(track)
}

pub static SPOTIFY_ONLY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// Collection of optional passive timeline proof is off unless chosen; no
/// new worker, poll interval or provider API call is introduced.
pub static PILL_PROGRESS:std::sync::atomic::AtomicBool=std::sync::atomic::AtomicBool::new(false);
pub fn spotify_source(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    lower == "spotify" || lower == "spotify.exe" || lower.ends_with("\\spotify.exe") || lower.starts_with("spotifyab.spotifymusic_") || lower == "spotify.spotify"
}
#[test]
fn only_desktop_spotify() {
    assert!(spotify_source("Spotify.exe") && spotify_source("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"));
    assert!(!spotify_source("Chrome") && !spotify_source("YouTube") && !spotify_source("Microsoft.MicrosoftEdge"));
}
pub fn start(post: Post<Option<Track>>, post_players: Post<Vec<Player>>) -> Sender<Cmd> {
    // The standalone probe retains its original event-only interface.
    start_with_refresh(Arc::new(move |e| match e {
        MediaEvent::Observed(update) => post(update.track),
        MediaEvent::Refreshed(..) => {},
        MediaEvent::Invalidated {lease:None,..} => post(None),
        MediaEvent::Invalidated {lease:Some(_),..} => {},
    }), post_players, RefreshGate::default())
}

pub fn start_with_refresh(post: Post<MediaEvent>, post_players: Post<Vec<Player>>, gate: RefreshGate) -> Sender<Cmd> {
    let (tx, rx) = channel();
    let own = tx.clone();
    crate::util::thread("media", move || {
        let mut manager:Option<Manager>=None;
        let mut manager_tokens=[None;2];
        let mut attempted=false;
        let mut watch: Option<Watch> = None;
        let mut picked: Option<String> = None;
        let mut song:Song=Default::default();
        let mut last: Option<Track> = None;
        let mut source=0u64;
        let mut first=Some(Cmd::Sessions);
        let mut transports = Vec::new();
        let mut players = Vec::new();
        let mut sequence = 0;
        loop {
            let Some(mut cmd)=first.take().or_else(||rx.recv().ok()) else {break;};
            // Players announce every change several times over.
            while cmd==Cmd::Changed {
                match rx.try_recv() { Ok(c)=>cmd=c, Err(_)=>break }
            }
            let until=Instant::now()+COMMAND_BUDGET;
            let spotify_only=SPOTIFY_ONLY.load(Ordering::Relaxed);
            if let Cmd::Pill(ticket)=cmd {
                if spotify_only||!ticket.matches(source)||watch.is_none()||manager.is_none(){continue;}
            }
            let valid=|l:RefreshLease| gate.current(l) && SPOTIFY_ONLY.load(Ordering::Relaxed)==l.spotify_only();
            if song.retire(&valid) { last=None; }
            let lease=match cmd {Cmd::Refresh(l)=>Some(l),_=>None};
            let current=|| lease.is_none_or(&valid) && SPOTIFY_ONLY.load(Ordering::Relaxed)==spotify_only;
            let work=||within(until,&current);
            if !work() {
                if let Some(l)=lease {gate.finish(l);}
                continue;
            }
            // Initial failure used to kill the worker forever. An actual
            // composed consumer may retry; no new retry timer runs hidden.
            if manager.is_none() && (!attempted || lease.is_some()) && work() {
                attempted=true;
                manager=answer(Manager::RequestAsync,until,&current).ok();
                if let Some(m)=&manager {
                    if lease.is_none(){subscribe_manager(m,&mut manager_tokens,&own,&work);}
                    else if work(){
                        // Restore the original preview/session event baseline
                        // once after the previously failed manager recovers.
                        let _=own.send(Cmd::Sessions);
                    }
                }
            }
            let Some(m)=&manager else {
                if let Some(l)=lease {if current(){post(MediaEvent::Invalidated{source,lease:Some(l)});} gate.finish(l);}
                continue;
            };
            // Supplemental reads have a distinct, read-only path. Never
            // enter preview/transport handling or schedule a Web/provider read.
            if let Some(l)=lease {
                let mut manager_failed=false;
                let mut invalidated=false;
                if work() {
                    subscribe_manager(m,&mut manager_tokens,&own,&work);
                    let result=(|| {
                        if !work(){return None;}
                        let live:Vec<Session>=match m.GetSessions() {
                            Ok(v)=>v.into_iter().collect(),
                            Err(_)=>{
                                if !work(){return None;}
                                manager_failed=true;invalidated=true;
                                return Some(retire_sample(&mut source,&mut song,&mut last,&mut watch,true));
                            }
                        };
                        if !work(){return None;}
                        let all=eligible(live,l.spotify_only());
                        if !work(){return None;}
                        let chosen=selected(m,&all,picked.as_deref(),l.spotify_only());
                        if !work(){return None;}
                        let replaced=!same_session(&watch,&chosen);
                        if replaced {
                            source=source.checked_add(1)?;
                            song=Default::default(); last=None;
                            watch=chosen.map(Watch::new);
                            // Retire the earlier selection before an expensive
                            // metadata call, even if the new one has no title.
                            if work(){post(MediaEvent::Invalidated{source,lease:Some(l)});}
                        }
                        let Some(w)=&mut watch else {return Some(Update::missing(source,false));};
                        w.subscribe(&own,&work);
                        if !work(){return None;}
                        // Prepare locally. Do not write a revoked/unproved
                        // read into the ordinary event worker's metadata cache.
                        let mut sampled_song=song.clone();
                        let sampled=sample_song(&w.session,&mut sampled_song,false,Some(l),until,&current);
                        if !work(){return None;}
                        let track=if sampled {read(&w.session,&sampled_song,all.len(),&work).ok()} else {None};
                        if !work(){return None;}
                        // Re-prove exact selected object (not merely the app
                        // name) after blocking reads. Disappearance/another
                        // current session cannot retain the previous title.
                        let again:Vec<Session>=match m.GetSessions() {
                            Ok(v)=>v.into_iter().collect(),
                            Err(_)=>{
                                if !work(){return None;}
                                manager_failed=true;invalidated=true;
                                return Some(retire_sample(&mut source,&mut song,&mut last,&mut watch,true));
                            }
                        };
                        if !work(){return None;}
                        let all=eligible(again,l.spotify_only());
                        let exact=selected(m,&all,picked.as_deref(),l.spotify_only());
                        if !work(){return None;}
                        if exact.as_ref()!=Some(&w.session) {
                            invalidated=true;
                            return Some(retire_sample(&mut source,&mut song,&mut last,&mut watch,true));
                        }
                        let track=track.filter(|t|!t.title.trim().is_empty() && (!l.spotify_only()||spotify_source(&t.app)));
                        let transient=track.is_none() && !replaced;
                        // Only the still-exact session may retain a sample,
                        // even if its native player controls are temporarily absent.
                        song=sampled_song;
                        if track.is_none() { last=None; }
                        Some(Update{source,track,transient})
                    })();
                    if let Some(update)=result.filter(|_|work()){
                        if invalidated{post(MediaEvent::Invalidated{source:update.source,lease:Some(l)});}
                        else{post(MediaEvent::Refreshed(l,update));}
                    } else if current()&&!work() {
                        // No post-read source proof, so this is not the
                        // same-session grace. Clear unproved cache/control
                        // evidence through the read-only refresh event.
                        let update=retire_sample(&mut source,&mut song,&mut last,&mut watch,false);
                        if current(){post(MediaEvent::Invalidated{source:update.source,lease:Some(l)});}
                    }
                } else if current() {
                    let update=retire_sample(&mut source,&mut song,&mut last,&mut watch,false);
                    if current(){post(MediaEvent::Invalidated{source:update.source,lease:Some(l)});}
                }
                if manager_failed&&current(){
                    // A previously successful manager can disconnect after
                    // sleep/provider restart. Retire only our own callbacks
                    // and let the next coalesced visible tick reacquire it.
                    if let Some(t)=manager_tokens[0].take(){let _=m.RemoveCurrentSessionChanged(t);}
                    if let Some(t)=manager_tokens[1].take(){let _=m.RemoveSessionsChanged(t);}
                    watch=None;transports.clear();
                    // Callback removal/Drop can block. Retire our disconnected
                    // manager, but do not publish a player clear for a lease
                    // that expired meanwhile. Retain the last published list
                    // so the next successful Sessions event will reconcile it.
                    if current()&&!players.is_empty(){players.clear();post_players(Vec::new());}
                    manager=None;
                }
                gate.finish(l);
                continue;
            }
            if let Cmd::Bound(expected,_)=cmd {
                if !transport_source(expected,source,watch.is_some()){continue;}
            }
            // Preserve event-based playback and previews. Query on user
            // commands too: a session may retire before its notification.
            // If ordinary source proof runs out of budget, retire the old
            // render serial without inventing a disappearance/song change.
            macro_rules! require_budget {()=>{if !work(){
                invalidate_event(&post,&current,&mut source,&mut song,&mut last,&mut watch,false);
                continue;
            }}}
            require_budget!();
            let live:Vec<Session>=match m.GetSessions(){
                Ok(v)=>v.into_iter().collect(),
                Err(_)=>{
                    invalidate_event(&post,&current,&mut source,&mut song,&mut last,&mut watch,false);
                    continue;
                }
            };
            require_budget!();
            if cmd == Cmd::Sessions {
                let prepared:Vec<_> = live
                    .iter()
                    .filter_map(|s| {
                        if !work() || spotify_only && !s.SourceAppUserModelId().is_ok_and(|id| spotify_source(&id.to_string())) {
                            return None;
                        }
                        sequence += 1;
                        Transport::new(sequence, s.clone(), &own).ok()
                    })
                    .collect();
                require_budget!();
                transports=prepared;
            }
            require_budget!();
            if let Cmd::Preview(key, button) = cmd {
                let allowed = !spotify_only;
                if let Some(p) = transports.iter().find(|p| p.key == key && (allowed || spotify_source(&p.app))) {
                    // Same exact WinRT object, not just another player's source name.
                    // Ambiguous source IDs never authorize a cached click.
                    if live.iter().any(|s| s == &p.session)
                        && live.iter().filter(|s| s.SourceAppUserModelId().is_ok_and(|id| p.app.eq_ignore_ascii_case(&id.to_string()))).count() == 1 && work()
                    {
                        let _ = p.press(button,&work);
                    }
                }
            }
            if matches!(cmd, Cmd::Sessions | Cmd::Players | Cmd::Preview(_, _)) {
                let next: Vec<_> = transports.iter().filter(|p| work()&&live.iter().any(|s| s == &p.session)).filter_map(|p| p.state().ok()).collect();
                require_budget!();
                if players != next {
                    players = next;
                    post_players(players.clone());
                }
            }
            let all=eligible(live,spotify_only);
            require_budget!();
            if cmd == Cmd::Other && all.len() > 1 {
                let at = watch.as_ref().and_then(|w| all.iter().position(|s| name(s) == name(&w.session))).unwrap_or(0);
                picked = Some(name(&all[(at + 1) % all.len()]));
            }
            if matches!(cmd, Cmd::Sessions | Cmd::Other) || watch.as_ref().is_none_or(|w| !all.iter().any(|s|s==&w.session)) {
                if spotify_only || picked.as_ref().is_some_and(|id| !all.iter().any(|s| name(s) == *id)) {
                    picked = None;
                }
                let chosen=selected(m,&all,picked.as_deref(),spotify_only);
                require_budget!();
                if !same_session(&watch,&chosen) {
                    let Some(next)=source.checked_add(1) else {break;};
                    source=next;
                    song=Default::default(); last=None;
                    watch=chosen.map(Watch::new);
                    post(MediaEvent::Invalidated{source,lease:None});
                    if let Some(w)=&mut watch {w.subscribe(&own,&work);}
                    // Never redirect a queued transport action to a newly
                    // selected replacement merely because the old one retired.
                    cmd=Cmd::Song;
                }
            }
            // Preserve the last accepted ordinary event until another
            // exact source proof. Never adopt a late or revoked sample.
            let mut sampled_song=song.clone();
            let mut sampled=false;
            if let Some(w) = &watch {
                let s = &w.session;
                // Bound controls may have waited behind a native refresh.
                // Recheck the exact selected object is still eligible now.
                let expected=if let Cmd::Bound(expected,_)=cmd{Some(expected)}else{None};
                let hover=if let Cmd::Pill(ticket)=cmd{Some(ticket)}else{None};
                let cmd=match cmd {
                    Cmd::Bound(expected,action) if transport_source(expected,source,all.iter().any(|a|a==s))
                        && SPOTIFY_ONLY.load(Ordering::Relaxed)==spotify_only =>
                        match action {TransportAction::Toggle=>Cmd::Toggle,TransportAction::Next=>Cmd::Next,
                            TransportAction::Prev=>Cmd::Prev,TransportAction::Seek(t)=>Cmd::Seek(t)},
                    other=>other,
                };
                // Some actual providers support only explicit Play/Pause
                // (the preview path already handles these). Check the same
                // selected session's current capabilities; never inject an
                // OS key or route to a different player on refusal.
                let unproved=std::cell::Cell::new(None);
                let _=(||->Result<()> {
                    if !work()||!matches!(cmd,Cmd::Toggle|Cmd::Next|Cmd::Prev|Cmd::Seek(_)|Cmd::Pill(_)){return Ok(());}
                    if hover.is_some_and(|ticket|!ticket.matches(source)||spotify_only||!pill_session(s)){
                        return Ok(());
                    }
                    let action_current=||{
                        if !work(){return false;}
                        // For hover, verify the retained non-Spotify source
                        // before the final (potentially blocking) selection
                        // proof, so the cheap receipt is all that follows it.
                        if hover.is_some_and(|ticket|!ticket.matches(source)||spotify_only||!pill_session(s))||!work(){return false;}
                        let Ok(sessions)=m.GetSessions()else{unproved.set(Some(false));return false;};
                        if !work(){return false;}
                        let all=eligible(sessions.into_iter().collect(),spotify_only);
                        if !work(){return false;}
                        let exact=if hover.is_some(){
                            if let Some(picked)=picked.as_deref(){
                                let chosen=pill::unique_pick(&all,picked,|v|v.SourceAppUserModelId().ok().map(|id|id.to_string()));
                                pill::strict_selection(s,&all,chosen)
                            }else{
                                let chosen=m.GetCurrentSession().ok();
                                pill::strict_selection(s,&all,chosen.as_ref())
                            }
                        }else{
                            // Retain the pre-existing observer and ordinary
                            // bound-control selection (including fallbacks).
                            Some(selected(m,&all,picked.as_deref(),spotify_only).as_ref()==Some(s))
                        };
                        let proof=deadline::sample_proof(work(),exact);
                        if proof!=SampleProof::Exact{unproved.set(Some(proof==SampleProof::Replaced));return false;}
                        expected.is_none_or(|id|transport_source(id,source,true))
                            &&hover.is_none_or(|ticket|ticket.matches(source)&&!spotify_only&&work())
                    };
                    if let Some(ticket)=hover{
                        if !action_current(){return Ok(());}
                        // Fresh native capabilities, not visible metadata
                        // or an arbitrary global media key.
                        let now=s.GetPlaybackInfo()?;
                        let c=now.Controls()?;
                        let (prev,next,play,pause)=(c.IsPreviousEnabled()?,c.IsNextEnabled()?,c.IsPlayEnabled()?,c.IsPauseEnabled()?);
                        // The actual provider phase is the final playback
                        // read after its capabilities, never the older snapshot.
                        let phase=match s.GetPlaybackInfo()?.PlaybackStatus()?{
                            GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing=>Some(true),
                            GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused
                            |GlobalSystemMediaTransportControlsSessionPlaybackStatus::Stopped=>Some(false),
                            _=>None,
                        };
                        let action=pill::mode(ticket.button(),phase,prev,next,play,pause);
                        // The selected object may change during those reads.
                        // Reprove it immediately before the single idempotent
                        // explicit Play/Pause or exact Prev/Next operation.
                        if action.is_none()||!action_current(){return Ok(());}
                        let still=||current()&&ticket.matches(source)&&!SPOTIFY_ONLY.load(Ordering::Relaxed);
                        // Same native object, one explicit operation, never
                        // retry or hand this click to Spotify.
                        return match action{
                            Some(pill::Mode::Prev)=>answer(||s.TrySkipPreviousAsync(),until,&still).map(|_|()),
                            Some(pill::Mode::Next)=>answer(||s.TrySkipNextAsync(),until,&still).map(|_|()),
                            Some(pill::Mode::Play)=>answer(||s.TryPlayAsync(),until,&still).map(|_|()),
                            Some(pill::Mode::Pause)=>answer(||s.TryPauseAsync(),until,&still).map(|_|()),
                            None=>Ok(()),
                        };
                    }
                    let info=s.GetPlaybackInfo()?;let c=info.Controls()?;
                    let phase=info.PlaybackStatus()?;
                    let playing=phase==GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
                    match cmd{
                        Cmd::Toggle=>match toggle_mode(playing,c.IsPlayPauseToggleEnabled().unwrap_or(false),c.IsPlayEnabled().unwrap_or(false),c.IsPauseEnabled().unwrap_or(false)){
                            Some(ToggleMode::Toggle) if action_current()=>{
                                let accepted=answer(||s.TryTogglePlayPauseAsync(),until,&current)?;
                                if !accepted && spotify_source(&name(s)) && action_current() {
                                    let observed=s.GetPlaybackInfo()?;
                                    if observed.PlaybackStatus()? != phase { return Ok(()); }
                                    let capabilities=observed.Controls()?;
                                    let play=capabilities.IsPlayEnabled().unwrap_or(false);
                                    let pause=capabilities.IsPauseEnabled().unwrap_or(false);
                                    match retry_explicit(true,action_current(),playing,playing,play,pause) {
                                        Some(ToggleMode::Play)=>{answer(||s.TryPlayAsync(),until,&current)?;},
                                        Some(ToggleMode::Pause)=>{answer(||s.TryPauseAsync(),until,&current)?;},
                                        _=>{},
                                    }
                                }
                                Ok(())
                            },
                            Some(ToggleMode::Play) if action_current()=>answer(||s.TryPlayAsync(),until,&current).map(|_|()),
                            Some(ToggleMode::Pause) if action_current()=>answer(||s.TryPauseAsync(),until,&current).map(|_|()),
                            _=>Ok(()),
                        },
                        Cmd::Next if c.IsNextEnabled()?&&action_current()=>answer(||s.TrySkipNextAsync(),until,&current).map(|_|()),
                        Cmd::Prev if c.IsPreviousEnabled()?&&action_current()=>answer(||s.TrySkipPreviousAsync(),until,&current).map(|_|()),
                        Cmd::Seek(t) if t.is_finite()&&t>=0.0&&c.IsPlaybackPositionEnabled()?=>{
                            let time=s.GetTimelineProperties()?;
                            let duration=(time.EndTime()?.Duration as f64-time.StartTime()?.Duration as f64)/TICKS;
                            if duration>0.0&&t<=duration&&action_current(){answer(||s.TryChangePlaybackPositionAsync((t*TICKS) as i64),until,&current).map(|_|())}else{Ok(())}
                        }
                        _=>Ok(()),
                    }
                })();
                if let Some(replaced)=unproved.get(){
                    invalidate_event(&post,&current,&mut source,&mut song,&mut last,&mut watch,replaced);
                    continue;
                }
                if matches!(cmd,Cmd::Song|Cmd::Sessions) || cmd==Cmd::Changed&&!song.present{
                    // A SessionsChanged event can be the only signal from an
                    // existing background session. A later actual Changed
                    // event can also recover an interrupted title read.
                    // No new retry timer or decode of unchanged cover.
                    let _=sample_song(s,&mut sampled_song,cmd==Cmd::Song,None,until,&current);
                    sampled=true;
                }
            } else {
                sampled_song=Default::default();
            }
            // Nothing sampled with an expired budget can extend the old
            // action serial. This includes an awaited transport whose
            // result became ambiguous; the next real event can recover
            // native state, but there is no automatic command replay.
            require_budget!();
            let now=watch.as_ref().and_then(|w|read(&w.session,&sampled_song,all.len(),&work).ok()).filter(|t|!t.title.trim().is_empty());
            require_budget!();
            if sampled {
                // A background media event can be queued before another
                // source replaces it. Bind the read to the exact selected
                // WinRT object again before adopting any new text or image.
                let exact=(|| {
                    let sessions=m.GetSessions().ok()?;
                    if !work(){return None;}
                    let live=eligible(sessions.into_iter().collect(),spotify_only);
                    if !work(){return None;}
                    Some(selected(m,&live,picked.as_deref(),spotify_only))
                })();
                let proof=deadline::sample_proof(work(),exact.as_ref().map(|s|same_session(&watch,s)));
                if proof!=SampleProof::Exact {
                    // There is no fresh proof. Retire the old action ID even
                    // if A later becomes current again. Drop the watcher on
                    // a real replacement, keep only its callbacks if unknown.
                    invalidate_event(&post,&current,&mut source,&mut song,&mut last,&mut watch,proof==SampleProof::Replaced);
                    continue;
                }
            }
            song=sampled_song;
            if now!=last||now.as_ref().and_then(|t|t.pill_progress).is_some()!=last.as_ref().and_then(|t|t.pill_progress).is_some() {
                last=now.clone();
                let update=Update {source,transient:now.is_none() && watch.is_some(),track:now};
                if let Some(l)=song.evidence.publish() {
                    if valid(l){post(MediaEvent::Refreshed(l,update));}
                } else {
                    post(MediaEvent::Observed(update));
                }
            }
        }
    });
    tx
}

#[test]
fn old_rendered_command_is_rejected_after_unknown_and_aba() {
    use deadline::retired_source;
    let a=7;
    let (retired,drop_callbacks)=retired_source(a,false);
    assert!(!drop_callbacks);
    assert!(!transport_source(a,retired,true));
    let (replacement,drop_callbacks)=retired_source(retired,true);
    assert!(drop_callbacks);
    assert!(!transport_source(retired,replacement,false));
    let (returned_a,drop_callbacks)=retired_source(replacement,true);
    assert!(drop_callbacks);
    assert!(!transport_source(a,returned_a,true));
    assert!(transport_source(returned_a,returned_a,true));
}

#[test]
#[ignore = "native WinRT/WIC synthetic stream, no installed provider or account"]
fn native_media_complete_stream_and_revocation() {
    use windows::Win32::System::Com::{CoInitializeEx,CoUninitialize,COINIT_MULTITHREADED};
    unsafe{CoInitializeEx(None,COINIT_MULTITHREADED).ok().unwrap();}
    struct Com;
    impl Drop for Com {fn drop(&mut self){unsafe{CoUninitialize();}}}
    let _com=Com;
    let original=Pixels{w:2,h:1,bgra:vec![0,20,255,255,255,64,0,255]};
    let png=image::png_bytes(&original,64*1024).unwrap();
    let stream=InMemoryRandomAccessStream::new().unwrap();
    let writer=DataWriter::CreateDataWriter(&stream.GetOutputStreamAt(0).unwrap()).unwrap();
    writer.WriteBytes(&png).unwrap();
    let until=Instant::now()+COMMAND_BUDGET;
    assert_eq!(answer(||writer.StoreAsync(),until,&||true).unwrap() as usize,png.len());
    assert!(answer(||writer.FlushAsync(),until,&||true).unwrap());
    let _=writer.DetachStream().unwrap();
    stream.Seek(0).unwrap();
    let reference:IRandomAccessStreamReference=RandomAccessStreamReference::CreateFromStream(&stream).unwrap().cast().unwrap();
    assert!(cover(&reference,Instant::now()+COMMAND_BUDGET,&||false).is_none());
    let art=cover(&reference,Instant::now()+COMMAND_BUDGET,&||true).unwrap();
    assert_eq!(art,original);
    // No operation may be issued after revocation/already expired budget.
    let never=||->Result<IAsyncOperation<bool>>{panic!("no provider request")};
    assert!(answer(never,Instant::now(),&||true).is_err());
    assert!(answer(never,Instant::now()+COMMAND_BUDGET,&||false).is_err());
}
