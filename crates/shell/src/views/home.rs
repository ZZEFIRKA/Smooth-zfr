//! The pill's main panel: music, timer, things kept, the day.
use super::bar::{greeting, music_color};
use crate::state::*;
use crate::ui::*;
use smooth_compose::Align;
use smooth_core::date::{clock, countdown, minutes};
use smooth_core::i18n::{capital, long_date, month_year, tr, weekday_short};
use smooth_core::stash::StashKind;
use smooth_core::{rect, Rect};

const W: f32 = 456.0;
const PAD: f32 = 18.0;
const LIST: f32 = 186.0;
pub(crate) const AGENDA_PAGE: usize = 4;
const AGENDA_NAV: f32 = 30.0;
const CENTER_HEAD: f32 = 32.0;
const CENTER_ROW: f32 = 48.0;

fn tabs(st: &State) -> Vec<Tab> {
    let h = &st.cfg.home;
    [(h.stash, Tab::Stash), (h.todo, Tab::Todo), (h.notifications, Tab::Notes)].into_iter().filter(|t| t.0).map(|t| t.1).collect()
}
/// The tab on show; the chosen one may have been switched off.
fn tab(st: &State) -> Option<Tab> {
    let t = tabs(st);
    t.iter().copied().find(|x| *x == st.tab).or(t.first().copied())
}
fn weeks(st: &State) -> usize {
    if !st.month {
        return 1;
    }
    let first = smooth_core::date::Date::new(st.day.y, st.day.m, 1);
    let start = first.week_start(st.cfg.general.week_starts_monday);
    ((first.days() - start.days()) as usize + first.month_len() as usize).div_ceil(7)
}
fn agenda_height(st: &State) -> f32 {
    let n = st.agenda(st.day).len();
    if n == 0 {
        40.0
    } else {
        n.min(AGENDA_PAGE) as f32 * 40.0 + if n > AGENDA_PAGE { AGENDA_NAV } else { 0.0 }
    }
}

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let h = &st.cfg.home;
    let mut y = PAD + 50.0 + 12.0;
    if h.media && st.track.is_some() {
        y += 116.0 + 10.0;
    }
    if h.timer {
        y += 52.0 + 10.0;
    }
    if tab(st).is_some() {
        y += 36.0 + 10.0 + LIST + 10.0;
    }
    if h.calendar {
        y += calendar_height(st) + PAD - 4.0;
        let rows=calendar_notice_count(st).min(2);
        if rows>0 {y+=CENTER_HEAD+CENTER_ROW*rows as f32;}
    }
    (W, y.min(ctx.h - 24.0))
}

/// Keep the live time fully visible without taking the settings button or
/// all the greeting/date space on a narrow panel. The old minute-only layout
/// stays byte-for-byte equivalent when the preference is disabled.
fn clock_header(ui: &mut Ui, head: &mut Rect, preferred: f32, padding: f32) {
    let st = ui.st;
    let time = st.current_clock();
    let mut size = preferred;
    let measure = |font_size| super::bar::current_clock_width(st, ui.p.shared(), &time, font_size, 600);
    let mut width = measure(size) + padding;
    if st.cfg.general.clock_seconds {
        let budget = (head.w - 86.0).max(head.w * 0.56).min(head.w).max(1.0);
        if width > budget {
            size *= ((budget - padding).max(1.0) / (width - padding).max(1.0)).min(1.0);
            width = measure(size) + padding;
        }
        width = width.min(head.w.max(0.0));
    }
    ui.right(&time, head.cut_right(width), size, 600, ui.c.text);
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let h = &st.cfg.home;
    let mut a = ui.p.area().inset(PAD, PAD);
    let mut head = a.cut_top(50.0);
    a.cut_top(12.0);
    let set = head.cut_right(36.0);
    ui.icon_button(set.center(34.0, 34.0), g::SETTINGS, tr("Settings"), Act::Open(What::Settings(Page::General)));
    if let Some(r) = st.update.newer() {
        let b = head.cut_right(36.0).center(30.0, 30.0);
        ui.p.fill(b, 15.0, c.accent.alpha(0.18));
        ui.p.icon(g::DOWNLOAD, b, 14.0, c.accent);
        ui.spot(b, &tr("Update to {}").replace("{}", &r.version.to_string()), 15.0, Act::Open(What::Update));
        head.cut_right(8.0);
    }
    clock_header(ui, &mut head, 30.0, 6.0);
    head.cut_right(10.0);
    ui.text(&greeting(st), rect(head.x, head.y + 2.0, head.w, 26.0), 19.0, 600, c.text);
    ui.text(&capital(&long_date(st.today())), rect(head.x, head.y + 28.0, head.w, 18.0), 12.5, 400, c.dim);

    if h.media && st.track.is_some() {
        media(ui, a.cut_top(116.0));
        a.cut_top(10.0);
    }
    if h.timer {
        timer(ui, a.cut_top(52.0));
        a.cut_top(10.0);
    }
    if let Some(on) = tab(st) {
        let items: Vec<_> = tabs(st)
            .into_iter()
            .map(|t| {
                let (name, n) = match t {
                    Tab::Stash => (tr("Stash"), 0),
                    Tab::Todo => (tr("To do"), st.todos.iter().filter(|t| !t.done).count()),
                    Tab::Notes => (tr("Notifications"), st.unread()),
                };
                (if n > 0 { format!("{name}  {n}") } else { name.to_string() }, t == on, Act::Tab(t))
            })
            .collect();
        ui.segments(a.cut_top(36.0), &items);
        a.cut_top(10.0);
        let mut list = a.cut_top(LIST);
        if on == Tab::Stash && h.stash { ui.out.stash_drop = Some(list); }
        a.cut_top(10.0);
        if on == Tab::Todo {
            ui.field(list.cut_bottom(36.0), Field::Todo, tr("Add a to-do"), Some(g::ADD), 13.0);
            list.cut_bottom(6.0);
        }
        let rows = rows(st, on);
        if rows == 0 {
            match on {
                Tab::Stash => ui.empty(list, g::STASH, tr("Nothing here yet"), tr("What you copy waits here for you")),
                Tab::Todo => ui.empty(list, g::TODO, tr("All done"), tr("Write down what you must not forget")),
                Tab::Notes if st.notes_denied => {
                    ui.empty(rect(list.x, list.y, list.w, list.h - 40.0), g::BELL, tr("Windows is not sharing notifications"), tr("Allow access in Windows settings"));
                    let b = rect(list.cx() - 80.0, list.bottom() - 44.0, 160.0, 32.0);
                    ui.button(b, None, tr("Open settings"), Kind::Normal, Act::Url("ms-settings:privacy-notifications".into()));
                }
                Tab::Notes => ui.empty(list, g::BELL, tr("No notifications"), tr("Enjoy the quiet")),
            }
        } else {
            let extra = if on == Tab::Todo { 0.0 } else { 34.0 };
            ui.out.body = Some((list, rows as f32 * row_height(on) + extra));
        }
    }
    if h.calendar {
        home_calendar_notices(ui,&mut a);
        calendar(ui, a);
    }
}

fn player_target(st: &State, source: &str) -> Option<Act> {
    if source.is_empty() {
        return None;
    }
    let windows = st.wins.iter().filter_map(|w| Some((st.owner.get(&w.hwnd)?.as_str(), w.aumid.as_str(), w.exe.as_str())));
    if let Some(id) = smooth_core::tasks::media_owner(source, windows) {
        return Some(Act::App(id.to_owned()));
    }
    let apps: Vec<(&str, &str)> = st.apps.iter().map(|a| (a.id.as_str(), a.target.as_str())).collect();
    let idx = smooth_core::tasks::match_app(source, source, &apps)?;
    Some(Act::Launch(st.apps[idx].id.clone()))
}

fn media(ui: &mut Ui, r: Rect) {
    let (st, c) = (ui.st, ui.c);
    let Some(t) = &st.track else { return };
    let tint = music_color(st);
    ui.p.fill_gradient(r, 18.0, &[(0.0, tint.alpha(0.26)), (1.0, tint.alpha(0.07))], true);
    let mut a = r.inset(12.0, 12.0);
    let cover = a.cut_left(92.0);
    match &st.cover {
        Some(k) => ui.p.image(&k.1, cover, 13.0, 1.0),
        None => {
            ui.p.fill(cover, 13.0, c.track);
            ui.picture(&IconRef::App(t.app.clone()), cover.center(44.0, 44.0));
        }
    }
    a.cut_left(14.0);
    let mut top = a.cut_top(40.0);
    if t.sources > 1 {
        let b = top.cut_right(30.0);
        ui.icon_button(rect(b.x, b.y, 28.0, 28.0), g::CAST, tr("Another player"), Act::Media(smooth_platform::media::Cmd::Other));
    }
    if let Some(open)=player_target(st,&t.app){
        ui.spot(cover,tr("Open player"),13.0,open.clone());
        ui.spot(top,tr("Open player"),6.0,open);
    }
    ui.text(&t.title, rect(top.x, top.y, top.w, 21.0), 14.5, 600, c.text);
    ui.text(if t.artist.is_empty() { tr("Unknown artist") } else { &t.artist }, rect(top.x, top.y + 20.0, top.w, 18.0), 12.5, 400, c.dim);
    let mut keys = a.cut_bottom(32.0);
    let now = t.now();
    if t.duration > 0.0 {
        let line = rect(a.x, a.y + 3.0, a.w, 14.0);
        let bar = rect(line.x, line.cy() - 2.0, line.w, 4.0);
        let v = (now / t.duration) as f32;
        ui.p.fill(bar, 2.0, c.track);
        ui.p.fill(rect(bar.x, bar.y, (bar.w * v).max(4.0), 4.0), 2.0, tint);
        if t.can_seek {
            ui.p.circle(bar.x + bar.w * v, bar.cy(), 5.0, tint.mix(c.text, 0.3));
            let s = ui.spot(line, tr("Position"), 0.0, Act::Slide(Slide::Seek(st.media_source)));
            s.role = Role::Slider;
            s.glow = None;
            s.value = v;
        }
        let w = 56.0;
        ui.text(&countdown(now as i64), keys.cut_left(w), 11.5, 400, c.dim);
        ui.right(&countdown(t.duration as i64), keys.cut_right(w), 11.5, 400, c.dim);
    }
    use smooth_platform::media::Cmd;
    let source=st.media_source;
    transport_keys(ui, keys, t.playing, t.can_prev.then_some(Cmd::Prev.bind(source)), t.can_toggle.then_some(Cmd::Toggle.bind(source)), t.can_next.then_some(Cmd::Next.bind(source)));
}

pub(super) fn transport_keys(
    ui: &mut Ui,
    keys: Rect,
    playing: bool,
    prev: Option<smooth_platform::media::Cmd>,
    toggle: Option<smooth_platform::media::Cmd>,
    next: Option<smooth_platform::media::Cmd>,
) {
    let c = ui.c;
    let m = keys.center(128.0, 32.0);
    let [p, k, n] = [0.0, 48.0, 96.0].map(|x| rect(m.x + x, m.y, 32.0, 32.0));
    if let Some(cmd) = prev {
        ui.icon_button(p, g::PREV, tr("Previous"), Act::Media(cmd));
    }
    if let Some(cmd) = toggle {
        ui.p.circle(k.cx(), k.cy(), 16.0, c.text);
        let ink = if c.dark { smooth_core::color::rgb(0x111114) } else { smooth_core::color::Color::WHITE };
        ui.p.icon(if playing { g::PAUSE } else { g::PLAY }, k, 14.0, ink);
        ui.spot(k, if playing { tr("Pause") } else { tr("Play") }, 16.0, Act::Media(cmd));
    }
    if let Some(cmd) = next {
        ui.icon_button(n, g::NEXT, tr("Next"), Act::Media(cmd));
    }
}

fn timer(ui: &mut Ui, r: Rect) {
    let (st, c) = (ui.st, ui.c);
    ui.card(r);
    let mut a = r.inset(10.0, 9.0);
    if let Some(t) = &st.timer {
        let (shown, full) = t.shown();
        let ring = a.cut_left(34.0);
        ui.p.ring(ring.cx(), ring.cy(), 13.0, 3.2, full, c.accent, c.track);
        a.cut_left(10.0);
        ui.text(&shown, a.cut_left(86.0), 20.0, 600, c.text);
        ui.icon_button(a.cut_right(34.0), g::CLOSE, tr("End"), Act::TimerStop);
        a.cut_right(4.0);
        let (gl, l) = if t.paused.is_some() { (g::PLAY, tr("Resume")) } else { (g::PAUSE, tr("Pause")) };
        ui.icon_button(a.cut_right(34.0), gl, l, Act::TimerPause);
        let label = if t.focus { tr("Focus: alerts are quiet") } else if t.counts_up() { tr("Stopwatch") } else { tr("Timer") };
        ui.text(label, a, 12.5, 400, c.dim);
        return;
    }
    let focus = a.cut_right(118.0);
    let m = st.cfg.home.focus_minutes;
    ui.button(focus, Some(g::FOCUS), &format!("{} {m}", tr("Focus")), Kind::Primary, Act::Focus);
    a.cut_right(8.0);
    for n in [15, 5] {
        ui.button(a.cut_right(if n > 9 { 62.0 } else { 55.0 }), None, &format!("{n} {}", tr("min")), Kind::Normal, Act::Timer(n * 60)).label = format!("{} {n} {}", tr("Timer"), tr("min"));
        a.cut_right(6.0);
    }
    let stopwatch = a.cut_left(20.0);
    ui.p.icon(g::TIMER, stopwatch, 15.0, c.dim);
    ui.spot(stopwatch, tr("Stopwatch"), 10.0, Act::Stopwatch).tip = Some(tr("Stopwatch").into());
    a.cut_left(6.0);
    ui.spot(a, tr("Set a timer"), 10.0, Act::Field(Field::Timer)).role = Role::Field;
    ui.edit(a, Field::Timer, tr("Timer: 1h 30…"), 13.0);
}

fn rows(st: &State, t: Tab) -> usize {
    match t {
        Tab::Stash => st.stash.live_items(std::time::Instant::now()).len().max((!st.stash.items.is_empty()) as usize),
        Tab::Todo => st.todos.len(),
        Tab::Notes => st.notes.len(),
    }
}
fn row_height(t: Tab) -> f32 {
    match t {
        Tab::Stash => 46.0,
        Tab::Todo => 36.0,
        Tab::Notes => 62.0,
    }
}
pub fn ago(st: &State, utc: i64) -> String {
    let s = (super::bar::utc(st) - utc).max(0);
    match s {
        0..=59 => tr("now").into(),
        60..=3599 => format!("{} {}", s / 60, tr("min")),
        3600..=86399 => format!("{} {}", s / 3600, tr("h")),
        _ => smooth_core::i18n::plural((s / 86400) as u64, "day", "days", ["dzień", "dni", "dni"], ["день", "дня", "дней"]),
    }
}

pub fn body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let Some(t) = tab(st) else { return };
    let mut a = ui.p.area();
    let h = row_height(t);
    match t {
        Tab::Stash => {
            for i in st.stash.live_items(std::time::Instant::now()) {
                let mut r = a.cut_top(h);
                let hit = rect(r.x, r.y + 1.0, r.w, h - 2.0);
                let title = super::clips::title(i,ui.st.cfg.alerts.mask_codes);
                let sub = if matches!(i.kind, StashKind::Code { .. }) { super::clips::about(i,ui.st.cfg.alerts.mask_codes) } else { String::new() };
                let s = ui.spot(hit, &format!("{}: {title}", tr("Copy")), 12.0, Act::StashCopy(i.id));
                s.alt = Act::Open(What::Menu(Menu::Stash(i.id)));
                s.take = i.can_keep().then_some(i.id);
                r.cut_left(6.0);
                super::clips::tile(ui, i, r.cut_left(34.0).center(34.0, 34.0), 9.0);
                r.cut_left(10.0);
                ui.icon_button(r.cut_right(30.0).center(28.0, 28.0), g::CLOSE, tr("Delete"), Act::StashDelete(i.id));
                if i.pinned {
                    ui.p.icon(g::PIN, r.cut_right(20.0), 12.0, c.accent);
                }
                ui.right(&ago(st, i.at), r.cut_right(58.0), 11.5, 400, c.faint);
                r.cut_right(8.0);
                if sub.is_empty() {
                    ui.text(&title, r, 13.0, 400, c.text);
                } else {
                    ui.text(&title, rect(r.x, r.y + 5.0, r.w, 20.0), 14.0, 600, c.text);
                    ui.text(&sub, rect(r.x, r.y + 24.0, r.w, 16.0), 11.5, 400, c.dim);
                }
            }
            let [more, clear] = a.center(a.w.min(340.0), 28.0).columns(2, 8.0)[..] else { return };
            ui.button(more, None, tr("Show everything"), Kind::Quiet, Act::Open(What::Clips));
            ui.button(clear, None, tr("Clear everything"), Kind::Quiet, Act::StashClear);
        }
        Tab::Todo => {
            for i in 0..st.todos.len(){ task(ui,a.cut_top(h),i); }
        }
        Tab::Notes => {
            for n in 0..st.notes.len() { notice(ui,a.cut_top(h),n); }
            if let Some(lease) = st.notes_lease {
                ui.button(a.center(170.0, 28.0), None, tr("Clear everything"), Kind::Quiet, Act::NotesClear(lease, st.notes.iter().map(|n| n.key()).collect()));
            }
        }
    }
}

fn task(ui:&mut Ui, mut r:Rect,i:usize){
    let t=&ui.st.todos[i]; let h=r.h; let c=ui.c;
    let hit = rect(r.x, r.y + 1.0, r.w, h - 2.0);
    let s = ui.spot(hit, &t.text, 10.0, Act::TodoDone(i));
    s.role = Role::Toggle(t.done);
    r.cut_left(8.0);
    let b = r.cut_left(20.0).center(18.0, 18.0);
    if t.done {
        ui.p.fill(b, 6.0, c.accent);
        ui.p.icon(g::CHECK, b, 11.0, c.on_accent);
    } else {
        ui.p.stroke(b, 6.0, 1.6, c.faint);
    }
    r.cut_left(10.0);
    ui.icon_button(r.cut_right(30.0).center(26.0, 26.0), g::CLOSE, tr("Delete"), Act::TodoDelete(i));
    ui.text(&t.text, r, 13.0, 400, if t.done { c.faint } else { c.text });
}
fn notice(ui:&mut Ui,mut r:Rect,index:usize){
    let (st,c)=(ui.st,ui.c);let original=&st.notes[index];let n=&*st.display_note(original);let h=r.h;
    let label=st.note_label(n);
    let title=if smooth_core::messenger::identify(&n.aumid,&n.app).is_some() && !n.title.is_empty() && n.title!=label {
        format!("{label} · {}",n.title)
    }else{n.title.clone()};

    let hit = rect(r.x, r.y + 1.0, r.w, h - 2.0);
    ui.spot(hit, &format!("{label}: {}. {}", n.title, n.body), 12.0, Act::NoteOpen(original.key(), st.notes_lease));
    r.cut_left(8.0);
    ui.sender(n, r.cut_left(34.0).center(32.0, 32.0));
    r.cut_left(10.0);
    ui.icon_button(r.cut_right(30.0).center(28.0, 28.0), g::CLOSE, tr("Dismiss"), Act::NoteDismiss(original.key(), st.notes_lease));
    ui.right(&ago(st, n.at), rect(r.right() - 60.0, r.y + 8.0, 56.0, 16.0), 11.5, 400, c.faint);
    ui.text(&title, rect(r.x, r.y + 6.0, r.w - 64.0, 20.0), 13.0, 600, c.text);
    let body = if n.body.is_empty() { label.to_owned() } else { n.body.replace('\n', " ") };
    ui.p.text(&body, rect(r.x, r.y + 24.0, r.w, (h-27.).min(32.)), smooth_compose::TextStyle { size: 12.0, weight: 400, align: Align::Left, color: c.dim, wrap: h>54. });
}
fn calendar(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let monday = st.cfg.general.week_starts_monday;
    let today = st.today();
    let mut head = a.cut_top(34.0);
    let step = |n: i64| Act::Day(if st.month { st.day.add_months(n as i32) } else { st.day.add(n * 7) });
    ui.icon_button(head.cut_right(30.0).center(28.0, 28.0), g::RIGHT, tr("Later"), step(1));
    ui.icon_button(head.cut_right(30.0).center(28.0, 28.0), g::LEFT, tr("Earlier"), step(-1));
    if st.day != today {
        ui.button(head.cut_right(68.0).inset(2.0, 3.0), None, tr("Today"), Kind::Normal, Act::Day(today));
    }
    let title = month_year(st.day);
    let w = ui.p.measure(&title, 14.0, 600) + 34.0;
    let mut t = head.cut_left(w);
    ui.spot(t.inset(-4.0, 3.0), if st.month{tr("Week view")}else{tr("Whole month")}, 9.0, Act::Month).role = Role::Toggle(st.month);
    ui.p.icon(if st.month{'\u{E70E}'}else{g::DOWN}, t.cut_right(20.0), 10.0, c.dim);
    ui.text(&title, t, 14.0, 600, c.text);

    let first = if st.month { smooth_core::date::Date::new(st.day.y, st.day.m, 1) } else { st.day }.week_start(monday);
    let names = a.cut_top(22.0).columns(7, 4.0);
    for (i, r) in names.into_iter().enumerate() {
        ui.center(weekday_short(first.add(i as i64).weekday()).trim_end_matches('.'), r, 11.5, 400, c.faint);
    }
    for week in 0..weeks(st) {
        for (i, r) in a.cut_top(40.0).inset(0.0, 1.0).columns(7, 4.0).into_iter().enumerate() {
            let d = first.add((week * 7 + i) as i64);
            let on = d == st.day;
            let q = r.center(36.0, 36.0);
            if on {
                ui.p.fill(q, 12.0, c.accent);
            } else if d == today {
                ui.p.stroke(q, 12.0, 1.5, c.accent);
            }
            let col = if on {
                c.on_accent
            } else if st.month && d.m != st.day.m {
                c.faint
            } else {
                c.text
            };
            ui.center(&d.d.to_string(), rect(q.x, q.y - 1.0, q.w, q.h - 4.0), 13.5, 600, col);
            for k in 0..st.agenda(d).len().min(3) {
                let n = st.agenda(d).len().min(3) as f32;
                ui.p.circle(q.cx() + (k as f32 - (n - 1.0) / 2.0) * 5.0, q.bottom() - 6.5, 1.7, if on { c.on_accent } else { c.accent });
            }
            ui.spot(q, &long_date(d), 12.0, Act::Day(d)).role = Role::Radio(on);
        }
    }
    a.cut_top(8.0);
    let list = st.agenda(st.day);
    if list.is_empty() {
        ui.text(tr("Nothing planned"), a.cut_top(40.0).inset(4.0, 0.0), 13.0, 400, c.dim);
    }
    let pages = list.len().div_ceil(AGENDA_PAGE);
    let page = st.agenda_page.min(pages.saturating_sub(1));
    for e in list.iter().skip(page * AGENDA_PAGE).take(AGENDA_PAGE) {
        let mut r = a.cut_top(40.0).inset(0.0, 2.0);
        ui.p.fill(r, 11.0, c.card);
        let past = if e.all_day { st.day < today } else { e.end.max(e.start) < st.now };
        ui.p.fill(rect(r.x + 7.0, r.y + 8.0, 3.0, r.h - 16.0), 1.5, if past { c.faint } else { c.accent });
        r.cut_left(18.0);
        let when = if e.all_day { tr("All day").to_string() } else { clock(minutes(e.start), st.h24()) };
        ui.text(&when, r.cut_left(62.0), 12.5, 600, c.dim);
        if let Some(k) = e.own {
            ui.icon_button(r.cut_right(32.0).center(26.0, 26.0), g::CLOSE, tr("Delete"), Act::EventDelete(k));
        } else if let Some(key) = e.key {
            ui.icon_button(r.cut_right(32.0).center(26.0, 26.0), g::HIDE, tr("Hide event from Smooth"), Act::EventHide(key.clone()));
        }
        if r.w>=56.0 {
            if let Some(event)=e.source_event {
                if let (Some(link),Some(target))=(event.link.as_ref(),smooth_core::calendar_links::Target::bind(event)) {
                    // Host only in the tooltip/accessibility label, never a
                    // private query token or a complete external address.
                    let label=format!("{} · {}",tr("Open event website"),link.domain());
                    let s=ui.icon_button(r.cut_right(30.).center(26.,26.),g::LINK,&label,Act::OpenCalendarEventLink(target));
                    s.tip=Some(label);
                }
            }
        }
        let w = ui.p.measure(e.title, 13.0, 400).min(r.w);
        ui.text(e.title, r, 13.0, 400, if past { c.dim } else { c.text });
        if !e.place.is_empty() && r.w - w > 60.0 {
            ui.text(e.place, rect(r.x + w + 10.0, r.y, r.w - w - 18.0, r.h), 12.0, 400, c.faint);
        }
    }
    if pages > 1 {
        let mut nav = a.cut_top(AGENDA_NAV);
        let (left, right) = (nav.cut_left(30.0), nav.cut_right(30.0));
        if page > 0 {
            ui.icon_button(left.center(26.0, 26.0), g::LEFT, tr("Previous events"), Act::AgendaPage(page - 1));
        }
        if page + 1 < pages {
            ui.icon_button(right.center(26.0, 26.0), g::RIGHT, tr("More events"), Act::AgendaPage(page + 1));
        }
        ui.center(&format!("{} / {}", page + 1, pages), nav, 12.0, 600, c.dim);
    }
    a.cut_top(8.0);
    let hint = if st.day == today { tr("Add to today: lunch 13:00") } else { tr("Add to this day: lunch 13:00") };
    ui.field(a.cut_top(40.0), Field::Agenda, hint, Some(g::ADD), 13.0);
}
fn calendar_height(st:&State)->f32{
    56.+weeks(st) as f32*40.+16.+agenda_height(st)+40.
}
fn calendar_notice_count(st:&State)->usize{
    if st.cfg.alerts.calendar_reminders.enabled && st.cfg.home.center_rows>0 {st.calendar_notices.len()}else{0}
}
fn center_rows(st:&State,height:f32)->(f32,usize,usize,usize){
    let base=PAD*2.+62.+calendar_height(st);
    let calendar=calendar_notice_count(st);
    let notes=if st.cfg.home.notifications{st.notes.len()+st.reminders.len()}else{0};
    let todos=if st.cfg.home.todo{st.todos.iter().filter(|t|t.day==st.day).count()}else{0};
    let fit=(((height-base-CENTER_HEAD).max(0.)/CENTER_ROW) as usize).max(usize::from(calendar>0));
    let cap=fit.min(st.cfg.home.center_rows.min(9) as usize).min(calendar+notes+todos);
    (base,cap,calendar+notes,todos)
}
fn center_height(cap:usize)->f32{if cap==0{0.}else{CENTER_HEAD+CENTER_ROW*cap as f32}}

pub fn date_size(st:&State,ctx:Ctx)->(f32,f32){
    let (base,cap,_,_)=center_rows(st,ctx.h-24.);
    (396f32.min(ctx.w-24.),(base+center_height(cap)).min(ctx.h-24.))
}
fn calendar_notice(ui:&mut Ui, mut r:Rect, index:usize){
    let n=&ui.st.calendar_notices[index];
    let detail=crate::calendar_alerts::center_phase(n,ui.st.now_utc);
    // Reuse the normal code-masking presentation preference, without offering
    // calendar content as a clipboard login code or opening external URLs.
    let title=crate::calendar_alerts::displayed_title(&n.title,ui.st.cfg.alerts.mask_codes);
    let c=ui.c;
    let spot=ui.spot(r.inset(0.,2.),&format!("{title}. {detail}"),10.,Act::CalendarNotice(n.key.clone()));
    spot.detail=detail.clone();
    r.cut_left(8.);
    let icon=r.cut_left(32.).center(28.,28.);
    ui.p.fill(icon,9.,c.accent.alpha(0.13));
    ui.p.icon(g::CALENDAR,icon,15.,c.accent);
    r.cut_left(9.);
    ui.text(title,rect(r.x,r.y+4.,r.w,22.),13.,600,c.text);
    ui.text(&detail,rect(r.x,r.y+24.,r.w,18.),12.,400,c.dim);
}
fn home_calendar_notices(ui:&mut Ui,a:&mut Rect){
    let st=ui.st;
    let fit=(((a.h-calendar_height(st)-CENTER_HEAD).max(0.)/CENTER_ROW) as usize)
        .min(calendar_notice_count(st)).min(2);
    if fit==0{return;}
    let mut head=a.cut_top(CENTER_HEAD);
    ui.icon_button(head.cut_right(30.).center(26.,26.),g::RIGHT,tr("Open calendar"),Act::Open(What::Calendar));
    ui.text(tr("Calendar reminders"),head,13.,600,ui.c.dim);
    for n in 0..fit {calendar_notice(ui,a.cut_top(CENTER_ROW),n);}
}
fn center(ui:&mut Ui,a:&mut Rect,cap:usize,notes:usize,todos:usize){
    if cap==0{return;}
    let st=ui.st;let calendar=calendar_notice_count(st);
    let pages=(notes+todos).div_ceil(cap);
    let page=st.center_page.min(pages-1);
    let mut head=a.cut_top(CENTER_HEAD);
    if notes>0{
        let clear=Act::ClearCenter(st.notes_lease,
            if st.cfg.home.notifications{st.notes.iter().map(|n|n.key()).collect()}else{vec![]},
            st.calendar_notices.iter().take(calendar).map(|n|n.key.clone()).collect(),
            if st.cfg.home.notifications{st.reminders.clone()}else{vec![]});
        ui.icon_button(head.cut_right(32.),g::CLOSE,tr("Clear notifications"),clear).tip=Some(tr("Clear notifications").into());
    }
    if pages>1{
        ui.icon_button(head.cut_right(30.),g::RIGHT,tr("Later"),Act::CenterPage((page+1)%pages));
        ui.icon_button(head.cut_right(30.),g::LEFT,tr("Earlier"),Act::CenterPage((page+pages-1)%pages));
        ui.right(&format!("{} / {}",page+1,pages),head.cut_right(62.),12.,500,ui.c.dim);
    }
    let label=if calendar>0 && notes==calendar && todos==0 {tr("Calendar reminders").to_owned()}
        else {match (notes,todos){(0,_)=>tr("To do").to_owned(),(_,0)=>tr("Notifications").to_owned(),_=>format!("{} · {}",tr("Notifications"),tr("To do"))}};
    ui.text(&label,head,13.,600,ui.c.dim);
    let mut tasks=st.todos.iter().enumerate().filter(|(_,t)|t.day==st.day).skip((page*cap).saturating_sub(notes));
    for n in page*cap..((page+1)*cap).min(notes+todos){
        let r=a.cut_top(CENTER_ROW);
        if n<calendar {calendar_notice(ui,r,n);}
        else if n<notes && n-calendar<st.reminders.len(){
            let (at,title)=&st.reminders[n-calendar];
            let mut line=r.inset(4.,4.);
            ui.spot(line,title,10.,Act::Open(What::Notebook));
            ui.icon_button(line.cut_right(30.).center(26.,26.),g::CLOSE,tr("Dismiss"),Act::RemoveReminder(*at,title.clone()));
            ui.text(title,line.cut_top(26.),13.,600,ui.c.text);
            ui.text(&clock(minutes(*at),st.h24()),line,12.,400,ui.c.dim);
        }else if n<notes {notice(ui,r,n-calendar-st.reminders.len());}
        else if let Some((i,_))=tasks.next(){task(ui,r.center(r.w,36.),i);}
    }
}
pub fn date(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let full=ui.p.area();
    let mut a = full.inset(PAD, PAD);
    let mut head = a.cut_top(50.0);
    clock_header(ui, &mut head, 28.0, 10.0);
    ui.text(&capital(&long_date(st.today())), head, 16.0, 600, c.text);
    ui.spot(head, tr("Date and time settings"), 10.0, Act::Url("ms-settings:dateandtime".into()));
    a.cut_top(12.0);
    let (_,cap,notes,todos)=center_rows(st,full.h+0.5);
    let body=calendar_height(st)+center_height(cap);
    if body>a.h+0.75 && a.h>0. {
        // Keep both the notice center and the existing grid/add-event
        // controls reachable on short or scaled displays.
        ui.out.body=Some((a,body));
    }else{
        center(ui,&mut a,cap,notes,todos);
        calendar(ui,a);
    }
}
pub fn date_body(ui:&mut Ui){
    let mut a=ui.p.area();
    let (_,cap,notes,todos)=center_rows(ui.st,a.h+PAD*2.+62.+0.5);
    center(ui,&mut a,cap,notes,todos);
    calendar(ui,a);
}

pub fn music_rows(st: &State, col: usize) -> Vec<(usize, &(String, String))> {
    let q = &st.spotify;
    let text = st.draft(Field::MusicFilter).trim().to_lowercase();
    let words:Vec<_>=text.split_whitespace().collect();
    [&q.library, &q.tracks, &q.items][col].iter().enumerate().filter(|(_,v)|{
        if words.is_empty(){return true;}
        let (name,artist)=(v.0.to_lowercase(),v.1.to_lowercase());
        words.iter().all(|w|name.contains(w)||artist.contains(w))
    }).collect()
}
fn player_line(ui: &mut Ui, r: Rect, v: f32, slide: Slide, label: &str) {
    let v = v.clamp(0.0, 1.0);
    let b = r.center(r.w, 3.0);
    ui.p.fill(b, 1.5, ui.c.track);
    ui.p.fill(rect(b.x, b.y, b.w * v, b.h), 1.5, ui.c.text);
    ui.p.circle(b.x + b.w * v, b.cy(), 3.6, ui.c.text);
    let spot = ui.spot(r, label, 5.0, Act::Slide(slide));
    spot.value = v;
    spot.role = Role::Slider;
    spot.glow = None;
}
pub(crate) fn transport_action(st:&State,cmd:smooth_platform::media::Cmd)->Act {
    use smooth_platform::media::Cmd;
    let q=&st.spotify;
    let t=st.track.as_ref();
    if q.connect_selected(t.is_some()).is_some(){
        q.rendered_command(crate::spotify::Command::Transport(cmd),t.is_some())
            .map_or(Act::None,|cmd|Act::Spotify(cmd,q.provider))
    }else if t.is_some_and(|t|match cmd{Cmd::Prev=>t.can_prev,Cmd::Toggle=>t.can_toggle,Cmd::Next=>t.can_next,_=>false}){
        Act::Media(cmd.bind(st.media_source))
    }else{Act::None}
}

pub fn music(ui: &mut Ui) {
    if ui.st.external_media() {
        return media(ui, ui.p.area().inset(14., 14.));
    }
    use crate::spotify::Command::*;
    use smooth_core::color::rgb;
    use smooth_platform::media::Cmd;
    let (st, c) = (ui.st, ui.c);
    let green = rgb(0x1ed760);
    let q = &st.spotify;
    let native=st.track.is_some();
    let command=|cmd|q.rendered_command(cmd,native).map_or(Act::None,|cmd|Act::Spotify(cmd,q.provider));
    let connect=q.connect.as_ref().filter(|_|q.web && q.provider.is_some_and(|p|p.web));
    let selected=q.connect_selected(native);
    let layout=smooth_core::player_layout::Player::new(ui.p.area());
    let footer=layout.footer;
    let mut top=layout.header;
    if st.track.as_ref().is_some_and(|t| t.sources > 1) {
        ui.icon_button(top.cut_right(34.), g::CAST, tr("Another player"), Act::Media(Cmd::Other));
    }
    let brand = top.cut_left(layout.content_w * 0.27);
    ui.p.circle(brand.x + 17.0, brand.cy(), 13.0, green);
    ui.p.icon(g::PLAY, rect(brand.x + 4.0, brand.cy() - 13.0, 26.0, 26.0), 11.0, rgb(0x101010));
    let mut brand_text=brand;
    if footer.compact {brand_text.cut_left(37.0);}else{brand_text=brand.inset(37.0,0.0);}
    if let Some(connect)=connect {
        let h=brand_text.h;
        ui.text("Spotify",brand_text.cut_top(h*0.55),14.0,700,c.text);
        ui.text(&connect.name,brand_text,10.5,500,green);
    } else {ui.text("Spotify", brand_text, 16.0, 700, c.text);}
    let open=ui.spot(brand,tr("Open Spotify"),10.0,Act::Url("spotify:".into()));
    if let Some(connect)=connect {open.tip=Some(format!("Spotify Connect · {}",connect.name));}
    ui.icon_button(top.cut_right(34.0), g::RESTART, tr("Refresh"), command(Read));
    top.cut_right(8.0);
    ui.field(top, Field::MusicFilter, tr("Filter here or press Enter to search Spotify"), Some(g::SEARCH), 13.0);
    for (col, column) in layout.columns.into_iter().enumerate() {
        let area=column.area;
        ui.p.fill(area, 12.0, if c.dark { rgb(0x111113).alpha(0.92) } else { c.card });
        if col == 1 {
            ui.p.fill_gradient(area, 12.0, &[(0.0, rgb(0x7052cb).alpha(0.52)), (0.70, rgb(0x38205a).alpha(0.0))], false);
        }
        let mut list=column.rows;
        let head=column.head;
        if col == 2 {
            for ((label, cmd, on),tab) in [(tr("Queue"), Queue, !q.history), (tr("Recently played"), History, q.history)].into_iter().zip(column.tabs) {
                if tab.w<=0.0||tab.h<=0.0{continue;}
                let measured=ui.p.measure(label,11.5,600);
                let font=if !footer.compact&&column.head.w>=173.0{11.5}else{11.5*(tab.w/measured.max(1.0)).clamp(0.78,1.0)};
                ui.text(label, tab, font, 600, if on { c.text } else { c.dim });
                if on {
                    ui.p.fill(rect(tab.x, tab.bottom() - 4.0, (tab.w - 18.0).max(2.0), 2.0), 1.0, green);
                }
                ui.spot(tab, label, 8.0, command(cmd)).tip=Some(label.into());
            }
            let status=if !q.status.is_empty(){q.status.as_str()}else if q.history{tr("History")}else{tr("Up next")};
            ui.text(status,column.status,11.5,600,if q.status.is_empty(){c.dim}else{c.warn});
        } else {
            ui.text(
                if col == 0 {
                    tr("Your Library")
                } else if q.heading.is_empty() {
                    tr("Tracks")
                } else {
                    &q.heading
                },
                head,
                13.0,
                700,
                c.text,
            );
        }
        let rows = music_rows(st, col);
        let cap=column.capacity();
        let off = st.music_offset[col].min(rows.len().saturating_sub(cap));
        if cap>0 && rows.len() > cap {
            let span = cap as f32 * column.row_height;
            let unit = span / rows.len() as f32;
            ui.p.fill(rect(area.right() - 4.0, list.y + off as f32 * unit, 2.0, cap as f32 * unit), 1.0, c.faint);
        }
        if rows.is_empty() && list.h>=22.0 {
            if col == 1 && !q.ready {
                ui.button(list.cut_top(34.0), None, tr("Open Spotify"), Kind::Normal, Act::Url("spotify:".into()));
            } else if col == 2 && !q.status.is_empty() {
                ui.para(&q.status, list.inset(6.0, 3.0), 12.0, c.dim);
            } else {
                ui.center(tr("No matches"), list.cut_top(40.0), 12.0, 400, c.dim);
            }
        }
        for (i, (name, artist)) in rows.into_iter().skip(off).take(cap) {
            let mut row = list.cut_top(column.row_height).inset(0.0, 1.0);
            let selected = if col == 0 { *name == q.heading } else if let Some(d)=selected {
                q.ids.get(&(col,i)).is_some_and(|id|d.uri.as_ref()==Some(id))
            } else { st.track.as_ref().is_some_and(|t| t.title == *name) };
            if selected {
                ui.p.fill(row, 7.0, c.track);
            }
            let act = if let Some(id)=q.ids.get(&(col,i)){Select(col,i,id.clone())}else{match col {
                0 => Browse(name.clone()),
                1 => Pick(if artist.is_empty() { name.clone() } else { format!("{name} by {artist}") }),
                _ => Play(i, name.clone()),}
            };
            let act=command(act);
            if !matches!(act,Act::None){ui.spot(row,name,8.0,act).tip=Some(name.clone());}
            let cell=row.cut_left(38.0f32.min(column.row_height));
            let tile=cell.center(29.0f32.min(cell.w).min(cell.h),29.0f32.min(cell.w).min(cell.h));
            let cover = if selected && col != 0 && q.connect_selected(native).is_none() { st.cover.as_ref().map(|k| k.1.clone()) } else { None };
            if let Some(image) = cover.or_else(|| q.art.get(&(col, i)).and_then(|key| st.icon(key))) {
                ui.p.image(&image, tile, 4.0, 1.0);
            } else {
                ui.p.fill(tile, 4.0, c.track);
                ui.p.icon(if col == 0 { g::FOLDER } else { '\u{E8D6}' }, tile, 13.0, c.dim);
            }
            row.cut_left(2.0);
            row.cut_right(4.0);
            let title=if artist.is_empty(){row}else{let h=20.0f32.min(row.h*0.56);row.cut_top(h)};
            ui.text(name,title,12.0f32.min((title.h-1.0).max(8.0)),600,if selected{green}else{c.text});
            if !artist.is_empty(){
                ui.text(artist,row,10.8f32.min((row.h-1.0).max(8.0)),400,c.dim);
            }
        }
    }
    let (art,mut title,like)=footer.track_parts();
    let web_art=selected.and_then(|d|d.uri.as_ref()).and_then(|uri|q.ids.iter().find_map(|(key,id)|{
        if id==uri{q.art.get(key).and_then(|key|st.icon(key))}else{None}
    }));
    if let Some(image)=web_art {
        ui.p.image(&image,art,7.0,1.0);
    }else if let Some(k) = st.cover.as_ref().filter(|_|selected.is_none()) {
        ui.p.image(&k.1, art, 7.0, 1.0);
    } else {
        ui.p.fill(art, 7.0, c.track);
        ui.p.icon(g::PLAY, art, 15.0, c.dim);
    }
    let open=if selected.is_some(){Some(Act::Url("spotify:".into()))}
        else {st.track.as_ref().and_then(|t|player_target(st,&t.app))};
    if let Some(open)=open{
        ui.spot(art,tr("Open player"),7.0,open.clone());
        ui.spot(title,tr("Open player"),5.0,open);
    }
    let like_action=command(Like);
    let can_like=!matches!(like_action,Act::None);
    let liked=q.liked&&can_like;
    ui.p.circle(like.cx(), like.cy(), 9.0, if liked { green } else { c.track });
    ui.p.icon(if liked { g::CHECK } else { g::ADD }, like, 11.0, if liked { rgb(0x111111) } else if can_like{c.text}else{c.dim});
    if can_like{ui.spot(like,tr("Save to library"),14.0,like_action).tip=Some(q.library_label.clone());}
    let t = st.track.as_ref();
    let title_h=20.0f32.min(title.h*0.55);
    let (song,artist)=if let Some(d)=selected {
        (if d.title.is_empty(){"Spotify"}else{d.title.as_str()},if d.artist.is_empty(){tr("Spotify Connect")}else{d.artist.as_str()})
    }else{
        (t.map_or("Spotify",|s|s.title.as_str()),t.map_or(tr("Not playing"),|s|s.artist.as_str()))
    };
    ui.text(song,title.cut_top(title_h),12.0,600,c.text);
    ui.text(artist,title,11.0,400,c.dim);
    let playback=crate::spotify::playback(t.filter(|_|selected.is_none()).map(|t|t.playing),selected.is_some(),selected.is_some_and(|d|d.playing));
    let playing=playback.playing();
    let transport=|cmd|transport_action(st,cmd);
    for ((gl,label,act,on),k) in [
        ('\u{E8B1}', tr("Shuffle"), command(Shuffle), q.shuffle),
        (g::PREV, tr("Previous"), transport(Cmd::Prev), false),
        (if playing { g::PAUSE } else { g::PLAY }, tr("Play / Pause"), transport(Cmd::Toggle), false),
        (g::NEXT, tr("Next"), transport(Cmd::Next), false),
        ('\u{E8EE}', tr("Repeat"), command(Repeat), q.repeat),
    ].into_iter().zip(footer.key_cells()) {
        let enabled=!matches!(act,Act::None);
        let on=on&&enabled;
        let main = gl == g::PLAY || gl == g::PAUSE;
        if main {
            ui.p.circle(k.cx(), k.cy(), 16.0f32.min((k.w.min(k.h)/2.0-1.0).max(1.0)), c.text);
        }
        ui.p.icon(
            gl,
            k,
            14.0,
            if !enabled{c.dim}else if main {
                if c.dark {
                    rgb(0x101010)
                } else {
                    rgb(0xffffff)
                }
            } else if on {
                green
            } else {
                c.text
            },
        );
        if on {ui.p.circle(k.cx(),k.bottom()-3.,2.,green);}
        if enabled{ui.spot(k,label,17.0,act).tip=Some(label.into());}
    }
    if let Some((pos,len))=selected.and_then(|d|d.progress) {
        // Read-only progress from this actual Connect player. A native seek
        // belongs to a different source and cannot act on this bar.
        let (now,seek,end)=footer.progress_parts();
        ui.center(&countdown((pos/1000) as i64),now,10.5,400,c.dim);
        ui.center(&countdown((len/1000) as i64),end,10.5,400,c.dim);
        let b=seek.center(seek.w,3.0);
        ui.p.fill(b,1.5,c.track);
        ui.p.fill(rect(b.x,b.y,b.w*(pos as f64/len as f64) as f32,b.h),1.5,c.dim);
    }else if let Some(t)=t.filter(|t|selected.is_none()&&t.duration>0.0) {
        let (now,seek,end)=footer.progress_parts();
        ui.center(&countdown(t.now() as i64),now,10.5,400,c.dim);
        ui.center(&countdown(t.duration as i64),end,10.5,400,c.dim);
        if t.can_seek{player_line(ui,seek,(t.now()/t.duration) as f32,Slide::Seek(st.media_source),tr("Seek"));}
        else{let b=seek.center(seek.w,3.0);ui.p.fill(b,1.5,c.track);ui.p.fill(rect(b.x,b.y,b.w*(t.now()/t.duration) as f32,b.h),1.5,c.dim);}
    }
    use crate::spotify_volume::Display;
    let reported=q.read_only_volume.filter(|_|crate::spotify::current_volume_proof(q)&&(!q.web||selected.is_some()));
    if let Display::Adjustable(source, actual) = crate::spotify_volume::display(st.spotify_control(), reported) {
        let percent = st.spotify_volume.shown(source, actual);
        let v = f32::from(percent) / 100.0;
        let volume=footer.volume_parts(source.is_windows());
        if source.is_windows(){
            // The Windows scalar is distinct from Spotify's playback/Connect
            // control, and changing it never clears an independent mute.
            ui.p.icon(if st.spotify_local_muted{g::MUTE}else{g::VOLUME[(v*3.0).ceil() as usize]},volume.icon,14.0,c.dim);
            let text=if st.spotify_local_muted{tr("Windows app muted")}else{tr("Local Windows app volume")};
            ui.right(&format!("{percent}%"),volume.percent,11.0,500,c.dim);
            ui.text(text,volume.name,10.5,400,c.dim);
            player_line(ui,volume.slider,v,Slide::SpotifyVolume(source.clone()),tr("Spotify Windows app volume"));
        }else{
            let (glyph,label,target)=
                if percent==0{(g::MUTE,tr("Unmute Spotify"),st.spotify_volume.unmute(source))}else{(g::VOLUME[(v*3.0).ceil() as usize],tr("Mute Spotify"),0)};
            ui.icon_button(volume.icon,glyph,label,Act::SpotifyVolume(source.clone(),target));
            ui.right(&format!("{percent}%"),volume.percent,11.0,500,c.dim);
            player_line(ui,volume.slider,v,Slide::SpotifyVolume(source.clone()),tr("Spotify player volume"));
        }
    } else {
        let mut right=footer.volume;right.cut_left(if footer.compact{4.0}else{14.0});
        ui.p.icon(g::VOLUME[0], right.cut_left(32.0), 14.0, c.dim);
        match crate::spotify_volume::display(st.spotify_control(), reported) {
            Display::ReadOnly(value) => {
                ui.text(&format!("{value}% · {}", tr("Read-only")), right.cut_top(18.0), 11.5, 500, c.dim);
                ui.text(tr("Adjust in Spotify"), right.cut_top(18.0), 10.5, 400, c.dim);
            }
            _ => ui.text(tr("Volume unavailable"), right, 10.5, 400, c.dim),
        }
    }
}

#[test]
#[ignore = "requires isolated Windows offscreen rendering; synthetic provider only"]
fn adaptive_player_real_spots_preserve_exact_volume_and_transport_sources() -> windows::core::Result<()> {
    use crate::spotify::{self,Command};
    use crate::spotify_volume::{Mode,ProviderKey,Source};
    use smooth_core::config::{Config,Lang};
    use smooth_platform::{media::{Cmd,Track},util::SystemLook};
    use std::time::Instant;
    use windows::Win32::System::WinRT::*;
    unsafe {RoInitialize(RO_INIT_SINGLETHREADED)?;}
    let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{
        dwSize:size_of::<DispatcherQueueOptions>() as u32,
        threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA,
    })?};
    let gfx=smooth_compose::Gfx::new()?;
    // Only the in-memory render scope is changed. Never start the Spotify
    // worker, touch credentials, open another app or execute any spot.
    struct Reset;
    impl Drop for Reset {fn drop(&mut self){spotify::reset_view();smooth_core::i18n::set_language(Lang::En);}}
    let _reset=Reset;
    for lang in [Lang::En,Lang::Ru,Lang::Pl] {
        smooth_core::i18n::set_language(lang);
        let mut st=State::new(Config::default(),SystemLook{
            dark:true,transparency:true,animations:false,h24:true,language:lang,
        });
        st.cfg.general.language=lang;
        st.cfg.bar.spotify_only=true;
        let track=Track{
            app:"synthetic Spotify".into(),title:"A longer song".into(),artist:"Artist".into(),
            cover:None,playing:true,position:60.0,duration:300.0,at:Instant::now(),
            can_next:true,can_prev:true,can_toggle:true,can_seek:true,sources:2,
        };
        st.spotify.ready=true;
        st.spotify.playing=true;
        st.spotify.library=vec![("Album".into(),"Artist".into())];
        st.spotify.tracks=vec![("Track".into(),"Singer".into())];
        st.drafts.insert(Field::MusicFilter,smooth_core::edit::TextBox::new(" SING  tra "));
        assert_eq!(music_rows(&st,1).len(),1);
        assert!(music_rows(&st,0).is_empty());
        st.drafts.remove(&Field::MusicFilter);
        st.spotify.items=(0..8).map(|i|(format!("Queue track {i}"),"Singer".into())).collect();
        st.spotify.ids.insert((2,0),"synthetic:queue:0".into());
        st.spotify.library_label="Save track".into();
        for (mode,native_track,device) in [(Mode::Web,true,Some(true)),(Mode::Web,true,Some(false)),(Mode::Web,false,Some(false)),(Mode::Web,false,None),(Mode::Windows,true,None),(Mode::Off,true,None)]{
            st.spotify.connect=device.map(|computer|crate::spotify::ConnectPlayer{id:"synthetic-device".into(),name:"Exact PC".into(),computer,title:"Connect song".into(),artist:"Connect artist".into(),uri:Some("spotify:track:item".into()),playing:false,liked:Some(false),progress:Some((1500,3000))});
            st.track=native_track.then(||track.clone());
            if native_track {st.track.as_mut().unwrap().app="Spotify.exe".into();}
            let selected=device.is_some_and(|computer|computer||!native_track);
            st.media_source=if native_track{42}else{0};
            let epoch=spotify::control_mode(mode,true);
            let provider=ProviderKey{web:mode==Mode::Web,view:42,revision:7};
            st.spotify.web=mode==Mode::Web;st.spotify.provider=Some(provider);st.spotify.control_view=spotify::view_epoch();
            st.spotify.volume=None;st.spotify.local_volume_allowed=false;st.spotify_local_volume=None;
            st.spotify.read_only_volume=None;
            let source=match mode{
                Mode::Web if device.is_some()=>{
                    let source=Source::Web("synthetic-device".into(),epoch);
                    st.spotify.volume=Some((source.clone(),37));selected.then_some(source)
                }
                Mode::Windows=>{
                    let source=Source::Windows{epoch,ticket:23};
                    st.spotify.local_volume_allowed=true;st.spotify_local_volume=Some((source.clone(),37));st.spotify_local_observed_at=Some(std::time::Instant::now());Some(source)
                }
                Mode::Off|Mode::Web=>{st.spotify.read_only_volume=Some(37);None}
            };
            for (physical_w,physical_h,scale,edge_offset) in [(1920.0,1080.0,1.25,5),(1280.0,720.0,2.0,5),(768.0,1366.0,2.0,5),
                (1080.0,1920.0,2.5,5),(1366.0,768.0,2.8,5),(1280.0,720.0,2.8,5),(1280.0,720.0,2.8,36)] {
                st.cfg.bar.edge_offset=edge_offset;
                let(ctx_w,ctx_h)=(physical_w/scale,physical_h/scale);
                let ctx=Ctx{apps:0,monitor:1,w:ctx_w,h:ctx_h};
                let(w,h)=smooth_core::player_layout::size(ctx_w,ctx_h-crate::layout::strip(&st));
                gfx.offscreen((w*scale).ceil() as u32,(h*scale).ceil() as u32,scale,|p|{
                    let panel=p.area();let layout=smooth_core::player_layout::Player::new(panel);
                    let mut ui=Ui::new(p,&st,ctx);
                    music(&mut ui);
                    let spots=&ui.out.spots;
                    let volume:Vec<_>=spots.iter().filter(|s|matches!(&s.act,Act::Slide(Slide::SpotifyVolume(_)))).collect();
                    match &source {
                        Some(expected)=>{
                            assert_eq!(volume.len(),1);
                            let s=volume[0];
                            assert!(matches!(&s.act,Act::Slide(Slide::SpotifyVolume(actual)) if actual==expected));
                            assert_eq!(s.role,Role::Slider);
                            assert_eq!(s.r,layout.footer.volume_parts(expected.is_windows()).slider);
                            assert_eq!(s.label,tr(if expected.is_windows(){"Spotify Windows app volume"}else{"Spotify player volume"}));
                            assert!(s.r.w>=30.0&&s.r.h>=12.0&&(s.value-0.37).abs()<0.01,"{:?}",s.r);
                        }
                        None=>assert!(volume.is_empty()),
                    }
                    let mute=spots.iter().filter(|s|matches!(&s.act,Act::SpotifyVolume(_, _))).collect::<Vec<_>>();
                    if let Some(expected)=source.as_ref().filter(|s|!s.is_windows()){
                        assert_eq!(mute.len(),1);
                        assert!(matches!(&mute[0].act,Act::SpotifyVolume(actual,0) if actual==expected));
                    }else{assert!(mute.is_empty());}
                    use crate::spotify::ConnectAction;
                    for wanted in [Command::Like,Command::Shuffle,Command::Repeat,Command::Queue,Command::History] {
                        let expected=st.spotify.rendered_command(wanted,native_track);
                        if let Some(expected)=expected{
                            assert!(spots.iter().any(|s|matches!(&s.act,Act::Spotify(cmd,Some(key)) if *key==provider&&cmd==&expected)));
                        }
                    }
                    for wanted in [Cmd::Prev,Cmd::Toggle,Cmd::Next] {
                        let matching=spots.iter().any(|s|if selected{
                            matches!(&s.act,Act::Spotify(Command::Device(ConnectAction::Transport(cmd),id),Some(key)) if *cmd==wanted&&*key==provider&&id=="synthetic-device")
                        }else{matches!(&s.act,Act::Media(cmd) if *cmd==wanted.bind(st.media_source))});
                        assert_eq!(matching,selected||native_track);
                    }
                    let row=st.spotify.rendered_command(Command::Select(2,0,"synthetic:queue:0".into()),native_track);
                    if let Some(row)=row{
                        assert!(spots.iter().any(|s|matches!(&s.act,Act::Spotify(cmd,Some(key)) if *cmd==row&&*key==provider)));
                    }
                    assert_eq!(spots.iter().any(|s|matches!(&s.act,Act::Slide(Slide::Seek(_)))),native_track&&!selected);
                    assert!(!spots.iter().any(|s|matches!(&s.act,Act::Spotify(Command::Transport(_),_))));
                    // The real renderer's clickable rectangles must stay
                    // visible and mutually exclusive across the dense footer.
                    let targets:Vec<_>=spots.iter().filter(|s|matches!(&s.act,
                        Act::Spotify(Command::Like|Command::Shuffle|Command::Repeat|Command::Transport(_)|Command::Device(ConnectAction::Transport(_)|ConnectAction::Like(..)|ConnectAction::Shuffle|ConnectAction::Repeat,_),_)|
                        Act::Media(Cmd::Bound(_, _))|Act::Slide(Slide::Seek(_)|Slide::SpotifyVolume(_))|Act::SpotifyVolume(_,_)
                    )).collect();
                    for (i,a) in targets.iter().enumerate(){
                        let r=a.r;
                        assert!(r.w>0.0&&r.h>0.0&&r.x>=panel.x&&r.y>=panel.y&&r.right()<=panel.right()+0.1&&r.bottom()<=panel.bottom()+0.1,"{lang:?} {mode:?} {panel:?} {r:?}");
                        assert!(r.contains(r.cx(),r.cy()));
                        for b in targets.iter().skip(i+1){
                            let t=b.r;
                            assert!(r.right()<=t.x+0.01||t.right()<=r.x+0.01||r.bottom()<=t.y+0.01||t.bottom()<=r.y+0.01,"{lang:?} {mode:?} {panel:?} {r:?} {t:?}");
                        }
                    }
                })?;
            }
        }
    }
    Ok(())
}

#[test]
fn calendar_center_only_counts_selected_day_and_stays_bounded(){
    let mut st=State::new(Default::default(),smooth_platform::util::SystemLook{dark:true,transparency:false,animations:false,h24:true,language:smooth_core::config::Lang::En});
    let day=st.today();st.day=day;
    assert_eq!(center_rows(&st,1200.).1,0);
    for _ in 0..6{st.todos.push(smooth_core::store::Todo{text:"test".into(),done:false,day});}
    let (base,cap,_,n)=center_rows(&st,1200.);
    assert_eq!((cap,n),(6,6));
    assert_eq!(center_rows(&st,base+94.).1,1);
    st.day=day.add(1);
    assert_eq!(center_rows(&st,1200.).1,0);
}
