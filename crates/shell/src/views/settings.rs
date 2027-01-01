//! Settings. Each page is a list of rows; every change applies at once.
use super::bar::{limit, utc};
use super::welcome::mark;
use crate::state::*;
use crate::ui::*;
use smooth_core::color::Color;
use smooth_core::config::*;
use smooth_core::date::minutes;
use smooth_core::i18n::{plural, tr};
use smooth_core::release::Version;
use smooth_core::settings_search;
use smooth_core::usage::seats;
use smooth_core::{rect, Rect};
use std::rc::Rc;

pub const W: f32 = 880.0;
pub const H: f32 = 620.0;
const NAV: f32 = 216.0;
const ROW_PAD: f32 = 16.0;
const ROW_RADIUS: f32 = 14.0;

pub(crate) fn page(p: Page) -> (char, &'static str) {
    match p {
        Page::General => (g::SETTINGS, tr("General")),
        Page::Look => (g::BRUSH, tr("Appearance")),
        Page::Panels => (g::CLOCK,tr("Panels")),
        Page::Bar => (g::APPS, tr("Bar")),
        Page::Home => (g::HOME, tr("Extra tools")),
        Page::Search => (g::SEARCH, tr("Start and search")),
        Page::Alerts => (g::BELL, tr("Notifications")),
        Page::Keys => (g::KEYBOARD, tr("Shortcuts")),
        Page::Ai => (g::BOLT, tr("AI limits")),
        Page::Feeds => (g::GLOBE, tr("Weather and accounts")),
        Page::Privacy => (g::SHIELD, tr("Privacy")),
        Page::About => (g::INFO, tr("About")),
    }
}

#[derive(Clone, Copy)]
struct Navigation {
    width: f32,
    columns: usize,
    compact: bool,
}

fn navigation(w: f32, h: f32) -> Navigation {
    let full_height = 28.0 + 46.0 + 6.0 + Page::ALL.len() as f32 * 36.0;
    if w >= 680.0 && h >= full_height {
        return Navigation { width: NAV.min(w * 0.30), columns: 1, compact: false };
    }
    // A small logical desktop (for example 150%-200% scaling on a secondary
    // display) must still expose every page, rather than drawing rows outside.
    let free = (h - 52.0).max(1.0);
    let rows = (free / 32.0).floor().max(1.0) as usize;
    let columns = Page::ALL.len().div_ceil(rows).clamp(1, 4);
    let width = (columns as f32 * 40.0 + 12.0).min(w * 0.36).max(44.0_f32.min(w));
    Navigation { width, columns, compact: true }
}

fn navigation_item(ui: &mut Ui, r: Rect, x: Page, selected: Option<Page>, compact: bool) {
    let c = ui.c;
    let on = Some(x) == selected;
    let (gl, name) = page(x);
    if on {
        ui.out.ring = Some((r, 12.0));
    }
    let spot = ui.spot(r, name, 12.0, Act::Open(What::Settings(x)));
    spot.role = Role::Radio(on);
    spot.tip = Some(name.into());
    let updating = x == Page::About && ui.st.update.newer().is_some() || ui.st.tour && matches!(x,Page::Panels|Page::Home|Page::Look|Page::Feeds);
    if compact {
        ui.p.icon(gl, r, 16.0, if on { c.accent } else { c.dim });
        if updating {
            ui.p.circle(r.right() - 5.0, r.y + 5.0, 2.7, c.accent);
        }
    } else {
        let mut q = r.inset(11.0, 0.0);
        ui.p.icon(gl, q.cut_left(18.0), 15.0, if on { c.accent } else { c.dim });
        q.cut_left(11.0);
        if updating {
            q.cut_right(9.0);
        }
        let weight = if on { 600 } else { 400 };
        if ui.p.measure(name, 13.0, weight) > q.w {
            let mut size = 12.5;
            let mut h = ui.p.height(name, size, weight, q.w).ceil() + 1.0;
            // Leave enough vertical space for both lines rather than letting
            // DirectWrite trim a long translated label on the second line.
            while h > q.h && size > 11.5 {
                size -= 0.5;
                h = ui.p.height(name, size, weight, q.w).ceil() + 1.0;
            }
            let mut style = Ui::style(size, weight, c.text, smooth_compose::Align::Left);
            style.wrap = true;
            ui.p.text(name, rect(q.x, q.cy() - h.min(q.h) / 2.0, q.w, h.min(q.h)), style);
        } else {
            ui.text(name, q, 13.0, weight, c.text);
        }
        if updating {
            ui.p.circle(r.right() - 14.0, r.cy(), 3.5, c.accent);
        }
    }
}

fn search_box(ui: &mut Ui, mut r: Rect, sidebar: bool) {
    let clear = (!ui.st.draft(Field::SettingsSearch).is_empty())
        .then(|| r.cut_right(32.0).center(28.0, 28.0));
    ui.field(r, Field::SettingsSearch, tr("Search settings"), sidebar.then_some(g::SEARCH), 13.0);
    if let Some(clear) = clear {
        ui.icon_button(clear, g::CLOSE, tr("Clear search"), Act::ClearSettingsSearch);
    }
}

fn settings_heading(ui: &mut Ui, title: &str, mut head: Rect, small: bool, inline_search: bool) {
    ui.icon_button(head.cut_right(34.0).center(32.0, 32.0), g::CLOSE, tr("Close"), Act::Close);
    if inline_search {
        let search = head.cut_right((head.w * 0.43).min(243.0)).inset(6.0, 4.0);
        search_box(ui, search, false);
    }
    let grab_area = head;
    let dots = head.cut_right(24.0);
    for x in [-3.0, 3.0] {
        for y in [-5.0, 0.0, 5.0] {
            ui.p.circle(dots.cx() + x, dots.cy() + y, 1.15, ui.c.faint);
        }
    }
    ui.text(title, head, if small { 17.0 } else { 20.0 }, 600, ui.c.text);
    let grip = ui.spot(grab_area, tr("Drag to move Settings"), 10.0, Act::SettingsGrip);
    grip.tip = Some(tr("Drag to move Settings").into());
    grip.detail = title.into();
}

pub fn draw(ui: &mut Ui, p: Page) {
    let c = ui.c;
    let mut a = ui.p.area();
    let plan = navigation(a.w, a.h);
    let query = settings_search::query(ui.st.draft(Field::SettingsSearch));
    let selected = query.is_empty().then_some(p);
    let nav_area = a.cut_left(plan.width);
    if plan.compact {
        let mut nav = nav_area.inset(6.0, 9.0);
        mark(ui, nav.cut_top(30.0).center(20.0, 20.0));
        nav.cut_top(4.0);
        let rows = Page::ALL.len().div_ceil(plan.columns);
        let h = (nav.h / rows as f32).min(36.0);
        for pages in Page::ALL.chunks(plan.columns) {
            for (&x, r) in pages.iter().zip(nav.cut_top(h).columns(plan.columns, 2.0)) {
                navigation_item(ui, r.inset(0.0, 1.0), x, selected, true);
            }
        }
    } else {
        let mut nav = nav_area.inset(12.0, 14.0);
        let mut top = nav.cut_top(46.0);
        top.cut_left(8.0);
        mark(ui, top.cut_left(22.0).center(20.0, 20.0));
        top.cut_left(10.0);
        ui.text(smooth_core::APP, top, 15.0, 600, c.text);
        nav.cut_top(6.0);
        search_box(ui, nav.cut_top(34.0), true);
        nav.cut_top(8.0);
        // Keep all of the fork's pages in view at the old sidebar threshold.
        let step = (nav.h / Page::ALL.len() as f32).min(36.0);
        for x in Page::ALL {
            navigation_item(ui, nav.cut_top(step).inset(0.0, 1.5), x, selected, false);
        }
    }
    ui.p.fill(rect(a.x, a.y + 16.0, 1.0, (a.h - 32.0).max(0.0)), 0.0, c.line);
    let narrow = a.w < 490.0;
    let mut a = a.inset(if narrow { 14.0 } else { 26.0 }, if plan.compact { 12.0 } else { 16.0 });
    let title = selected.map_or_else(|| tr("Search settings"), |p| page(p).1);
    settings_heading(ui, title, a.cut_top(if narrow { 36.0 } else { 42.0 }), narrow, plan.compact && !narrow);
    // Compact rails have no room for an editable field; retain the old
    // accessible fallback in the header or just above the scroll body.
    if plan.compact && narrow {
        let search = a.cut_top(34.0).inset(0.0, 2.0);
        search_box(ui, search, false);
    }
    a.cut_top(8.0);
    if ui.st.config_save_pending {
        ui.text(tr("Settings not saved. Retrying…"),a.cut_top(22.0),12.0,600,c.warn);
    }
    // Measure the page by laying it out without painting.
    let h = {
        let mut l = List { heading: None, section: "", ui, query, a: rect(0.0, 0.0, a.w, 1e5), dry: true };
        rows(&mut l, p);
        1e5 - l.a.h
    };
    ui.out.body = Some((a, h + 12.0));
}

pub fn body(ui: &mut Ui, p: Page) {
    let a = ui.p.area();
    let query = settings_search::query(ui.st.draft(Field::SettingsSearch));
    rows(&mut List { heading: None, section: "", ui, a, dry: false, query }, p);
}

fn wrapped_height(sh: &smooth_compose::painter::Shared, text: &str, size: f32, width: f32) -> f32 {
    let one = sh.measure(text, size, 400, None);
    if one.0 <= width && !text.contains('\n') {
        one.1.ceil() + 1.0
    } else {
        sh.measure(text, size, 400, Some(width.max(1.0))).1.ceil() + 1.0
    }
}

fn wrapped_row_text(ui: &Ui, text: &str, r: Rect, size: f32, color: Color) {
    if ui.p.measure(text, size, 400) <= r.w && !text.contains('\n') {
        ui.text(text, r, size, 400, color);
    } else {
        let mut style = Ui::style(size, 400, color, smooth_compose::Align::Left);
        style.wrap = true;
        ui.p.text(text, r, style);
    }
}

struct List<'u, 'a, 'p> {
    ui: &'u mut Ui<'a, 'p>,
    a: Rect,
    dry: bool,
    query: String,
    heading: Option<Page>,
    section: &'static str,
}

type Pick<'x> = (&'x str, bool, Change);

impl List<'_, '_, '_> {
    fn matches(&self,title:&str,sub:&str)->bool {
        settings_search::matches(&self.query, [title, sub, self.section])
    }
    fn section(&mut self, s: &'static str) {
        self.section = s;
        if !self.query.is_empty() { return; }
        self.a.cut_top(8.0);
        let r = self.a.cut_top(28.0);
        if !self.dry {
            self.ui.text(s, r.inset(4.0, 0.0), 12.5, 600, self.ui.c.dim);
        }
    }
    fn group_heading(&mut self) {
        if let Some(p) = self.heading.take() {
            let r = self.a.cut_top(32.).inset(5., 0.);
            if !self.dry {
                self.ui.text(page(p).1, r, 12.5, 600, self.ui.c.dim);
            }
        }
    }
    fn control_width(&self, desired: f32) -> f32 {
        desired.min((self.a.w - 32.0).max(1.0)).max(0.0)
    }

    /// The frame of one setting. The exact same widths and wrapping determine its
    /// scrollable height during the measure and paint passes.
    fn row(&mut self, title: &str, sub: &str, ctl: f32) -> Option<Rect> {
        self.setting_card(title, sub, ctl).map(|(_, control)| control)
    }
    fn setting_card(&mut self, title: &str, sub: &str, ctl: f32) -> Option<(Rect, Rect)> {
        if !self.matches(title,sub){return None;}
        self.matched_setting_card(title,sub,ctl)
    }
    fn matched_setting_card(&mut self, title: &str, sub: &str, ctl: f32) -> Option<(Rect, Rect)> {
        self.group_heading();
        let sub = if !self.query.is_empty() && sub.is_empty() { self.section } else { sub };
        let ctl = self.control_width(ctl);
        let available = self.control_width(f32::MAX);
        let beside = (available - ctl - if ctl > 0.0 { 14.0 } else { 0.0 }).max(1.0);
        let stacked = ctl > 0.0 && beside < 135.0;
        let w = if stacked { available } else { beside };
        let sh = self.ui.p.shared();
        let title_h = wrapped_height(sh, title, 13.5, w).max(20.0);
        let sub_h = if sub.is_empty() { 0.0 } else { wrapped_height(sh, sub, 12.0, w).max(18.0) };
        let text_h = title_h + sub_h;
        let card_h = if stacked {
            text_h + 16.0 + 42.0
        } else {
            (text_h + 16.0).max(if sub.is_empty() { 44.0 } else { 56.0 })
        };
        let r = self.a.cut_top(card_h + 6.0).inset(0.0, 3.0);
        if self.dry {
            return None;
        }
        let c = self.ui.c;
        self.ui.p.fill(r, 14.0, c.card);
        let mut q = r.inset(16.0, 0.0);
        let below = stacked.then(|| q.cut_bottom(42.0));
        let y = q.cy() - text_h / 2.0;
        wrapped_row_text(self.ui, title, rect(q.x, y, w, title_h), 13.5, c.text);
        if sub_h > 0.0 {
            wrapped_row_text(self.ui, sub, rect(q.x, y + title_h, w, sub_h), 12.0, c.faint);
        }
        Some((r, below.unwrap_or(q)))
    }
    fn toggle(&mut self, title: &str, sub: &str, on: bool, f: fn(&mut Config)) {
        self.switch(title, sub, on, Act::Set(Rc::new(f)));
    }
    fn switch(&mut self, title: &str, sub: &str, on: bool, act: Act) {
        if let Some((r, control)) = self.setting_card(title, sub, 44.0) {
            self.ui.toggle_card(r, control, 14.0, on, title, act);
        }
    }
    fn pick(&mut self, title: &str, sub: &str, items: &[Pick]) {
        let v:Vec<_>=items.iter().map(|(label,on,f)|(*label,*on,Act::Set(f.clone()))).collect();
        self.pick_actions(title,sub,&v);
    }
    fn pick_actions(&mut self,title:&str,sub:&str,items:&[(&str,bool,Act)]) {
        if !self.matches(title,sub){return;}
        let w = items.iter().map(|i| self.ui.p.measure(i.0, 12.5, 600)).fold(0.0, f32::max) + 26.0;
        let available = self.control_width(f32::MAX);
        let w = (w * items.len() as f32).min(if available < 400.0 { available } else { available * 0.62 });
        let Some(q) = self.row(title, sub, w) else { return };
        let r = rect(q.right() - w, q.cy() - 17.0, w, 34.0);
        let v: Vec<_> = items.iter().map(|(l, on, a)| (l.to_string(), *on, a.clone())).collect();
        let from = self.ui.out.spots.len();
        self.ui.segments(r, &v);
        // Whoever cannot see the row hears which one it is.
        self.ui.out.spots[from..].iter_mut().for_each(|s| s.detail = title.into());
    }
    fn slider(&mut self, title: &str, sub: &str, k: SettingSlider) {
        let (lo, hi, unit) = k.range();
        let unit = match unit {
            " px" => format!(" {}", tr("px")),
            " ms" => format!(" {}", tr("ms")),
            _ => unit.to_string(),
        };
        let value = k.get(self.ui.st);
        let shown = if k == SettingSlider::BarOutlineWidth {
            format!("{:.1}{unit}", f32::from(value) * 0.1)
        } else {
            format!("{value}{unit}")
        };
        self.display_slider(title, sub, f32::from(value.saturating_sub(lo)) / f32::from(hi - lo), &shown, Slide::Setting(k));
    }
    fn display_slider(&mut self, title: &str, sub: &str, value: f32, shown: &str, slide: Slide) {
        let available = self.control_width(f32::MAX);
        let w = 228.0_f32.min(if available < 360.0 { available } else { available * 0.57 });
        if let Some(q) = self.row(title, sub, w) {
            let mut r = rect(q.right() - w, q.cy() - 15.0, w, 30.0);
            let shown_w = 54.0_f32.min(r.w * 0.4);
            self.ui.right(shown, r.cut_right(shown_w), 12.5, 600, self.ui.c.text);
            r.cut_right(6.0_f32.min(r.w * 0.1));
            self.ui.slider(r, value, None, title, slide);
            if let Some(s) = self.ui.out.spots.last_mut() {
                s.detail = shown.into();
            }
        }
    }
    fn button(&mut self, title: &str, sub: &str, label: &str, act: Act) {
        if !self.matches(title,sub){return;}
        let w = self.control_width(self.ui.p.measure(label, 13.0, 600) + 32.0);
        if let Some(q) = self.row(title, sub, w) {
            self.ui.button(rect(q.right() - w, q.cy() - 16.0, w, 32.0), None, label, Kind::Normal, act).detail =
                [title, sub].iter().filter(|s| !s.is_empty()).map(|s| s.to_string()).collect::<Vec<_>>().join(", ");
        }
    }
    fn field(&mut self, title: &str, sub: &str, f: Field, hint: &str) {
        let available = self.control_width(f32::MAX);
        let w = if available < 360.0 { available.min(180.0) } else { available * 0.36 };
        if let Some(q) = self.row(title, sub, w) {
            self.ui.field(rect(q.right() - w, q.cy() - 17.0, w, 34.0), f, hint, None, 13.0);
            if let Some(s) = self.ui.out.spots.last_mut() {
                s.detail = title.into();
            }
        }
    }
    fn note(&mut self, s: &str) {
        if !settings_search::matches(&self.query, [s, "", ""]) { return; }
        self.group_heading();
        let w = self.a.w - 8.0;
        let h = self.ui.p.shared().measure(s, 12.5, 400, Some(w)).1;
        let r = self.a.cut_top(h + 12.0);
        if !self.dry {
            self.ui.para(s, rect(r.x + 4.0, r.y + 4.0, w, h), 12.5, self.ui.c.dim);
        }
    }
}

/// Small informational block on Privacy, never a setting or command. No
/// counts in global Settings search or when clipboard history is disabled.
fn clipboard_retention_preview(l:&mut List){
    let st=l.ui.st;
    if !st.cfg.feeds.clipboard || !l.query.is_empty(){return;}
    // The same captured UTC value is used during dry measure and body paint.
    let Some(preview)=st.stash.retention_preview(st.now_utc)else{
        l.note(tr("History preview unavailable. Nothing was changed."));return;
    };
    use smooth_core::stash::{RETENTION_PREVIEW_LIMITS,RETENTION_PREVIEW_AGE_DAYS};
    // Empty history has nothing to preview; do not make a new empty card.
    if preview.other_items==0&&preview.image_items==0{return;}
    // Avoid adding multiple rows/cards or additional controls to Privacy.
    // These estimates consider only entries, independently of byte limits.
    let current=tr("History preview only: {} text/file-list entries, {} copied pictures (unpinned). Login codes excluded; nothing is deleted.")
        .replacen("{}",&preview.other_items.to_string(),1).replacen("{}",&preview.image_items.to_string(),1);
    // The existing 150/60 cap normally makes the two larger comparisons
    // zero; avoid clutter unless a loaded legacy history exceeds one.
    let counts=RETENTION_PREVIEW_LIMITS.iter().zip(preview.excess_count).enumerate().filter_map(|(i,((other,picture),n))|
        (i==0||n>0).then(||format!("{other}/{picture}: {n}"))).collect::<Vec<_>>().join(" · ");
    let ages=RETENTION_PREVIEW_AGE_DAYS.iter().zip(preview.older_than).map(|(days,n)|
        format!("{}: {n}",tr("{} days").replace("{}",&days.to_string()))).collect::<Vec<_>>().join(" · ");
    let unknown=if preview.unknown_age==0{String::new()}else{format!(" · {}",
        tr("Age unknown for {} entries").replace("{}",&preview.unknown_age.to_string()))};
    l.note(&format!("{current}\n{} {counts}\n{} {ages}{unknown}\n{}",
        tr("Above hypothetical text/file-list and picture count limits:"),tr("Older than:"),
        tr("Current entry and byte limits stay unchanged.")));
}

/// Separate, read-only Windows sources. Keep custom pin/folder data available as fallback.
fn native_pin_review(l: &mut List) {
    use smooth_core::pins::ReadStatus;
    let st = l.ui.st;
    l.section(tr("Start and Windows taskbar pins"));
    let start_supported = smooth_platform::apps::start_pin_json_supported();
    let start_copy = st.start_layout().pins;
    l.switch(tr("Follow Windows Start pins"), if start_supported { tr("Use the native Start app order") } else { tr("Windows 11 Start pin reader unavailable; cached or local Smooth pins are kept.") }, st.cfg.bar.native_start_pins, Act::Set(Rc::new(move |c| {
        c.bar.native_start_pins ^= true;
        if !c.bar.native_start_pins {
            if c.bar.start_pins.is_none() { c.bar.start_pins = Some(start_copy.clone()); }
            c.bar.follow_start_pins = false;
        }
    })));
    let bar_copy = st.pins().to_vec();
    l.switch(tr("Follow Windows taskbar pins"), tr("Use the native taskbar order, separately from Start"), st.cfg.bar.native_taskbar_pins, Act::Set(Rc::new(move |c| {
        c.bar.native_taskbar_pins ^= true;
        if !c.bar.native_taskbar_pins {
            if c.bar.pins.is_none() { c.bar.pins = Some(bar_copy.clone()); }
            c.bar.follow_start_pins = false;
        }
    })));
    if !st.cfg.bar.native_start_pins && !st.cfg.bar.native_taskbar_pins {
        l.toggle(tr("Follow Smooth Start pins"), tr("Add explicit Start apps to the Smooth bar"), st.cfg.bar.follow_start_pins, |c| c.bar.follow_start_pins ^= true);
    }
    l.note(tr("Start and taskbar pins are independent. Installing an app does not pin it. Turn off either Windows source to return to your custom Smooth pins."));
    let status = |read| match read {
        ReadStatus::Unread => tr("Windows snapshot not read yet"),
        ReadStatus::Reading => tr("Reading Windows pins..."),
        ReadStatus::Read => tr("Recognized Windows entries"),
        ReadStatus::Partial => tr("Windows snapshot is incomplete"),
        ReadStatus::Unavailable => tr("Unavailable; may show earlier entries"),
    };
    if start_supported {
        let start = st.native_start_view.as_ref().map_or(0, |layout| layout.pins.len());
        let native_start = format!("{} · {}", status(st.native_start_status), tr("{count} pinned apps").replace("{count}", &start.to_string()));
        l.button(tr("Windows Start"), &native_start, tr("Refresh"), Act::RefreshPinSnapshot);
    }
    l.button(tr("Edit Windows Start"), if start_supported { tr("Edit native pins in Windows; Smooth follows their order when enabled.") } else { "" }, tr("Open"), Act::EditWindowsStart);
    if start_supported {
        if st.native_start.as_ref().is_none_or(|layout| layout.folders.is_none()) {
            l.note(tr("Windows exports the app order but not folder names or membership. Smooth keeps your known local folders; new pins stay separate until you group them. Native folder edits cannot be detected."));
        }
        if st.cfg.bar.native_start_pins && st.native_start_status != ReadStatus::Read {
            l.note(tr("A failed or incomplete read keeps the last complete list, or your saved local layout."));
        }
    }
    let native_bar = format!("{} · {}", status(st.native_pin_status), tr("{count} pinned apps").replace("{count}", &st.taskbar_pins.len().to_string()));
    l.button(tr("Windows taskbar comparison"), &native_bar, tr("Refresh"), Act::RefreshPinSnapshot);
    if start_supported {
        l.note(tr("Windows pins are read-only. Changes made in Windows appear here automatically; Pin to Smooth Start edits only this menu. Refresh checks for new native pins."));
    }
    if !l.query.is_empty() && st.settings_choice != Some(SettingsChoice::PinReview) { return; }
    for (name, apps) in st.start_layout().folders {
        let _ = l.row(&name, &tr("Start folder · {count} pinned apps").replace("{count}", &apps.len().to_string()), 0.0);
    }
    if !st.cfg.bar.native_taskbar_pins && st.native_taskbar_loaded {
        for id in &st.taskbar_pins {
            let _ = l.row(&st.app_name(id), tr("Detected in Windows"), 0.0);
        }
    }
}

macro_rules! picks {
    ($cur:expr, $a:ident . $b:ident; $($label:expr => $val:expr),+ $(,)?) => {
        &[$(($label, $cur == $val, Rc::new(|c: &mut Config| c.$a.$b = $val) as Change)),+]
    };
}

pub fn island_name(i: Island) -> &'static str {
    match i {
        Island::Clipboard => tr("Stash · Win + V"),
        Island::Status => tr("Clock and status"),
        Island::Pill => tr("Pill"),
        Island::Apps => tr("Apps"),
        Island::Memory => tr("Memory"),
        Island::Cpu => tr("Processor"),
        Island::Gpu => tr("Graphics card"),
        Island::Disk => tr("Disks"),
        Island::Network => tr("Network"),
        Island::Ai => tr("AI limits"),
        Island::Github => "GitHub",
        Island::ScreenTime => tr("Screen time"),
        Island::Wallpaper => tr("Wallpaper"),
        Island::TrayGroup(_) => tr("Background apps"),
    }
}

fn spotify(l: &mut List, cfg: &Config) {
    const DASH: &str = "https://developer.spotify.com/dashboard";
    const REDIRECT: &str = crate::spotify_web::REDIRECT;
    l.section("Spotify");
    l.toggle(tr("Spotify only"), tr("Turn off for other Windows media sessions"), cfg.bar.spotify_only, |c| c.bar.spotify_only ^= true);
    l.button(tr("1. Redirect URI"), REDIRECT, tr("Copy"), Act::CopySetting(REDIRECT.into()));
    l.button(tr("2. Spotify Developer Dashboard"), tr("Create an app for the Web API"), tr("Open"), Act::Url(DASH.into()));
    l.note(tr("In Create app, name it Smooth-zfr, add a description and paste the address into Redirect URIs. Choose Web API if asked and save. Open Settings for that app and copy Client ID."));
    l.field(tr("3. Client ID"), tr("Paste, press Enter, then approve in your browser."), Field::SpotifyClient, tr("Client ID"));
    l.note(tr("Use the exact 127.0.0.1 address above, not localhost. Never paste your client secret here. Basic playback works without this setup; the Spotify Web API may require Premium."));
    if crate::spotify_web::saved_or_pending() {
        l.button("Spotify Web API", tr("Remove this device’s saved session"), tr("Disconnect"), Act::SpotifyDisconnect);
    }
    if crate::app::file("spotify-client.txt").is_file() {
        l.button(tr("Personal Spotify app"), tr("Authorize in your browser"), tr("Sign in"), Act::SpotifyLogin);
    }
}

fn rows(l: &mut List, p: Page) {
    if l.query.is_empty() { page_rows(l, p); return; }
    let top = l.a.y;
    for page in Page::ALL {
        l.heading = Some(page);
        l.section = "";
        page_rows(l, page);
    }
    if top == l.a.y {
        let r = l.a.cut_top(60.0);
        if !l.dry { l.ui.center(tr("No results"), r, 14.0, 400, l.ui.c.dim); }
    }
}

fn display_panels(l:&mut List) {
    let st=l.ui.st;
    if !st.cfg.bar.all_screens || st.display_profiles.entries().is_empty(){return;}
    l.section(tr("Panels by display"));
    for (index,(monitor,_)) in st.display_profiles.entries().iter().enumerate(){
        let Some(key)=st.display_profiles.key(*monitor) else {continue;};
        let current=st.panels(*monitor);
        let profile=current.cloned().unwrap_or_default();
        let change=|next:Option<DisplayPanels>|st.display_profiles.edit(&st.cfg.bar,*monitor,next).map_or(Act::None,Act::DisplayProfile);
        let title=format!("{} {} · {}",tr("Display"),index+1,key.trim_start_matches(r"\\.\"));
        let preset=|compact|st.display_profiles.preset(&st.cfg.bar,*monitor,compact).map_or(Act::None,Act::DisplayProfile);
        l.pick_actions(&title,if *monitor==st.main{tr("Main display")}else{""},&[
            (tr("Shared"),current.is_none(),change(None)),
            (tr("Apps and time"),profile.compact,preset(true)),
            (tr("Custom"),current.is_some()&&!profile.compact,preset(false)),
        ]);
        let placement=|mount|{let mut p=profile.clone();p.mount=mount;change(Some(p))};
        l.pick_actions(tr("Place on the screen"),&title,&[
            (tr("Shared"),profile.mount==Mount::Shared,placement(Mount::Shared)),
            (if st.cfg.bar.edge==Edge::Top{tr("Top")}else{tr("Bottom")},profile.mount==Mount::Horizontal,placement(Mount::Horizontal)),
            (tr("Left"),profile.mount==Mount::Left,placement(Mount::Left)),
            (tr("Right"),profile.mount==Mount::Right,placement(Mount::Right)),
        ]);
        if crate::layout::side_fallback(st,*monitor){l.note(tr("Side placement does not fit every configured panel. The horizontal bar is kept; adjust the layout or placement to retry."));}
        let independent=profile.status_order.is_some();
        let mut next=profile.clone();
        // Snapshot the shared order on first opt-in, not on subsequent
        // startup, reconnect, workspace switches or ordinary profile edits.
        next.status_order=(!independent).then(||st.cfg.bar.status_order.clone());
        l.switch(tr("Separate Status order"),&title,independent,change(Some(next)));
        if current.is_none(){continue;}
        if !profile.compact {
            for &i in &st.cfg.bar.order {
                let on=profile.shows(i);
                let mut next=profile.clone();
                if on {next.hidden.push(i);}else{next.hidden.retain(|x|*x!=i);}
                let label=match i{Island::TrayGroup(n)=>format!("{} {}",island_name(i),n),_=>island_name(i).into()};
                l.switch(&label,&title,on,change(Some(next)));
            }
        }
        for (text,on,k) in [(tr("Time only"),profile.time_only,0),(tr("Only open apps on this display"),profile.local_apps,1),(tr("Hide Start button"),profile.hide_start,2)] {
            if profile.compact&&k==0{continue;}
            let mut next=profile.clone();
            match k {0=>next.time_only^=true,1=>next.local_apps^=true,_=>next.hide_start^=true}
            l.switch(text,&title,on,change(Some(next)));
        }
    }
    display_anchors(l);
}

fn display_anchors(l:&mut List){
    use smooth_core::config::IslandAnchor;
    let st=l.ui.st;
    let title=tr("Panel anchors by display");
    let side_any=st.display_profiles.entries().iter().any(|(m,_)|crate::layout::side(st,*m).vertical());
    let help=if side_any{tr("Choose each panel's leading, centre or trailing anchor")}else{tr("Choose each panel's left, centre or right anchor")};
    let open=st.settings_choice==Some(SettingsChoice::DisplayAnchors);
    let matches=l.matches(title,help);
    l.button(title,help,if open{tr("Hide")}else{tr("Choose")},Act::SettingsChoice(SettingsChoice::DisplayAnchors));
    if !open&&l.query.is_empty(){return;}
    let query=(open&&matches).then(||std::mem::take(&mut l.query));
    for (index,(monitor,_)) in st.display_profiles.entries().iter().enumerate(){
        let vertical=crate::layout::side(st,*monitor).vertical();
        let side=|anchor|match anchor{IslandAnchor::Left=>tr(if vertical{"Top"}else{"Left"}),IslandAnchor::Center=>tr("Centre"),IslandAnchor::Right=>tr(if vertical{"Bottom"}else{"Right"})};
        let Some(key)=st.display_profiles.key(*monitor)else{continue;};
        let profile=st.panels(*monitor).cloned().unwrap_or_default();
        let display=format!("{} {} · {}",tr("Display"),index+1,key.trim_start_matches(r"\\.\"));
        if profile.compact{
            l.note(&format!("{display} · {}",tr("Full panels are needed to edit saved anchors")));continue;
        }
        // Built-ins have stable enum identity; detached numeric IDs may be
        // reassigned to a different group by old Workspace restoration.
        for &island in Island::ALL.iter().filter(|&&i|st.bar_shows(*monitor,i)||profile.anchor_override(i).is_some()){
            let current=profile.anchor_override(island);
            let label=format!("{} · {display}",island_name(island));
            let effective=st.display_profiles.island_anchor(&st.cfg.bar,*monitor,island);
            let sub=format!("{}: {} · {}",tr("Panel anchor"),side(effective),if current.is_some(){tr("This display only")}else{tr("Shared displays")});
            let choose=|anchor|{
                // The selected radio stays readable/invokable as a true
                // no-op. Do not manufacture a custom profile for Shared.
                let next=if current==anchor{st.panels(*monitor).cloned()}else{
                    let mut next=profile.clone();if !next.set_anchor_override(island,anchor){return Act::None;}Some(next)
                };
                st.display_profiles.edit(&st.cfg.bar,*monitor,next).map_or(Act::None,Act::DisplayProfile)
            };
            l.pick_actions(&label,&sub,&[
                (tr("Shared"),current.is_none(),choose(None)),
                (side(IslandAnchor::Left),current==Some(IslandAnchor::Left),choose(Some(IslandAnchor::Left))),
                (side(IslandAnchor::Center),current==Some(IslandAnchor::Center),choose(Some(IslandAnchor::Center))),
                (side(IslandAnchor::Right),current==Some(IslandAnchor::Right),choose(Some(IslandAnchor::Right))),
            ]);
        }
    }
    if let Some(query)=query{l.query=query;}
}

fn headsetcontrol(l: &mut List) {
    use crate::headsetcontrol::Status;
    let st = l.ui.st;
    let title = tr("HeadsetControl adapter");
    l.section(tr("Optional USB headset batteries"));
    if st.headsetcontrol_status == Status::PreviewDisabled {
        l.note(tr("HeadsetControl is disabled in preview mode."));
        return;
    }
    if st.cfg.bar.headsetcontrol.is_some() {
        let status = match &st.headsetcontrol_status {
            Status::Verified { version } => tr("Verified release {version}").replace("{version}", version),
            Status::Invalid => tr("File unavailable or no longer verified").into(),
            _ => tr("Checking approved file").into(),
        };
        l.button(title, &status, tr("Disable adapter"), Act::RemoveHeadsetControl);
        if let Some(cfg) = &st.cfg.bar.headsetcontrol {
            l.note(&format!("HeadsetControl: {}", cfg.path));
        }
        l.note(tr("HeadsetControl only queries battery levels for supported connected devices. Verified does not mean a device is reporting a level. Disabling removes approval, not the file."));
        l.note(tr("Smooth requests HeadsetControl battery reads only while the wireless devices panel is open or a receiver battery is pinned."));
        if matches!(st.headsetcontrol_status, Status::Invalid) {
            l.note(tr("HeadsetControl requires a normal, non-administrator Smooth process. To select another file, remove this approval first."));
        }
        return;
    }
    match &st.headsetcontrol_status {
        Status::PreviewDisabled => {},
        Status::Choosing => l.note(tr("Choose the official portable HeadsetControl executable in the Windows file picker.")),
        Status::Candidate { version, path } => {
            l.note(&tr("HeadsetControl {version}: verified official portable file. Allow Smooth to run this file periodically only to read battery levels?").replace("{version}", version));
            l.note(&format!("HeadsetControl: {path}"));
            l.note(tr("Smooth requests HeadsetControl battery reads only while the wireless devices panel is open or a receiver battery is pinned."));
            l.button(title, "", tr("Enable battery queries"), Act::ApproveHeadsetControl);
            l.button(tr("HeadsetControl selection"), "", tr("Cancel"), Act::RemoveHeadsetControl);
        }
        Status::Invalid | Status::PickerFailed | Status::Disabled | Status::Checking | Status::Verified { .. } => {
            let detail = match st.headsetcontrol_status {
                Status::Invalid => tr("Unsupported or changed file"),
                Status::PickerFailed => tr("File picker unavailable"),
                _ => tr("Off by default"),
            };
            l.button(title, detail, tr("Choose"), Act::ChooseHeadsetControl);
            l.note(tr("HeadsetControl is optional. Select the official Windows x64 portable release 4.3.0 or 4.4.0. Smooth verifies it before asking permission; nothing is downloaded or installed."));
            l.button(tr("HeadsetControl official release"), "4.4.0", tr("Open"), Act::Url("https://github.com/Sapd/HeadsetControl/releases/tag/4.4.0".into()));
        }
    }
}

fn page_rows(l: &mut List, p: Page) {
    let st = l.ui.st;
    let cfg = &st.cfg;
    match p {
        Page::General => {
            l.section(tr("Basics"));
            language(l);
            l.field(tr("What to call you"), "", Field::Name, st.user.split(' ').next().unwrap_or(""));
            l.toggle(tr("Windows account photo"), tr("Use it in Start when there is no custom photo"), cfg.bar.account_photo, |c| c.bar.account_photo ^= true);
            l.button(tr("Custom Start photo"), tr("A local picture; this does not change your Windows account"), tr("Choose"), Act::ChooseAvatar);
            l.button(tr("Reset Start photo"), tr("Return to Windows photo or initials"), tr("Reset"), Act::ResetAvatar);
            l.slider(tr("Size"), tr("Applied when you release the control"), SettingSlider::Scale);
            l.pick(tr("Clock"), "", picks!(cfg.general.clock, general.clock; tr("Automatic") => Clock::Auto, tr("24 h") => Clock::H24, tr("12 h") => Clock::H12));
            l.toggle(tr("Show seconds"), "", cfg.general.clock_seconds, |c| c.general.clock_seconds ^= true);
            date_format(l);
            l.toggle(tr("Native numerals on bar clock"),tr("Uses native Windows digits for Bengali, Hindi and Thai when enabled in Windows."),cfg.general.regional_clock_digits,|c|c.general.regional_clock_digits^=true);
            l.toggle(tr("Week starts on Monday"), "", cfg.general.week_starts_monday, |c| c.general.week_starts_monday ^= true);
            secondary_calendar(l);
            l.section(tr("Sound"));
            l.toggle(tr("Volume keys sound"),tr("Only when Smooth handles physical system volume keys."),cfg.general.volume_feedback,|c|c.general.volume_feedback^=true);
            l.switch(tr("Show per-app audio routing"),tr("Existing Windows output assignments are kept."),cfg.general.show_app_audio_routing,
                Act::ShowAppAudioRouting(!cfg.general.show_app_audio_routing));
            l.section(tr("Quick settings"));
            l.toggle(tr("Show slider percentages"), tr("Brightness and volume in Quick settings"), cfg.general.quick_slider_percent, |c| c.general.quick_slider_percent ^= true);
            l.toggle(tr("Show battery saver status"), tr("Only in the Power panel; read-only"), cfg.general.quick_power_saver_status, |c| c.general.quick_power_saver_status ^= true);
            l.toggle(tr("Group brightness slider"),tr("Apply only to supported visible displays; individual sliders remain"),cfg.general.group_brightness,|c|c.general.group_brightness^=true);
            quick_tile_order(l);
            l.section(tr("Windows"));
            l.toggle(tr("Show Hibernate"),tr("Only when available in Windows power options"),cfg.general.hibernate_menu,|c|c.general.hibernate_menu^=true);
            l.toggle(tr("Offer to reopen apps"),tr("Ask after signing in"),cfg.general.resume_apps,|c|c.general.resume_apps^=true);
            l.switch(tr("Start with Windows"), "", st.autostart, Act::Autostart(!st.autostart));
            l.toggle(tr("Replace the taskbar"), tr("The Windows taskbar hides while this runs"), cfg.general.replace_taskbar, |c| c.general.replace_taskbar ^= true);
            l.toggle(tr("Step aside for games"), tr("Hide the idle bar during fullscreen games"), cfg.games.step_aside, |c| c.games.step_aside ^= true);
            l.toggle(tr("Panel shortcuts in games"),tr("Keep Windows key shortcuts available when Smooth replaces the taskbar"),cfg.games.panel_shortcuts,|c|c.games.panel_shortcuts^=true);
        }
        Page::Look => {
            l.pick(tr("Theme"), "", picks!(cfg.look.theme, look.theme; tr("Dark") => Theme::Dark, tr("Light") => Theme::Light, tr("Like Windows") => Theme::Auto));
            themes(l);
            palette_share(l);
            portable_settings(l);
            l.section(tr("Colours"));
            l.toggle(tr("As in Windows"), tr("Accent"), cfg.look.accent=="windows", |c| c.look.accent=if c.look.accent=="windows"{String::new()}else{"windows".into()});
            colour(l, tr("Accent"), tr("Automatic follows the wallpaper"), ColourSetting::Accent);
            l.section(tr("Taskbar background"));
            let solid=cfg.bar.background_opacity==100 && !cfg.bar.background_fade;
            l.pick(tr("Background"),"",&[
                (tr("Off"),!cfg.bar.flat_bar,Rc::new(|c|c.bar.flat_bar=false)),
                (tr("Solid"),cfg.bar.flat_bar && solid,Rc::new(|c|{
                    c.bar.flat_bar=true;
                    c.bar.background_opacity=100;
                    c.bar.background_fade=false;
                    c.bar.background_frost=0;
                })),
                (tr("Transparent"),cfg.bar.flat_bar && !solid,Rc::new(|c|{
                    c.bar.flat_bar=true;
                    c.bar.background_opacity=0;
                    if c.bar.background_blur==0 {c.bar.background_blur=16;}
                })),
            ]);
            if cfg.bar.flat_bar || !st.draft(Field::SettingsSearch).trim().is_empty() {
                colour(l,tr("Taskbar background colour"),"",ColourSetting::Bar);
                l.slider(tr("Taskbar transparency"),"",SettingSlider::BarTransparency);
                l.slider(tr("Blur"),if !st.look.transparency {tr("Windows transparency effects are off")} else if solid {tr("Increase transparency to see the blur")} else {""},SettingSlider::BarBlur);
                l.slider(tr("Frosting"),"",SettingSlider::BarFrost);
                l.toggle(tr("Edge fade"),"",cfg.bar.background_fade,|c|c.bar.background_fade^=true);
            }
            l.section(tr("Floating buttons"));
            colour(l,tr("Panel colour"),"",ColourSetting::Panel);
            l.slider(tr("Panel background opacity"), "", SettingSlider::GlassOpacity);
            l.slider(tr("Corner radius"), "", SettingSlider::PanelRadius);
            l.slider(tr("Island outline width"), tr("Zero hides the outline"), SettingSlider::BarOutlineWidth);
            l.slider(tr("Island outline opacity"), "", SettingSlider::BarOutlineOpacity);
            colour(l, tr("Outline colour"), tr("Used by panels and taskbar islands"), ColourSetting::Outline);
            l.section(tr("Menus and popups"));
            colour(l, tr("Glass colour"), tr("Menus and popups"), ColourSetting::Glass);
            l.button(tr("Glass, shadows and motion"),"",if st.advanced_look{tr("Hide")}else{tr("Show")},Act::AdvancedLook);
            if !st.advanced_look && st.draft(Field::SettingsSearch).trim().is_empty(){return;}
            l.pick(
                tr("Background"),
                tr("Material for popovers and islands that use glass"),
                picks!(cfg.look.glass, look.glass; tr("Live") => Glass::Live, tr("Wallpaper") => Glass::Wallpaper, tr("Solid") => Glass::Solid),
            );
            l.display_slider(tr("Tint"), tr("How strongly the glass is coloured"), (cfg.look.tint - 0.3) / 0.65, &format!("{:.0}%", cfg.look.tint * 100.0), Slide::Tint);
            l.slider(tr("Extra blur"), tr("Live glass"), SettingSlider::Blur);
            l.toggle(tr("Liquid highlights"), tr("Light edges on open panels"), cfg.look.liquid, |c| c.look.liquid ^= true);
            l.section(tr("Shadows and outlines"));
            l.toggle(tr("Panel shadows"), "", cfg.look.shadow, |c| c.look.shadow ^= true);
            if cfg.look.shadow {
                colour(l, tr("Shadow colour"), "", ColourSetting::Shadow);
                l.slider(tr("Shadow opacity"), "", SettingSlider::ShadowOpacity);
            }
            l.toggle(tr("Panel outlines"), tr("For floating panels and menus"), cfg.look.outline, |c| c.look.outline ^= true);
            if cfg.look.outline {
                l.slider(tr("Panel outline width"), "", SettingSlider::OutlineWidth);
                l.slider(tr("Panel outline opacity"), "", SettingSlider::OutlineOpacity);
            }
            l.field(tr("Typeface"), tr("Name of an installed font; empty for the system one"), Field::Font, "Segoe UI");
            l.section(tr("Motion"));
            l.pick(tr("Panel animation"), "", picks!(cfg.look.style, look.style; tr("Springy") => MotionStyle::Springy, tr("Calm") => MotionStyle::Calm, tr("Off") => MotionStyle::Instant));
            l.pick(tr("Speed"), "", picks!(cfg.look.speed, look.speed; tr("Relaxed") => MotionSpeed::Relaxed, tr("Normal") => MotionSpeed::Normal, tr("Snappy") => MotionSpeed::Snappy));
            l.toggle(tr("Pause music visualization in battery saver"),tr("Playback and controls stay unchanged"),
                cfg.general.pause_wave_on_saver,|c|c.general.pause_wave_on_saver^=true);
            if st.pause_wave_for_saver(){
                l.note(tr("Windows battery saver: decorative waveform paused"));
            }

            l.toggle(tr("Colour from the album cover"), "", cfg.look.album_colour, |c| c.look.album_colour ^= true);
            if !st.look.animations {
                l.note(tr("Animation effects are switched off in Windows, so everything appears at once here too."));
            }
        }
        Page::Bar => {
            l.section(tr("Position"));
            let horizontal=!matches!(cfg.bar.mount,Mount::Left|Mount::Right);
            let set=|mount,edge:Option<Edge>|Act::Set(Rc::new(move |c:&mut Config|{c.bar.mount=mount;if let Some(e)=edge{c.bar.edge=e;}}));
            l.pick_actions(tr("Place on the screen"),"",&[
                (tr("Bottom"),horizontal&&cfg.bar.edge==Edge::Bottom,set(Mount::Shared,Some(Edge::Bottom))),
                (tr("Top"),horizontal&&cfg.bar.edge==Edge::Top,set(Mount::Shared,Some(Edge::Top))),
                (tr("Left"),cfg.bar.mount==Mount::Left,set(Mount::Left,None)),
                (tr("Right"),cfg.bar.mount==Mount::Right,set(Mount::Right,None)),
            ]);
            if !cfg.bar.all_screens&&crate::layout::side_fallback(st,st.main){l.note(tr("Side placement does not fit every configured panel. The horizontal bar is kept; adjust the layout or placement to retry."));}
            l.toggle(tr("On every screen"), "", cfg.bar.all_screens, |c| c.bar.all_screens ^= true);
            l.slider(tr("Distance from screen edge"), tr("Moves the bar away from its selected edge"), SettingSlider::EdgeOffset);
            if cfg.bar.all_screens {
                l.pick(
                    tr("Open apps"),
                    tr("On the bar of each screen"),
                    picks!(cfg.bar.apps_on, bar.apps_on; tr("All") => AppsOn::Everywhere, tr("All on main") => AppsOn::MainAndOwn, tr("Only its own") => AppsOn::Own),
                );
                display_panels(l);
            }
            let locked=cfg.bar.locked;
            l.switch(tr("Lock bar layout"),tr("Prevent dragging apps, widgets, panels and tray items. Menus and Settings still work."),locked,
                Act::Set(Rc::new(move |c|c.bar.locked=!locked)));
            l.toggle(tr("Floating panels"), tr("Open panels without moving the icons on the bar"), cfg.bar.floating_panels, |c| c.bar.floating_panels ^= true);
            l.pick(
                tr("Hide by itself"),
                tr("Touch the edge of the screen to bring it back"),
                picks!(cfg.bar.hide, bar.hide; tr("Never") => Hide::Never, tr("When in the way") => Hide::Covered, tr("Always") => Hide::Always),
            );
            l.toggle(tr("Glow at the screen edge"),tr("Only the animation; the hidden bar still opens"),cfg.bar.edge_glow,|c|c.bar.edge_glow^=true);
            match cfg.bar.hide {
                Hide::Never => l.toggle(tr("Keep space for the bar"), tr("Maximised windows end above it"), cfg.bar.reserve_space, |c| c.bar.reserve_space ^= true),
                Hide::Covered => l.note(tr("The bar leaves while a window reaches it. The pill still comes out for notifications, codes and the volume.")),
                Hide::Always => l.note(tr("The pill still comes out for notifications, codes and the volume.")),
            }
            l.section(tr("Size and spacing"));
            l.slider(tr("Panel spacing"), "", SettingSlider::PanelGap);
            l.toggle(tr("Slim bar"), tr("Keep app icons at full size"), cfg.look.compact, |c| c.look.compact ^= true);
            l.section(tr("Apps"));
            l.toggle(tr("All apps in Start"), tr("Show the full list below pins"), cfg.bar.all_apps, |c| c.bar.all_apps ^= true);
            let hidden=crate::views::start::hidden_management(l.ui.st);
            if !hidden.is_empty(){
                l.section(tr("Hidden in All apps"));
                for (name,edit) in hidden{l.button(&name,tr("Still searchable; pins and the taskbar are unchanged"),tr("Show in All apps"),Act::StartListVisibility(edit));}
            }
            l.toggle(tr("Start folders"), tr("Group pinned apps by dragging"), cfg.bar.folders_enabled, |c| c.bar.folders_enabled ^= true);
            l.slider(tr("App icon size"), "", SettingSlider::IconSize);
            l.toggle(tr("Recycle Bin"),tr("Open the Recycle Bin when the apps strip has room"),cfg.bar.recycle_bin,|c|c.bar.recycle_bin^=true);
            l.pick(tr("Marks under open apps"),tr("Window attention stays visible"),picks!(cfg.bar.app_marks,bar.app_marks;
                tr("Dots")=>AppMarks::Dots,tr("Lines")=>AppMarks::Lines,tr("Off")=>AppMarks::None));
            l.slider(tr("Player width"), tr("Also applies to screenshot previews"), SettingSlider::PlayerWidth);
            l.toggle(tr("Song progress"),tr("A thin line on the music pill"),cfg.bar.song_progress,|c|c.bar.song_progress^=true);
            l.toggle(tr("Native media on hover"),tr("Previous, play/pause and next on the music pill (except Spotify)"),cfg.bar.native_media_hover,|c|c.bar.native_media_hover^=true);
            idle_pill(l);
            l.toggle(tr("Lock key indicator"),tr("Briefly show Caps Lock or Num Lock on the visible pill"),cfg.general.lock_key_hint,|c|c.general.lock_key_hint^=true);
            l.toggle(tr("Keyboard language hint"),tr("Show a measured language change only on the visible pill"),cfg.general.layout_language_hint,|c|c.general.layout_language_hint^=true);
            l.toggle(tr("Separate audio button"), "", cfg.bar.split_controls, |c| c.bar.split_controls ^= true);
            l.toggle(tr("Combined Home panel"), tr("Open music, timer, tasks and notifications together"), cfg.bar.classic_home, |c| c.bar.classic_home ^= true);
            l.toggle(tr("Close buttons in Alt+Tab"), "", cfg.bar.switch_close, |c| c.bar.switch_close ^= true);
            l.slider(tr("Window previews"), tr("Follows the window aspect ratio"), SettingSlider::PreviewSize);
            l.pick(tr("Hover previews"),tr("Only when pointing at apps"),picks!(cfg.bar.hover_previews,bar.hover_previews;tr("Always")=>HoverPreviews::Always,tr("Several windows")=>HoverPreviews::Several,tr("Off")=>HoverPreviews::Never));
            l.pick(tr("Drag to restore"),tr("Hold a file over an app icon"),picks!(cfg.bar.drag_delay,bar.drag_delay;tr("Off")=>0,tr("250 ms")=>250,tr("450 ms")=>450,tr("800 ms")=>800));
            l.slider(tr("Hover delay"), tr("Time before a preview appears"), SettingSlider::PreviewDelay);
            l.toggle(tr("Shift + click opens new window"),tr("Only ordinary known taskbar apps"),cfg.bar.shift_click_new_window,|c|c.bar.shift_click_new_window^=true);
            l.toggle(tr("Experimental touchscreen"),tr("Tap, list scroll and keyboard only; use a mouse for tray and dragging"),cfg.bar.experimental_touch,|c|c.bar.experimental_touch^=true);
            l.toggle(tr("Magnify icons"), "", cfg.bar.magnify, |c| c.bar.magnify ^= true);
            l.toggle(tr("Show names while pointing"), "", cfg.bar.labels, |c| c.bar.labels ^= true);
            let show=st.settings_choice==Some(SettingsChoice::PinReview);
            l.button(tr("Windows taskbar comparison"),"",if show{tr("Hide")}else{tr("Show")},Act::SettingsChoice(SettingsChoice::PinReview));
            if show || !st.draft(Field::SettingsSearch).trim().is_empty(){native_pin_review(l);}
        }
        Page::Panels => {
            workspaces(l);
            workspace_suggestions(l);
            l.toggle(tr("Scroll for app volume"),"",cfg.bar.wheel_audio,|c|c.bar.wheel_audio^=true);
            l.section("Discord");
            l.toggle("Discord","",cfg.bar.discord_enabled,|c|c.bar.discord_enabled^=true);
            if cfg.bar.discord_enabled || !st.draft(Field::SettingsSearch).trim().is_empty(){
                l.pick(tr("Voice controls"),"",picks!(cfg.bar.discord_mode,bar.discord_mode;tr("Discord Voice")=>0,tr("On hover")=>1,tr("In calls")=>2));
                l.toggle(tr("Combine voice controls"),tr("Move microphone and headphones together; each has its own switch"),cfg.bar.discord_voice_grouped,|c|c.bar.discord_voice_grouped^=true);
                l.toggle(tr("Discord microphone"),"",cfg.bar.discord_mic,|c|c.bar.discord_mic^=true);
                l.toggle(tr("Headphones button"),"",cfg.bar.discord_ears,|c|c.bar.discord_ears^=true);
            }
            l.section(tr("Clock and status"));
            l.toggle(tr("Virtual desktop indicator"),tr("Show confirmed desktop number and count; Win + Tab opens Task View"),cfg.bar.virtual_desktop_indicator,|c|c.bar.virtual_desktop_indicator^=true);
            l.note(tr("Drag status controls to reorder them. Drag an ordinary control to another panel to group it."));
            status_order(l);
            for (key,title) in [
                ("control:discord",tr("Discord status dot")),("control:voice",tr("Discord Voice")),
                ("control:clock",tr("Date and time")),("control:layout",tr("Keyboard layout")),("control:weather",tr("Weather")),
                ("control:sound",tr("Sound")),("control:tray",tr("Tray")),
                ("control:network",tr("Network")),("control:power",tr("Power")),
                ("control:notes",tr("Notes")),
                ("control:headset",tr("Device battery")),
            ] {
                let off=cfg.bar.hidden_controls.iter().any(|s|s==key);
                let group=cfg.bar.tray_groups.iter().find(|g|g.icons.iter().any(|k|k==key)).map(|g|g.id);
                l.pick(title,"",&[
                    (tr("Off"),off,Rc::new(move|c|{if !c.bar.hidden_controls.iter().any(|k|k==key){c.bar.hidden_controls.push(key.into());}})),
                    (tr("Together"),!off && group.is_none(),Rc::new(move|c|{
                        c.bar.hidden_controls.retain(|k|k!=key);
                        if let Some(id)=group {c.bar.remove_tray_icon(id,key);}
                    })),
                    (tr("Separate"),!off && group.is_some(),Rc::new(move|c|{
                        c.bar.hidden_controls.retain(|k|k!=key);
                        if group.is_none() || group.and_then(|id|c.bar.tray_group(id)).is_some_and(|g|g.icons.len()>1) {c.bar.place_tray_icon(key.into(),None,None);}
                    })),
                ]);
            }
            let desktop=cfg.bar.desktop_button;
            let key="control:desktop";
            let group=cfg.bar.tray_groups.iter().find(|g|g.icons.iter().any(|k|k==key)).map(|g|g.id);
            l.pick(tr("Show desktop"),"", &[
                (tr("Off"),!desktop,Rc::new(move|c|{c.bar.desktop_button=false;if let Some(id)=group{c.bar.remove_tray_icon(id,key);}})),
                (tr("Together"),desktop&&group.is_none(),Rc::new(move|c|{c.bar.desktop_button=true;if let Some(id)=group{c.bar.remove_tray_icon(id,key);}})),
                (tr("Separate"),desktop&&group.is_some(),Rc::new(move|c|{c.bar.desktop_button=true;c.bar.place_tray_icon(key.into(),None,None);})),
            ]);
            l.section(tr("Device battery"));
            for (index,pin) in cfg.bar.battery_pins.iter().enumerate(){
                let same=cfg.bar.battery_pins.iter().filter(|p|p.name.eq_ignore_ascii_case(&pin.name)).count();
                let name=if same>1{format!("{} · {} {}",pin.name,tr("Device"),cfg.bar.battery_pins[..index].iter().filter(|p|p.name.eq_ignore_ascii_case(&pin.name)).count()+1)}else{pin.name.clone()};
                l.button(tr("Device battery"),&name,tr("Unpin"),Act::BatteryPin(super::device_battery::Edit::saved_unpin(st,pin)));
            }
            l.button(tr("Device battery"),tr("Pin a Bluetooth or wireless USB device's battery"),tr("Choose"),Act::Open(What::Quick(Quick::Bluetooth)));
            headsetcontrol(l);
            l.section(tr("Islands"));
            l.button(tr("Tray icons"), "", tr("Choose"), Act::Open(What::Quick(Quick::Tray)));
            for i in Island::ALL.iter().copied().filter(|i| !i.fixed()) {
                let on = cfg.bar.order.contains(&i);
                l.switch(island_name(i), "", on, Act::Set(Rc::new(move |c| if on { c.bar.order.retain(|x| *x != i) } else { c.bar.order.push(i) })));
            }
            if cfg.bar.order.contains(&Island::Disk) {
                l.pick(tr("On the disk island"), "", picks!(cfg.bar.disk, bar.disk; tr("Free space") => DiskShows::Free, tr("Activity") => DiskShows::Activity));
                if cfg.bar.disk==DiskShows::Activity{
                    use crate::disk_activity_choice::Pick;
                    let monitor=l.ui.ctx.monitor;let selected=st.disk_choice.selected();
                    let act=|pick|st.disk_activity_edit(monitor,pick).map_or(Act::None,Act::DiskActivitySelect);
                    l.section(tr("Disk activity volume"));
                    l.switch(tr("First disk (default)"),tr("This session only"),selected==Pick::First,act(Pick::First));
                    for d in &st.stats.disks{
                        let Some(id)=d.activity_identity else{continue;};let pick=Pick::Volume(id);
                        if selected==pick&&st.disk_bar_sample().is_none()||selected!=pick&&st.disk_activity_edit(monitor,pick).is_none(){continue;}
                        if id.letter()!=d.letter||!d.busy.is_some_and(|v|v.is_finite()&&(0.0..=1.0).contains(&v)){continue;}
                        let label=d.label.chars().filter(|c|!c.is_control()&&!matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')).take(36).collect::<String>();
                        let title=if label.trim().is_empty(){format!("{}:",d.letter)}else{format!("{}: {label}",d.letter)};
                        l.switch(&title,tr("This session only"),selected==pick,act(pick));
                    }
                    if st.disk_activity_selected().is_some()&&st.disk_bar_sample().is_none(){l.note(tr("Selected disk unavailable"));}
                    else if st.disk_activity_rows().next().is_none(){l.note(tr("Show the activity island to measure available disks"));}
                }
            }
            l.pick(tr("Metric display"),tr("CPU, memory, disks and network only"),
                picks!(cfg.bar.meters, bar.meters; tr("Full")=>Meters::Full,tr("Compact")=>Meters::Compact,tr("Number only")=>Meters::Number));
            l.pick(tr("Network speeds"),"",picks!(cfg.bar.bits, bar.bits; tr("Bytes per second")=>false,tr("Bits per second (SI)")=>true));
            if cfg.bar.order.contains(&Island::Gpu) {
                use smooth_core::gpu::{Pick,Selection};
                l.pick(tr("On the graphics card island"), "", picks!(cfg.bar.gpu_shows, bar.gpu_shows; tr("Load") => GpuShows::Load, tr("Dedicated GPU memory") => GpuShows::Memory));
                l.section(tr("Card to show"));
                let monitor=l.ui.ctx.monitor;
                let act=|pick|st.gpu_select(monitor,pick).map_or(Act::None,Act::GpuSelect);
                l.switch(tr("Automatic"), "", cfg.bar.gpu == Selection::Automatic,act(Pick::Automatic));
                for (n,card) in st.gpu.cards.iter().enumerate() {
                    if st.gpu.cards.iter().filter(|other| other.key == card.key).count() != 1
                        ||st.gpu.cards.iter().filter(|other|other.id==card.id).count()!=1 { continue; }
                    let pick=Pick::Card{id:card.id,key:card.key};
                    let name=if st.gpu.cards.iter().filter(|other|other.name.eq_ignore_ascii_case(&card.name)).count()>1{
                        format!("{} · {}",card.name,n+1)
                    }else{card.name.clone()};
                    l.switch(&name,tr("Unique matching model only"),cfg.bar.gpu==pick.selection(),act(pick));
                }
                if st.gpu.cards.is_empty() {
                    l.note(tr("Show the graphics card island on a display to list adapters."));
                } else if matches!(cfg.bar.gpu, Selection::Card(_)) && st.gpu.chosen().is_none() {
                    l.note(tr("Selected graphics card unavailable"));
                    l.note(tr("Choose Automatic, then the model again to reselect"));
                }
            }
            l.section(tr("Apps"));
            l.toggle(tr("Middle-click to close an app"), tr("Closes all its windows instead of opening a new one"), cfg.bar.middle_click_closes, |c| c.bar.middle_click_closes ^= true);
            l.section(tr("Background app panels"));
            l.note(tr("Drag an icon from Tray onto the bar, or onto another background app panel to group it."));
            panel_merge(l);
            l.toggle(tr("High resolution icons"),tr("Use app artwork for small tray icons"),cfg.bar.sharp_tray,|c|c.bar.sharp_tray^=true);
            l.toggle(tr("Wireless Battery icons"),tr("Show device symbols with a charge bar"),cfg.bar.wireless_icons,|c|c.bar.wireless_icons^=true);
            l.toggle(tr("Show hidden tray icons"),"",cfg.bar.show_hidden_tray,|c|c.bar.show_hidden_tray^=true);
            l.toggle(tr("Minimize on second click"),"",cfg.bar.tray_toggle,|c|c.bar.tray_toggle^=true);
            let open=st.settings_choice==Some(SettingsChoice::TrayApps);
            l.button(tr("Tray apps"),"",if open {tr("Hide")} else {tr("Add to bar")},Act::SettingsChoice(SettingsChoice::TrayApps));
            for n in super::quick::tray(st) {
                let Some(key) = st.tray_keys.get(n) else { continue };
                let label = st.tray[n].tip.lines().next().filter(|s| !s.is_empty()).unwrap_or(tr("Background app"));
                if let Some(id) = st.tray_keys.group_of(&cfg.bar, key) {
                    l.button(label, tr("On the bar"), tr("Remove"), Act::TrayUnpin(id, key.clone()));
                } else if open || !st.draft(Field::SettingsSearch).trim().is_empty() {
                    l.button(label, tr("Tray"), tr("Add to bar"), Act::TrayPin(key.clone()));
                }
            }
        }
        Page::Home => {
            l.section(tr("Extra tools"));
            l.button(tr("Notes"),"",tr("Open"),Act::Open(What::Notebook));
            l.toggle(tr("Music"), "", cfg.home.media, |c| c.home.media ^= true);
            l.toggle(tr("Timer and focus"), "", cfg.home.timer, |c| c.home.timer ^= true);
            timer_presets(l);
            l.toggle(tr("Stash"), tr("Remembers what you copied"), cfg.home.stash, |c| c.home.stash ^= true);
            l.toggle(tr("To do"), "", cfg.home.todo, |c| c.home.todo ^= true);
            l.toggle(tr("Notifications"), "", cfg.home.notifications, |c| c.home.notifications ^= true);
            l.pick(tr("Calendar notifications"),"",picks!(cfg.home.center_rows,home.center_rows;tr("Off")=>0,"1"=>1,"2"=>2,"3"=>3,"5"=>5,"7"=>7,"9"=>9));
            l.toggle(tr("Calendar"), "", cfg.home.calendar, |c| c.home.calendar ^= true);
            l.section(tr("Focus"));
            l.pick(tr("Length"), "", picks!(cfg.home.focus_minutes, home.focus_minutes; "15" => 15, "25" => 25, "45" => 45, "60" => 60, "90" => 90));
        }
        Page::Search => {
            let open = st.settings_choice == Some(SettingsChoice::Projects);
            l.button(tr("Project folders"), tr("Type > in Start to open a pinned folder"),
                if open { tr("Hide") } else { tr("Show") }, Act::SettingsChoice(SettingsChoice::Projects));
            if open || !l.query.is_empty() {
                l.button(tr("Choose a project folder"), tr("Unpinning keeps the folder on disk"),
                    if st.choosing_project { "…" } else { tr("Browse") }, Act::ChooseProject);
                l.note(tr("Use >dir for Explorer, >code for VS Code or >wt for Windows Terminal, followed by a space and the folder name."));
                for path in &cfg.search.project_folders {
                    let key = path.clone();
                    l.button(crate::projects::title(path), path, tr("Unpin"), Act::Set(Rc::new(move |c| {
                        c.search.project_folders.retain(|p| p != &key);
                    })));
                }
            }
            let start_supported = smooth_platform::apps::start_pin_json_supported();
            let fallback = st.start_layout().pins;
            l.switch(tr("Follow Windows Start pins"), if start_supported { tr("Use the native Start app order") } else { tr("Windows 11 Start pin reader unavailable; cached or local Smooth pins are kept.") }, st.cfg.bar.native_start_pins, Act::Set(Rc::new(move |c| {
                c.bar.native_start_pins ^= true;
                if !c.bar.native_start_pins {
                    if c.bar.start_pins.is_none() { c.bar.start_pins = Some(fallback.clone()); }
                    c.bar.follow_start_pins = false;
                }
            })));
            if start_supported {
                l.button(tr("Windows Start pins"), tr("Refresh native pins without changing your folders"), tr("Refresh"), Act::RefreshPinSnapshot);
            }
            l.button(tr("Edit Windows Start"), if start_supported { tr("Edit native pins in Windows; Smooth follows their order when enabled.") } else { "" }, tr("Open"), Act::EditWindowsStart);
            if start_supported {
                if cfg.bar.start_restore_v2_once.is_some() {
                    l.note(tr("Previously hidden Windows pins will be imported once after a complete refresh."));
                } else {
                    l.note(tr("Previous Smooth removals stay hidden. New Windows pins appear after the initial sync; reset overrides to show the full native list."));
                }
                l.button(tr("Reset Smooth Start pin overrides"), tr("Keep only native Windows pins and known folders"), tr("Reset"), Act::Set(Rc::new(|c| {
                    c.bar.start_local_added.clear();
                    c.bar.start_local_hidden.clear();
                    c.bar.start_restore_v2_once = None;
                    c.bar.start_restore_v2_edits.clear();
                    c.bar.start_protect_legacy = false;
                })));
            }
            l.section(tr("Search"));
            l.pick(
                tr("Search the web with"),
                "",
                picks!(cfg.search.engine, search.engine; "Google" => Engine::Google, "DuckDuckGo" => Engine::DuckDuckGo, "Bing" => Engine::Bing, "Brave" => Engine::Brave),
            );
            l.toggle(tr("Find files"), tr("Uses the index Windows already keeps"), cfg.search.files, |c| c.search.files ^= true);
            l.section(tr("Start"));
            l.toggle(tr("Show recent files"), "", cfg.search.recent, |c| c.search.recent ^= true);
            l.toggle(tr("Start folder shortcuts"), tr("Documents, Downloads and Pictures beside the power buttons"),
                cfg.search.start_folder_links, |c| c.search.start_folder_links ^= true);
            l.pick(tr("Size of Start"),"",
                picks!(cfg.search.start_size,search.start_size;tr("Small")=>StartSize::Small,tr("Normal")=>StartSize::Normal,tr("Large")=>StartSize::Large));
            l.pick(tr("Where Start opens"),tr("Uses the original layout if the display cannot fit it"),
                picks!(cfg.search.start_at,search.start_at;tr("Original position")=>StartAt::Legacy,tr("At the pill")=>StartAt::Pill,tr("In the middle")=>StartAt::Middle,tr("At its button")=>StartAt::Button));
            let expanded = st.settings_choice == Some(SettingsChoice::Integrations);
            l.button(tr("Search shortcuts"), tr("Open a service only when you choose its result"),
                if expanded { tr("Hide") } else { tr("Choose") }, Act::SettingsChoice(SettingsChoice::Integrations));
            if expanded || !l.query.is_empty() {
                for &(id, label, _) in smooth_core::search::SHORTCUTS {
                    let enabled = !cfg.search.disabled_shortcuts.iter().any(|k| k == id);
                    l.switch(label, &format!("{id}  ·  {}", tr("Search term")), enabled, Act::Set(Rc::new(move |c| {
                        let keys = &mut c.search.disabled_shortcuts;
                        if keys.iter().any(|k| k == id) { keys.retain(|k| k != id); }
                        else { keys.push(id.into()); }
                    })));
                }
            }
            l.section(tr("Good to know"));
            l.note(tr("Type > in Start to switch panel profiles or open a settings page."));
            l.note(tr("Type a sum to calculate it, “timer 10” to start a timer, “yt”, “gh”, “wiki” or “maps” and a few words to search there."));
        }
        Page::Alerts => {
            l.section(tr("Notifications"));
            l.toggle(tr("Do not disturb"), tr("New ones wait quietly in the home panel"), cfg.alerts.do_not_disturb, |c| c.alerts.do_not_disturb ^= true);
            l.toggle(tr("Show in the pill"), "", cfg.alerts.in_pill, |c| c.alerts.in_pill ^= true);
            l.pick(tr("For how long"), "", picks!(cfg.alerts.seconds, alerts.seconds; tr("4 s") => 4, tr("6 s") => 6, tr("10 s") => 10, tr("20 s") => 20));
            l.toggle(tr("Offer login codes"), tr("A code from a message is one click from the clipboard"), cfg.alerts.codes, |c| c.alerts.codes ^= true);
            l.toggle(tr("Hide login codes"),tr("Show ****** in Smooth and copy the full code"),cfg.alerts.mask_codes,|c|c.alerts.mask_codes^=true);
            l.toggle(tr("Screenshots"), tr("They wait in the pill for a moment, to be dragged where you need them"), cfg.alerts.shots, |c| c.alerts.shots ^= true);
            calendar_reminders(l,&cfg.alerts.calendar_reminders);
            l.section(tr("Messengers"));
            l.toggle(tr("App activity"),tr("Show a hint when a chat app flashes its taskbar icon without a Windows banner"),cfg.alerts.messenger_attention,|c|c.alerts.messenger_attention^=true);
            l.note(tr("For message previews, enable Windows notifications in the messenger. App only hides the sender, picture and text in Smooth."));
            let expanded=st.settings_choice==Some(SettingsChoice::Messengers);
            for (index,&name) in smooth_core::messenger::APPS.iter().enumerate() {
                if index==2 {
                    l.button(tr("More messengers"),"WhatsApp, Signal, Slack, Teams…",if expanded {tr("Hide")} else {tr("Choose")},Act::SettingsChoice(SettingsChoice::Messengers));
                }
                if index>=2 && !expanded && l.query.is_empty(){continue;}
                use smooth_core::messenger::Preview;
                let mode=cfg.alerts.messengers.get(name).copied().unwrap_or_default();
                let change=|next:Preview|->Change {Rc::new(move|c:&mut Config|{
                    if next==Preview::Message {c.alerts.messengers.remove(name);}
                    else {c.alerts.messengers.insert(name.into(),next);}
                })};
                l.pick(name,tr("Show in the pill"),&[
                    (tr("Message"),mode==Preview::Message,change(Preview::Message)),
                    (tr("App only"),mode==Preview::App,change(Preview::App)),
                    (tr("Off"),mode==Preview::Off,change(Preview::Off)),
                ]);
            }
            l.section("T3 Code");
            l.pick(
                tr("Agents"),
                if st.found.t3.is_some() { tr("The pill tells, a click opens the thread") } else { tr("T3 Code is not on this computer") },
                picks!(cfg.alerts.agents, alerts.agents; tr("Off") => Agents::Off, tr("When needed") => Agents::Needed, tr("Also when done") => Agents::All),
            );
            l.section(tr("From other programs"));
            for id in &cfg.alerts.muted {
                let k = id.clone();
                l.button(&st.app_name(id), tr("Muted"), tr("Unmute"), Act::Set(Rc::new(move |c| c.alerts.muted.retain(|x| *x != k))));
            }
            if st.notes_denied {
                l.button(tr("Windows is not sharing notifications"), tr("Allow access in Windows settings"), tr("Open settings"), Act::Url("ms-settings:privacy-notifications".into()));
            }
            l.button(tr("Windows shows its own banners too"), tr("You can switch them off there"), tr("Open settings"), Act::Url("ms-settings:notifications".into()));
        }
        Page::Keys => {
            l.section(tr("Taken over from Windows"));
            l.toggle(tr("Windows key"), tr("Start, Win+1–9, Win+A, Win+B, Win+S"), cfg.general.win_key, |c| c.general.win_key ^= true);
            let keys=cfg.panel_keys();
            for (action,title) in [(0u8,tr("Quick settings")),(1,tr("Tray")),(2,tr("Start and search"))]{
                l.pick(title,"",&[
                    ("Win+A",keys[0]==action,Rc::new(move|c|c.swap_panel_key(action,0))),
                    ("Win+B",keys[1]==action,Rc::new(move|c|c.swap_panel_key(action,1))),
                    ("Win+S",keys[2]==action,Rc::new(move|c|c.swap_panel_key(action,2))),
                ]);
            }
            l.button(tr("Panel shortcuts"),tr("Choosing an occupied key swaps both actions. Win+Q follows Win+S."),tr("Reset"),
                Act::Set(Rc::new(|c|c.general.panel_keys=[0,1,2])));
            l.toggle("Win+N", tr("Notifications"), cfg.general.notifications_key, |c| c.general.notifications_key ^= true);
            l.toggle("Win+X", tr("System tools in ordinary windows"), cfg.general.system_tools_key, |c| c.general.system_tools_key ^= true);
            if cfg.general.system_tools_key {
                l.button(tr("System tools"),"",tr("Open"),Act::Open(What::Menu(Menu::SystemTools)));
            }
            l.pick(tr("Volume mixer"),tr("Win+G replaces Xbox Game Bar"),&[
                (tr("Off"),!cfg.general.sound_key,Rc::new(|c|{c.general.sound_key=false;c.general.sound_win_g=false;})),
                ("Win+Ctrl+V",cfg.general.sound_key&&!cfg.general.sound_win_g,Rc::new(|c|{c.general.sound_key=true;c.general.sound_win_g=false;})),
                ("Win+G",cfg.general.sound_key&&cfg.general.sound_win_g,Rc::new(|c|{c.general.sound_key=true;c.general.sound_win_g=true;})),
            ]);
            l.toggle("Ctrl+Esc",tr("Start and search"),cfg.general.ctrl_esc_key,|c|c.general.ctrl_esc_key^=true);
            if cfg.general.ctrl_esc_key&&st.ctrl_esc_gate.paused(){
                l.note(if smooth_platform::apps::start_pin_json_supported() {
                    tr("Press Ctrl+Esc to open Windows Start, then return to Smooth to refresh.")
                } else {
                    tr("Press Ctrl+Esc to open Windows Start, then return to Smooth.")
                });
            }
            l.section(tr("Administrator app shortcuts"));
            l.toggle(tr("Administrator app shortcuts"), tr("Ask for Windows permission only when needed; ordinary apps still launch normally"), cfg.general.elevated_input, |c| c.general.elevated_input ^= true);
            if cfg.general.elevated_input {
                let status = match st.elevated_input_status {
                    ElevatedInputStatus::Idle => tr("Administrator helper not requested"),
                    ElevatedInputStatus::Asking => tr("Waiting for Windows permission"),
                    ElevatedInputStatus::Ready => tr("Administrator input helper is active"),
                    ElevatedInputStatus::Declined => tr("Permission declined or helper unavailable"),
                    ElevatedInputStatus::Stopping => tr("Stopping administrator input helper"),
                };
                if matches!(st.elevated_input_status, ElevatedInputStatus::Idle | ElevatedInputStatus::Declined) {
                    l.button(tr("Administrator input helper"), status, tr("Enable now"), Act::EnableElevatedInput);
                } else {
                    l.note(status);
                }
            }
            l.section(tr("Windows shortcuts"));
            l.toggle("Alt+Tab", tr("Live window switcher; type to filter, Del closes"), cfg.general.alt_tab, |c| c.general.alt_tab ^= true);
            if cfg.general.alt_tab{
                l.toggle(tr("Alt+Tab: only windows on this display"),tr("Uses the switcher screen. If it is empty, show all windows."),cfg.general.switch_this_screen,|c|c.general.switch_this_screen^=true);
            }
            l.toggle(tr("Volume keys"), tr("The pill shows the volume instead of the Windows bubble"), cfg.general.media_keys, |c| c.general.media_keys ^= true);
            l.toggle(
                "Win+V",
                if cfg.feeds.clipboard { tr("What you copied, with pictures and a search") } else { tr("Needs “Remember what I copy”, under Privacy") },
                cfg.general.clips_key,
                |c| c.general.clips_key ^= true,
            );
            l.section(tr("Extra shortcuts"));
            l.note(tr("Click a shortcut and press Ctrl+Shift with a letter, number or F1–F12. Esc cancels."));
            l.note(tr("These are additional local shortcuts. Windows defaults stay separate; unavailable in fullscreen or elevated apps."));
            use smooth_core::custom_shortcuts::Action as Shortcut;
            for (action,title) in [
                (Shortcut::Start,tr("Start and search")),(Shortcut::Quick,tr("Quick settings")),
                (Shortcut::Tray,tr("Tray")),(Shortcut::Clips,tr("What you copied")),
                (Shortcut::Notifications,tr("Notifications")),(Shortcut::Sound,tr("Volume mixer")),
            ]{
                let f=Field::CustomShortcut(action);
                let width=l.control_width(232.0);
                if let Some(q)=l.row(title,"",width){
                    let reset=width.min(70.0);
                    let r=rect(q.right()-width,q.cy()-17.0,(width-reset-6.0).max(1.0),34.0);
                    l.ui.field(r,f,tr("Not assigned"),None,13.0);
                    if let Some(s)=l.ui.out.spots.last_mut(){s.detail=title.into();}
                    l.ui.button(rect(q.right()-reset,q.cy()-16.0,reset,32.0),None,tr("Reset"),Kind::Normal,Act::ResetShortcut(action)).detail=title.into();
                }
            }
            l.section(tr("All shortcuts"));
            for (k, t) in [
                ("Win", tr("Start and search")),
                ("Win + 1…9", tr("Open or switch to an app on the bar")),
                ("Win + Shift + 1…9", tr("New window of that app")),
                ("Win + V", tr("What you copied")),
                ("Alt + Tab", tr("Switch windows")),
                ("Ctrl + ↵", tr("Open a result as administrator")),
                ("Esc", tr("Close")),
            ] {
                if let Some(q) = l.row(t, "", 190.0) {
                    let w = (l.ui.p.measure(k, 12.5, 600) + 20.0).min(q.w);
                    let r = rect(q.right() - w, q.cy() - 13.0, w, 26.0);
                    l.ui.p.fill(r, 8.0, l.ui.c.track);
                    l.ui.center(k, r, 12.5, 600, l.ui.c.dim);
                }
            }
            l.note(tr("The input helper needs your UAC approval for elevated apps. If declined, Windows handles their shortcuts."));
        }
        Page::Ai => {
            l.section(tr("Where the numbers come from"));
            match st.found.t3 {
                Some(n) => {
                    let sub = format!("{} {}", tr("Found:"), plural(n as u64, "account with limits", "accounts with limits", ["konto z limitami", "konta z limitami", "kont z limitami"], ["аккаунт с лимитами", "аккаунта с лимитами", "аккаунтов с лимитами"]));
                    l.toggle("T3 Code", &sub, cfg.ai.t3, |c| c.ai.t3 ^= true)
                }
                None => {
                    l.row("T3 Code", tr("Not on this PC. It knows the limits of all accounts you use in it"), 0.0);
                }
            }
            l.toggle("Claude Code", tr("Reads your limits from its status line, never your account"), cfg.ai.claude, |c| c.ai.claude ^= true);
            l.toggle("Claude Desktop", tr("Recorded usage, account unverified"), cfg.ai.claude_desktop, |c| c.ai.claude_desktop ^= true);
            if cfg.ai.claude {
                if st.claude_ready {
                    l.row("Claude Code", tr("Connected: limits update while you use it"), 0.0);
                } else {
                    l.button("Claude Code", tr("Reads your limits from its status line, never your account"), tr("Connect"), Act::ClaudeSetup);
                }
            }
            l.toggle("Codex", tr("Recorded usage, account unverified"), cfg.ai.codex, |c| c.ai.codex ^= true);
            for (i, s) in cfg.ai.sources.iter().enumerate() {
                let name = if s.starts_with("https://") { short_url(s) } else { smooth_platform::util::file_stem(s) };
                let sub = match st.found.own.get(i) {
                    Some(0) => tr("No limits in there").to_string(),
                    Some(n) => plural(*n as u64, "account with limits", "accounts with limits", ["konto z limitami", "konta z limitami", "kont z limitami"], ["аккаунт с лимитами", "аккаунта с лимитами", "аккаунтов с лимитами"]),
                    None => String::new(),
                };
                let gone = s.clone();
                l.button(&name, &sub, tr("Remove"), Act::Set(Rc::new(move |c| c.ai.sources.retain(|x| *x != gone))));
            }
            l.field(tr("Something else"), tr("A JSON file or an https:// address"), Field::Limits, "C:\\…\\limits.json");
            l.button(tr("Example of such a file"), tr("Any program or script can write one"), tr("Copy"), Act::Copy(EXAMPLE.into()));
            if !st.accounts.is_empty() {
                l.section(tr("Accounts"));
                for (p, seat) in st.accounts.iter().zip(seats(&cfg.ai, &st.accounts)) {
                    let used = p.main(cfg.ai.number, utc(st)).map_or(String::new(), |w| {
                        w.measured(utc(st)).map_or_else(|| tr("Awaiting refresh").into(), |used| limit(&cfg.ai, used))
                    });
                    let sub = if p.historical(){tr("Recorded usage, account unverified").into()}
                        else if p.maker == p.name { used } else { format!("{}, {used}", p.maker) };
                    let to = |s: Seat| -> Change {
                        let id = p.id.clone();
                        Rc::new(move |c: &mut Config| {
                            c.ai.accounts.insert(id.clone(), s);
                        })
                    };
                    if p.historical(){
                        l.pick(&p.name,&sub,&[(tr("In the panel"),Seat::Panel),(tr("Hidden"),Seat::Hidden)].map(|(n,s)|(n,seat==s,to(s))));
                    }else{
                        l.pick(&p.name, &sub, &[(tr("On the bar"), Seat::Bar), (tr("In the panel"), Seat::Panel), (tr("Hidden"), Seat::Hidden)].map(|(n, s)| (n, seat == s, to(s))));
                    }
                }
            }
            l.section(tr("On the bar"));
            l.pick(tr("Compact account display"),tr("A click always shows everything"),
                picks!(cfg.ai.bar_limits, ai.bar_limits; tr("Classic")=>BarLimits::Legacy,
                    tr("Separate rings")=>BarLimits::Apart, tr("Marked numbers")=>BarLimits::Marks));
            if cfg.ai.bar_limits==BarLimits::Legacy{
                l.pick(
                    tr("How much to show"),
                    tr("A click always shows everything"),
                    picks!(cfg.ai.detail, ai.detail; tr("Only rings") => Detail::Rings, tr("Numbers") => Detail::Numbers, tr("Names too") => Detail::Names),
                );
            }
            l.pick(tr("Numbers and rings show"), "", picks!(cfg.ai.count, ai.count; tr("What is left") => Count::Left, tr("What is used") => Count::Used));
            l.toggle(tr("Session and week together"),tr("Each account has a ring of its own, the session around the week"),
                cfg.ai.both,|c|c.ai.both^=true);
            if !cfg.ai.both{
                l.pick(tr("Which limit"), "", picks!(cfg.ai.number, ai.number; tr("The most used") => Number::Fullest, tr("Session") => Number::Session, tr("Week") => Number::Week));
            }
            let on = cfg.bar.order.contains(&Island::Ai);
            l.switch(tr("Show this island"), "", on, Act::Set(Rc::new(move |c| if on { c.bar.order.retain(|x| *x != Island::Ai) } else { c.bar.order.push(Island::Ai) })));
            l.section(tr("In the panel"));
            l.toggle(tr("Accounts of one service together"),tr("Each account keeps its own limits"),cfg.ai.grouped,|c|c.ai.grouped^=true);
            l.section(tr("Notifications"));
            l.toggle(tr("Tell me about my limits"), tr("When one is nearly used up, and when it is back"), cfg.ai.warn, |c| c.ai.warn ^= true);
        }
        Page::Feeds => {
            l.section(tr("Weather"));
            match &cfg.weather.town {
                Some(t) => l.button(&t.name, &t.region, tr("Remove"), Act::Set(Rc::new(|c| c.weather.town = None))),
                None => {
                    l.field(tr("Town"), tr("Weather comes from Open-Meteo once you choose one"), Field::Town, tr("Search for a town"));
                    for (choice, t) in st.towns.choices(st.draft(Field::Town)) {
                        l.button(&t.name, &t.region, tr("Choose"), Act::Town(choice));
                    }
                }
            }
            l.toggle(tr("Temperature only"),"",cfg.weather.temperature_only,|c|c.weather.temperature_only^=true);
            l.pick(tr("Units"), "", picks!(cfg.weather.units, weather.units; "°C" => Units::Celsius, "°F" => Units::Fahrenheit));
            l.section(tr("Calendars"));
            l.button("Google Calendar", tr("Sync events every five minutes"), tr("Connect"), Act::Url("https://calendar.google.com/calendar/u/0/r/settings".into()));
            l.note(tr("Select your calendar, then Integrate calendar. Copy the secret iCal address, paste it below and press Enter. Keep this address private. You can hide a synced event in Smooth, but only the source calendar can delete it."));
            if !cfg.feeds.calendars.is_empty(){
                l.button(tr("Calendars"),tr("Refreshes every five minutes"),if st.calendar_busy{tr("Working…")}else{tr("Refresh")},Act::CalendarRefresh);
            }
            for (index,u) in cfg.feeds.calendars.iter().enumerate() {
                let label=smooth_core::calendar_sync::host_label(u).unwrap_or_else(||tr("Calendar").into());
                let action=smooth_core::calendar_sync::CalendarTarget::bind(u,smooth_platform::util::sha256).map_or(Act::None,Act::CalendarRemove);
                use smooth_core::calendar_sync::CopyKind;
                let status=match st.calendar_sources.get(index){
                    Some(Some(CopyKind::Fresh))=>tr("Synced"),
                    Some(Some(CopyKind::Cached))=>tr("Using saved calendar"),
                    Some(None)=>tr("Could not refresh calendar"),
                    None=>tr("Refreshes every five minutes"),
                };
                l.button(&label,status,tr("Remove"),action);
            }
            l.field(tr("Add a calendar"), tr("Private .ics address from Google, Outlook or Apple"), Field::Calendar, "https://…");
            l.button(tr("Local calendar file"),tr("Preview an .ics file for this session, without reminders"),
                if st.local_calendar.busy {tr("Working…")} else {tr("Choose")},
                st.local_calendar.action(false).map_or(Act::None,Act::LocalCalendar));
            if let Some(clear)=st.local_calendar.action(true) {
                l.button(tr("Local calendar preview"),tr("This session only"),tr("Remove"),Act::LocalCalendar(clear));
            }
            if !st.hidden_events.is_empty() {
                l.section(tr("Hidden calendar events"));
                for event in st.hidden_events.iter().rev() {
                    l.button(&event.label, tr("Hidden in Smooth only"), tr("Show"), Act::EventRestore(event.key.clone()));
                }
            }
            spotify(l, cfg);
            l.section(tr("Accounts"));
            l.field("GitHub", tr("Shows public contributions of this user"), Field::Github, tr("User name"));
        }
        Page::Privacy => {
            l.section(tr("What stays here"));
            l.note(tr("There is no account and no tracking. Notes, codes, clipboard and screen time live in one folder on this PC and are never sent anywhere."));
            l.toggle(tr("Remember what I copy"), tr("Passwords from password managers are always skipped"), cfg.feeds.clipboard, |c| c.feeds.clipboard ^= true);
            clipboard_retention_preview(l);
            l.section(tr("What goes online"));
            l.note(tr("GitHub is asked for new versions, unless you switch that off. The rest only if you switch it on: weather (Open-Meteo), calendars at the addresses you add, public contributions from GitHub. Web searches open in your browser."));
            l.button(tr("Your data"), "", tr("Open folder"), Act::Url(smooth_platform::util::data_dir().to_string_lossy().into_owned()));
        }
        Page::About => {
            l.section(smooth_core::APP);
            if crate::install::dev_available() {
                l.button("Smooth-zfr · Dev",tr("Restart with the local development build"),tr("Switch to Dev"),Act::SwitchDev);
            }
            let u = &st.update;
            let title = format!("Smooth-zfr {} · Smooth {}", Version::own(), smooth_core::release::UPSTREAM);
            let last = || u.looked.map_or(String::new(), |t| format!("{} {}", tr("looked at"), st.clock(minutes(t))));
            match (&u.stage, u.newer()) {
                (Stage::Fetching(_) | Stage::Ready, _) => drop(l.row(&title, tr("Downloading Smooth-zfr"), 0.0)),
                (Stage::CheckFailed(e), _) => l.button(&title, e, tr("Look again"), Act::LookForUpdate),
                (Stage::Looking, _) => drop(l.row(&title, tr("Looking for a new version…"), 0.0)),
                (_, Some(r)) => l.button(&title, &tr("Smooth {} is here").replace("{}", &r.version.to_string()), tr("See what is new"), Act::Open(What::Update)),
                (Stage::Failed(e), _) => l.button(&title, e, tr("Look again"), Act::LookForUpdate),
                (Stage::Rest, None) if u.looked.is_some() => l.button(&title, &format!("{} · {}", tr("No newer version at last check"), last()), tr("Look again"), Act::LookForUpdate),
                (Stage::Rest, None) => l.button(&title, "", tr("Look for a new one"), Act::LookForUpdate),
            }
            if crate::update::rollback_ui_available() && !u.installing() {
                let title = tr("Return to an earlier stable version");
                if !l.query.is_empty() {
                    l.button(title, "", tr("Open"), Act::Open(What::Settings(Page::About)));
                } else {
                    match &u.rollback {
                        RollbackView::Checking { ticket, .. } => {
                            l.button(title, tr("Checking the published version…"), tr("Cancel"), Act::CancelRollback(*ticket));
                        }
                        RollbackView::Confirm { ticket, offer, .. } => {
                            let label = format!("Smooth-zfr {} → {}", Version::own(), offer.version());
                            l.button(&label, tr("Smooth will restart and back up your settings. New options may be unavailable."), tr("Confirm rollback"), Act::ConfirmRollback(*ticket));
                            if cfg.bar.locked{l.note(tr("The earlier version does not support the layout lock."));}
                            if cfg.search.start_folder_links{l.note(tr("The earlier version does not show the Start folder shortcuts."));}
                            if !cfg.general.secondary_calendar.is_default(){l.note(tr("The earlier version shows only the Gregorian calendar."));}
                            if !cfg.search.start_size.is_default()||!cfg.search.start_at.is_default(){l.note(tr("The earlier version uses the original Start size and position."));}
                            if !cfg.general.quick_tile_order.is_default(){l.note(tr("The earlier version uses the original Quick tile order."));}
                            l.button(title, "", tr("Cancel"), Act::CancelRollback(*ticket));
                        }
                        RollbackView::Unavailable(reason) => l.button(title, reason, tr("Look again"), Act::LookForRollback),
                        RollbackView::Closed if !u.busy() => {
                            l.button(title, "", tr("Check earlier version"), Act::LookForRollback);
                        }
                        _ => {}
                    }
                }
            }
            l.toggle(tr("Show update tips"),"",cfg.general.update_tips,|c|c.general.update_tips^=true);
            l.section(tr("See what is new"));
            l.toggle("Discord",tr("Mute and deafen from the bar"),cfg.bar.discord_enabled,|c|c.bar.discord_enabled^=true);
            l.toggle(tr("Scroll for app volume"),"",cfg.bar.wheel_audio,|c|c.bar.wheel_audio^=true);
            l.toggle(tr("Temperature only"),"",cfg.weather.temperature_only,|c|c.weather.temperature_only^=true);
            l.button(tr("Calendar notifications"),tr("Choose how many rows to show"),tr("Open"),Act::Open(What::Settings(Page::Home)));
            l.button(tr("Panel animation"),"",tr("Open"),Act::Open(What::Settings(Page::Look)));
            diagnostics(l);
            l.note(tr("Updates come from ZZEFIRKA/Smooth-zfr on GitHub."));
            l.toggle(tr("Automatic updates"), tr("Install new Smooth-zfr releases from GitHub"), cfg.general.updates, |c| c.general.updates ^= true);
            l.note(tr("Free software under the GPL 3.0 licence. An independent project, not connected with Microsoft."));
            l.button(tr("Quit"), tr("The Windows taskbar comes back at once"), tr("Quit"), Act::Quit);
        }
    }
}

/// The order editor works on configured controls in the resting, shared
/// Status panel. A disconnected pinned device keeps its own slot; a hidden
/// or detached group is not inadvertently pulled back into the panel.
pub(crate) fn status_order_items(st:&State,monitor:isize)->Vec<smooth_core::status_order::Item>{
    use smooth_core::status_order::Item::*;
    let b=&st.cfg.bar;
    let together=|key:&str|!b.hidden_controls.iter().any(|k|k==key)&&!b.tray_groups.iter().any(|g|g.icons.iter().any(|k|k==key));
    let default=b.default_status_order();
    st.display_profiles.status_order(b,monitor).complete(&default).into_iter().filter(|item|{
        if !default.contains(item){return false;}
        if *item==VirtualDesktop{return b.virtual_desktop_indicator;}
        let control=item.detach_key().unwrap_or("control:headset");
        if !together(control){return false;}
        match item {
            Desktop=>b.desktop_button,
            Discord=>b.discord_enabled,
            DiscordMic=>!b.discord_voice_grouped&&b.discord_enabled&&b.discord_mode==0&&b.discord_mic,
            DiscordEars=>!b.discord_voice_grouped&&b.discord_enabled&&b.discord_mode==0&&b.discord_ears,
            DiscordVoice=>b.discord_voice_grouped&&b.discord_enabled&&b.discord_mode==0&&(b.discord_mic||b.discord_ears),
            Battery(_)|LegacyBattery(_)=>!b.battery_pins.is_empty(),
            MoreBatteries=>b.battery_pins.len()>1,
            HeadsetFallback=>b.battery_pins.is_empty()&&super::quick::wireless_headset(st).is_some(),
            Sound=>b.split_controls||!together("control:network"),
            _=>true,
        }
    }).collect()
}
fn status_order_name(st:&State,key:&smooth_core::status_order::Item)->String {
    use smooth_core::status_order::Item;
    use Item::*;
    match key {
        Battery(_)|LegacyBattery(_)=>{
            let pins=&st.cfg.bar.battery_pins;
            if let Some((index,pin))=pins.iter().enumerate().find(|(_,p)|Item::battery(p.id.as_deref(),&p.name)==*key){
                let same=pins.iter().filter(|p|p.name.eq_ignore_ascii_case(&pin.name)).count();
                if same>1 {format!("{} · {} {}",pin.name,tr("Device"),pins[..index].iter().filter(|p|p.name.eq_ignore_ascii_case(&pin.name)).count()+1)}
                else {pin.name.clone()}
            }else {tr("Device battery").into()}
        },
        _=>match key {
            Notes=>tr("Notes"),Weather=>tr("Weather"),Desktop=>tr("Show desktop"),VirtualDesktop=>tr("Virtual desktop indicator"),DiscordMic=>tr("Discord microphone"),
            DiscordEars=>tr("Headphones button"),DiscordVoice=>tr("Discord Voice"),Discord=>tr("Discord status dot"),Layout=>tr("Keyboard layout"),
            Tray=>tr("Tray"),Power=>tr("Power"),MoreBatteries=>tr("More device batteries"),HeadsetFallback=>tr("Headset battery"),
            Network=>if st.cfg.bar.split_controls {tr("Network")}else{tr("Quick settings")},Sound=>tr("Sound"),Clock=>tr("Date and time"),
            _=>unreachable!(),
        }.into(),
    }
}
pub(crate) fn status_order_action_current(st:&State,act:&Act)->bool {
    if st.settings_choice!=Some(SettingsChoice::StatusOrder){return false;}
    let target=match act{Act::StatusSelect(target,_)|Act::StatusMove(target,_)=>target,_=>return false};
    if !st.display_profiles.status_current(&st.cfg.bar,target){return false;}
    let rows=status_order_items(st,target.monitor());
    match act {
        Act::StatusSelect(_,item)=>rows.contains(item),
        Act::StatusMove(_,step)=>st.status_selected.as_ref()==Some(step.item())&&step.current(&rows),
        _=>false,
    }
}
fn status_order(l:&mut List){
    use smooth_core::status_order::{Direction,Step};
    let st=l.ui.st;
    let monitor=l.ui.ctx.monitor;
    let target=st.display_profiles.status_target(&st.cfg.bar,monitor);
    let title=tr("Status order");
    let scope=if target.as_ref().is_some_and(|t|t.independent()){tr("This display only")}else{tr("Shared displays")};
    let help=format!("{} · {}",scope,tr("Choose a widget, then move it left or right"));
    let open=st.settings_choice==Some(SettingsChoice::StatusOrder);
    let matches=l.matches(title,&help);
    l.button(title,&help,if open{tr("Hide")}else{tr("Choose")},Act::SettingsChoice(SettingsChoice::StatusOrder));
    if !open{return;}
    let Some(target)=target else{l.note(tr("Display layout is changing"));return;};
    // Expanding a matching search result should also show its nested editor.
    let query=matches.then(||std::mem::take(&mut l.query));
    let rows=status_order_items(st,monitor);
    let chosen=st.status_selected.as_ref().filter(|item|rows.contains(item));
    let selected=chosen.map(|key|status_order_name(st,key)).unwrap_or_else(||tr("Select a widget").into());
    let action=|direction|chosen.and_then(|key|Step::new(&rows,key,direction)).map_or(Act::None,|step|Act::StatusMove(target.clone(),step));
    let (earlier,later)=(action(Direction::Earlier),action(Direction::Later));
    let from=l.ui.out.spots.len();
    l.pick_actions(tr("Move selected widget"),&selected,&[(tr("Move earlier"),!matches!(&earlier,Act::None),earlier),(tr("Move later"),!matches!(&later,Act::None),later)]);
    for spot in &mut l.ui.out.spots[from..]{
        spot.role=if matches!(spot.act,Act::StatusMove(..)){Role::Button}else{Role::Label};
        spot.detail=selected.clone();
    }
    for (index,item) in rows.iter().enumerate(){
        let name=status_order_name(st,item);
        let on=chosen==Some(item);
        let before=l.ui.out.spots.len();
        l.button(&name,&(index+1).to_string(),if on{tr("Selected")}else{tr("Choose")},Act::StatusSelect(target.clone(),item.clone()));
        for spot in &mut l.ui.out.spots[before..]{spot.role=Role::Radio(on);}
    }
    if let Some(query)=query{l.query=query;}
}

fn quick_tile_order(l: &mut List) {
    use smooth_core::quick_tile_order::{Tile::*, DEFAULT};
    let st=l.ui.st;
    let title=tr("Quick tile order");
    let help=tr("Reorder the eight shortcuts without moving sound, network or sliders");
    let open=st.settings_choice==Some(SettingsChoice::QuickTileOrder);
    let matches=l.matches(title,help);
    l.button(title,help,if open{tr("Hide")}else{tr("Choose")},Act::SettingsChoice(SettingsChoice::QuickTileOrder));
    if !open || !matches{return;}
    let query=std::mem::take(&mut l.query);
    let order=st.cfg.general.quick_tile_order.effective();
    for (index,tile) in order.into_iter().enumerate(){
        let name=match tile{
            Quiet=>tr("Quiet"),Focus=>tr("Focus"),Theme=>tr("Theme"),Screenshot=>tr("Screenshot"),
            ColourPicker=>tr("Colour picker"),NightLight=>tr("Night light"),Cast=>tr("Cast"),Accessibility=>tr("Accessibility"),
        };
        let edit=|later|Act::Set(Rc::new(move |cfg|{
            cfg.general.quick_tile_order.move_tile(order,tile,later);
        }));
        let earlier=if index>0{edit(false)}else{Act::None};
        let later=if index+1<order.len(){edit(true)}else{Act::None};
        let from=l.ui.out.spots.len();
        l.pick_actions(name,&(index+1).to_string(),&[
            (tr("Move earlier"),!matches!(&earlier,Act::None),earlier),
            (tr("Move later"),!matches!(&later,Act::None),later),
        ]);
        for spot in &mut l.ui.out.spots[from..]{
            spot.role=if matches!(&spot.act,Act::None){Role::Label}else{Role::Button};
            spot.detail=name.into();
        }
    }
    if order!=DEFAULT{
        l.button(title,"",tr("Reset"),Act::Set(Rc::new(move |c|c.general.quick_tile_order.reset(order))));
    }
    l.query=query;
}

fn timer_presets(l:&mut List){
    use smooth_core::timer_presets::{Edit,MAX};
    let st=l.ui.st;let values=&st.cfg.home.timer_presets;
    let choice=SettingsChoice::TimerPresets;
    let open=st.settings_choice==Some(choice);
    let title=tr("Timer presets");let help=tr("Choose the quick timers shown in Home");
    l.button(title,help,if open{tr("Hide")}else{tr("Show")},Act::SettingsChoice(choice));
    if !(open||!l.query.is_empty())||!l.matches(title,help){return;}
    // Searching for the parent reveals the complete set of controls rather
    // than hiding its numeric input or removal buttons by their own labels.
    let query=std::mem::take(&mut l.query);
    for &m in values{
        let Some(edit)=Edit::remove(values,m)else{continue;};
        l.button(&format!("{m} {}",tr("min")),title,tr("Remove"),Act::TimerPresetEdit(edit));
    }
    if values.len()<MAX{
        l.field(tr("Add timer preset"),tr("Enter 1–1440 minutes and press Enter"),Field::TimerPresetMinutes,tr("Minutes"));
    }else{l.note(tr("Use a unique duration and at most 16 presets."));}
    if let Some(edit)=Edit::reset(values){l.button(title,"",tr("Reset"),Act::TimerPresetEdit(edit));}
    l.query=query;
}

fn calendar_reminders(l:&mut List, cfg:&smooth_core::calendar_reminders::Settings) {
    use smooth_core::calendar_reminders::{MAX_LEADS,PRESETS};
    l.section(tr("Calendar reminders"));
    l.switch(tr("Event notifications"),tr("Show a reminder when an event begins"),cfg.enabled,Act::CalendarReminderEnabled(!cfg.enabled));
    if !cfg.enabled {return;}
    for (heading,choices) in [(tr("Before the event"),&PRESETS[..3]),(tr("Longer reminders"),&PRESETS[3..])] {
        let labels:Vec<_>=choices.iter().map(|&m|crate::calendar_alerts::interval(m)).collect();
        let items:Vec<_>=choices.iter().zip(&labels).map(|(&m,label)|{
            let on=cfg.before_minutes.contains(&m);
            (label.as_str(),on,if !on&&cfg.before_minutes.len()>=MAX_LEADS{Act::None}else{Act::CalendarReminderLead(m,!on)})
        }).collect();
        let from=l.ui.out.spots.len();
        l.pick_actions(heading,"",&items);
        for spot in &mut l.ui.out.spots[from..] {
            if let Act::CalendarReminderLead(_,on)=spot.act {spot.role=Role::Toggle(!on);}
        }
    }
    for &m in cfg.before_minutes.iter().filter(|n|!PRESETS.contains(n)) {
        l.button(&crate::calendar_alerts::interval(m),tr("Custom reminder"),tr("Remove"),Act::CalendarReminderLead(m,false));
    }
    if cfg.before_minutes.len()<MAX_LEADS{
        l.field(tr("Custom reminder"),tr("Enter 1–10080 minutes and press Enter"),Field::CalendarLead,tr("Minutes"));
    }else{
        l.note(tr("Remove an interval before adding another."));
    }
}

/// Limits from anywhere, in the format of `usage::own`.
const EXAMPLE: &str = r#"{"name": "Budget", "windows": [{"label": "Tokens", "used": 40, "of": 200, "resets_at": "2027-02-01", "minutes": 43200}]}"#;

fn diagnostics(l: &mut List) {
    let st = l.ui.st;
    let open = st.settings_choice == Some(SettingsChoice::Diagnostics);
    l.button(tr("Local diagnostics"), tr("In memory only"), if open {tr("Hide")} else {tr("Show")},
        Act::SettingsChoice(SettingsChoice::Diagnostics));
    if !open && l.query.is_empty() { return; }
    let d = &st.diagnostics;
    let timings = d.timings().map_or_else(|| tr("No samples").to_owned(), |(n, median, high)| {
        format!("P50  {median:.1} {}    P95  {high:.1} {}    n = {n}",tr("ms"),tr("ms"))
    });
    l.button(tr("UI refresh time"), &timings, tr("Refresh"), Act::DiagnosticsRefresh);
    l.button(tr("Graphics errors / recoveries"), &format!("{} / {}",d.graphics_errors,d.graphics_restored),
        tr("Reset"), Act::DiagnosticsReset);
    l.section(tr("Time since last data"));
    for (name, sample) in [(tr("App catalogue"),d.apps), (tr("Weather"),d.weather),
        (tr("Calendar"),d.calendar), ("Spotify",d.spotify)] {
        let age = sample.map_or_else(||tr("No samples").to_owned(), |at| match at.elapsed().as_secs() {
            0..=59 => tr("now").to_owned(),
            s @ 60..=3599 => format!("{} {}",s/60,tr("min")),
            s => format!("{} {}",s/3600,tr("h")),
        });
        let _ = l.row(name,&age,0.);
    }
}

fn workspaces(l: &mut List) {
    use smooth_core::workspace::Workspace;
    let st = l.ui.st;
    let cfg = &st.cfg;
    let expanded = st.settings_choice == Some(SettingsChoice::Workspaces);
    let current = Workspace::capture(cfg);
    let selected = cfg.workspaces.iter().find(|(_, w)| **w == current)
        .map_or(tr("Custom"), |(name, _)| name.as_str());
    l.button(tr("Panel profiles"), selected, if expanded { tr("Hide") } else { tr("Choose") },
        Act::SettingsChoice(SettingsChoice::Workspaces));
    if expanded || !l.query.is_empty() {
        l.field(tr("Profile name"), tr("Layout and appearance only"), Field::WorkspaceName, tr("My profile"));
        l.button(tr("Save panel profile"), tr("Use the same name to update it"), tr("Save"), Act::SaveWorkspace);
        if cfg.previous_workspace.is_some() {
            l.button(tr("Restore previous layout"), "", tr("Undo"), Act::UndoWorkspace);
        }
        for (name, w) in &cfg.workspaces {
            let sub = if *w == current { tr("Current profile") } else { tr("Panel profile") };
            if let Some(mut q) = l.row(name, sub, 174.) {
                let key = name.clone();
                l.ui.icon_button(q.cut_right(36.), g::CLOSE, tr("Delete"), Act::Set(Rc::new(move |c| {
                    c.workspaces.remove(&key);
                }))).detail = name.clone();
                let key = name.clone();
                let apply = Act::ApplyWorkspace(key);
                let width = 86.0_f32.min(q.w);
                let button = q.cut_right(width).center(width, 32.);
                l.ui.button(button, None, tr("Apply"), Kind::Normal, apply).detail = name.clone();
                if let Some(col) = Color::parse(&w.appearance.look.accent).filter(|_| q.w >= 24.) {
                    l.ui.p.circle(q.right()-13.,q.cy(),8.,col);
                }
            }
        }
    }
}

/// Suggestions are visible local Settings previews, never a background
/// trigger or automatic workspace switch. The typed button owns its exact
/// saved target, current layout, topology observation and editor revision.
pub(crate) fn workspace_suggestion_action_current(st:&State,act:&Act)->bool{
    use smooth_core::workspace_suggestions::Action;
    let Act::WorkspaceSuggestion(action)=act else{return false;};
    if matches!(action,Action::Bind(_)|Action::Remove{..})&&st.settings_choice!=Some(SettingsChoice::WorkspaceSuggestions){return false;}
    let obs=if st.display_profiles.pending(){None}else{st.workspace_observation.as_ref()};
    action.current(&st.cfg,obs,st.workspace_suggestion_revision,st.workspace_suggestion_dismissed.as_ref())
}
fn suggestion_layout_label(sig:&smooth_core::workspace_suggestions::Signature)->String{
    sig.displays().map(|d|format!("{}{} · {}×{} · {:.0}% · ({}, {})",d.name.trim_start_matches(r"\\.\"),if d.primary{" *"}else{""},d.w,d.h,
        f32::from_bits(d.scale_bits)*100.,d.x,d.y)).collect::<Vec<_>>().join("; ")
}
fn workspace_suggestions(l:&mut List){
    use smooth_core::workspace::{Workspace};
    use smooth_core::workspace_suggestions::{Action,Binding,Dismissed,Preview,MAX_RULES};
    let st=l.ui.st;let cfg=&st.cfg;let settings=&cfg.workspace_suggestions;let rev=st.workspace_suggestion_revision;
    let obs=if st.display_profiles.pending(){None}else{st.workspace_observation.as_ref()};
    let sha=&smooth_platform::util::sha256;
    let act=Act::WorkspaceSuggestion;
    l.switch(tr("Suggest profiles by display layout"),tr("Preview only. Never applies automatically."),settings.enabled,act(Action::Toggle{before:settings.enabled,revision:rev}));
    if !settings.enabled&&settings.rules().is_empty(){return;}
    if settings.enabled {
        if let Some(obs)=obs {
            if let Some(rule)=settings.matched(obs){
                let dismissed=Dismissed::current(obs,rule);
                if st.workspace_suggestion_dismissed.as_ref()==Some(&dismissed){l.note(tr("Current layout kept until displays change"));}
                else if let Some(preview)=Preview::new(cfg,obs,rev,sha){
                    let (edge,screens,count)=preview.summary();
                    let placement=match preview.mount(){Mount::Left=>tr("Left"),Mount::Right=>tr("Right"),_ if edge==Edge::Top=>tr("Top"),_=>tr("Bottom")};
                    let detail=format!("{} · {} · {} · {count} {}",preview.workspace(),placement,
                        if screens{tr("On every screen")}else{tr("Main display")},tr("panels"));
                    l.button(tr("Suggested panel profile"),&detail,tr("Apply"),act(Action::Apply(preview.clone())));
                    l.note(tr("Applies the saved shared layout. Individual display settings stay."));
                    l.button(tr("Keep current layout"),tr("Until displays change"),tr("Dismiss"),act(Action::Dismiss(preview)));
                }else if !rule.profile_current(cfg,sha){
                    l.note(tr("Linked profile changed or was removed. Bind it again."));
                }else if cfg.workspaces.get(rule.workspace())!=Some(&Workspace::capture(cfg)){
                    l.note(tr("Saved profile cannot be previewed safely. Save it again."));
                }
            }
        }else{l.note(tr("Waiting for a complete display layout"));}
    }
    let open=st.settings_choice==Some(SettingsChoice::WorkspaceSuggestions);
    let title=tr("Display layout rules");let help=tr("Bind an existing panel profile to the connected displays");
    let matches=l.matches(title,help);
    l.button(title,help,if open{tr("Hide")}else{tr("Choose")},Act::SettingsChoice(SettingsChoice::WorkspaceSuggestions));
    if !open{return;}
    let query=matches.then(||std::mem::take(&mut l.query));
    for rule in settings.rules(){
        let summary=suggestion_layout_label(rule.signature());
        l.button(rule.workspace(),&summary,tr("Remove"),act(Action::Remove{rule:rule.clone(),revision:rev}));
    }
    if settings.enabled {
        if let Some(obs)=obs{
            let summary=suggestion_layout_label(obs.signature());
            l.note(&format!("{}: {summary}",tr("Connected displays")));
            if cfg.workspaces.is_empty(){l.note(tr("Save a panel profile first"));}
            else if settings.rules().len()>=MAX_RULES&&settings.matched(obs).is_none(){l.note(tr("Remove a display rule before adding another"));}
            else{
                let help=tr("Suggest on this exact display layout");
                // Only hash visible candidates in the expanded editor. The
                // user can search for any remaining workspace name.
                let matching:Vec<_>=cfg.workspaces.keys().filter(|name|l.matches(name,help)).take(25).cloned().collect();
                for name in matching.iter().take(24){
                    if let Some(binding)=Binding::new(cfg,obs,name,rev,sha){l.button(name,help,tr("Bind"),act(Action::Bind(binding)));}
                }
                if matching.len()>24{l.note(tr("Search for another saved profile to bind it"));}
            }
        }
    }
    if let Some(query)=query{l.query=query;}
}

/// The editor rearranges saved local panels, not running native tray
/// registrations. Offline/hidden items stay part of the exact membership.
pub(crate) fn panel_merge_action_current(st:&State,act:&Act)->bool{
    if st.settings_choice!=Some(SettingsChoice::MergeTrayPanels){return false;}
    let revision=st.panel_merge_preview_revision;
    let bar=&st.cfg.bar;
    match act{
        Act::PanelMergeSelect(source)=>source.current(bar,revision),
        Act::PanelMergeBack(source)=>st.panel_merge_source.as_ref()==Some(source)&&source.current(bar,revision),
        Act::PanelMerge(plan)=>st.panel_merge_source.as_ref()==Some(plan.source())&&plan.current(bar,revision)
            &&!smooth_core::panel_merge::known_alias_collision(bar,&st.tray_keys,plan.source().id(),plan.destination().id()),
        Act::PanelMergeUndo(undo)=>st.panel_merge_undo.as_ref()==Some(undo)&&undo.current(bar,st.panel_merge_revision),
        _=>false,
    }
}
fn panel_merge_title(id:u16,count:usize)->String{
    format!("{} {id} · {count} {}",tr("Panel"),tr("items"))
}
fn panel_merge_item_label(st:&State,id:u16,saved:&str)->String{
    // Do not surface the saved raw tray key (it may contain an executable
    // path). Use current, already-visible tray display names or a generic
    // placeholder for every disconnected/hidden item.
    if saved.starts_with("control:"){
        if st.cfg.bar.hidden_controls.iter().any(|key|key==saved){return tr("Hidden item").into();}
        return match saved {
            "control:discord"=>tr("Discord status dot"),"control:voice"=>tr("Discord Voice"),"control:clock"=>tr("Date and time"),
            "control:layout"=>tr("Keyboard layout"),"control:weather"=>tr("Weather"),"control:sound"=>tr("Sound"),
            "control:tray"=>tr("Tray"),"control:network"=>tr("Network"),"control:power"=>tr("Power"),
            "control:headset"=>tr("Device battery"),"control:desktop"=>tr("Show desktop"),_=>tr("Control"),
        }.into();
    }
    let key=st.tray_keys.resolve(saved);
    if st.tray_keys.group_of(&st.cfg.bar,key)!=Some(id){return tr("Unavailable item").into();}
    let Some(icon)=st.tray_keys.index(key).and_then(|n|st.tray.get(n)).filter(|i|!i.of_windows()&&(!i.hidden||st.cfg.bar.show_hidden_tray))else{return tr("Unavailable item").into();};
    let label:String=icon.tip.lines().next().unwrap_or("").chars()
        .filter(|c|!c.is_control()&&!matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .take(40).collect();
    let label=label.trim();
    if label.is_empty()||label.contains('\\')||label.contains('/')||label.starts_with("guid:")||label.starts_with("path:") {tr("Background app").into()}else{label.into()}
}
fn panel_merge_summary(st:&State,id:u16)->String{
    st.cfg.bar.tray_group(id).map(|g|g.icons.iter().map(|key|panel_merge_item_label(st,id,key)).collect::<Vec<_>>().join(", ")).unwrap_or_default()
}
fn panel_merge(l:&mut List){
    use smooth_core::panel_merge::{Selection,Merge,Block};
    let st=l.ui.st;
    let bar=&st.cfg.bar;
    let rev=st.panel_merge_preview_revision;
    let undo=st.panel_merge_undo.as_ref().filter(|u|u.current(bar,st.panel_merge_revision));
    let groups:Vec<_>=bar.order.iter().filter_map(|i|if let Island::TrayGroup(id)=i{
        Selection::bind(bar,*id,rev)
    }else{None}).collect();
    if groups.len()<2&&undo.is_none(){return;}
    let open=st.settings_choice==Some(SettingsChoice::MergeTrayPanels);
    let title=tr("Merge panels");
    let help=tr("Group background panels without dragging");
    let matched=l.matches(title,help);
    l.button(title,help,if open{tr("Hide")}else{tr("Choose")},Act::SettingsChoice(SettingsChoice::MergeTrayPanels));
    if !open{return;}
    let query=matched.then(||std::mem::take(&mut l.query));
    if let Some(undo)=undo{
        l.button(tr("Undo last panel merge"),"",tr("Undo"),Act::PanelMergeUndo(undo.clone()));
    }
    if groups.len()>=2{
        let selected=st.panel_merge_source.as_ref().filter(|s|s.current(bar,rev));
        l.note(tr("Select the source panel"));
        for source in &groups{
            let on=selected==Some(source);
            let name=panel_merge_title(source.id(),source.count());
            let summary=panel_merge_summary(st,source.id());
            let start=l.ui.out.spots.len();
            l.button(&name,&summary,if on{tr("Selected")}else{tr("Choose")},Act::PanelMergeSelect(source.clone()));
            for spot in &mut l.ui.out.spots[start..]{spot.role=Role::Radio(on);}
        }
        if let Some(source)=selected{
            l.button(tr("Source panel"),&panel_merge_title(source.id(),source.count()),tr("Clear"),Act::PanelMergeBack(source.clone()));
            l.note(tr("The source panel disappears. Items are appended to the destination; its position and visibility are kept."));
            for destination in groups.iter().filter(|d|d.id()!=source.id()){
                let name=panel_merge_title(destination.id(),destination.count());
                let summary=panel_merge_summary(st,destination.id());
                match Merge::preview(bar,source,destination.id(),rev){
                    Ok(plan) if smooth_core::panel_merge::known_alias_collision(bar,&st.tray_keys,source.id(),destination.id())=>{
                        let _=plan;
                        l.row(&name,tr("A tray item is already assigned to another panel"),0.);
                    }
                    Ok(plan)=>{
                        let preview=format!("{} + {} = {}/12 · {summary}",destination.count(),source.count(),plan.count());
                        l.button(&name,&preview,tr("Merge"),Act::PanelMerge(plan));
                    }
                    Err(reason)=>{
                        let reason=match reason{
                            Block::Full=>tr("Panel limit is 12 items"),
                            Block::DifferentVisibility=>tr("Different display visibility; match it before merging"),
                            _=>tr("Panel changed; select it again"),
                        };
                        l.row(&name,reason,0.);
                    }
                }
            }
        }
    }
    if let Some(query)=query{l.query=query;}
}

pub(crate) fn theme_share_action_current(st:&State,act:&Act)->bool {
    use smooth_core::palette_code::ThemeShare;
    if st.settings_choice!=Some(SettingsChoice::PaletteShare)&&st.draft(Field::SettingsSearch).trim().is_empty(){return false;}
    match act {
        Act::CopyPalette|Act::CopyTheme=>true,
        Act::ApplyPalette(plan)=>plan.current(&st.cfg,st.theme_share_revisions.get(plan.full()))
            &&!st.drafts.get(&Field::PaletteCode).is_some_and(|t|t.composing())
            &&ThemeShare::parse(st.draft(Field::PaletteCode)).as_ref()==Some(plan.next()),
        Act::UndoPalette(undo)=>st.previous_palette.as_ref()==Some(undo)
            &&undo.current(&st.cfg,st.theme_share_revisions.get(undo.full())),
        _=>false,
    }
}

fn theme_preview_detail(code:&smooth_core::palette_code::ThemeShare)->String {
    let mode=match code.palette().theme {
        Theme::Auto=>tr("Like Windows"),Theme::Dark=>tr("Dark"),Theme::Light=>tr("Light"),
    };
    if !code.full(){return mode.to_owned();}
    let a=code.preview();
    let l=&a.look;
    let on=|value|if value{tr("On")}else{tr("Off")};
    let material=match l.glass{Glass::Live=>tr("Live"),Glass::Wallpaper=>tr("Wallpaper"),Glass::Solid=>tr("Solid")};
    let motion=match l.style{MotionStyle::Springy=>tr("Springy"),MotionStyle::Calm=>tr("Calm"),MotionStyle::Instant=>tr("Off")};
    let speed=match l.speed{MotionSpeed::Normal=>tr("Normal"),MotionSpeed::Relaxed=>tr("Relaxed"),MotionSpeed::Snappy=>tr("Snappy")};
    // Keep an explicit description of the imported values next to the swatches,
    // including the backing material that cannot be reproduced by six colours.
    format!("{mode} · {}: {} · {}: {}% · {}: {} px · {}: {}% · {}: {}\n{}: {material} · {}: {:.0}% · {}: {}% · {}: {} px · {}: {} · {}: {}% · {}: {} · {}: {} px / {}%\n{}: {motion} / {speed} · {}: {} · {}: {} · {}: {} · {}: {} · {}: {:.1} px · {}: {}%",
        tr("Taskbar background"),on(a.flat_bar),tr("Opacity"),a.opacity,tr("Blur"),a.blur,tr("Frosting"),a.frost,tr("Edge fade"),on(a.fade),
        tr("Background"),tr("Tint"),l.tint*100.,tr("Panel background opacity"),l.opacity,tr("Extra blur"),l.blur,
        tr("Panel shadows"),on(l.shadow),tr("Shadow opacity"),l.shadow_opacity,tr("Panel outlines"),on(l.outline),tr("Panel outline width"),l.outline_width,l.outline_opacity,
        tr("Panel animation"),tr("Liquid highlights"),on(l.liquid),tr("Compact"),on(l.compact),tr("Marquee"),on(l.marquee),tr("Colour from the album cover"),on(l.album_colour),
        tr("Island outline width"),a.rim_width as f32*0.1,tr("Island outline opacity"),a.rim_strength)
}

fn palette_share(l: &mut List) {
    use smooth_core::palette_code::{ThemeShare,Transfer};
    let st=l.ui.st;
    let open=st.settings_choice==Some(SettingsChoice::PaletteShare);
    let title=tr("Share theme and colours");
    let help=tr("Appearance only; keeps your local font and layout");
    let matched=l.matches(title,help);
    l.button(title,help,if open{tr("Hide")}else{tr("Show")},Act::SettingsChoice(SettingsChoice::PaletteShare));
    if !open&&l.query.is_empty(){return;}
    let query=(open&&matched).then(||std::mem::take(&mut l.query));
    l.button(tr("Copy theme code"),"",tr("Copy"),Act::CopyTheme);
    l.button(tr("Copy palette code"),tr("Six colours and theme mode"),tr("Copy"),Act::CopyPalette);
    l.field(tr("Import theme or palette"),"",Field::PaletteCode,"SZ2-… / SZ1-…");
    let raw=st.draft(Field::PaletteCode);
    if !st.drafts.get(&Field::PaletteCode).is_some_and(|t|t.composing()) {
        if let Some(code)=ThemeShare::parse(raw) {
            let title=if code.full(){tr("Theme preview")}else{tr("Palette preview")};
            let detail=theme_preview_detail(&code);
            if let Some(mut q)=l.row(title,&detail,244.) {
                let width=90.0_f32.min(q.w*0.53);
                let colours=[tr("Accent"),tr("Panel colour"),tr("Taskbar background colour"),tr("Glass colour"),tr("Shadow colour"),tr("Outline colour")]
                    .iter().zip(&code.palette().colours)
                    .map(|(name,hex)|format!("{name}: {}",if hex.is_empty(){tr("Automatic")}else if hex=="windows"{tr("As in Windows")}else{hex.as_str()}))
                    .collect::<Vec<_>>().join(", ");
                l.ui.button(q.cut_right(width).center(width,32.),None,tr("Apply"),Kind::Normal,Act::ApplyPalette(Transfer::new(&st.cfg,code.clone(),st.theme_share_revisions.get(code.full())))).detail=format!("{title}, {detail}, {colours}");
                let step=(q.w/6.).min(24.);
                for hex in code.palette().colours.iter().rev(){
                    let r=q.cut_right(step);
                    let radius=(step*0.39).min(9.);
                    l.ui.p.circle(r.cx(),r.cy(),radius,Color::parse(hex).unwrap_or(l.ui.c.track));
                    l.ui.p.stroke(r.center(radius*2.,radius*2.),radius,1.,l.ui.c.line);
                    if hex.is_empty(){l.ui.center("A",r,10.,600,l.ui.c.dim);}
                    else if hex=="windows"{l.ui.center("W",r,10.,600,l.ui.c.dim);}
                }
            }
        } else if !raw.trim().is_empty() {
            l.note(tr("Check the theme or palette code"));
        }
    }
    if let Some(old)=st.previous_palette.as_ref().filter(|undo|undo.current(&st.cfg,st.theme_share_revisions.get(undo.full()))) {
        l.button(if old.full(){tr("Restore previous theme")}else{tr("Restore previous colours")},"",tr("Undo"),Act::UndoPalette(old.clone()));
    }
    if let Some(query)=query{l.query=query;}
}

fn portable_settings(l:&mut List){
    use crate::settings_file::{Notice,Op};
    use smooth_core::settings_bundle::{BuiltIn,Scale};
    let st=l.ui.st;
    let title=tr("Portable settings file");
    if !l.query.is_empty(){
        l.button(title,tr("Import, export and review default appearance"),tr("Open"),Act::Open(What::Settings(Page::Look)));
        return;
    }
    let open=st.settings_choice==Some(SettingsChoice::PortableSettings);
    l.button(title,tr("Appearance, layout and display preferences only"),if open{tr("Hide")}else{tr("Show")},Act::SettingsChoice(SettingsChoice::PortableSettings));
    if !open{return;}
    let state=&st.settings_file;
    let act=|op|Act::PortableSettings(state.command(op));
    if state.choosing(){
        l.note(tr("Choose a local settings file…"));
        return;
    }
    l.button(tr("Save portable settings"),tr("A new JSON file; existing files are not replaced"),tr("Export"),act(Op::Export));
    l.button(tr("Read portable settings"),tr("Choose a file, then review changes before applying"),tr("Import"),act(Op::Choose));
    l.button(tr("Default appearance"),tr("Review only visual colours and effects; layout and font are kept"),tr("Review"),act(Op::ResetAppearance));
    if let Some(notice)=state.notice {
        l.note(tr(match notice {
            Notice::Saved=>"Portable settings saved",
            Notice::Read=>"File read. Review the settings before applying.",
            Notice::Invalid=>"Unsupported portable file, path or setting",
            Notice::Exists=>"Choose a new filename; existing files are not replaced",
            Notice::Failed=>"Could not read or finish writing the settings file",
            Notice::Changed=>"Settings changed; review again before applying",
            Notice::Applied=>"Portable settings applied",
            Notice::NotSaved=>"Settings not saved. Retrying…",
        }));
    }
    for (op,label) in [(Op::ToggleAppearance,"Appearance"),(Op::ToggleLayout,"Bar"),
        (Op::TogglePreferences,"General")] {
        if let Some(selected)=state.selected_group(op){
            l.button(tr(label),"",if selected{tr("Included")}else{tr("Excluded")},act(op));
        }
    }
    if state.loaded.is_some() && state.changes().is_none(){
        if state.available(state.command(Op::Review)){
            l.button(tr(if state.resetting{"Review default appearance"}else{"Review imported settings"}),"",tr("Review"),act(Op::Review));
        }else{l.note(tr("Select settings to review"));}

        l.button(tr(if state.resetting{"Discard appearance preview"}else{"Discard the imported file"}),"",tr("Cancel"),act(Op::Discard));
    }
    if let Some(change)=state.changes(){
        if change.empty(){l.note(tr("No portable settings would change"));}
        let sections=|before:&smooth_core::palette_code::ThemeShare,after:&smooth_core::palette_code::ThemeShare|{
            let describe=|code:&smooth_core::palette_code::ThemeShare|{
                let names=[tr("Accent"),tr("Panel colour"),tr("Taskbar background"),tr("Glass colour"),tr("Shadow colour"),tr("Outline colour")];
                let colours=names.into_iter().zip(&code.palette().colours)
                    .map(|(name,hex)|format!("{name}: {}",if hex.is_empty(){tr("Automatic")}else if hex=="windows"{tr("As in Windows")}else{hex.as_str()}))
                    .collect::<Vec<_>>().join(", ");
                format!("{}\n{colours}",theme_preview_detail(code))
            };
            format!("{}:\n{}\n{}:\n{}",tr("Current"),describe(before),tr(if state.resetting{"Default appearance"}else{"After import"}),describe(after))
        };
        if let Some((before,after))=&change.appearance{
            l.section(tr("Appearance"));l.note(&sections(before,after));
        }
        let bit=|v:bool|if v{tr("On")}else{tr("Off")};
        let order_name=|i:&BuiltIn|match i{
            BuiltIn::Status=>tr("Status"),BuiltIn::Clipboard=>tr("Clipboard"),BuiltIn::Pill=>tr("Pill"),
            BuiltIn::Apps=>tr("Apps"),BuiltIn::Memory=>tr("Memory"),BuiltIn::Cpu=>tr("Processor"),
            BuiltIn::Disk=>tr("Disks"),BuiltIn::Network=>tr("Network"),BuiltIn::Ai=>tr("AI"),
            BuiltIn::Github=>"GitHub",BuiltIn::ScreenTime=>tr("Screen time"),BuiltIn::Wallpaper=>tr("Wallpaper"),
        };
        let mut lines:Vec<String>=vec![];
        macro_rules! diff{($a:expr,$b:expr,$label:expr)=>{
            if $a!=$b{lines.push(format!("{}: {:?} → {:?}",tr($label),$a,$b));}
        };}
        macro_rules! flag{($a:expr,$b:expr,$label:expr)=>{
            if $a!=$b{lines.push(format!("{}: {} → {}",tr($label),bit($a),bit($b)));}
        };}
        if let Some((a,b))=&change.layout{
            l.section(tr("Bar"));
            diff!(a.edge,b.edge,"Edge");diff!(a.edge_offset,b.edge_offset,"Edge offset");
            diff!(a.panel_gap,b.panel_gap,"Island gap");diff!(a.panel_radius,b.panel_radius,"Corner radius");
            flag!(a.magnify,b.magnify,"Magnify");flag!(a.labels,b.labels,"Labels");
            diff!(a.icon_size,b.icon_size,"Icon size");diff!(a.player_width,b.player_width,"Player width");
            diff!(a.preview_size,b.preview_size,"Preview size");diff!(a.preview_ms,b.preview_ms,"Preview delay");
            if a.order!=b.order{
                let show=|order:&[BuiltIn]|order.iter().map(order_name).collect::<Vec<_>>().join(", ");
                lines.push(format!("{}: {}\n{}: {}",tr("Current"),show(&a.order),tr("After import"),show(&b.order)));
            }
            l.note(&lines.join("\n"));lines.clear();
        }
        if let Some((a,b))=&change.preferences{
            l.section(tr("General"));
            if a.language!=b.language{lines.push(format!("{}: {} → {}",tr("Language"),a.language.code(),b.language.code()));}
            if a.scale!=b.scale{
                let scale=|v:Scale|match v{
                    Scale::Custom{size,percent}=>format!("{percent}% ({size:?})"),
                    Scale::Named{size}=>format!("{size:?}"),
                };
                lines.push(format!("{}: {} → {}",tr("Interface scale"),scale(a.scale),scale(b.scale)));
            }
            diff!(a.clock,b.clock,"Time format");flag!(a.clock_seconds,b.clock_seconds,"Seconds");
            diff!(a.date,b.date,"Date format");flag!(a.week_starts_monday,b.week_starts_monday,"Week starts on Monday");
            diff!(a.temperature_units,b.temperature_units,"Temperature units");flag!(a.temperature_only,b.temperature_only,"Temperature only");
            flag!(a.quick_slider_percent,b.quick_slider_percent,"Show slider percentages");
            flag!(a.show_app_audio_routing,b.show_app_audio_routing,"Show per-app audio routing");
            l.note(&lines.join("\n"));lines.clear();
        }
        if state.omitted()>0{
            l.note(&format!("{}: {}",tr("Not enabled on this PC"),state.omitted()));
        }
        if !change.empty(){
            l.button(tr(if state.resetting{"Apply reviewed appearance"}else{"Apply reviewed portable settings"}),tr("Existing pins, devices, accounts and local layouts are kept."),tr("Apply"),act(Op::Apply));
        }
        l.button(tr(if state.resetting{"Discard appearance preview"}else{"Discard the imported file"}),"",tr("Cancel"),act(Op::Discard));
    }
    if state.undo_available(){
        l.button(tr("Undo last reviewed settings"),"",tr("Undo"),act(Op::Undo));
    }
}

fn themes(l:&mut List) {
    let st=l.ui.st;
    let current=Appearance::capture(&st.cfg);
    let open=st.settings_choice==Some(SettingsChoice::Themes);
    let searching=!st.draft(Field::SettingsSearch).trim().is_empty();
    let names=[tr("Default"),tr("Midnight"),tr("Paper"),tr("Graphite"),tr("Porcelain"),tr("Espresso"),tr("Linen"),tr("Fjord"),tr("Plum"),tr("Glacier"),tr("Blue hour"),tr("Snow"),tr("Smoke"),tr("Iris"),tr("Apricot"),tr("Lagoon")];
    let descriptions=[tr("System palette"),tr("Ink and blue"),tr("Warm white"),tr("Carbon grey"),tr("Cool white"),tr("Cocoa and sand"),tr("Ivory and sage"),tr("Deep teal"),tr("Dark lavender"),tr("Pale blue"),tr("Frosted navy"),tr("Milky glass"),tr("Soft charcoal fade"),tr("Violet mist"),tr("Warm satin"),tr("Sea-glass fade")];
    let selected=names.iter().enumerate().find(|(i,_)|Appearance::preset(*i)==current).map(|(_,s)|*s)
        .or_else(||st.cfg.saved_themes.iter().find(|(_,a)|**a==current).map(|(name,_)|name.as_str())).unwrap_or(tr("Custom"));
    l.button(tr("Themes"),selected,if open{tr("Hide")}else{tr("Choose")},Act::SettingsChoice(SettingsChoice::Themes));
    if open || searching {
        let cols=if l.a.w>=510.{3}else if l.a.w>=310.{2}else{1};
        let mut cards=Vec::new();
        for (i,(name,desc)) in names.into_iter().zip(descriptions).enumerate(){
            if l.matches(name,desc)||l.matches(tr("Themes"),""){
                cards.push((name,desc,Appearance::preset(i),false));
            }
        }
        for (name,a) in &st.cfg.saved_themes{
            if l.matches(name,tr("Saved theme"))||l.matches(tr("Themes"),""){
                cards.push((name.as_str(),tr("Saved theme"),a.clone(),true));
            }
        }
        if !cards.is_empty(){l.group_heading();}
        for row in cards.chunks(cols){
            let strip=l.a.cut_top(114.).inset(0.,4.);
            if l.dry{continue;}
            for ((name,desc,a,saved),r) in row.iter().zip(strip.columns(cols,8.)){
                let c=l.ui.c;
                let active=*a==current;
                let accent=Color::parse(&a.look.accent).unwrap_or(c.accent);
                let panel=Color::parse(&a.panel_color).unwrap_or(c.solid);
                let bg=Color::parse(&a.background).unwrap_or(c.solid);
                l.ui.p.fill(r,14.,if active{c.accent.mix(c.card,0.87)}else{c.card});
                if active{l.ui.p.stroke(r.inset(0.8,0.8),13.,1.5,c.accent);}
                let mut inside=r.inset(8.,8.);
                if *saved{inside.cut_right(25.);}
                let preview=inside.cut_top(44.);
                let sky=accent.mix(panel,0.35);
                let strip_color=sky.mix(bg,a.opacity as f32/100.);
                l.ui.p.fill_gradient(preview,9.,&[(0.,sky),(0.52,sky.mix(bg,0.38)),(1.,bg)],true);
                let bar=rect(preview.x,preview.bottom()-32.,preview.w,32.);
                l.ui.p.fill_gradient(bar,8.,&[(0.,strip_color.alpha(if a.fade{0.}else{0.92})),(1.,strip_color)],false);
                if a.frost>0{
                    for j in 0..58{
                        let x=bar.x+4.+(j*47%101)as f32/101.*(bar.w-8.);
                        let y=bar.y+4.+(j*71%97)as f32/97.*24.;
                        l.ui.p.circle(x,y,0.75,Color::WHITE.alpha(a.frost as f32/260.));
                    }
                }
                let dock=bar.center((bar.w*0.79).min(134.),18.);
                let mut icons=dock;
                let time=icons.cut_left(dock.w*0.34);
                icons.cut_left(4.);
                l.ui.p.fill(time,9.,panel);
                l.ui.p.fill(icons,9.,panel);
                l.ui.p.fill(time.center(time.w*0.54,3.),1.5,accent);
                for icon in icons.inset(5.,2.).columns(4,2.){
                    l.ui.p.circle(icon.cx(),icon.cy(),(icon.w*0.42).min(4.),accent);
                }
                inside.cut_top(4.);
                let mut heading=inside.cut_top(21.);
                if active{l.ui.p.icon(g::CHECK,heading.cut_right(17.),12.,c.accent);}
                l.ui.text(name,heading,13.,600,c.text);
                let mut action=r;
                if *saved{
                    let key=name.to_string();
                    let del=action.cut_right(30.).center(28.,28.);
                    l.ui.icon_button(del,g::CLOSE,tr("Delete"),Act::Set(Rc::new(move|c|{c.saved_themes.remove(&key);}))).detail=name.to_string();
                }
                l.ui.text(desc,inside,11.5,400,c.dim);
                let spot=l.ui.spot(action,tr("Apply"),14.,Act::ApplyAppearance(Rc::new(a.clone())));
                spot.role=Role::Radio(active);
                spot.detail=format!("{name} · {desc}");
                spot.tip=Some(format!("{name} · {desc}"));
            }
        }
        let w=l.control_width(290.);
        let title=tr("Save current theme");
        let name=tr("Theme name");
        // "Theme name" is the embedded field label, not a second row.
        if l.matches(title,name) {
            if let Some((_,q))=l.matched_setting_card(title,"",w){
                let mut r=rect(q.right()-w,q.cy()-17.,w,34.);
                let save=r.cut_right((l.ui.p.measure(tr("Save"),13.,600)+24.).min(w*0.52));
                r.cut_right(6.);
                l.ui.field(r,Field::ThemeName,name,None,13.);
                l.ui.button(save,None,tr("Save"),Kind::Normal,Act::SaveTheme);
            }
        }
    }
    l.button(tr("Reset appearance"),tr("Keep your saved themes and layout"),tr("Reset"),Act::ApplyAppearance(Rc::new(Appearance::default())));
}

fn idle_label(mode:IdlePill)->&'static str{
    match mode{
        IdlePill::Legacy=>tr("Greeting + year progress"),IdlePill::Greeting=>tr("Greeting"),
        IdlePill::Date=>tr("Date"),IdlePill::Weather=>tr("Weather"),IdlePill::Words=>tr("Custom text"),
        IdlePill::Dot=>tr("Only a dot"),IdlePill::Blank=>tr("Blank (keep space)"),
    }
}
fn idle_pill(l:&mut List){
    let mode=l.ui.st.cfg.bar.idle_pill;
    let choice=SettingsChoice::IdlePill;
    let open=l.ui.st.settings_choice==Some(choice);
    let title=tr("Idle pill");let help=tr("Only when there is no music, timer, reminder or other activity");
    l.button(title,help,&format!("{}  {}",idle_label(mode),if open{"⌃"}else{"⌄"}),Act::SettingsChoice(choice));
    if open&&l.matches(title,help){
        for &candidate in IdlePill::ALL{
            let r=l.a.cut_top(34.).inset(16.,2.);
            if !l.dry{
                let selected=candidate==mode;
                let s=l.ui.button(r,None,idle_label(candidate),if selected{Kind::Primary}else{Kind::Normal},Act::Set(Rc::new(move|c|c.bar.idle_pill=candidate)));
                s.role=Role::Radio(selected);s.detail=title.into();
            }
        }
    }
    if mode==IdlePill::Words{l.field(tr("Custom idle text"),tr("Up to 64 characters; empty uses greeting"),Field::IdlePillText,tr("Enter a short line"));}
}

fn secondary_calendar(l:&mut List){
    let mode=l.ui.st.cfg.general.secondary_calendar;
    let choice=SettingsChoice::SecondaryCalendar;let open=l.ui.st.settings_choice==Some(choice);
    let title=tr("Secondary calendar");let help=tr("Civil day labels, 1950–2050; events stay Gregorian");
    let label=super::home::secondary_calendar_name;
    // Full-width expanded choices avoid truncating long translated names
    // (particularly the exact Umm al-Qura variant) on compact displays.
    l.button(title,help,&format!("{}  {}",label(mode),if open{"⌃"}else{"⌄"}),Act::SettingsChoice(choice));
    if open&&l.matches(title,help){
        for candidate in [SecondaryCalendar::Off,SecondaryCalendar::Persian,SecondaryCalendar::Islamic,SecondaryCalendar::Hebrew]{
            let r=l.a.cut_top(34.0).inset(16.0,2.0);
            if !l.dry{
                let selected=candidate==mode;
                let s=l.ui.button(r,None,label(candidate),if selected{Kind::Primary}else{Kind::Normal},Act::Set(Rc::new(move|c|c.general.secondary_calendar=candidate)));
                s.role=Role::Radio(selected);s.detail=title.into();
            }
        }
    }
    if !mode.is_default(){
        l.toggle(tr("Show secondary months"),tr("Standalone Calendar only. Event dates and week view stay Gregorian."),
            l.ui.st.cfg.general.secondary_calendar_month,|c|c.general.secondary_calendar_month^=true);
    }
}

fn date_format(l: &mut List) {
    let label = |mode: DateShows| match mode {
        DateShows::Day => tr("Weekday + day"),
        DateShows::Windows => tr("Windows date"),
        DateShows::Full => tr("Weekday + date"),
        DateShows::Off => tr("Hide date"),
    };
    let title = tr("Date format");
    let help = tr("Only next to the bar clock");
    let mode = l.ui.st.cfg.general.status_date;
    let choice = SettingsChoice::StatusDate;
    let open = l.ui.st.settings_choice == Some(choice);
    // Expand into full-width rows rather than four narrow segments: the
    // longer translated formats stay reachable on compact Settings screens.
    let caption = format!("{}  {}", label(mode), if open { "⌃" } else { "⌄" });
    l.button(title, help, &caption, Act::SettingsChoice(choice));
    if open && l.matches(title, help) {
        for &candidate in DateShows::ALL {
            let r = l.a.cut_top(34.0).inset(16.0, 2.0);
            if !l.dry {
                let act = Act::Set(Rc::new(move |c| c.general.status_date = candidate));
                let selected = candidate == mode;
                let s = l.ui.button(r, None, label(candidate), if selected { Kind::Primary } else { Kind::Normal }, act);
                s.role = Role::Radio(selected);
                s.detail = title.into();
            }
        }
    }
}

fn language_choices() -> Vec<(Lang, &'static str)> {
    std::iter::once((Lang::Auto, tr("Automatic")))
        .chain(smooth_core::i18n::locales().iter().map(|locale| (locale.lang, locale.name())))
        .collect()
}
fn language(l: &mut List) {
    let selected = l.ui.st.cfg.general.language;
    let choice = SettingsChoice::Language;
    let open = l.ui.st.settings_choice == Some(choice);
    let options = language_choices();
    let title = tr("Language");
    let label = options.iter().find(|(k, _)| *k == selected).map(|(_, label)| *label).unwrap_or(tr("Automatic"));
    let width = l.control_width(155.0_f32.min(if l.a.w < 400.0 { l.a.w } else { l.a.w * 0.5 }));
    if let Some(q) = l.row(title, "", width) {
        let r = rect(q.right() - width, q.cy() - 17.0, width, 34.0);
        let text = format!("{label}  {}", if open { "\u{2303}" } else { "\u{2304}" });
        l.ui.button(r, None, &text, Kind::Normal, Act::SettingsChoice(choice)).detail = title.into();
    }
    if open && l.matches(title,"") {
        for (k, label) in options {
            let q = l.a.cut_top(34.0).inset(16.0, 2.0);
            if !l.dry {
                let r = rect(q.right() - width, q.y, width, q.h);
                l.ui.button(r, None, label, if k == selected { Kind::Primary } else { Kind::Normal }, Act::SettingsLanguage(k)).role = Role::Radio(k == selected);
            }
        }
    }
}

fn hue_ring(ui: &Ui, at: (f32, f32), radius: f32, width: f32) {
    let edge = radius + width;
    if !ui.p.sees(rect(at.0 - edge, at.1 - edge, 2.0 * edge, 2.0 * edge)) {
        return;
    }
    let segments = if radius < 20.0 { 8 } else { 48 };
    for i in 0..segments {
        let from = i as f32 / segments as f32;
        let to = (i as f32 + 1.12) / segments as f32;
        ui.p.arc(at.0, at.1, radius, width, from, to, Color::from_hsl(from * 360.0, 0.9, 0.54));
    }
}

fn colour(l: &mut List, title: &str, sub: &str, k: ColourSetting) {
    let st = l.ui.st;
    let current = k.stored(&st.cfg);
    let col = k.color(st);
    let choice = SettingsChoice::Colour(k);
    let open = st.settings_choice == Some(choice);
    let exact_title = tr("Exact colour");
    let exact_help = tr("Hex colour or leave blank for automatic");
    // Match the glass picker when its nested field matches, but keep the
    // normal picker button and do not open it implicitly during search.
    let matched = l.matches(title,sub)
        || k==ColourSetting::Glass && l.matches(exact_title,exact_help);
    if !matched { return; }
    let width = l.control_width(140.0_f32.min(if l.a.w < 400.0 { l.a.w } else { l.a.w * 0.47 }));
    if let Some((_,q)) = l.matched_setting_card(title, sub, width) {
        let mut r = rect(q.right() - width, q.cy() - 17.0, width, 34.0);
        let all = r;
        l.ui.p.fill(r, 12.0, l.ui.c.track);
        let wheel = r.cut_left(32.0);
        hue_ring(l.ui, wheel.center_point(), 8.8, 3.2);
        l.ui.p.circle(wheel.cx(), wheel.cy(), 4.5, col);
        l.ui.text(if current.is_empty() { tr("Automatic") } else { current }, r, 12.5, 600, l.ui.c.text);
        l.ui.spot(all, &format!("{title}: {}", tr("choose colour")), 12.0, Act::SettingsChoice(choice));
    }
    if !open {
        return;
    }
    let choices = ["", "#000000", "#ffffff", "#141925", "#e8eaf3", "#7aa2f7", "#a78bfa", "#f472b6", "#fb923c", "#4ade80", "#2dd4bf"];
    let swatches = l.a.cut_top(38.0).inset(4.0, 2.0);
    let mut editor=l.a.cut_top(150.0).inset(8.0,3.0);
    let diameter=(editor.w*0.39).clamp(54.0,126.0);
    let wheel=editor.cut_left(diameter).center(diameter,diameter);
    editor.cut_left(14.0);
    let radius=diameter*0.42;
    let (h, sat, light) = k.channels(st);
    if !l.dry {
        for (hex, r) in choices.into_iter().zip(swatches.columns(choices.len(), 3.0)) {
            let c = Color::parse(hex).unwrap_or_else(|| k.automatic(st));
            let radius = (r.w * 0.5 - 2.0).clamp(3.0, 11.0);
            l.ui.p.circle(r.cx(), r.cy(), radius, c);
            if hex == current {
                l.ui.p.ring(r.cx(), r.cy(), radius + 2.0, 1.5, 1.0, l.ui.c.text, l.ui.c.text);
            }
            let label = if hex.is_empty() { tr("Automatic") } else { hex };
            if hex.is_empty() {
                let text = if c.contrast(Color::BLACK) > c.contrast(Color::WHITE) { Color::BLACK } else { Color::WHITE };
                l.ui.center("A", r, 10.0, 700, text);
            }
            l.ui.spot(r, label, 10.0, Act::SettingsColour(k, hex.into())).role = Role::Radio(hex == current);
        }
        hue_ring(l.ui, wheel.center_point(), radius, diameter*0.096);
        let (sin, cos) = (h.to_radians()).sin_cos();
        let (x, y) = (wheel.cx() + sin * radius, wheel.cy() - cos * radius);
        l.ui.p.ring(x, y, 7.0, 2.0, 1.0, Color::WHITE, Color::BLACK);
        l.ui.p.circle(wheel.cx(), wheel.cy(), diameter*0.245, col);
        let spot = l.ui.spot(wheel, tr("Choose hue on the colour wheel"), 0.0, Act::SettingsHue(k));
        spot.glow = None;
    }
    if !l.dry{
        for (index,(label,value,shown)) in [
            (tr("Hue"),h/360.0,format!("{h:.0}°")),
            (tr("Saturation"),sat,format!("{:.0}%",sat*100.0)),
            (tr("Lightness"),light,format!("{:.0}%",light*100.0)),
        ].into_iter().enumerate(){
            let mut row=editor.cut_top(48.0);
            let mut label_area=row.cut_top(21.0);
            l.ui.right(&shown,label_area.cut_right(42.0),11.5,600,l.ui.c.dim);
            l.ui.text(label,label_area,12.0,500,l.ui.c.text);
            l.ui.slider(row.cut_top(19.0),value,None,label,Slide::Colour(k,index));
            if let Some(spot)=l.ui.out.spots.last_mut(){spot.detail=shown;}
        }
    }
    if k == ColourSetting::Glass {
        l.field(exact_title, exact_help, Field::Background, "#152033");
    }
}
fn short_url(u: &str) -> String {
    let host = u.split("//").nth(1).unwrap_or(u).split('/').next().unwrap_or(u);
    format!("{host}/…")
}

#[cfg(test)]
mod tests {
    use super::*;
    use smooth_compose::Gfx;
    use smooth_platform::util::SystemLook;
    use windows::Win32::System::WinRT::*;

    #[test]
    fn workspace_suggestion_action_requires_exact_observed_full_topology_and_manual_override(){
        use smooth_core::workspace_suggestions::{Action,Binding,Display,Observation,Preview};
        let mut st=State::new(Config::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
        st.cfg.repair();st.cfg.bar.edge=Edge::Top;st.cfg.save_workspace("Docked".into());st.cfg.bar.edge=Edge::Bottom;
        let full=|epoch|Observation::new(epoch,vec![(1,Display{name:"fixture1".into(),primary:true,x:0,y:0,w:1920,h:1080,scale_bits:1f32.to_bits()}),
            (2,Display{name:"fixture2".into(),primary:false,x:1920,y:0,w:2560,h:1440,scale_bits:1.25f32.to_bits()})]).unwrap();
        // The visible bar profile map intentionally has just one monitor.
        st.display_profiles.replace(vec![(1,"fixture1".into())]);st.observe_workspace_topology(Some(full(0)));
        assert!(!st.cfg.workspace_suggestions.enabled);
        st.cfg.workspace_suggestions.enabled=true;st.settings_choice=Some(SettingsChoice::WorkspaceSuggestions);
        let bind=Binding::new(&st.cfg,st.workspace_observation.as_ref().unwrap(),"Docked",st.workspace_suggestion_revision,&smooth_platform::util::sha256).unwrap();
        assert!(workspace_suggestion_action_current(&st,&Act::WorkspaceSuggestion(Action::Bind(bind.clone()))));
        assert!(bind.apply_proven(&mut st.cfg));st.retire_workspace_suggestion_edits();
        let preview=Preview::new(&st.cfg,st.workspace_observation.as_ref().unwrap(),st.workspace_suggestion_revision,&smooth_platform::util::sha256).unwrap();
        let action=Act::WorkspaceSuggestion(Action::Apply(preview));assert!(workspace_suggestion_action_current(&st,&action));
        st.dismiss_current_workspace_suggestion();assert!(!workspace_suggestion_action_current(&st,&action));
        let dismissed=st.workspace_suggestion_dismissed.clone();assert!(dismissed.is_some());
        st.observe_workspace_topology(None);assert!(st.workspace_suggestion_dismissed==dismissed);
        st.observe_workspace_topology(Some(full(0)));assert!(st.workspace_suggestion_dismissed==dismissed);
        let plan=Preview::new(&st.cfg,st.workspace_observation.as_ref().unwrap(),st.workspace_suggestion_revision,&smooth_platform::util::sha256).unwrap();
        assert!(!workspace_suggestion_action_current(&st,&Act::WorkspaceSuggestion(Action::Apply(plan))));
        st.observe_workspace_topology(Some(full(1)));assert!(st.workspace_suggestion_dismissed.is_none());let plan=Preview::new(&st.cfg,st.workspace_observation.as_ref().unwrap(),st.workspace_suggestion_revision,&smooth_platform::util::sha256).unwrap();
        let action=Act::WorkspaceSuggestion(Action::Apply(plan));assert!(workspace_suggestion_action_current(&st,&action));
        st.display_profiles.invalidate();assert!(!workspace_suggestion_action_current(&st,&action));
    }
    #[test]
    #[ignore="Windows native offscreen timer preset editing controls"]
    fn timer_preset_editor_keeps_all_controls_reachable_in_settings_search()->windows::core::Result<()>{
        if crate::isolated_graphics_test(concat!(module_path!(),"::timer_preset_editor_keeps_all_controls_reachable_in_settings_search")){return Ok(());}
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>()as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=Gfx::new()?;
        let ctx=Ctx{apps:0,monitor:1,w:416.,h:330.};
        for lang in [Lang::En,Lang::Ru,Lang::Pl]{
            smooth_core::i18n::set_language(lang);
            let mut st=State::new(Config::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:lang});
            st.settings_choice=Some(SettingsChoice::TimerPresets);
            st.drafts.insert(Field::SettingsSearch,smooth_core::edit::TextBox::new(tr("Timer presets")));
            for count in [0u16,3,16]{
                st.cfg.home.timer_presets=(1..=count).collect();
                gfx.offscreen(416,330,1.,|p|{
                    let mut ui=Ui::new(p,&st,ctx);draw(&mut ui,Page::Home);
                    let (area,total)=ui.out.body.expect("scrollable timer preset controls");
                    p.inner(rect(0.,0.,area.w,total),|p|{
                        let mut ui=Ui::new(p,&st,ctx);body(&mut ui,Page::Home);
                        let edits:Vec<_>=ui.out.spots.iter().filter(|s|matches!(&s.act,Act::TimerPresetEdit(_))).collect();
                        assert_eq!(edits.len(),usize::from(count)+1); // every removal and restore default
                        for s in edits{assert!(crate::ui::action_available(&st,&s.act)&&s.r.h>0.&&s.r.w>0.&&s.r.bottom()<=total+0.1);}
                        assert_eq!(ui.out.spots.iter().any(|s|matches!(s.act,Act::Field(Field::TimerPresetMinutes))),count<16);
                        assert!(!ui.out.spots.iter().any(|s|matches!(s.act,Act::TimerPreset(_)|Act::OpenTimerPresets(_))));
                    });
                })?;
                assert!(st.timer.is_none());
            }
        }
        smooth_core::i18n::set_language(Lang::En);Ok(())
    }

    #[test]
    #[ignore="Windows offscreen idle pill choices in compact Settings"]
    fn idle_pill_choices_are_all_reachable_with_one_selected()->windows::core::Result<()>{
        if crate::isolated_graphics_test(concat!(module_path!(),"::idle_pill_choices_are_all_reachable_with_one_selected")){return Ok(());}
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>()as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=Gfx::new()?;
        for lang in [Lang::En,Lang::Ru,Lang::Pl]{
            smooth_core::i18n::set_language(lang);
            let mut st=State::new(Config::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:lang});
            st.cfg.bar.idle_pill=IdlePill::Words;st.settings_choice=Some(SettingsChoice::IdlePill);
            st.drafts.insert(Field::IdlePillText,smooth_core::edit::TextBox::new("Synthetic words"));
            let ctx=Ctx{apps:0,monitor:1,w:416.,h:330.};
            gfx.offscreen(416,330,1.,|p|{
                let mut ui=Ui::new(p,&st,ctx);draw(&mut ui,Page::Bar);
                let (area,total)=ui.out.body.expect("scrollable idle choices");assert!(total>area.h);
                p.inner(rect(0.,0.,area.w,total),|p|{
                    let mut ui=Ui::new(p,&st,ctx);body(&mut ui,Page::Bar);
                    let options:Vec<_>=ui.out.spots.iter().filter(|s|s.detail==tr("Idle pill")&&matches!(s.role,Role::Radio(_))).collect();
                    assert_eq!(options.len(),IdlePill::ALL.len());
                    assert_eq!(options.iter().filter(|s|s.role==Role::Radio(true)).count(),1);
                    for &mode in IdlePill::ALL{assert!(options.iter().any(|s|s.label==idle_label(mode)&&s.role==Role::Radio(mode==IdlePill::Words)));}
                    assert!(options.iter().all(|s|s.r.w>0.&&s.r.h>0.&&s.r.y>=0.&&s.r.bottom()<=total+0.1));
                    assert!(ui.out.spots.iter().any(|s|matches!(s.act,Act::Field(Field::IdlePillText))&&s.r.bottom()<=total+0.1));
                });
            })?;
        }
        smooth_core::i18n::set_language(Lang::En);Ok(())
    }

    #[test]
    #[ignore="Windows synthetic off-screen profile suggestion editor"]
    fn workspace_suggestion_editor_stays_off_and_renders_exact_explicit_actions()->windows::core::Result<()> {
        if crate::isolated_graphics_test(concat!(module_path!(),"::workspace_suggestion_editor_stays_off_and_renders_exact_explicit_actions")){return Ok(());}
        use smooth_core::workspace_suggestions::{Action,Binding,Display,Observation};
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>()as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=Gfx::new()?;
        for language in [Lang::En,Lang::Ru,Lang::Pl]{
            smooth_core::i18n::set_language(language);
            let mut st=State::new(Config::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language});
            st.cfg.repair();st.cfg.bar.edge=Edge::Top;st.cfg.save_workspace("Docked".into());st.cfg.bar.edge=Edge::Bottom;
            st.display_profiles.replace(vec![(1,"fixture1".into())]);
            let obs=Observation::new(0,vec![(1,Display{name:"fixture1".into(),primary:true,x:0,y:0,w:1920,h:1080,scale_bits:1f32.to_bits()})]).unwrap();
            st.observe_workspace_topology(Some(obs.clone()));st.settings_choice=Some(SettingsChoice::WorkspaceSuggestions);
            for width in [340u32,440,612]{
                gfx.offscreen(width,1600,1.0,|p|{
                    let mut ui=Ui::new(p,&st,Ctx{apps:0,monitor:1,w:960.,h:720.});let a=ui.p.area();
                    workspace_suggestions(&mut List{ui:&mut ui,a,query:String::new(),dry:false,heading:None,section:""});
                    assert!(ui.out.spots.iter().any(|s|matches!(s.act,Act::WorkspaceSuggestion(Action::Toggle{before:false,..}))));
                    assert!(!ui.out.spots.iter().any(|s|matches!(s.act,Act::WorkspaceSuggestion(Action::Bind(_)|Action::Apply(_)|Action::Dismiss(_)))));
                })?;
            }
            st.cfg.workspace_suggestions.enabled=true;let bind=Binding::new(&st.cfg,&obs,"Docked",st.workspace_suggestion_revision,&smooth_platform::util::sha256).unwrap();
            assert!(bind.apply_proven(&mut st.cfg));st.retire_workspace_suggestion_edits();let saved=st.cfg.clone();
            for width in [340u32,440,612]{
                gfx.offscreen(width,1600,1.0,|p|{
                    let mut ui=Ui::new(p,&st,Ctx{apps:0,monitor:1,w:960.,h:720.});let a=ui.p.area();
                    workspace_suggestions(&mut List{ui:&mut ui,a,query:String::new(),dry:false,heading:None,section:""});
                    assert!(ui.out.spots.iter().any(|s|matches!(s.act,Act::WorkspaceSuggestion(Action::Toggle{before:true,..}))));
                    assert!(ui.out.spots.iter().any(|s|matches!(s.act,Act::WorkspaceSuggestion(Action::Apply(_)))&&workspace_suggestion_action_current(&st,&s.act)));
                    assert!(ui.out.spots.iter().any(|s|matches!(s.act,Act::WorkspaceSuggestion(Action::Dismiss(_)))));
                    assert!(ui.out.spots.iter().all(|s|s.r.x>=0.0&&s.r.w>0.0&&s.r.right()<=width as f32+0.1));
                })?;assert_eq!(st.cfg,saved);
            }
        }
        smooth_core::i18n::set_language(Lang::En);Ok(())
    }

    #[test]
    fn panel_merge_editor_rejects_stale_selection_aba_and_hides_saved_keys(){
        use smooth_core::panel_merge::{Selection,Merge};
        let mut st=State::new(Config::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
        let a=st.cfg.bar.place_tray_icon("path:C:/PRIVATE/source.exe:1".into(),None,None).unwrap();
        st.cfg.bar.place_tray_icon("control:clock".into(),Some(a),None).unwrap();
        let b=st.cfg.bar.place_tray_icon("guid:PRIVATE-destination".into(),None,None).unwrap();
        let c=st.cfg.bar.place_tray_icon("legacy:inactive".into(),None,None).unwrap();
        assert!(!panel_merge_summary(&st,a).contains("PRIVATE"));
        assert!(!panel_merge_summary(&st,b).contains("guid:"));
        let source=Selection::bind(&st.cfg.bar,a,st.panel_merge_preview_revision).unwrap();
        assert!(!panel_merge_action_current(&st,&Act::PanelMergeSelect(source)));
        st.settings_choice=Some(SettingsChoice::MergeTrayPanels);st.select_panel_merge_source(a);
        let source=st.panel_merge_source.clone().unwrap();
        let old=Merge::preview(&st.cfg.bar,&source,b,st.panel_merge_preview_revision).unwrap();
        let act=Act::PanelMerge(old.clone());assert!(panel_merge_action_current(&st,&act));
        st.cfg.bar.locked=true;assert!(panel_merge_action_current(&st,&act),"lock must not disable explicit keyboard merge");
        st.select_panel_merge_source(c);st.select_panel_merge_source(a);
        assert!(!panel_merge_action_current(&st,&act),"source selection ABA retires the rendered action");
        let plan=Merge::preview(&st.cfg.bar,st.panel_merge_source.as_ref().unwrap(),b,st.panel_merge_preview_revision).unwrap();
        let next=Act::PanelMerge(plan.clone());
        assert_ne!(crate::search_identity::activation_key(&act,None),crate::search_identity::activation_key(&next,None));
        assert!(crate::ui::action_available(&st,&next));
        let draft=plan.apply(&mut st.cfg.bar,st.panel_merge_preview_revision).unwrap();
        st.retire_panel_merge();
        let undo=draft.finish(&st.cfg.bar,st.panel_merge_revision).unwrap();st.panel_merge_undo=Some(undo.clone());
        let rollback=Act::PanelMergeUndo(undo);
        assert!(panel_merge_action_current(&st,&rollback));
        st.select_panel_merge_source(c);assert!(panel_merge_action_current(&st,&rollback),"choosing another source does not overwrite the inverse");
        st.settings_choice=None;assert!(!panel_merge_action_current(&st,&rollback));
        st.settings_choice=Some(SettingsChoice::MergeTrayPanels);st.retire_panel_merge();
        assert!(!panel_merge_action_current(&st,&rollback));
    }

    #[test]
    #[ignore="Windows synthetic off-screen local panel merge editor"]
    fn panel_merge_preview_and_undo_have_exact_localized_controls()->windows::core::Result<()>{
        if crate::isolated_graphics_test(concat!(module_path!(),"::panel_merge_preview_and_undo_have_exact_localized_controls")){return Ok(());}
        use smooth_core::panel_merge::Merge;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>() as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=Gfx::new()?;
        for language in [Lang::En,Lang::Ru,Lang::Pl]{
            smooth_core::i18n::set_language(language);
            let mut st=State::new(Config::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language});
            let a=st.cfg.bar.place_tray_icon("control:clock".into(),None,None).unwrap();
            let b=st.cfg.bar.place_tray_icon("path:C:/PRIVATE/test.exe:1".into(),None,None).unwrap();
            let c=st.cfg.bar.place_tray_icon("guid:PRIVATE-other".into(),None,None).unwrap();
            st.cfg.bar.displays.insert("offline".into(),DisplayPanels{hidden:vec![Island::TrayGroup(c)],..Default::default()});
            st.settings_choice=Some(SettingsChoice::MergeTrayPanels);st.select_panel_merge_source(a);
            let plan=Merge::preview(&st.cfg.bar,st.panel_merge_source.as_ref().unwrap(),b,st.panel_merge_preview_revision).unwrap();
            for w in [300,410,612]{
                let before=st.cfg.clone();
                gfx.offscreen(w,1300,1.0,|p|{
                    let a=p.area();let mut ui=Ui::new(p,&st,Ctx{apps:0,monitor:1,w:960.,h:720.});
                    panel_merge(&mut List{heading:None,ui:&mut ui,a,dry:false,query:String::new(),section:""});
                    let merges:Vec<_>=ui.out.spots.iter().filter(|s|matches!(s.act,Act::PanelMerge(_))).collect();
                    assert_eq!(merges.len(),1);
                    assert!(matches!(&merges[0].act,Act::PanelMerge(current) if current==&plan));
                    assert_eq!(merges[0].role,Role::Button);
                    assert!(ui.out.spots.iter().any(|s|matches!(&s.act,Act::PanelMergeSelect(source) if source==plan.source())&&s.role==Role::Radio(true)));
                    assert!(ui.out.spots.iter().all(|s|s.r.w>0.0&&s.r.x>=0.0&&s.r.right()<=w as f32+0.1&&!s.detail.contains("PRIVATE")));
                })?;
                assert_eq!(st.cfg,before,"preview never changes configuration");
            }
            let draft=plan.apply(&mut st.cfg.bar,st.panel_merge_preview_revision).unwrap();
            st.retire_panel_merge();st.panel_merge_undo=draft.finish(&st.cfg.bar,st.panel_merge_revision);
            gfx.offscreen(410,1300,1.0,|p|{
                let a=p.area();let mut ui=Ui::new(p,&st,Ctx{apps:0,monitor:1,w:960.,h:720.});
                panel_merge(&mut List{heading:None,ui:&mut ui,a,dry:false,query:String::new(),section:""});
                assert!(ui.out.spots.iter().any(|s|matches!(&s.act,Act::PanelMergeUndo(undo) if st.panel_merge_undo.as_ref()==Some(undo))&&s.role==Role::Button));
                assert!(!ui.out.spots.iter().any(|s|matches!(s.act,Act::PanelMerge(_))));
            })?;
        }
        smooth_core::i18n::set_language(Lang::En);Ok(())
    }

    #[test]
    fn theme_share_requires_the_exact_preview_and_undo_snapshot() {
        use smooth_core::{palette_code::{ThemeShare,Transfer},edit::{TextBox,Preedit}};
        let mut st=State::new(Config::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
        let mut from=Config::default();
        Appearance::preset(10).apply(&mut from);
        let first=ThemeShare::capture(&from,true);
        Appearance::preset(13).apply(&mut from);
        let second=ThemeShare::capture(&from,true);
        let preview=|st:&State,code:ThemeShare|Transfer::new(&st.cfg,code,st.theme_share_revisions.get(true));
        let apply=Act::ApplyPalette(preview(&st,first.clone()));
        assert!(!theme_share_action_current(&st,&apply));
        st.settings_choice=Some(SettingsChoice::PaletteShare);
        st.drafts.insert(Field::PaletteCode,TextBox::new(&first.encode()));
        assert!(theme_share_action_current(&st,&apply));
        assert!(crate::ui::action_available(&st,&apply));
        st.drafts.get_mut(&Field::PaletteCode).unwrap().preedit=Some(Preedit{text:"unfinished".into(),cursor:1});
        assert!(!theme_share_action_current(&st,&apply));
        st.drafts.insert(Field::PaletteCode,TextBox::new(&second.encode()));
        let later=Act::ApplyPalette(preview(&st,second.clone()));
        assert!(!theme_share_action_current(&st,&apply));
        assert!(theme_share_action_current(&st,&later));
        assert_ne!(crate::search_identity::activation_key(&apply,None),crate::search_identity::activation_key(&later,None));
        assert_ne!(crate::search_identity::activation_key(&Act::CopyTheme,None),crate::search_identity::activation_key(&Act::CopyPalette,None));
        // A pending Background field commit after clicking Apply changes the
        // current revision; the same text/preview can no longer invoke it.
        let previous=st.cfg.clone();
        st.cfg.look.background="#223344".into();
        st.theme_share_changed(&previous);
        assert!(!theme_share_action_current(&st,&later));
        let plan=preview(&st,second.clone());
        let previous=st.cfg.clone();
        assert!(plan.apply(&mut st.cfg,st.theme_share_revisions.get(true)));
        st.theme_share_changed(&previous);
        let undo=plan.inverse(&st.cfg,st.theme_share_revisions.get(true)).unwrap();
        st.previous_palette=Some(undo.clone());
        let action=Act::UndoPalette(undo);
        assert!(theme_share_action_current(&st,&action));
        let previous=st.cfg.clone();
        st.cfg.general.name="new unrelated name".into();
        st.theme_share_changed(&previous);
        assert!(theme_share_action_current(&st,&action));
        // Even a workspace switch that uses identical visual settings must
        // invalidate the old profile's undo and queued accessibility action.
        st.retire_theme_share();
        assert!(!theme_share_action_current(&st,&action));
        assert!(st.previous_palette.is_none());
        let preview=Act::ApplyPalette(preview(&st,second));
        assert!(theme_share_action_current(&st,&preview));
        st.settings_choice=None;
        assert!(!theme_share_action_current(&st,&preview));
    }

    #[test]
    #[ignore="Windows synthetic off-screen theme import previews"]
    fn theme_share_previews_both_formats_in_all_locales()->windows::core::Result<()> {
        if crate::isolated_graphics_test(concat!(module_path!(),"::theme_share_previews_both_formats_in_all_locales")){return Ok(());}
        use smooth_core::{palette_code::{ThemeShare,Transfer},edit::TextBox};
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=Gfx::new()?;
        for language in [Lang::En,Lang::Ru,Lang::Pl]{
            smooth_core::i18n::set_language(language);
            let mut st=State::new(Config::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language});
            st.settings_choice=Some(SettingsChoice::PaletteShare);
            let mut other=Config::default();Appearance::preset(5).apply(&mut other);
            let plan=Transfer::new(&other,ThemeShare::capture(&st.cfg,true),st.theme_share_revisions.get(true));
            st.previous_palette=plan.inverse(&st.cfg,st.theme_share_revisions.get(true));
            let original=st.cfg.clone();
            let mut from=Config::default();Appearance::preset(13).apply(&mut from);
            let ctx=Ctx{apps:0,monitor:0,w:640.,h:460.};
            for full in [false,true]{
                let code=ThemeShare::capture(&from,full);
                st.drafts.insert(Field::PaletteCode,TextBox::new(&code.encode()));
                for w in [340,410,612]{
                    gfx.offscreen(w,1900,1.0,|p|{
                        let mut ui=Ui::new(p,&st,ctx);
                        body(&mut ui,Page::Look);
                        let apply=ui.out.spots.iter().find(|s|matches!(&s.act,Act::ApplyPalette(v) if v.next()==&code && v.current(&st.cfg,st.theme_share_revisions.get(full)))).expect("exact apply");
                        assert!(apply.detail.contains(if full{tr("Theme preview")}else{tr("Palette preview")}));
                        if full{assert!(apply.detail.contains(tr("Frosting"))&&apply.detail.contains(tr("Edge fade")));}
                        assert!(ui.out.spots.iter().any(|s|matches!(s.act,Act::CopyTheme)));
                        assert!(ui.out.spots.iter().any(|s|matches!(&s.act,Act::UndoPalette(old) if Some(old)==st.previous_palette.as_ref())));
                        assert!(ui.out.spots.iter().all(|s|s.r.w>0.0&&s.r.x>=0.0&&s.r.right()<=w as f32+0.1));
                    })?;
                    assert_eq!(st.cfg,original,"preview is read-only");
                }
            }
        }
        smooth_core::i18n::set_language(Lang::En);Ok(())
    }

    #[test]
    fn keyboard_status_editor_never_selects_another_pin_or_detached_control(){
        use smooth_core::status_order::{Item,Step,Direction};
        let mut st=State::new(Config::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
        st.cfg.bar.battery_pins=["receiver:one","receiver:two"].into_iter().map(|id|BatteryPin{id:Some(id.into()),name:"Same name".into()}).collect();
        let (one,two)=(Item::Battery("receiver:one".into()),Item::Battery("receiver:two".into()));
        st.cfg.bar.place_tray_icon("control:weather".into(),None,None);
        st.display_profiles.replace(vec![(1,"first".into()),(2,"second".into())]);
        st.cfg.bar.displays.insert("second".into(),DisplayPanels{status_order:Some(st.cfg.bar.status_order.clone()),..Default::default()});
        let target=st.display_profiles.status_target(&st.cfg.bar,2).unwrap();
        let rows=status_order_items(&st,2);
        assert!(!rows.contains(&Item::Weather)&&!rows.contains(&Item::Network));
        assert_ne!(status_order_name(&st,&one),status_order_name(&st,&two));
        assert!(!status_order_action_current(&st,&Act::StatusSelect(target.clone(),one.clone())));
        st.settings_choice=Some(SettingsChoice::StatusOrder);st.status_selected=Some(one.clone());
        let step=Step::new(&rows,&one,Direction::Later).unwrap();
        assert!(status_order_action_current(&st,&Act::StatusMove(target.clone(),step.clone())));
        st.cfg.bar.locked=true;
        assert!(status_order_action_current(&st,&Act::StatusMove(target.clone(),step.clone())),"lock must not disable explicit keyboard reordering");
        st.status_selected=Some(two.clone());assert!(!status_order_action_current(&st,&Act::StatusMove(target.clone(),step.clone())));
        st.status_selected=Some(one.clone());
        let d=st.cfg.bar.default_status_order();
        let mut order=target.previous().clone();assert!(order.apply_step(&d,&rows,&step));
        assert!(target.clone().apply_proven(&mut st.cfg.bar,order));
        assert!(!status_order_action_current(&st,&Act::StatusMove(target,step)));
        assert!(!status_order_items(&st,2).contains(&Item::Weather));
        assert_eq!(status_order_items(&st,1),rows,"shared display untouched");
    }
    #[test]
    fn notes_status_editor_binds_the_exact_neighbor_and_excludes_hidden_or_detached(){
        use smooth_core::status_order::{Item::Notes,Step,Direction};
        let mut st=State::new(Config::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
        st.display_profiles.replace(vec![(1,"first".into())]);
        st.settings_choice=Some(SettingsChoice::StatusOrder);
        st.status_selected=Some(Notes);
        let target=st.display_profiles.status_target(&st.cfg.bar,1).unwrap();
        let rows=status_order_items(&st,1);
        assert_eq!(rows.first(),Some(&Notes));
        assert_eq!(status_order_name(&st,&Notes),tr("Notes"));
        let step=Step::new(&rows,&Notes,Direction::Later).unwrap();
        let action=Act::StatusMove(target,step);
        assert!(status_order_action_current(&st,&action));
        st.cfg.bar.hidden_controls.push("control:notes".into());
        assert!(!status_order_items(&st,1).contains(&Notes));
        assert!(!status_order_action_current(&st,&action));
        st.cfg.bar.hidden_controls.retain(|k|k!="control:notes");
        st.cfg.bar.place_tray_icon("control:notes".into(),None,None);
        assert!(!status_order_items(&st,1).contains(&Notes));
        assert!(!status_order_action_current(&st,&action));
    }

    #[test]
    #[ignore="Windows synthetic offscreen Status ordering controls"]
    fn keyboard_status_editor_renders_exact_localized_controls()->windows::core::Result<()> {
        if crate::isolated_graphics_test(concat!(module_path!(),"::keyboard_status_editor_renders_exact_localized_controls")){return Ok(());}
        use smooth_core::status_order::Item;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>()as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=Gfx::new()?;
        for lang in [Lang::En,Lang::Ru,Lang::Pl]{
            smooth_core::i18n::set_language(lang);
            let mut st=State::new(Config::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:lang});
            st.cfg.bar.battery_pins=["receiver:one","receiver:two"].into_iter().map(|id|BatteryPin{id:Some(id.into()),name:"Same name".into()}).collect();
            let one=Item::Battery("receiver:one".into());
            st.display_profiles.replace(vec![(1,"first".into())]);
            st.settings_choice=Some(SettingsChoice::StatusOrder);st.status_selected=Some(one.clone());
            for width in [260u32,440,612] {
                gfx.offscreen(width,1600,1.0,|p|{
                    let mut ui=Ui::new(p,&st,Ctx{apps:0,monitor:1,w:960.,h:720.});
                    let a=ui.p.area();let query=settings_search::query(tr("Status order"));
                    status_order(&mut List{ui:&mut ui,a,dry:false,query,heading:None,section:""});
                    let rows:Vec<_>=ui.out.spots.iter().filter(|s|matches!(s.act,Act::StatusSelect(..))).collect();
                    assert_eq!(rows.len(),status_order_items(&st,1).len());
                    assert_eq!(rows.iter().filter(|s|s.role==Role::Radio(true)).count(),1);
                    assert!(rows.iter().any(|s|matches!(&s.act,Act::StatusSelect(target,key) if target.monitor()==1&&key==&one)&&s.role==Role::Radio(true)));
                    assert_eq!(ui.out.spots.iter().filter(|s|matches!(s.act,Act::StatusMove(..))&&s.role==Role::Button).count(),2);
                    assert!(ui.out.spots.iter().all(|s|s.r.x>=0.0&&s.r.w>0.0&&s.r.right()<=width as f32+0.1));
                })?;
            }
        }
        smooth_core::i18n::set_language(Lang::En);Ok(())
    }
    #[test]
    fn compact_navigation_adapts_to_logical_width_and_height() {
        let normal = navigation(880.0, 620.0);
        assert!(!normal.compact);
        assert_eq!(normal.columns, 1);
        assert_eq!(normal.width, NAV);
        let low = navigation(616.0, 370.0);
        assert!(low.compact && low.columns >= 2 && low.width < NAV);
        let narrow = navigation(416.0, 620.0);
        assert!(narrow.compact && narrow.columns == 1 && narrow.width < 60.0);
        assert!(navigation(456.0, 180.0).columns >= 3);
    }

    #[test]
    #[ignore = "requires Windows native offscreen text rendering; run alone"]
    fn settings_search_reaches_embedded_theme_name_and_exact_glass_colour() -> windows::core::Result<()> {
        if crate::isolated_graphics_test(concat!(module_path!(), "::settings_search_reaches_embedded_theme_name_and_exact_glass_colour")) { return Ok(()); }
        unsafe { RoInitialize(RO_INIT_SINGLETHREADED)?; }
        let _queue = unsafe { CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })? };
        let gfx = Gfx::new()?;
        let glass=SettingsChoice::Colour(ColourSetting::Glass);
        for language in [Lang::En,Lang::Ru] {
            smooth_core::i18n::set_language(language);
            let mut st=State::new(Config::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language});
            let original=st.cfg.clone();
            for (w,h) in [(880,620),(416,290)] {
                let ctx=Ctx{apps:0,monitor:1,w:w as f32,h:h as f32};
                for (query,choice,theme,hex) in [
                    (tr("Theme name"),None,true,false),
                    (tr("Exact colour"),None,false,false),
                    (tr("Exact colour"),Some(glass),false,true),
                ] {
                    st.settings_choice=choice;
                    st.drafts.insert(Field::SettingsSearch,smooth_core::edit::TextBox::new(query));
                    gfx.offscreen(w,h,1.0,|p|{
                        let mut ui=Ui::new(p,&st,ctx);
                        draw(&mut ui,Page::General);
                        let (area,total)=ui.out.body.expect("settings scroll body");
                        p.inner(rect(0.,0.,area.w,total),|p|{
                            let mut ui=Ui::new(p,&st,ctx);
                            body(&mut ui,Page::General);
                            let spots=&ui.out.spots;
                            assert_eq!(spots.iter().filter(|s|matches!(s.act,Act::Field(Field::ThemeName))).count(),usize::from(theme),"{language:?} {w} {query}");
                            assert_eq!(spots.iter().filter(|s|matches!(s.act,Act::SaveTheme)).count(),usize::from(theme));
                            assert_eq!(spots.iter().filter(|s|matches!(s.act,Act::SettingsChoice(k) if k==glass)).count(),usize::from(!theme));
                            assert_eq!(spots.iter().filter(|s|matches!(s.act,Act::Field(Field::Background))).count(),usize::from(hex));
                        });
                    })?;
                }
            }
            assert_eq!(st.cfg,original);
        }
        smooth_core::i18n::set_language(Lang::En);
        Ok(())
    }

    #[test]
    #[ignore = "requires Windows native offscreen text rendering; run alone"]
    fn settings_sidebar_search_reaches_fork_controls_at_each_size() -> windows::core::Result<()> {
        if crate::isolated_graphics_test(concat!(module_path!(), "::settings_sidebar_search_reaches_fork_controls_at_each_size")) { return Ok(()); }
        unsafe { RoInitialize(RO_INIT_SINGLETHREADED)?; }
        let _queue = unsafe { CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })? };
        let gfx = Gfx::new()?;
        for language in [Lang::En, Lang::Ru, Lang::Pl] {
            smooth_core::i18n::set_language(language);
            let mut cfg = Config::default();
            cfg.bar.all_apps = false;
            cfg.search.recent = false;
            cfg.general.show_app_audio_routing = true;
            let mut st = State::new(cfg, SystemLook { dark: true, transparency: true, animations: false, h24: true, language });
            let baseline = st.cfg.clone();
            for (w, h) in [(880, 620), (680, 512), (416, 290)] {
                let (w_f, h_f) = (w as f32, h as f32);
                let ctx = Ctx { apps: 0, monitor: 1, w: w_f, h: h_f };
                let navigation = navigation(w_f, h_f);
                for (query, expected) in [
                    ("", None),
                    ("per-app audio", Some("Show per-app audio routing")),
                    ("second click", Some("Minimize on second click")),
                    ("all apps in start", Some("All apps in Start")),
                    ("show recent files", Some("Show recent files")),
                    ("size of start", Some("Size of Start")),
                    ("where start opens", Some("Where Start opens")),
                    ("secondary calendar", Some("Secondary calendar")),
                    ("lock bar layout", Some("Lock bar layout")),
                    ("qzxy_no_result_774", None),
                ] {
                    st.field = Some(Field::SettingsSearch);
                    st.drafts.insert(Field::SettingsSearch, smooth_core::edit::TextBox::new(query));
                    gfx.offscreen(w, h, 1.0, |p| {
                        let mut ui = Ui::new(p, &st, ctx);
                        draw(&mut ui, Page::General);
                        let spots = &ui.out.spots;
                        let mut fields = spots.iter().filter(|s| matches!(s.act, Act::Field(Field::SettingsSearch)));
                        let field = fields.next().expect("search still reachable");
                        assert!(fields.next().is_none());
                        assert_eq!(field.role, Role::Field);
                        assert_eq!(field.r.right() <= navigation.width, !navigation.compact);
                        assert!(ui.out.caret.is_some());
                        let pages: Vec<_> = spots.iter().filter(|s| matches!(s.act, Act::Open(What::Settings(_)))).collect();
                        assert_eq!(pages.len(), Page::ALL.len());
                        assert_eq!(pages.iter().filter(|s| s.role == Role::Radio(true)).count(), usize::from(query.is_empty()));
                        for page in pages {
                            let (a, b) = (page.r, field.r);
                            assert!(a.right() <= b.x || b.right() <= a.x || a.bottom() <= b.y || b.bottom() <= a.y);
                        }
                        let clears: Vec<_> = spots.iter().filter(|s| matches!(s.act, Act::ClearSettingsSearch)).collect();
                        assert_eq!(clears.len(), usize::from(!query.is_empty()));
                        if let Some(clear) = clears.first() { assert!(clear.r.x >= field.r.right()); }
                        let (area, total) = ui.out.body.expect("settings scroll body");
                        if !query.is_empty() && expected.is_none() {
                            assert!((total - 72.0).abs() < 1.0, "empty state occupies visible space: {total}");
                        }
                        if let Some(expected) = expected {
                            p.inner(rect(0.0, 0.0, area.w, total), |p| {
                                let mut ui = Ui::new(p, &st, ctx);
                                let mut l = List { ui: &mut ui, a: rect(0.0, 0.0, area.w, total), query: settings_search::query(query), dry: false, heading: None, section: "" };
                                rows(&mut l, Page::General);
                                assert!((l.a.y + 12.0 - total).abs() < 1.0, "measure and draw agree");
                                assert!(l.ui.out.spots.iter().any(|s| s.label == tr(expected)), "{language:?} {w} {expected}");
                                if expected=="Lock bar layout"{
                                    let row=l.ui.out.spots.iter().find(|s|s.label==tr(expected)).unwrap();
                                    assert_eq!(row.navigation_role(&st),Role::Toggle(false));
                                    let Act::Set(change)=&row.act else{panic!("expected one explicit setting action");};
                                    let mut cfg=baseline.clone();change(&mut cfg);change(&mut cfg);
                                    assert!(cfg.bar.locked);cfg.bar.locked=false;assert_eq!(cfg,baseline);
                                }
                            });
                        }
                    })?;
                }
            }
            assert_eq!(st.cfg, baseline);
        }
        smooth_core::i18n::set_language(Lang::En);
        Ok(())
    }

    #[test]
    #[ignore = "requires Windows native offscreen text rendering; run alone"]
    fn ui_polish_settings_all_pages_reachable_and_layout_measure_matches_paint() -> windows::core::Result<()> {
        if crate::isolated_graphics_test(concat!(module_path!(), "::ui_polish_settings_all_pages_reachable_and_layout_measure_matches_paint")) { return Ok(()); }
        unsafe { RoInitialize(RO_INIT_SINGLETHREADED)? };
        let _queue = unsafe { CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })? };
        let gfx = Gfx::new()?;
        for language in [Lang::En, Lang::Ru, Lang::Pl] {
            smooth_core::i18n::set_language(language);
            let mut st = State::new(Config::default(), SystemLook { dark: true, transparency: true, animations: false, h24: true, language });
            st.cfg.general.language = language;
            for (w, h) in [(960.0, 720.0), (640.0, 460.0), (440.0, 380.0), (480.0, 270.0)] {
                let ctx = Ctx { apps: 0, monitor: 2, w, h };
                let (pw, ph) = (W.min(w - 24.0), H.min(h - 90.0));
                for page in Page::ALL {
                    gfx.offscreen(pw as u32, ph as u32, 1.0, |p| {
                        let mut ui = Ui::new(p, &st, ctx);
                        draw(&mut ui, page);
                        let mut pages = std::collections::HashSet::new();
                        let mut spots = Vec::new();
                        for spot in &ui.out.spots {
                            if let Act::Open(What::Settings(x)) = &spot.act {
                                let r = spot.r;
                                assert!(r.w > 15.0 && r.h > 15.0, "{language:?} {w}x{h} {x:?} {r:?}");
                                assert!(r.x >= 0.0 && r.y >= 0.0 && r.right() <= pw && r.bottom() <= ph, "{x:?} {r:?}");
                                assert!(spots.iter().all(|b: &Rect| b.right() <= r.x || b.x >= r.right() || b.bottom() <= r.y || b.y >= r.bottom()));
                                spots.push(r);
                                pages.insert(format!("{x:?}"));
                                assert!(spot.tip.is_some());
                            }
                        }
                        assert_eq!(pages.len(), Page::ALL.len(), "{language:?} {w}x{h}");
                        let (area, total) = ui.out.body.expect("settings scroll body");
                        assert!(area.w > 0.0 && area.h > 0.0);
                        p.inner(rect(0.0, 0.0, area.w, total), |p| {
                            let mut ui = Ui::new(p, &st, ctx);
                            let mut list = List { heading: None, section: "", ui: &mut ui, a: rect(0.0, 0.0, area.w, total), dry: false, query: String::new() };
                            rows(&mut list, page);
                            assert!((list.a.y + 12.0 - total).abs() < 1.0, "measure/paint mismatch {language:?} {w}x{h} {page:?}");
                            for spot in &list.ui.out.spots {
                                let r = spot.r;
                                assert!(r.w > 0.0 && r.h > 0.0 && r.x >= -0.1 && r.right() <= area.w + 0.1 && r.y >= -0.1 && r.bottom() <= total + 0.1,
                                    "out-of-bounds setting {language:?} {w}x{h} {page:?}: {} {r:?} width={}", spot.label, area.w);
                            }
                        });
                    })?;
                }
            }
        }
        smooth_core::i18n::set_language(Lang::En);
        let long = "Ask for Windows permission only when needed; ordinary apps still launch normally";
        assert!(wrapped_height(&gfx.shared, long, 12.0, 165.0) > 18.0);
        Ok(())
    }

    #[test]
    #[ignore = "Windows native offscreen rendering; run alone"]
    fn private_headsetcontrol_settings_requires_explicit_consent_in_every_locale() -> windows::core::Result<()> {
        if crate::isolated_graphics_test(concat!(module_path!(), "::private_headsetcontrol_settings_requires_explicit_consent_in_every_locale")) { return Ok(()); }
        use crate::headsetcontrol::Status;
        unsafe { RoInitialize(RO_INIT_SINGLETHREADED)? };
        let _queue = unsafe { CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })? };
        let gfx = Gfx::new()?;
        let path = r"C:\Preview\headsetcontrol-windows-x86_64.exe".to_owned();
        let approved = smooth_core::config::HeadsetControlApproval { path: path.clone(), sha256: "synthetic-no-executable".into() };
        for language in [Lang::En, Lang::Ru, Lang::Pl] {
            smooth_core::i18n::set_language(language);
            let mut st = State::new(Config::default(), SystemLook { dark: true, transparency: true, animations: false, h24: true, language });
            st.drafts.insert(Field::SettingsSearch, smooth_core::edit::TextBox::new("HeadsetControl"));
            let ctx = Ctx { apps: 0, monitor: 2, w: 640.0, h: 460.0 };
            for (status, configured, expected) in [
                (Status::Disabled, false, (true, false, false)),
                (Status::PreviewDisabled, false, (false, false, false)),
                (Status::PreviewDisabled, true, (false, false, false)),
                (Status::Choosing, false, (false, false, false)),
                (Status::Invalid, false, (true, false, false)),
                (Status::PickerFailed, false, (true, false, false)),
                (Status::Candidate { version: "4.4.0", path: path.clone() }, false, (false, true, true)),
                (Status::Checking, true, (false, false, true)),
                (Status::Verified { version: "4.4.0" }, true, (false, false, true)),
                (Status::Invalid, true, (false, false, true)),
            ] {
                st.headsetcontrol_status = status;
                st.cfg.bar.headsetcontrol = configured.then(|| approved.clone());
                for w in [410, 612] {
                    gfx.offscreen(w, 1100, 1.0, |p| {
                        let mut ui = Ui::new(p, &st, ctx);
                        body(&mut ui, Page::Bar);
                        let choose = ui.out.spots.iter().any(|s| matches!(s.act, Act::ChooseHeadsetControl));
                        let approve = ui.out.spots.iter().any(|s| matches!(s.act, Act::ApproveHeadsetControl));
                        let remove = ui.out.spots.iter().any(|s| matches!(s.act, Act::RemoveHeadsetControl));
                        assert_eq!((choose, approve, remove), expected, "{language:?} {:?}", st.headsetcontrol_status);
                        assert!(ui.out.spots.iter().all(|s| s.r.w > 0.0 && s.r.x >= 0.0 && s.r.right() <= w as f32 + 0.1));
                    })?;
                }
            }
        }
        smooth_core::i18n::set_language(Lang::En);
        Ok(())
    }

    #[test]
    #[ignore = "requires Windows desktop graphics; renders off-screen only"]
    fn settings_search_timing() -> windows::core::Result<()> {
        if crate::isolated_graphics_test(concat!(module_path!(), "::settings_search_timing")) { return Ok(()); }
        unsafe { RoInitialize(RO_INIT_SINGLETHREADED)? };
        let _queue = unsafe { CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })? };
        let gfx=Gfx::new()?;
        let mut st=State::new(Config::load(&crate::app::file("config.toml")).unwrap(),smooth_platform::util::system_look());
        st.apps=smooth_platform::apps::installed();
        let ctx=Ctx { apps:0,monitor:0,w:3440.,h:1440. };
        st.field=Some(Field::SettingsSearch);
        let start=std::time::Instant::now();
        for text in ["","t","tr","tra","tran","trans","transp","transpa","transpar","transpare","transparen","transparent","язык"] {
            st.drafts.insert(Field::SettingsSearch,smooth_core::edit::TextBox::new(text));
            gfx.offscreen(880,620,1.,|p|{
                let mut ui=Ui::new(p,&st,ctx);
                draw(&mut ui,Page::General);
                assert!(ui.out.caret.is_some());
                let (area,h)=ui.out.body.unwrap();
                p.inner(rect(area.x,area.y,area.w,h),|p| {
                    let mut ui=Ui::new(p,&st,ctx);
                    body(&mut ui,Page::General);
                });
            })?;
        }
        println!("13 settings frames {:?}",start.elapsed());
        Ok(())
    }

    #[test]
    #[ignore = "requires Windows desktop graphics; renders off-screen only"]
    fn private_settings_controls_render_in_both_themes() -> windows::core::Result<()> {
        if crate::isolated_graphics_test(concat!(module_path!(), "::private_settings_controls_render_in_both_themes")) { return Ok(()); }
        unsafe { RoInitialize(RO_INIT_SINGLETHREADED)? };
        let _queue = unsafe { CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })? };
        let gfx = Gfx::new()?;
        for dark in [true, false] {
            let mut st = State::new(Config::default(), SystemLook { dark, transparency: true, animations: false, h24: true, language: smooth_core::config::Lang::En });
            st.pal = smooth_core::color::Palette::new(dark, st.accent, st.cfg.look.tint);
            let ctx = Ctx { apps: 0, monitor: 0, w: 960.0, h: 720.0 };
            st.cfg.search.project_folders.push(r"D:\Work\Studio".to_owned());
            st.cfg.save_workspace("Desk".into());
            st.drafts.insert(Field::PaletteCode, smooth_core::edit::TextBox::new("SZ1-D-abcdef-_-_-_-_-_"));
            st.cfg.bar.flat_bar=true;
            let panel_colour = ColourSetting::Panel;
            let bar_colour = ColourSetting::Bar;
            for (key, hue, saturation) in [(panel_colour, 0.75, 0.25), (bar_colour, 0.5, 0.75)] {
                key.put(&mut st.cfg, "#000000".into());
                for (axis, value) in [(0, hue), (1, saturation)] {
                    let hex = key.adjust(&mut st, axis, value);
                    key.put(&mut st.cfg, hex);
                    st.retain_current_colour_edits();
                }
            }
            for (page, choice, label) in [
                (Page::Look, SettingsChoice::PaletteShare, "Apply"),
                (Page::About, SettingsChoice::Diagnostics, "Refresh"),
                (Page::Search, SettingsChoice::Projects, "Unpin"),
                (Page::Panels, SettingsChoice::Workspaces, "Apply"),
                (Page::Search, SettingsChoice::Integrations, "Steam"),
                (Page::Look, SettingsChoice::Themes, "Apply"),
                (Page::General, SettingsChoice::Language, "Polski"),
                (Page::Look, SettingsChoice::Colour(ColourSetting::Glass), "Saturation"),
                (Page::Look, SettingsChoice::Colour(panel_colour), "Saturation"),
                (Page::Look, SettingsChoice::Colour(bar_colour), "Saturation"),
            ] {
                st.settings_choice = Some(choice);
                let pixels = gfx.offscreen(410, 1600, 1.0, |p| {
                    let mut ui = Ui::new(p, &st, ctx);
                    body(&mut ui, page);
                    assert!(ui.out.spots.iter().any(|s| s.label == label));
                    if let SettingsChoice::Colour(key @ (ColourSetting::Panel | ColourSetting::Bar)) = choice {
                        let (hue, saturation) = if key == panel_colour { ("270°", "25%") } else { ("180°", "75%") };
                        for (axis, expected) in [(0, hue), (1, saturation)] {
                            assert!(ui.out.spots.iter().any(|s| matches!(&s.act, Act::Slide(Slide::Colour(k, a)) if *k == key && *a == axis) && s.detail == expected));
                        }
                    }
                    assert!(ui.out.spots.iter().all(|s| s.r.w > 0.0 && s.r.x >= 0.0 && s.r.right() <= 410.1));
                })?;
                assert!(pixels.chunks_exact(4).any(|p| p[3] > 32));
            }
            st.settings_choice=None;
            st.drafts.insert(Field::SettingsSearch,smooth_core::edit::TextBox::new("wireless battery"));
            gfx.offscreen(410,620,1.,|p|{
                let mut ui=Ui::new(p,&st,ctx);
                body(&mut ui,Page::General);
                assert!(ui.out.spots.iter().any(|s|s.label=="Wireless Battery icons"));
                assert!(!ui.out.spots.iter().any(|s|s.label=="Windows account photo"));
            })?;
        }
        Ok(())
    }

    #[test]
    #[ignore="Windows synthetic per-display anchor editor; run alone"]
    fn local_builtin_anchors_render_exact_display_and_reset_without_tray_groups()->windows::core::Result<()> {
        if crate::isolated_graphics_test(concat!(module_path!(),"::local_builtin_anchors_render_exact_display_and_reset_without_tray_groups")){return Ok(());}
        use smooth_core::config::IslandAnchor;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>()as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=Gfx::new()?;
        for language in [Lang::En,Lang::Ru,Lang::Pl]{
            smooth_core::i18n::set_language(language);
            let mut st=State::new(Config::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language});
            st.display_profiles.replace(vec![(1,"first-fixture".into()),(2,"second-fixture".into()),(3,"compact-fixture".into())]);
            let group=st.cfg.bar.place_tray_icon("fixture-group".into(),None,None).unwrap();
            let mut local=DisplayPanels::default();local.hide_start=true;local.set_anchor_override(Island::Status,Some(IslandAnchor::Left));
            st.cfg.bar.displays.insert("second-fixture".into(),local);st.cfg.bar.displays.insert("compact-fixture".into(),DisplayPanels::apps_and_time());
            st.settings_choice=Some(SettingsChoice::DisplayAnchors);
            for width in [340u32,440,612] {
                let mut reset=None;
                gfx.offscreen(width,2400,1.0,|p|{
                    let mut ui=Ui::new(p,&st,Ctx{apps:0,monitor:1,w:960.,h:720.});
                    let a=ui.p.area();let query=settings_search::query(tr("Panel anchors by display"));
                    display_anchors(&mut List{ui:&mut ui,a,query,dry:false,heading:None,section:""});
                    let spots=&ui.out.spots;
                    let row=|s:&&crate::ui::Spot|s.detail.contains("second-fixture")&&s.detail.contains(island_name(Island::Status));
                    let selected=spots.iter().filter(row).find(|s|s.role==Role::Radio(true)).unwrap();assert_eq!(selected.label,tr("Left"));
                    reset=spots.iter().filter(row).find_map(|s|if s.label==tr("Shared"){if let Act::DisplayProfile(edit)=&s.act{Some(edit.clone())}else{None}}else{None});
                    assert!(spots.iter().all(|s|s.r.x>=0.&&s.r.w>0.&&s.r.right()<=width as f32+0.1));
                    assert!(!spots.iter().any(|s|s.detail.contains("compact-fixture")||s.detail.contains(island_name(Island::TrayGroup(group)))));
                    assert!(spots.iter().filter_map(|s|if let Act::DisplayProfile(e)=&s.act{Some(e)}else{None}).all(|e|st.display_profiles.valid(&st.cfg.bar,e)));
                })?;
                let mut bar=st.cfg.bar.clone();assert!(st.display_profiles.apply(&mut bar,reset.expect("exact reset")));
                assert_eq!(bar.displays["second-fixture"].anchor_override(Island::Status),None);assert!(bar.displays["second-fixture"].hide_start);
                assert_eq!(bar.positions,st.cfg.bar.positions);assert_eq!(bar.order,st.cfg.bar.order);assert_eq!(bar.tray_groups,st.cfg.bar.tray_groups);
            }
        }
        smooth_core::i18n::set_language(Lang::En);Ok(())
    }

    #[test]
    #[ignore="Windows native offscreen display-profile controls; run alone"]
    fn display_profiles_render_exact_controls_and_no_stale_edit() -> windows::core::Result<()> {
        if crate::isolated_graphics_test(concat!(module_path!(), "::display_profiles_render_exact_controls_and_no_stale_edit")) {return Ok(());}
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?};
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>() as u32,threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=Gfx::new()?;
        for language in [Lang::En,Lang::Ru,Lang::Pl] {
            smooth_core::i18n::set_language(language);
            let mut st=State::new(Config::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language});
            st.main=1;st.display_profiles.replace(vec![(1,"fixture-one".into()),(2,"fixture-two".into())]);
            st.cfg.bar.displays.insert("fixture-two".into(),DisplayPanels::apps_and_time());
            let ctx=Ctx{apps:0,monitor:1,w:960.,h:720.};
            let mut old=None;
            gfx.offscreen(440,1300,1.0,|p|{
                let mut ui=Ui::new(p,&st,ctx);
                body(&mut ui,Page::Bar);
                let edits:Vec<_>=ui.out.spots.iter().filter_map(|s|if let Act::DisplayProfile(edit)=&s.act{Some((s,edit))}else{None}).collect();
                // Shared primary: three choices. Compact secondary: three
                // choices plus local-app and hide-Start; no individual hides.
                assert_eq!(edits.len(),10,"{language:?}");
                assert!(edits.iter().all(|(s,e)|st.display_profiles.valid(&st.cfg.bar,e)&&s.r.x>=0.0&&s.r.right()<=440.1));
                for (s,e) in edits { if s.label==tr("Hide Start button"){old=Some(e.clone());} }
            })?;
            let old=old.expect("compact hide Start toggle");
            assert!(st.display_profiles.valid(&st.cfg.bar,&old));
            st.display_profiles.replace(vec![(8,"fixture-two".into()),(9,"fixture-one".into())]);
            assert!(!st.display_profiles.valid(&st.cfg.bar,&old));
            assert!(!st.cfg.bar.displays["fixture-two"].hide_start);
        }
        smooth_core::i18n::set_language(Lang::En);
        Ok(())
    }

    #[test]
    #[ignore = "Windows native offscreen text rendering; run alone"]
    fn private_russian_language_selector_and_glyphs() -> windows::core::Result<()> {
        if crate::isolated_graphics_test(concat!(module_path!(), "::private_russian_language_selector_and_glyphs")) { return Ok(()); }
        unsafe { RoInitialize(RO_INIT_SINGLETHREADED)? };
        let _queue = unsafe { CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })? };
        let gfx = Gfx::new()?;
        let mut cfg = Config::default();
        cfg.general.language = Lang::Ru;
        let mut st = State::new(cfg,SystemLook { dark: true, transparency: true, animations: false, h24: true, language: Lang::Ru });
        st.settings_choice = Some(SettingsChoice::Language);
        // Locale changes apply without rebuilding the Gfx object.
        smooth_core::i18n::set_language(Lang::Ru);
        let ctx = Ctx { apps: 0, monitor: 0, w: 1350.0, h: 900.0 };
        let pixels = gfx.offscreen(612, 1900, 1.0, |p| {
            let mut ui = Ui::new(p, &st, ctx);
            body(&mut ui, Page::General);
            let options: Vec<_> = ui.out.spots.iter().filter(|s| matches!(s.act, Act::SettingsLanguage(_))).collect();
            assert_eq!(options.len(), Lang::ALL.len());
            assert_eq!(options.iter().filter(|s| s.role == Role::Radio(true)).count(), 1);
            assert!(options.iter().all(|s|s.r.w>0.0&&s.r.h>0.0&&s.r.bottom()<=1900.1));
            for (lang,name) in language_choices(){assert!(options.iter().any(|s|matches!(s.act,Act::SettingsLanguage(k) if k==lang)&&s.label==name));}
            assert!(options.iter().any(|s|matches!(s.act,Act::SettingsLanguage(Lang::Ru)) && s.label=="Русский" && s.role==Role::Radio(true)));
            let (w,h)=p.shared().measure("Настройки • Русский", 14.0, 600, None);
            assert!(w > 90.0 && h > 10.0);
        })?;
        assert!(pixels.chunks_exact(4).any(|p|p[3]>32));
        smooth_core::i18n::set_language(Lang::En);
        Ok(())
    }

    #[test]
    #[ignore="Windows synthetic offscreen expanded language dropdown and script rendering"]
    fn expanded_languages_are_reachable_in_the_scrollable_settings_search()->windows::core::Result<()> {
        if crate::isolated_graphics_test(concat!(module_path!(),"::expanded_languages_are_reachable_in_the_scrollable_settings_search")){return Ok(());}
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>() as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=Gfx::new()?;
        for lang in [Lang::Bn,Lang::Hi,Lang::Th,Lang::El,Lang::Uk,Lang::Bg]{
            smooth_core::i18n::set_language(lang);
            let mut cfg=Config::default();cfg.general.language=lang;
            let mut st=State::new(cfg,SystemLook{dark:true,transparency:true,animations:false,h24:true,language:lang});
            st.settings_choice=Some(SettingsChoice::Language);st.field=Some(Field::SettingsSearch);
            st.drafts.insert(Field::SettingsSearch,smooth_core::edit::TextBox::new("language"));
            let ctx=Ctx{apps:0,monitor:1,w:416.,h:330.};
            let pixels=gfx.offscreen(416,330,1.0,|p|{
                let mut ui=Ui::new(p,&st,ctx);draw(&mut ui,Page::General);
                let (area,total)=ui.out.body.expect("scrollable language choices");
                assert!(total>area.h);
                p.inner(rect(0.,0.,area.w,total),|p|{
                    let mut ui=Ui::new(p,&st,ctx);body(&mut ui,Page::General);
                    let options:Vec<_>=ui.out.spots.iter().filter(|s|matches!(s.act,Act::SettingsLanguage(_))).collect();
                    assert_eq!(options.len(),39,"{lang:?}");
                    assert_eq!(options.iter().filter(|s|s.role==Role::Radio(true)).count(),1);
                    assert!(options.iter().any(|s|matches!(s.act,Act::SettingsLanguage(k) if k==lang)&&s.role==Role::Radio(true)));
                    for row in &options{assert!(row.r.w>0.&&row.r.h>0.&&row.r.y>=0.&&row.r.bottom()<=total+0.1,"{lang:?} {:?}",row.r);}
                    assert!(options.last().unwrap().r.bottom()>area.h,"last language reachable through scrolling");
                    let (w,h)=p.shared().measure(tr("Settings"),14.0,600,None);assert!(w>10.&&h>8.);
                });
            })?;
            assert!(pixels.chunks_exact(4).any(|p|p[3]>32));
        }
        smooth_core::i18n::set_language(Lang::En);Ok(())
    }
}


#[cfg(test)]
#[test]
fn language_dropdown_has_all_supported_choices_and_no_duplicates() {
    let choices = language_choices();
    assert_eq!(choices.len(), Lang::ALL.len());
    assert_eq!(choices.first().map(|(lang,_)| *lang), Some(Lang::Auto));
    for &lang in Lang::ALL {
        let matching: Vec<_> = choices.iter().filter(|(l,_)| *l == lang).collect();
        assert_eq!(matching.len(), 1);
        assert!(!matching[0].1.is_empty());
    }
    for (lang, native) in [(Lang::Ru,"Русский"),(Lang::Pl,"Polski"),(Lang::Ja,"日本語"),
        (Lang::ZhCn,"简体中文"),(Lang::ZhTw,"繁體中文"),(Lang::Ko,"한국어"),
        (Lang::Bn,"বাংলা"),(Lang::Hi,"हिन्दी"),(Lang::Th,"ไทย"),(Lang::Uk,"Українська"),(Lang::Nl,"Nederlands")] {
        assert!(choices.contains(&(lang,native)));
    }
}
