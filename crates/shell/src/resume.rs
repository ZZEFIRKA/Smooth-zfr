//! Session restore stores only catalog IDs. Never replay a command line or open a saved path.
use crate::{
    app::{file, App},
    state::State,
    views::topic,
};
use smooth_core::store;
use smooth_platform::{apps, util};

const FILE: &str = "previous-session.json";
const MAX: usize = 48;
#[derive(Default)]
pub struct Session {
    checked: bool,
    pub ids: Vec<String>,
}
fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 512 && !id.contains([':', '/', '\\', '"']) && !id.chars().any(char::is_control) && !id.starts_with('.')
}
fn valid(st: &State, id: &str) -> bool {
    safe_id(id) && st.apps.iter().filter(|a| a.id==id).count()==1 && st.app(id).is_some_and(|app| !st.profiles.contains_key(id) && (app.target.is_empty() || app.target.to_ascii_lowercase().ends_with(".exe")))
}
fn live(st: &State, id: &str) -> bool {
    st.tasks.iter().any(|t| t.id == id && !t.windows.is_empty())
}
impl App {
    pub fn save_session(&mut self) {
        if self.run.hands_off || self.run.trial || !self.st.cfg.general.resume_apps || self.st.apps.is_empty() {
            return;
        }
        let ids: Vec<_> = self.st.tasks.iter().filter(|t| !t.windows.is_empty() && valid(&self.st, &t.id)).take(MAX).map(|t| t.id.clone()).collect();
        let _ = store::save(&file(FILE), &ids);
    }
    pub fn offer_session(&mut self) {
        if self.run.hands_off || self.run.trial || self.st.resume.checked || !self.st.cfg.general.resume_apps || self.st.apps.is_empty() {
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
        self.dirty |= topic::APPS;
    }
    pub fn clear_session(&mut self) {
        self.st.resume = Session { checked: true, ..Default::default() };
        if !self.run.hands_off && !self.run.trial && file(FILE).exists() {
            let _ = store::save(&file(FILE), &Vec::<String>::new());
        }
        self.dirty |= topic::APPS;
    }
    pub fn answer_session(&mut self, yes: bool) {
        if self.run.hands_off || self.run.trial || self.st.resume.ids.is_empty() {
            return;
        }
        // Consume once before off-thread discovery. A second click cannot enqueue the batch again.
        let ids = std::mem::take(&mut self.st.resume.ids);
        self.clear_session();
        self.dirty |= topic::VIEW;
        if !yes {
            return;
        }
        let queue: Vec<_> = ids.iter().filter(|id| valid(&self.st, id) && !live(&self.st, id)).filter_map(|id| self.st.app(id).cloned()).collect();
        if !queue.is_empty() {
            util::thread("restore missing apps", move || apps::restore_missing(queue));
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
