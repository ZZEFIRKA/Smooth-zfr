//! What is playing, from whichever app plays it.
use crate::image::{self, Pixels};
use crate::Post;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, atomic::Ordering};
use std::time::Instant;
use windows::core::*;
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::*;
use windows::Storage::Streams::*;

type Session = GlobalSystemMediaTransportControlsSession;
type Manager = GlobalSystemMediaTransportControlsSessionManager;

#[path = "media_refresh.rs"]
mod refresh;
pub use refresh::{Consumer, RefreshGate, RefreshLease, RefreshTarget, transient_previous, transport_source, visible_consumer};
use refresh::{ToggleMode,toggle_mode};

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
    pub can_next: bool,
    pub can_prev: bool,
    pub can_toggle:bool,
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
            && (&self.app, &self.title, &self.artist, self.playing, self.duration, self.can_next, self.can_prev, self.can_toggle,self.can_seek, self.sources)
                == (&o.app, &o.title, &o.artist, o.playing, o.duration, o.can_next, o.can_prev,o.can_toggle,o.can_seek, o.sources)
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

    fn press(&self, button: Button) -> Result<()> {
        let s = &self.session;
        let info = s.GetPlaybackInfo()?;
        let c = info.Controls()?;
        let playing = info.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
        match button {
            Button::Previous if c.IsPreviousEnabled()? => {
                s.TrySkipPreviousAsync()?;
            }
            Button::Next if c.IsNextEnabled()? => {
                s.TrySkipNextAsync()?;
            }
            Button::Pause if playing && c.IsPauseEnabled()? => {
                s.TryPauseAsync()?;
            }
            Button::Play if !playing && c.IsPlayEnabled()? => {
                s.TryPlayAsync()?;
            }
            Button::Play | Button::Pause if playing == (button == Button::Pause) && c.IsPlayPauseToggleEnabled()? => {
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

fn cover(r: &IRandomAccessStreamReference, live: impl Fn()->bool) -> Option<Pixels> {
    if !live(){return None;}
    let s = r.OpenReadAsync().ok()?.join().ok()?;
    if !live(){return None;}
    let n = s.Size().ok()?;
    if n == 0 || n > 20_000_000 {
        return None;
    }
    let rd = DataReader::CreateDataReader(&s.GetInputStreamAt(0).ok()?).ok()?;
    if !live(){return None;}
    rd.LoadAsync(n as u32).ok()?.join().ok()?;
    if !live(){return None;}
    let mut b = vec![0u8; n as usize];
    rd.ReadBytes(&mut b).ok()?;
    if !live(){return None;}
    image::decode(&b, 400).ok()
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
type Song = (String, String, Option<Arc<Pixels>>);

// Ordinary Song events still recheck artwork. Supplemental polling reads it
// only after a title/artist change, so stable tracks don't repeatedly decode.
fn sample_song(s: &Session, song: &mut Song, artwork: bool, live: impl Fn() -> bool) -> bool {
    if !live() { return false; }
    let Ok(p)=s.TryGetMediaPropertiesAsync().and_then(|a| a.join()) else { return false; };
    if !live() { return false; }
    let title=p.Title().map(|t|t.to_string()).unwrap_or_default();
    let artist=p.Artist().map(|t|t.to_string()).unwrap_or_default();
    if title.trim().is_empty() || !live() { return false; }
    let same=song.0==title && song.1==artist;
    if same && !artwork { return true; }
    let new=p.Thumbnail().ok().and_then(|t| if live() { cover(&t,&live) } else { None });
    if !live() { return false; }
    if !same || song.2.as_deref()!=new.as_ref() {
        *song=(title,artist,new.map(Arc::new));
    }
    true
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

fn read(s: &Session, song: &(String, String, Option<Arc<Pixels>>), sources: usize, live:impl Fn()->bool) -> Result<Track> {
    let require=||if live(){Ok(())}else{Err(Error::from_hresult(windows::Win32::Foundation::E_ACCESSDENIED))};
    require()?;
    let i = s.GetPlaybackInfo()?;
    require()?;
    let c = i.Controls()?;
    require()?;
    let playing = i.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
    // Some desktop providers expose metadata/transport before publishing a
    // timeline (especially when minimized). Missing optional timing must not
    // suppress the actual title and controls; no timeline means no seek bar.
    let timeline=(||->Result<(f64,f64)> {
        let t=s.GetTimelineProperties()?;
        let duration=(t.EndTime()?.Duration as f64 / TICKS-t.StartTime()?.Duration as f64 / TICKS).max(0.0);
        let stamp=t.LastUpdatedTime()?.UniversalTime as f64/TICKS-11_644_473_600.0;
        let now=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0,|d|d.as_secs_f64());
        let age=if playing&&stamp>1e9{(now-stamp).clamp(0.0,6.0*3600.0)}else{0.0};
        Ok(((t.Position()?.Duration as f64/TICKS+age).max(0.0),duration))
    })().ok();
    let (position,duration)=timeline.unwrap_or((0.0,0.0));
    require()?;
    let app=s.SourceAppUserModelId()?.to_string();
    require()?;
    Ok(Track {
        app,
        title: song.0.clone(),
        artist: song.1.clone(),
        cover: song.2.clone(),
        playing,
        position,duration,
        at: Instant::now(),
        can_next: c.IsNextEnabled().unwrap_or(false),
        can_prev: c.IsPreviousEnabled().unwrap_or(false),
        can_toggle:toggle_mode(playing,c.IsPlayPauseToggleEnabled().unwrap_or(false),c.IsPlayEnabled().unwrap_or(false),c.IsPauseEnabled().unwrap_or(false)).is_some(),
        can_seek: timeline.is_some() && duration > 0.0 && c.IsPlaybackPositionEnabled().unwrap_or(false),
        sources,
    })
}

pub static SPOTIFY_ONLY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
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
        // A metadata cache filled only by a supplemental read retains its
        // lease. An ordinary Changed event cannot launder a revoked sample.
        let mut song_lease:Option<RefreshLease>=None;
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
            let valid=|l:RefreshLease| gate.current(l) && SPOTIFY_ONLY.load(Ordering::Relaxed)==l.spotify_only();
            if song_lease.is_some_and(|l|!valid(l)) {
                song=Default::default(); song_lease=None; last=None;
            }
            let lease=match cmd {Cmd::Refresh(l)=>Some(l),_=>None};
            let current=|| lease.is_none_or(&valid);
            if !current() {
                if let Some(l)=lease {gate.finish(l);}
                continue;
            }
            // Initial failure used to kill the worker forever. An actual
            // composed consumer may retry; no new retry timer runs hidden.
            if manager.is_none() && (!attempted || lease.is_some()) && current() {
                attempted=true;
                manager=Manager::RequestAsync().and_then(|a|a.join()).ok();
                if let Some(m)=&manager {
                    if lease.is_none(){subscribe_manager(m,&mut manager_tokens,&own,&current);}
                    else if current(){
                        // Restore the original preview/session event baseline
                        // once after the previously failed manager recovers.
                        let _=own.send(Cmd::Sessions);
                    }
                }
            }
            let Some(m)=&manager else {
                if let Some(l)=lease {if current(){post(MediaEvent::Refreshed(l,Update::missing(source,false)));} gate.finish(l);}
                continue;
            };
            // Supplemental reads have a distinct, read-only path. Never
            // enter preview/transport handling or schedule a Web/provider read.
            if let Some(l)=lease {
                let mut manager_failed=false;
                if current() {
                    subscribe_manager(m,&mut manager_tokens,&own,&current);
                    let result=(|| {
                        if !current(){return None;}
                        let live:Vec<Session>=match m.GetSessions() {
                            Ok(v)=>v.into_iter().collect(),
                            Err(_)=>{
                                if !current(){return None;}
                                manager_failed=true;
                                song=Default::default(); song_lease=None; last=None;
                                return Some(Update::missing(source,false));
                            }
                        };
                        if !current(){return None;}
                        let all=eligible(live,l.spotify_only());
                        if !current(){return None;}
                        let chosen=selected(m,&all,picked.as_deref(),l.spotify_only());
                        if !current(){return None;}
                        let replaced=!same_session(&watch,&chosen);
                        if replaced {
                            source=source.checked_add(1)?;
                            song=Default::default(); song_lease=None; last=None;
                            watch=chosen.map(Watch::new);
                            // Retire the earlier selection before an expensive
                            // metadata call, even if the new one has no title.
                            if current(){post(MediaEvent::Refreshed(l,Update::missing(source,false)));}
                        }
                        let Some(w)=&mut watch else {return Some(Update::missing(source,false));};
                        w.subscribe(&own,&current);
                        if !current(){return None;}
                        // Prepare locally. Do not write a revoked/unproved
                        // read into the ordinary event worker's metadata cache.
                        let mut sampled_song=song.clone();
                        let sampled=sample_song(&w.session,&mut sampled_song,false,&current);
                        if !current(){return None;}
                        let track=if sampled {read(&w.session,&sampled_song,all.len(),&current).ok()} else {None};
                        if !current(){return None;}
                        // Re-prove exact selected object (not merely the app
                        // name) after blocking reads. Disappearance/another
                        // current session cannot retain the previous title.
                        let again:Vec<Session>=match m.GetSessions() {
                            Ok(v)=>v.into_iter().collect(),
                            Err(_)=>{
                                if !current(){return None;}
                                manager_failed=true;song=Default::default(); song_lease=None; last=None;
                                return Some(Update::missing(source,false));
                            }
                        };
                        if !current(){return None;}
                        let all=eligible(again,l.spotify_only());
                        let exact=selected(m,&all,picked.as_deref(),l.spotify_only());
                        if !current(){return None;}
                        if exact.as_ref()!=Some(&w.session) {
                            song=Default::default(); song_lease=None; last=None;
                            return Some(Update::missing(source,false));
                        }
                        let track=track.filter(|t|!t.title.trim().is_empty() && (!l.spotify_only()||spotify_source(&t.app)));
                        let transient=track.is_none() && !replaced;
                        if track.is_some() {
                            song=sampled_song;
                            song_lease=Some(l);
                        } else {
                            song=Default::default(); song_lease=None; last=None;
                        }
                        Some(Update{source,track,transient})
                    })();
                    if let Some(update)=result.filter(|_|current()){post(MediaEvent::Refreshed(l,update));}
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
            let live: Vec<Session> = m.GetSessions().map(|v| v.into_iter().collect()).unwrap_or_default();
            if cmd == Cmd::Sessions {
                transports = live
                    .iter()
                    .filter_map(|s| {
                        if SPOTIFY_ONLY.load(Ordering::Relaxed) && !s.SourceAppUserModelId().is_ok_and(|id| spotify_source(&id.to_string())) {
                            return None;
                        }
                        sequence += 1;
                        Transport::new(sequence, s.clone(), &own).ok()
                    })
                    .collect();
            }
            if let Cmd::Preview(key, button) = cmd {
                let allowed = !SPOTIFY_ONLY.load(Ordering::Relaxed);
                if let Some(p) = transports.iter().find(|p| p.key == key && (allowed || spotify_source(&p.app))) {
                    // Same exact WinRT object, not just another player's source name.
                    // Ambiguous source IDs never authorize a cached click.
                    if live.iter().any(|s| s == &p.session)
                        && live.iter().filter(|s| s.SourceAppUserModelId().is_ok_and(|id| p.app.eq_ignore_ascii_case(&id.to_string()))).count() == 1
                    {
                        let _ = p.press(button);
                    }
                }
            }
            if matches!(cmd, Cmd::Sessions | Cmd::Players | Cmd::Preview(_, _)) {
                let next: Vec<_> = transports.iter().filter(|p| live.iter().any(|s| s == &p.session)).filter_map(|p| p.state().ok()).collect();
                if players != next {
                    players = next;
                    post_players(players.clone());
                }
            }
            let spotify_only=SPOTIFY_ONLY.load(Ordering::Relaxed);
            let all=eligible(live,spotify_only);
            if cmd == Cmd::Other && all.len() > 1 {
                let at = watch.as_ref().and_then(|w| all.iter().position(|s| name(s) == name(&w.session))).unwrap_or(0);
                picked = Some(name(&all[(at + 1) % all.len()]));
            }
            if matches!(cmd, Cmd::Sessions | Cmd::Other) || watch.as_ref().is_none_or(|w| !all.iter().any(|s|s==&w.session)) {
                if spotify_only || picked.as_ref().is_some_and(|id| !all.iter().any(|s| name(s) == *id)) {
                    picked = None;
                }
                let chosen=selected(m,&all,picked.as_deref(),spotify_only);
                if !same_session(&watch,&chosen) {
                    let Some(next)=source.checked_add(1) else {break;};
                    source=next;
                    song=Default::default(); song_lease=None; last=None;
                    watch=chosen.map(Watch::new);
                    post(MediaEvent::Observed(Update::missing(source,false)));
                    if let Some(w)=&mut watch {w.subscribe(&own,||true);}
                    // Never redirect a queued transport action to a newly
                    // selected replacement merely because the old one retired.
                    cmd=Cmd::Song;
                }
            }
            if let Some(w) = &watch {
                let s = &w.session;
                // Bound controls may have waited behind a native refresh.
                // Recheck the exact selected object is still eligible now.
                let expected=if let Cmd::Bound(expected,_)=cmd{Some(expected)}else{None};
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
                let _=(||->Result<()> {
                    if !matches!(cmd,Cmd::Toggle|Cmd::Next|Cmd::Prev|Cmd::Seek(_)){return Ok(());}
                    let info=s.GetPlaybackInfo()?;let c=info.Controls()?;
                    let playing=info.PlaybackStatus()?==GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
                    let action_current=||{
                        if SPOTIFY_ONLY.load(Ordering::Relaxed)!=spotify_only{return false;}
                        let Ok(sessions)=m.GetSessions()else{return false;};
                        let all=eligible(sessions.into_iter().collect(),spotify_only);
                        let exact=selected(m,&all,picked.as_deref(),spotify_only).as_ref()==Some(s);
                        exact&&expected.is_none_or(|id|transport_source(id,source,true))&&SPOTIFY_ONLY.load(Ordering::Relaxed)==spotify_only
                    };
                    match cmd{
                        Cmd::Toggle=>match toggle_mode(playing,c.IsPlayPauseToggleEnabled().unwrap_or(false),c.IsPlayEnabled().unwrap_or(false),c.IsPauseEnabled().unwrap_or(false)){
                            Some(ToggleMode::Toggle) if action_current()=>s.TryTogglePlayPauseAsync()?.join().map(|_|()),
                            Some(ToggleMode::Play) if action_current()=>s.TryPlayAsync()?.join().map(|_|()),
                            Some(ToggleMode::Pause) if action_current()=>s.TryPauseAsync()?.join().map(|_|()),
                            _=>Ok(()),
                        },
                        Cmd::Next if c.IsNextEnabled()?&&action_current()=>s.TrySkipNextAsync()?.join().map(|_|()),
                        Cmd::Prev if c.IsPreviousEnabled()?&&action_current()=>s.TrySkipPreviousAsync()?.join().map(|_|()),
                        Cmd::Seek(t) if t.is_finite()&&t>=0.0&&c.IsPlaybackPositionEnabled()?=>{
                            let time=s.GetTimelineProperties()?;
                            let duration=(time.EndTime()?.Duration as f64-time.StartTime()?.Duration as f64)/TICKS;
                            if duration>0.0&&t<=duration&&action_current(){s.TryChangePlaybackPositionAsync((t*TICKS) as i64)?.join().map(|_|())}else{Ok(())}
                        }
                        _=>Ok(()),
                    }
                })();
                if matches!(cmd,Cmd::Song|Cmd::Sessions){
                    // A SessionsChanged event can be the only signal from an
                    // existing background session. Re-read its actual title,
                    // without decoding unchanged art on each manager event.
                    song_lease=None;
                    if !sample_song(s,&mut song,cmd==Cmd::Song,||true){song=Default::default();}
                }
            } else {
                song=Default::default(); song_lease=None;
            }
            let now=watch.as_ref().and_then(|w|read(&w.session,&song,all.len(),||true).ok()).filter(|t|!t.title.trim().is_empty());
            if now!=last {
                last=now.clone();
                let update=Update {source,transient:now.is_none() && watch.is_some(),track:now};
                if let Some(l)=song_lease {
                    if valid(l){post(MediaEvent::Refreshed(l,update));}
                } else {
                    post(MediaEvent::Observed(update));
                }
            }
        }
    });
    tx
}
