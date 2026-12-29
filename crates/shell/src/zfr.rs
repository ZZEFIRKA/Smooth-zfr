use crate::{
    app::{App, CONFIG, file},
    jobs::Msg,
    spotify::{self, Command},
    spotify_web as web,
    views::topic,
};
use smooth_core::config::Config;

pub fn load_config() -> Config {
    if file(CONFIG).exists() {
        return Config::load(&file(CONFIG));
    }
    let Some(text) = smooth_core::store::read(&file("config.toml")) else { return Config::default() };
    migrate(&text)
}
use smooth_core::zfr_profile::migrate;
#[derive(Default)]
pub struct Extras {
    pub pending: u64,
    pub voice: Option<crate::discord::Voice>,
    pub speaking: bool,
    pub music: spotify::Snapshot,
    pub page: usize,
    pub library: usize,
    pub error: String,
}
#[derive(Clone)]
pub enum Action {
    Voice(crate::discord::Voice, bool),
    Resume(bool),
    Spotify(Command, Option<crate::spotify_volume::ProviderKey>),
    Page(bool, usize),
    Connect(bool),
}
use crate::spotify_volume::{Mode, Source};
impl App {
    pub fn spotify_slide(&mut self, source: &Source, v: f32) {
        let ext = &mut self.st.extra;
        let s = &mut ext.music;
        if self.run.hands_off
            || self.run.trial
            || s.auth != web::connection()
            || !spotify::accepts(source)
            || !spotify::current_volume_proof(s)
            || !s.provider.is_some_and(|p| p.view == spotify::view_epoch())
            || !s.volume_observed_at.is_some_and(|t| t.elapsed().as_secs() < 15)
        {
            return;
        }
        let until = s.transient_deadline();
        if let Some((_, level)) = s.volume.as_mut().filter(|(key, _)| key == source) {
            *level = (100. * v).round() as u8;
            ext.pending = spotify::request_volume(&self.link, source.clone(), *level, spotify::view_epoch(), s.auth, until);
            self.dirty |= topic::VIEW;
        }
    }
    fn spotify_scope(&mut self) {
        let s = &mut self.st.extra.music;
        if let Some((Source::Web(_, epoch), _)) = &mut s.volume {
            *epoch = spotify::control_mode(Mode::Web, *epoch == 0);
        } else if s.local_volume_allowed && !s.blocks_local {
            spotify::control_mode(Mode::Windows, false);
            spotify::request_local(&self.link);
        } else {
            spotify::control_mode(Mode::Off, false);
        }
    }
    pub fn zfr_refresh(&mut self) {
        if self.run.hands_off || self.run.trial {
            return;
        }
        if self.st.extra.music.auth != web::connection() {
            self.st.extra.music = Default::default();
        }
        self.after(Tick::SpotifyPoll, 5000);
        spotify::request(&self.link, Command::Read)
    }
    pub fn zfr_action(&mut self, a: Action) {
        if self.run.hands_off || self.run.trial {
            return;
        }
        let client = self.st.draft(crate::state::Field::SpotifyClient).trim().to_owned();
        let ext = &mut self.st.extra;
        match a {
            Action::Voice(v, ears) if self.st.cfg.bar.discord_enabled && ext.voice == Some(v) => {
                crate::discord::probe(&self.link, Some((v, ears)));
            }
            Action::Voice(..) => {}
            Action::Resume(yes) => self.answer_session(yes),
            Action::Page(lib, n) => {
                if lib {
                    ext.library = n
                } else {
                    ext.page = n
                }
            }
            Action::Connect(on) => {
                ext.error.clear();
                if on {
                    match web::begin_login((!client.is_empty()).then_some(client.as_str())) {
                        Ok(ticket) => {
                            let link = self.link.clone();
                            smooth_platform::util::thread("Spotify login", move || link.send(Msg::SpotifyLogin(ticket, web::login(ticket))));
                        }
                        Err(e) => ext.error = e,
                    }
                } else if let Err(e) = web::disconnect() {
                    ext.error = e
                } else {
                    spotify::reset_view();
                    ext.music = Default::default();
                    self.zfr_refresh();
                }
            }
            Action::Spotify(cmd, key) => {
                if ext.music.auth != web::connection() || ext.music.provider != key {
                    return;
                }
                if matches!(cmd, Command::Browse(_) | Command::Queue | Command::History) {
                    ext.page = 0;
                }
                spotify::request_bound(&self.link, cmd, key);
            }
        }
        self.dirty |= topic::ALL;
    }
    pub fn zfr_message(&mut self, m: Msg) {
        let ext = &mut self.st.extra;
        match m {
            Msg::DiscordLevel(pid, epoch, speaking)
                if crate::discord::current_level(epoch) && self.st.cfg.bar.discord_enabled && ext.voice.is_some_and(|v| v.pid == pid && v.muted == Some(false)) && ext.speaking != speaking =>
            {
                ext.speaking = speaking
            }
            Msg::Discord(v, _) if self.st.cfg.bar.discord_enabled && ext.voice != v => {
                ext.voice = v;
                ext.speaking = false;
            }
            Msg::SpotifyLogin(t, r) if web::login_current(t) => {
                ext.error = r.err().unwrap_or_default();
                spotify::reset_view();
                ext.music = Default::default();
                self.zfr_refresh();
            }
            Msg::SpotifyLocalVolume(view, epoch, reading, observed)
                if view == spotify::view_epoch()
                    && spotify::local_epoch() == Some(epoch)
                    && ext.music.local_volume_allowed
                    && !ext.music.blocks_local
                    && ext.music.auth == web::connection()
                    && ext.music.volume_observed_at.is_none_or(|t| t <= observed) =>
            {
                ext.music.volume = reading.filter(|r| !r.muted).map(|r| (Source::Windows { epoch, ticket: r.ticket }, r.percent));
                ext.music.volume_observed_at = Some(observed);
            }
            Msg::SpotifyVolume(view, id, source, _, result, observed)
                if view == spotify::view_epoch() && id == ext.pending && ext.music.auth == web::connection() && ext.music.volume.as_ref().is_some_and(|(s, _)| s == &source) =>
            {
                ext.pending = 0;
                match result {
                    Ok(value) => {
                        ext.music.volume = Some((source, value));
                        ext.music.volume_observed_at = Some(observed);
                    }
                    Err(e) => {
                        ext.music.volume = None;
                        ext.error = e;
                    }
                }
            }
            Msg::SpotifyReady(key, t, Some(mut s)) if key.view == spotify::view_epoch() && web::connection() == Some(t) && s.auth == Some(t) && !ext.music.ready => {
                s.provider = Some(key);
                ext.music = s;
            }
            Msg::SpotifyEarly(epoch, s) | Msg::SpotifyPlayer(epoch, s) if epoch == spotify::view_epoch() && s.auth == web::connection() && s.provider.is_some_and(|p| p.view == epoch) => {
                ext.music.apply_player(s);
                self.spotify_scope();
            }
            Msg::Spotify(epoch, mut s) if epoch == spotify::view_epoch() && s.auth == web::connection() && s.provider.is_some_and(|p| p.view == epoch) => {
                if s.library.is_empty() && !s.status.is_empty() && s.provider == ext.music.provider {
                    s.take_library(&mut ext.music);
                }
                ext.music = s;
                self.spotify_scope();
            }
            _ => return,
        }
        self.dirty |= topic::ALL;
    }
}
#[test]
fn legacy_pins_survive() {
    let cfg = migrate("[bar]\nstart_pins=['a','b']\n[general]\nlanguage='ru'");
    assert!(!cfg.search.windows_start);
    assert_eq!(cfg.general.language, "ru");
    assert!(cfg.bar.start_pins.unwrap().contains("b"));
}

use crate::{app::Tick, win};
impl App {
    pub(crate) fn update_game_pointer(&mut self) {
        let at = win::hidden_pointer();
        let mut visible = false;
        for s in &self.screens {
            let point = at.filter(|p| win::pointer_over(s.input, *p)).map(|p| (p.x, p.y));
            visible |= point.is_some();
            let _ = s.game_pointer(point);
        }
        let watching = self.shown.panel.is_some() && !self.soft && !self.covered.is_empty();
        if (visible || watching) && !self.waiting(Tick::GamePointer) {
            self.after(Tick::GamePointer, if visible { 16 } else { 100 });
        }
    }
}
