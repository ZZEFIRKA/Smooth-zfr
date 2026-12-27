//! Session restore stores only catalog IDs. Never replay a command line or open a saved path.
use crate::{
    app::{App, Tick, file},
    state::{Pill, State},
    views::topic,
};
use smooth_core::{i18n::tr, store};
use smooth_platform::{apps, util};
use std::time::{Duration, Instant};
const FILE: &str = "previous-session.json";
const MAX: usize = 48;
#[derive(Default)]
pub struct Session {
    checked: bool,
    pub ids: Vec<String>,
    pub started: Option<Instant>,
    pub done: usize,
}
fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 512 && !id.contains([':', '/', '\\', '"']) && !id.chars().any(char::is_control) && !id.starts_with('.')
}
fn valid(st: &State, id: &str) -> bool {
    safe_id(id) && st.catalog_id_unambiguous(id) && st.app(id).is_some_and(|app| !st.browser_profiles.claimed(id) && (app.target.is_empty() || app.target.to_ascii_lowercase().ends_with(".exe")))
}
fn live(st: &State, id: &str) -> bool {
    st.tasks.iter().any(|t| t.id == id && !t.windows.is_empty())
}
impl App {
    pub fn save_session(&mut self) {
        if self.run.hands_off || self.run.trial || !self.st.cfg.general.resume_apps || self.st.catalog_partial {
            return;
        }
        let ids: Vec<_> = self.st.tasks.iter().filter(|t| !t.windows.is_empty() && valid(&self.st, &t.id)).take(MAX).map(|t| t.id.clone()).collect();
        let _ = store::save(&file(FILE), &ids);
    }
    pub fn offer_session(&mut self) {
        if self.run.hands_off || self.run.trial || self.st.resume.checked || !self.st.cfg.general.resume_apps || self.st.catalog_partial {
            return;
        }
        self.st.resume.checked = true;
        let path = file(FILE);
        if !path.metadata().is_ok_and(|m| m.len() <= 128 * 1024) {
            return;
        }
        let ids: Vec<String> = store::load(&path);
        for id in ids.into_iter().take(MAX) {
            if valid(&self.st, &id) && !live(&self.st, &id) && !self.st.resume.ids.contains(&id) {
                self.st.resume.ids.push(id);
            }
        }
        self.dirty |= topic::PILL;
    }
    pub fn clear_session(&mut self) {
        self.st.resume = Session { checked: true, ..Default::default() };
        self.cancel(Tick::Resume);
        if !self.run.hands_off && !self.run.trial && file(FILE).exists() {
            let _ = store::save(&file(FILE), &Vec::<String>::new());
        }
        self.dirty |= topic::PILL;
    }
    pub fn answer_session(&mut self, yes: bool) {
        if self.run.hands_off || self.run.trial || self.st.pill() != Pill::Resume || self.st.resume.started.is_some() {
            return;
        }
        if !yes {
            return self.clear_session();
        }
        let ids = self.st.resume.ids.clone();
        self.clear_session();
        self.st.resume.ids = ids;
        self.st.resume.started = Some(Instant::now());
        let queue: Vec<_> = self.st.resume.ids.iter().filter(|id| valid(&self.st, id) && !live(&self.st, id)).cloned().collect();
        util::thread("restore apps", move || {
            for id in queue {
                let _ = apps::launch(&id, false);
                std::thread::sleep(Duration::from_millis(150));
            }
        });
        self.after(Tick::Resume, 300);
    }
    pub fn refresh_session(&mut self) {
        let Some(start) = self.st.resume.started else { return };
        self.windows();
        let done = self.st.resume.ids.iter().filter(|id| live(&self.st, id)).count();
        let total = self.st.resume.ids.len();
        self.st.resume.done = done;
        self.dirty |= topic::PILL;
        if done == total || start.elapsed() > Duration::from_secs(30) {
            self.clear_session();
            self.say(if done == total { tr("Everything is back") } else { tr("Some apps did not open") }, &format!("{done} / {total}"));
        } else {
            self.after(Tick::Resume, 800);
        }
    }
}
#[test]
fn rejects_commands_and_direct_paths() {
    for id in ["", "steam:123", "file://host/a", r"C:\a.exe", r"..\file", "https://example.test", "a\ncmd"] {
        assert!(!safe_id(id));
    }
    assert!(safe_id("Example.Identity_123!App"));
}
