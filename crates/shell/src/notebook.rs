//! Private Markdown panel. No separate window or process.
use crate::{
    app::{file, App},
    jobs::Msg,
    state::{Field, What},
    views::topic,
};
use serde_json::{json, Value};
use smooth_core::{
    date::Date,
    edit::TextBox,
    i18n::tr,
    store::{write_atomic, OwnEvent},
};
use smooth_platform::util;
use std::{
    fs, io,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};
use Field::{NoteBody, NotePrompt, NoteSearch, NoteTitle};

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Calendar,
    Month(i32),
    Day(Date),
    Folder(String),
    Pick(PathBuf),
    New,
    NewFolder,
    Check,
    Toggle(usize),
    Copy,
    Reminder,
    Delete,
    Confirm,
    Cancel,
    Format(u8),
    CloseFormat,
    Grip(u8),
    Reload,
}
#[derive(Default, Clone, Copy, PartialEq)]
pub enum Mode {
    #[default]
    Browse,
    Folder,
    Reminder,
    Delete,
}
pub struct Note {
    pub path: PathBuf,
    pub folder: String,
    pub title: String,
    pub first: String,
    pub progress: (usize, usize),
    pub created: i64,
    search: String,
}
#[derive(Default)]
pub struct Index {
    pub folders: Vec<String>,
    pub notes: Vec<Note>,
}
#[derive(Default)]
pub struct Book {
    pub prefs: Value,
    pub root: PathBuf,
    pub active: Option<PathBuf>,
    pub folder: String,
    pub index: Index,
    pub mode: Mode,
    pub date: Option<Date>,
    pub month: Option<Date>,
    pub offsets: [usize; 3],
    pub status: String,
    pub loading: bool,
    pub follow: bool,
    pub modified: bool,
    pub marks: Vec<u8>,
    rich_body: String,
    pub menu: Option<(f32, f32)>,
    pub click: Option<(std::time::Instant, f32, f32, u8)>,
    baseline: String,
    serial: u64,
    loaded: bool,
    prefs_dirty: bool,
}
fn plain(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.file_attributes() & (0x400 | 0x1000 | 0x4) == 0)
}
fn local(p: &Path) -> bool {
    let s = p.to_string_lossy();
    p.is_absolute() && s.as_bytes().get(1) == Some(&b':') && p.parent().is_some() && p.is_dir() && plain(p)
}
fn safe(root: &Path, path: &Path) -> bool {
    local(root)
        && path.strip_prefix(root).is_ok_and(|s| s.components().all(|c| matches!(c, std::path::Component::Normal(_))))
        && path.parent().is_some_and(|p| p.ancestors().take_while(|d| *d != root).all(plain))
}
fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() < 200
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
        && !name.chars().any(char::is_control)
        && !matches!(name.split('.').next().unwrap_or("").trim().to_uppercase().as_str(), "NUL" | "CON" | "PRN" | "AUX" | "COM1" | "LPT1")
}
fn read(p: &Path) -> io::Result<String> {
    if !plain(p) || fs::metadata(p)?.len() > 2_097_152 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    fs::read_to_string(p)
}
pub fn task(s: &str) -> Option<(usize, bool)> {
    let t = s.trim_start();
    if !(t.starts_with("- [") || t.starts_with("* [")) || t.as_bytes().get(4) != Some(&b']') {
        return None;
    }
    let c = *t.as_bytes().get(3)?;
    matches!(c, b' ' | b'x' | b'X').then(|| (s.chars().count() - t.chars().count() + 3, c != b' '))
}
pub fn word(t: &mut TextBox) {
    let chars: Vec<_> = t.text.chars().collect();
    if chars.is_empty() {
        return;
    }
    let letter = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '’' | '\'');
    let mut a = t.caret.min(chars.len() - 1);
    if !letter(chars[a]) && a > 0 && letter(chars[a - 1]) {
        a -= 1;
    }
    let mut b = a + 1;
    if letter(chars[a]) {
        while a > 0 && letter(chars[a - 1]) {
            a -= 1
        }
        while b < chars.len() && letter(chars[b]) {
            b += 1
        }
    }
    t.place(a, false);
    t.place(b, true);
}
pub fn visible(line: &str) -> &str {
    if task(line).is_none() {
        return line;
    }
    let content = &line.trim_start()[5..];
    content.strip_prefix(' ').unwrap_or(content)
}
fn line_bounds(t: &TextBox) -> (usize, usize, usize) {
    let before = t.before(t.caret);
    let start = t.caret - before.rsplit('\n').next().unwrap_or("").chars().count();
    let line = t.text[before.len() - before.rsplit('\n').next().unwrap_or("").len()..].split('\n').next().unwrap_or("");
    let end = start + line.chars().count();
    (start, end - visible(line).chars().count(), end)
}
pub fn skip_marker(t: &mut TextBox, left: bool, shift: bool) {
    let (a, b, _) = line_bounds(t);
    if t.caret < b {
        t.place(if left && a > 0 { a - 1 } else { b }, shift);
    }
}
pub fn erase_marker(t: &mut TextBox, back: bool) -> bool {
    if t.anchor != t.caret {
        return false;
    }
    let (a, b, end) = line_bounds(t);
    if back && t.caret == b && b > a {
        t.anchor = a;
        t.insert("");
        return true;
    }
    if !back && t.caret == end && end < t.len() {
        t.caret += 1;
        let (_, next, _) = line_bounds(t);
        t.caret = next;
        t.insert("");
        return true;
    }
    false
}
fn newline(t: &mut TextBox) {
    let (a, b, end) = line_bounds(t);
    if a < b && t.anchor == t.caret {
        if b == end {
            t.anchor = a;
            t.insert("");
        } else {
            t.insert_markdown("\n- [ ] ");
        }
    } else {
        t.insert_markdown("\n");
    }
}
fn note(root: &Path, path: &Path, body: &str) -> Note {
    let folder = path.parent().unwrap().strip_prefix(root).unwrap().to_string_lossy().to_string();
    let title = path.file_stem().unwrap().to_string_lossy().to_string();
    let created = fs::metadata(path).and_then(|m| m.created()).ok().and_then(|d| d.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |t| util::to_local(t.as_secs() as i64));
    let progress = body.lines().filter_map(task).fold((0, 0), |(d, n), (_, v)| (d + v as usize, n + 1));
    let search = format!("{title}\n{folder}\n{body}").to_lowercase();
    Note { path: path.into(), folder, title, created, search, progress, first: body.lines().next().unwrap_or("").chars().take(180).collect() }
}
fn scan(root: &Path) -> io::Result<Index> {
    if !local(root) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut index = Index::default();
    let mut pending = vec![root.to_owned()];
    let mut total = 0;
    while let Some(dir) = pending.pop() {
        if !plain(&dir) {
            continue;
        }
        index.folders.push(dir.strip_prefix(root).unwrap().to_string_lossy().into());
        let entries = match fs::read_dir(&dir) {
            Ok(v) => v,
            Err(e) if dir == root => return Err(e),
            Err(_) => continue,
        };
        for e in entries.flatten() {
            let p = e.path();
            if e.file_name().to_string_lossy().starts_with('.') || !plain(&p) {
                continue;
            }
            if p.is_dir() {
                if pending.len() + index.folders.len() < 3000 {
                    pending.push(p);
                }
                continue;
            }
            if !p.extension().is_some_and(|s| s.eq_ignore_ascii_case("md")) {
                continue;
            }
            if let Ok(text) = read(&p) {
                total += text.len();
                if total > 64 * 1024 * 1024 || index.notes.len() >= 20000 {
                    return Err(io::ErrorKind::OutOfMemory.into());
                }
                index.notes.push(note(root, &p, &text));
            }
        }
    }
    index.folders.sort();
    index.notes.sort_by_key(|n| std::cmp::Reverse(n.created));
    Ok(index)
}
impl Book {
    fn load_marks(&mut self, body: &str) {
        self.rich_body = body.to_owned();
        self.marks.clear();
        self.menu = None;
        self.click = None;
        let Some(p) = &self.active else { return };
        let key = p.to_string_lossy();
        let data = &self.prefs["Styles"][key.as_ref()];
        if data.is_object() && data["body"] == util::sha256(body.as_bytes()) {
            if let Some(rows) = data["runs"].as_array() {
                self.marks.resize(body.chars().count(), 0);
                for r in rows {
                    if let Ok([a, b, v]) = serde_json::from_value::<[usize; 3]>(r.clone()) {
                        if let Some(s) = self.marks.get_mut(a..b) {
                            s.fill(v as u8);
                        }
                    }
                }
            }
        }
    }
    fn save_marks(&mut self, old: &Path, path: &Path, body: &str) {
        let key = old.to_string_lossy();
        if let Some(map) = self.prefs["Styles"].as_object_mut() {
            if map.remove(key.as_ref()).is_some() {
                self.prefs_dirty = true;
            }
        }
        let mut runs = Vec::new();
        let mut a = 0;
        while a < self.marks.len() {
            let v = self.marks[a];
            let mut b = a + 1;
            while b < self.marks.len() && self.marks[b] == v {
                b += 1;
            }
            if v != 0 {
                runs.push([a, b, usize::from(v)]);
            }
            a = b;
        }
        if !runs.is_empty() {
            if !self.prefs["Styles"].is_object() {
                self.prefs["Styles"] = json!({});
            }
            self.prefs["Styles"][path.to_string_lossy().as_ref()] = json!({"body":util::sha256(body.as_bytes()),"runs":runs});
            self.prefs_dirty = true;
        }
    }
    pub fn adjust(&mut self, body: &str) {
        self.menu = None;
        self.click = None;
        if !self.marks.is_empty() {
            let n = body.chars().count();
            let m = self.marks.len();
            let a = self.rich_body.chars().zip(body.chars()).take_while(|(x, y)| x == y).count().min(m.min(n));
            let tail = self.rich_body.chars().rev().zip(body.chars().rev()).take(m.min(n) - a).take_while(|(x, y)| x == y).count();
            let ink = if a < m - tail {
                self.marks[a]
            } else if a > 0 {
                self.marks[a - 1]
            } else {
                0
            };
            self.marks.splice(a..m - tail, std::iter::repeat_n(ink, n - tail - a));
        }
        self.rich_body = body.to_owned();
    }
    pub fn num(&self, k: &str, f: f32) -> f32 {
        self.prefs[k].as_f64().map_or(f, |v| v as f32)
    }
    pub fn font(&self) -> f32 {
        self.num("FontSize", 14.).clamp(12., 24.)
    }
    pub fn zoom(&mut self, by: f32) {
        self.prefs["FontSize"] = json!((self.font() + by).clamp(12., 24.));
        self.prefs_dirty = true;
    }
    pub fn size(&self, w: f32, h: f32) -> (f32, f32) {
        (self.num("W", 925.).clamp(790., 1600.).min(w - 26.), self.num("H", 560.).clamp(360., 1100.).min(h - 28.))
    }
    pub fn columns(&self, w: f32) -> (f32, f32) {
        let a = self.num("A", w * 0.205).clamp(136., (w * 0.32).max(136.));
        let b = self.num("B", w * 0.275).clamp(185., (w - a - 362.).max(185.));
        (a, b)
    }
    pub fn color_key(&self, folder: &str) -> String {
        format!("{}|{}", self.root.display(), folder)
    }
    pub fn rows<'a>(&'a self, search: &str) -> impl Iterator<Item = &'a Note> {
        let q = search.trim().to_lowercase();
        self.index.notes.iter().filter(move |n| if q.is_empty() { n.folder == self.folder } else { n.search.contains(&q) })
    }
    fn persist(&mut self) -> io::Result<()> {
        if self.prefs_dirty {
            write_atomic(&file("notes-settings.json"), &serde_json::to_vec(&self.prefs)?)?;
            self.prefs_dirty = false;
        }
        Ok(())
    }
    pub fn resize(&mut self, which: u8, x: f32, y: f32, start: [f32; 4]) {
        let [w, h, a, b] = start;
        match which {
            0 => self.prefs["A"] = json!((a + x).round().clamp(136., (w * 0.32).max(136.))),
            1 => self.prefs["B"] = json!((b + x).round().clamp(185., (w - a - 362.).max(185.))),
            _ => {
                self.prefs["A"] = json!(a);
                self.prefs["B"] = json!(b);
                self.prefs["W"] = json!((w + x).round().clamp(790., 1600.));
                self.prefs["H"] = json!((h + y).round().clamp(360., 1100.));
            }
        }
        self.prefs_dirty = true;
    }
    fn save(&mut self, title: &str, body: &str) -> Result<(), &'static str> {
        self.persist().map_err(|_| tr("Cannot save settings"))?;
        if !self.modified {
            return Ok(());
        }
        let Some(old) = self.active.clone() else { return Ok(()) };
        let title = title.trim();
        if !valid(title) || body.len() > 2_097_152 {
            return Err(tr("Check the note name and size"));
        }
        if !safe(&self.root, &old) || read(&old).ok().as_ref() != Some(&self.baseline) {
            return Err(tr("Changed elsewhere. Copy your edits before reloading."));
        }
        let path = old.with_file_name(format!("{title}.md"));
        let renamed = path != old;
        if renamed && path.exists() {
            return Err(tr("Name already in use"));
        }
        let text = if self.baseline.contains("\r\n") { body.replace('\n', "\r\n") } else { body.to_owned() };
        let text = if self.baseline.starts_with('\u{feff}') { format!("\u{feff}{text}") } else { text };
        if text != self.baseline {
            write_atomic(&old, text.as_bytes()).map_err(|_| tr("Cannot save note"))?;
            self.baseline = text;
        }
        if renamed {
            move_new(&old, &path).map_err(|_| tr("Cannot rename note"))?;
        }
        let item = note(&self.root, &path, body);
        if let Some(n) = self.index.notes.iter_mut().find(|n| n.path == old) {
            *n = item;
        } else {
            self.index.notes.insert(0, item);
        }
        self.save_marks(&old, &path, body);
        self.active = Some(path);
        self.persist().map_err(|_| tr("Cannot save settings"))?;
        self.modified = false;
        self.status = tr("Saved").into();
        Ok(())
    }
}
impl App {
    pub fn book_save(&mut self) -> bool {
        if self.run.trial || self.run.hands_off {
            return false;
        }
        let b = &self.st.book;
        if !b.modified && !b.prefs_dirty {
            return true;
        }
        let title = self.st.draft(NoteTitle).to_owned();
        let body = self.st.draft(NoteBody).to_owned();
        self.dirty |= topic::VIEW;
        match self.st.book.save(&title, &body) {
            Ok(()) => true,
            Err(e) => {
                self.st.book.status = e.into();
                false
            }
        }
    }
    pub fn book_scan(&mut self) {
        let b = &mut self.st.book;
        b.serial += 1;
        b.loading = true;
        let (id, root, link) = (b.serial, b.root.clone(), self.link.clone());
        util::thread("Notes index", move || link.send(Msg::BookScan(id, scan(&root).map_err(|_| ()))));
    }
    pub fn book_open(&mut self) {
        if self.run.trial || self.run.hands_off {
            return;
        }
        let b = &mut self.st.book;
        if !b.loaded {
            b.prefs = fs::read(file("notes-settings.json")).ok().and_then(|v| serde_json::from_slice::<Value>(&v).ok()).filter(Value::is_object).unwrap_or(json!({}));
            if !b.prefs["Colors"].is_object() {
                b.prefs["Colors"] = json!({});
            }
            b.root = file("Notes");
            b.prefs.as_object_mut().unwrap().remove("Vault");
            b.loaded = true;
        }
        if b.modified {
            return;
        }
        b.mode = Mode::Browse;
        if fs::create_dir_all(&b.root).is_err() || !local(&b.root) {
            b.status = tr("Cannot read notes").into();
            return;
        }
        b.mode = Mode::Browse;
        self.book_scan();
    }
    pub fn book_index(&mut self, id: u64, result: Result<Index, ()>) {
        let opened = self.panel() == Some(&What::Notebook);
        let b = &mut self.st.book;
        if b.serial != id {
            return;
        }
        b.loading = false;
        self.dirty |= topic::VIEW;
        let Ok(index) = result else {
            b.status = tr("Cannot read notes").into();
            return;
        };
        b.index = index;
        if !b.index.folders.contains(&b.folder) {
            b.folder.clear();
        }
        if b.modified || b.mode != Mode::Browse || !opened {
            return;
        }
        let path = b.active.clone().filter(|p| b.index.notes.iter().any(|n| n.path == *p)).or_else(|| b.rows("").next().map(|n| n.path.clone()));
        self.book_select(path);
    }
    fn book_select(&mut self, path: Option<PathBuf>) {
        let b = &mut self.st.book;
        let text = if let Some(p) = &path {
            if !safe(&b.root, p) {
                return;
            }
            let Ok(t) = read(p) else {
                b.status = tr("Cannot read notes").into();
                return;
            };
            t
        } else {
            String::new()
        };
        let title = path.as_ref().and_then(|p| p.file_stem()).and_then(|s| s.to_str()).unwrap_or("");
        self.st.drafts.insert(NoteTitle, TextBox::new(title));
        let mut body = TextBox::new(&text.trim_start_matches('\u{feff}').replace("\r\n", "\n"));
        body.place(0, false);
        skip_marker(&mut body, false, false);
        b.active = path;
        b.load_marks(&body.text);
        self.st.drafts.insert(NoteBody, body);
        b.baseline = text;
        b.modified = false;
        b.offsets[2] = 0;
        b.follow = false;
        b.status.clear();
        self.dirty |= topic::VIEW;
    }
    fn book_prompt(&mut self, mode: Mode, text: &str) {
        self.st.book.mode = mode;
        self.st.book.month = None;
        self.st.drafts.insert(NotePrompt, TextBox::new(text));
        self.set_field(matches!(mode, Mode::Folder | Mode::Reminder).then_some(NotePrompt));
        self.dirty |= topic::VIEW;
    }
    pub fn book_action(&mut self, a: Action) {
        use Action::*;
        if self.run.trial || self.run.hands_off {
            return;
        }
        if self.panel() != Some(&What::Notebook) {
            return;
        }
        self.dirty |= topic::VIEW;
        if !matches!(a, Copy | Check | Toggle(_) | Cancel | Reload | Grip(_)) && !self.book_save() {
            return;
        }
        if matches!(a, Folder(_) | Pick(_) | New | Check | Reload) {
            self.st.book.mode = Mode::Browse;
            self.st.book.month = None;
        }
        match a {
            Calendar => {
                let b = &mut self.st.book;
                b.month = if b.month.is_some() { None } else { b.date };
            }
            Month(step) => {
                let b = &mut self.st.book;
                b.month = b.month.map(|m| m.add_months(step));
            }
            Day(day) => {
                self.st.book.date = Some(day);
                self.st.book.month = None;
                self.set_field(Some(NotePrompt));
            }
            Folder(folder) => {
                self.set_field(None);
                self.st.book.folder = folder;
                self.st.book.offsets[1] = 0;
                self.st.drafts.remove(&NoteSearch);
                let path = self.st.book.rows("").next().map(|n| n.path.clone());
                self.book_select(path);
            }
            Pick(path) => {
                if let Some(row) = self.st.book.index.notes.iter().find(|n| n.path == path) {
                    self.st.book.folder = row.folder.clone();
                    self.set_field(None);
                    self.book_select(Some(path));
                }
            }
            New => {
                let b = &self.st.book;
                let parent = b.root.join(&b.folder);
                for i in 1..10000 {
                    let filename = if i == 1 { tr("New note").to_owned() } else { format!("{} {i}", tr("New note")) };
                    let path = parent.join(format!("{filename}.md"));
                    if !safe(&b.root, &path) {
                        return;
                    }
                    match fs::File::create_new(&path) {
                        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                        Err(_) => {
                            self.st.book.status = tr("Cannot save note").into();
                            return;
                        }
                        Ok(_) => {}
                    }
                    let n = note(&b.root, &path, "");
                    self.st.book.index.notes.insert(0, n);
                    self.st.book.offsets[1] = 0;
                    self.st.drafts.remove(&NoteSearch);
                    self.book_select(Some(path));
                    self.set_field(Some(NoteTitle));
                    self.st.drafts.get_mut(&NoteTitle).unwrap().select_all();
                    return;
                }
            }
            NewFolder => self.book_prompt(Mode::Folder, ""),
            Check => {
                if self.st.book.active.is_none() {
                    return;
                }
                self.set_field(Some(NoteBody));
                let t = self.st.drafts.entry(NoteBody).or_default();
                let s = if t.caret == 0 || t.before(t.caret).ends_with('\n') { "- [ ] " } else { "\n- [ ] " };
                t.insert_markdown(s);
                self.edited(NoteBody);
            }
            Toggle(i) => {
                let t = self.st.drafts.entry(NoteBody).or_default();
                if let Some(c @ (' ' | 'x' | 'X')) = t.text.chars().nth(i) {
                    let pos = t.before(i).len();
                    t.text.replace_range(pos..pos + 1, if c == ' ' { "x" } else { " " });
                    self.edited(NoteBody);
                }
            }
            Copy => {
                if self.copy(self.st.draft(NoteBody)) {
                    self.st.book.status = tr("Copied").into();
                }
            }
            Reminder => {
                let at = util::local_now() + 3600;
                self.st.book.date = Some(Date::of(at));
                self.book_prompt(Mode::Reminder, &format!("{:02}:{:02}", at / 3600 % 24, at / 60 % 60));
            }
            Delete => self.book_prompt(Mode::Delete, ""),
            Cancel => {
                if self.st.book.root.as_os_str().is_empty() {
                    self.close(true);
                } else {
                    self.book_prompt(Mode::Browse, "");
                }
            }
            Reload => {
                self.st.book.modified = false;
                self.st.book.mode = Mode::Browse;
                self.book_scan();
            }
            Confirm => {
                let text = self.st.draft(NotePrompt).trim().to_owned();
                match self.st.book.mode {
                    Mode::Reminder => {
                        let Some((day, m)) = reminder(&format!("{} {text}", self.st.book.date.unwrap_or(self.st.today()).key()), util::local_now()) else {
                            self.st.book.status = tr("Choose a future time").into();
                            return;
                        };
                        let e = OwnEvent{title:format!("✎ {}",self.st.draft(NoteTitle)), start:day.at(m)};
                        if !self.st.own.iter().any(|old| old.title==e.title && old.start==e.start) {
                            self.st.own.push(e);
                        }
                        self.events_changed();
                        self.st.book.status = tr("Reminder added").into();
                    }
                    Mode::Folder => {
                        let path = self.st.book.root.join(&text);
                        if !valid(&text) || !safe(&self.st.book.root, &path) || fs::create_dir(&path).is_err() {
                            self.st.book.status = tr("Check the folder name").into();
                            return;
                        }
                        self.st.book.folder = text;
                        self.st.drafts.remove(&NoteSearch);
                        self.st.book.offsets = [0; 3];
                        self.book_select(None);
                        self.book_scan();
                    }
                    Mode::Delete => {
                        let b = &self.st.book;
                        let Some(p) = b.active.as_ref() else { return };
                        let trash = b.root.join(".trash");
                        let target = trash.join(format!("{}-{}.md", util::now(), self.st.draft(NoteTitle)));
                        if !safe(&b.root, p) || read(p).ok().as_ref() != Some(&b.baseline) || fs::create_dir_all(&trash).is_err() || !safe(&b.root, &target) || move_new(p, &target).is_err() {
                            self.st.book.status = tr("Cannot move note to trash").into();
                            return;
                        }
                        self.book_select(None);
                        self.book_scan();
                    }
                    _ => return,
                }
                self.book_prompt(Mode::Browse, "");
            }
            CloseFormat => self.st.book.menu = None,
            Format(bits) => {
                let Some(t) = self.st.drafts.get(&NoteBody) else { return };
                let (a, b) = t.selection();
                if a == b || b > t.len() {
                    return;
                }
                let book = &mut self.st.book;
                book.marks.resize(t.len(), 0);
                let marked = &mut book.marks[a..b];
                let remove = marked.iter().all(|v| v & bits == bits);
                for v in marked {
                    *v = match bits {
                        0 => 0,
                        1 | 2 if remove => *v & !bits,
                        1 | 2 => *v | bits,
                        _ => (*v & 3) | bits,
                    };
                }
                book.menu = None;
                book.modified = true;
                self.book_save();
            }
            Grip(_) => {}
        }
    }
    pub fn book_enter(&mut self, f: Field) {
        match f {
            NoteBody => {
                newline(self.st.drafts.entry(f).or_default());
                self.edited(f);
            }
            NoteTitle => self.set_field(Some(NoteBody)),
            NotePrompt => self.book_action(Action::Confirm),
            NoteSearch => {
                let path = self.st.book.rows(self.st.draft(f)).next().map(|n| n.path.clone());
                if let Some(p) = path {
                    self.book_action(Action::Pick(p));
                }
            }
            _ => {}
        }
    }
}
pub const COLORS: [&str; 6] = ["#FFDA61", "#65B9DE", "#DF8097", "#7ACCAA", "#BC9CF4", "#FFA766"];
fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    use windows::{core::HSTRING, Win32::Storage::FileSystem::MoveFileW};
    unsafe { MoveFileW(&HSTRING::from(from.as_os_str()), &HSTRING::from(to.as_os_str())).map_err(io::Error::other) }
}
fn reminder(text: &str, now: i64) -> Option<(Date, i64)> {
    let (date, time) = text.split_once(' ')?;
    let day = Date::parse(date)?;
    if day.key() != date || !(1970..=9999).contains(&day.y) {
        return None;
    }
    let (h, m) = time.split_once(':')?;
    let (h, m) = (h.parse::<u8>().ok()?, m.parse::<u8>().ok()?);
    let minutes = h as i64 * 60 + m as i64;
    (h < 24 && m < 60 && day.at(minutes) > now).then_some((day, minutes))
}
pub fn fixture(st: &mut crate::state::State) {
    let b = &mut st.book;
    b.index.folders = vec!["".into(), "Client work".into(), "Ideas".into(), "Recipes".into()];
    for (i, (title, body)) in [
        ("Harbour, Su", ""),
        ("Studio move", "Friday at 9:00. Two boxes\n- [x] Keys\n- [x] Books\n- [ ] Lamps\n- [ ] Boxes"),
        ("Weekend up north", "Leave before six, the car is ready\n- [ ] Map\n- [x] Camera\n- [ ] Water"),
        ("Books to find", "The one about lighthouses."),
        ("Birthday, Maya", "Table for six, near the window."),
    ]
    .iter()
    .enumerate()
    {
        let path = PathBuf::from(format!("{}.md", title));
        let n = Note {
            path: path.clone(),
            folder: String::new(),
            title: title.to_string(),
            first: body.lines().next().unwrap_or("").into(),
            progress: body.lines().filter_map(task).fold((0, 0), |(d, n), (_, v)| (d + v as usize, n + 1)),
            created: st.now - i as i64 * 7200,
            search: title.to_lowercase(),
        };
        b.index.notes.push(n);
        if i == 0 {
            b.active = Some(path);
            st.drafts.insert(NoteTitle, TextBox::new(title));
            st.drafts.insert(NoteBody, TextBox::default());
            st.field = Some(NoteTitle);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn notebook_external_edit_and_settings() {
        let dir = std::env::temp_dir().join(format!("smooth-books-{}-{}", std::process::id(), util::now()));
        fs::create_dir(&dir).unwrap();
        let p = dir.join("Тест.md");
        let text = "line\r\n- [x] done\r\n- [ ] todo";
        fs::write(&p, text).unwrap();
        let mut b = Book { active: Some(p.clone()), root: dir.clone(), baseline: text.into(), modified: true, index: scan(&dir).unwrap(), ..Default::default() };
        assert_eq!(b.index.notes[0].progress, (1, 2));
        b.save("Планы", "line\n- [x] done\n- [x] todo").unwrap();
        assert_eq!(b.index.notes[0].progress, (2, 2));
        let p = dir.join("Планы.md");
        assert!(fs::read_to_string(&p).unwrap().contains("\r\n"));
        fs::write(&p, "External").unwrap();
        b.modified = true;
        assert!(b.save("Планы", "Overwrite").is_err());
        assert_eq!(read(&p).unwrap(), "External");
        assert_eq!(b.rows("планы").count(), 1);
        assert!(reminder("2030-01-01 19:45", 0).is_some());
        assert!(reminder("2030-01-01 25:45", 0).is_none());
        b.resize(2, 30., 50., [920., 600., 200., 260.]);
        b.resize(0, 20., 0., [950., 650., 200., 260.]);
        b.resize(1, 10., 0., [950., 650., 220., 260.]);
        b.zoom(3.);
        let prefs = serde_json::from_slice(&serde_json::to_vec(&b.prefs).unwrap()).unwrap();
        let restored = Book { prefs, ..Default::default() };
        assert_eq!(restored.font(), 17.);
        assert_eq!(restored.size(1920., 1080.), (950., 650.));
        assert_eq!(restored.columns(950.), (220., 270.));
        fs::remove_file(p).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}

#[test]
fn task_editing_never_exposes_marker() {
    assert_eq!(visible("  - [x] Яблоки"), "Яблоки");
    assert_eq!(visible("обычный текст"), "обычный текст");
    let mut t = TextBox::new("Ёж\n- [ ] Купить");
    t.place(3, false);
    skip_marker(&mut t, false, false);
    assert_eq!(t.caret, 9);
    t.place(t.len(), false);
    newline(&mut t);
    assert_eq!(t.text, "Ёж\n- [ ] Купить\n- [ ] ");
    newline(&mut t);
    assert_eq!(t.text, "Ёж\n- [ ] Купить\n");
    t.place(9, false);
    assert!(erase_marker(&mut t, true));
    assert_eq!(t.text, "Ёж\nКупить\n");
}
#[test]
fn formatting_follows_unicode_edits_and_reopens_only_for_matching_text() {
    let mut t = TextBox::new("Раз два три");
    t.place(5, false);
    word(&mut t);
    assert_eq!(t.selected(), "два");
    let mut b = Book::default();
    b.prefs = json!({});
    let p = PathBuf::from("a.md");
    b.active = Some(p.clone());
    b.load_marks(&t.text);
    b.marks = vec![0; t.len()];
    b.marks[4..7].fill(7);
    b.adjust("🙂Раз два три");
    assert_eq!(&b.marks[5..8], &[7; 3]);
    b.save_marks(&p, &p, "🙂Раз два три");
    b.load_marks("🙂Раз два три");
    assert_eq!(&b.marks[5..8], &[7; 3]);
    b.load_marks("different");
    assert!(b.marks.is_empty());
}
