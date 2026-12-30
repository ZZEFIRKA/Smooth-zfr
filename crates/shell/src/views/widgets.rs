//! The panels that open above the smaller islands.
use super::bar::*;
use crate::state::*;
use crate::ui::*;
use smooth_core::config::{Count, Island, Seat};
use smooth_core::date::{span, Date, DAY};
use smooth_core::i18n::{capital, plural, tr, weekday, weekday_short};
use smooth_core::usage::{panel_groups,seats, Plan, Window};
use smooth_core::{rect, Rect};
use smooth_platform::media::{Button, Cmd, Player};
use smooth_platform::wins::Win;

const PAD: f32 = 18.0;
const TOP: usize = 6;
const TRANSPORT: f32 = 44.0;
/// One window among those of an app.
pub const PREVIEW: (f32, f32) = (320.0, 192.0);
const INSET: f32 = 6.0;
const BETWEEN: f32 = 6.0;
fn geometry(n: usize, aspect: f32, ctx: Ctx, preferred: f32) -> (usize, f32, f32) {
    let available = (ctx.w - 32.0).max(100.0);
    let cols = n.clamp(1, 4).min((available / 255.0).floor().max(1.0) as usize);
    let rows = n.max(1).div_ceil(cols);
    let room = (available - (cols - 1) as f32 * BETWEEN) / cols as f32;
    let height = preferred.min(((ctx.h - 112.0) / rows as f32 - 48.0).max(32.0));
    let ratio = aspect.clamp(0.95, 3.65);
    let w = (height * ratio).min(552.0).min(room - 12.0).round();
    (cols, w + 12.0, (w / ratio).round() + 42.0)
}
fn aspect(w: &Win) -> f32 {
    if w.extent.0 <= 0 || w.extent.1 <= 0 { 16.0 / 9.0 } else { w.extent.0 as f32 / w.extent.1 as f32 }
}
#[test]
fn ultrawide_cards_use_the_width_without_side_cropping() {
    let ctx = Ctx { apps: 0, monitor: 0, w: 2646.0, h: 1108.0 };
    let (_, w, h) = geometry(1, 3440.0 / 1440.0, ctx, 184.0);
    assert!(w > 440.0 && ((w - 12.0) / (h - 42.0) - 3440.0 / 1440.0).abs() < 0.01);
    let (cols, w, _) = geometry(5, 2.4, Ctx { w: 1024.0, ..ctx }, 184.0);
    assert!((w + BETWEEN) * (cols as f32) < 1024.0);
}

pub fn size(st: &State, ctx: Ctx, w: &What) -> (f32, f32) {
    let max = (ctx.h - 90.0).max(1.0);
    match w {
        What::Weather => (400.0, 376.0),
        What::Windows(id) => {
            let list = st.windows_on(id, ctx.monitor);
            let n = list.len().max(1);
            let ratio = list.iter().copied().map(aspect).reduce(f32::max).unwrap_or(16.0 / 9.0);
            let (cols, w, h) = geometry(n, ratio, ctx, st.cfg.bar.preview_size as f32);
            let rows = n.div_ceil(cols);
            let width = cols as f32 * (w + BETWEEN) + 2.0 * INSET - BETWEEN;
            let height = rows as f32 * (h + BETWEEN) + 2.0 * INSET - BETWEEN;
            let expanded = (height + TRANSPORT).min(max);
            let fits = transport_fits(rect(0.0, 0.0, width, expanded).inset(INSET, INSET), rows);
            (width, if fits && preview_player(st, id, &list).is_some() { expanded } else { height.min(max) })
        }
        What::Widget(i) => match i {
            Island::Memory | Island::Cpu => (340.0, PAD * 2.0 + 30.0 + 92.0 + 34.0 + TOP as f32 * 38.0),
            Island::Gpu => (370.0, (PAD * 2.0 + 240.0 + TOP as f32 * 38.0).min(max)),
            Island::Network => (340.0, PAD * 2.0 + 30.0 + 150.0 + 66.0),
            Island::Disk => (330.0, PAD * 2.0 + 34.0 + st.stats.disks.len().max(1) as f32 * 72.0 + 40.0),
            Island::Ai => (404.0, (PAD * 2.0 + 34.0 + if plans(st).next().is_none() { 210.0 } else { plans_height(st) - 10.0 }).min(max).min(620.0)),
            Island::Github => (400.0, 260.0),
            Island::ScreenTime => (350.0, PAD * 2.0 + 40.0 + 60.0 + 118.0 + 8.0 + 6.0 * 38.0),
            Island::Wallpaper => (440.0, 460.0f32.min(max)),
            Island::Apps => {
                let n = st.tasks_on(ctx.monitor).len().saturating_sub(ctx.apps).max(1);
                (n.min(5) as f32 * 84.0 + 24.0, (n.div_ceil(5) as f32 * 86.0 + 24.0).min(max))
            }
            _ => (300.0, 200.0),
        },
        _ => (300.0, 200.0),
    }
}

fn title(ui: &mut Ui, a: &mut Rect, s: &str, right: &str) {
    let mut h = a.cut_top(24.0);
    a.cut_top(6.0);
    let w = ui.p.measure(right, 12.5, 400) + 4.0;
    ui.right(right, h.cut_right(w), 12.5, 400, ui.c.dim);
    ui.text(s, h, 15.0, 600, ui.c.text);
}

pub(crate) fn metric_task_manager_kind(i:Island)->bool {
    matches!(i, Island::Cpu|Island::Memory|Island::Network|Island::Disk)
}
pub(crate) fn metric_task_manager_available(i:Island)->bool {
    // UI-process integrity is stable over its lifetime. The native action
    // independently rechecks it, as well as the actual fixed system path.
    static MEDIUM:std::sync::OnceLock<bool>=std::sync::OnceLock::new();
    metric_task_manager_kind(i) && *MEDIUM.get_or_init(smooth_platform::elevated_input::medium_process)
        && smooth_platform::system_tools::available(smooth_platform::system_tools::Tool::Tasks)
}
const METER_BUTTON:f32=28.0;
const METER_GAP:f32=8.0;
fn meter_header(a:Rect,left:f32,right:f32,available:bool)->Option<(Rect,Rect)> {
    if !available || !left.is_finite() || !right.is_finite() || left<0.0 || right<0.0
        || a.h<30.0 || a.w<left+right+10.0+METER_BUTTON+METER_GAP {return None;}
    let mut text=a;
    let b=text.cut_right(METER_BUTTON);
    text.cut_right(METER_GAP);
    Some((text,rect(b.x,b.y,METER_BUTTON,METER_BUTTON)))
}
/// Keep the existing metric text and body geometry. Only expose the fixed
/// local tool when it fits without shrinking or colliding with existing data.
fn meter_title(ui:&mut Ui,a:&mut Rect,i:Island,s:&str,right:&str) {
    let left=ui.p.measure(s,15.0,600);
    let value=ui.p.measure(right,12.5,400);
    if let Some((mut text,b))=meter_header(*a,left,value,metric_task_manager_available(i)) {
        let button=ui.icon_button(b,g::SPEED,tr("Task Manager"),Act::MetricTaskManager(i));
        button.tip=Some(tr("Task Manager").into());
        title(ui,&mut text,s,right);
        a.y=text.y;a.h=text.h;
    }else{title(ui,a,s,right);}
}

#[test]
fn metric_task_manager_header_preserves_body_and_never_steals_reading_space(){
    let area=rect(18.0,18.0,304.0,400.0);
    let (mut text,button)=meter_header(area,90.0,130.0,true).unwrap();
    assert!(text.right()+METER_GAP<=button.x&&button.right()<=area.right());
    assert!(button.bottom()<=area.y+30.0);
    text.cut_top(24.0);text.cut_top(6.0);
    assert_eq!((text.y,text.h),(area.y+30.0,area.h-30.0));
    for (left,right) in [(180.0,130.0),(90.0,190.0),(f32::NAN,1.0)] {
        assert!(meter_header(area,left,right,true).is_none());
    }
    assert!(meter_header(area,30.0,20.0,false).is_none());
    for i in [Island::Cpu,Island::Memory,Island::Network,Island::Disk] {assert!(metric_task_manager_kind(i));}
    assert!(!metric_task_manager_kind(Island::Apps));
    assert!(!metric_task_manager_kind(Island::Ai));
    assert_ne!(crate::search_identity::activation_key(&Act::MetricTaskManager(Island::Memory),None),
        crate::search_identity::activation_key(&Act::MetricTaskManager(Island::Cpu),None));
    assert_ne!(crate::search_identity::activation_key(&Act::MetricTaskManager(Island::Cpu),None),
        crate::search_identity::activation_key(&Act::SystemTool(smooth_platform::system_tools::Tool::Tasks),None));
}

pub fn draw(ui: &mut Ui, w: &What) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    let i = match w {
        What::Weather => return weather(ui, a),
        What::Windows(id) => return app_windows(ui, id),
        What::Carried(h) => {
            if let Some(w) = st.wins.iter().find(|w| w.hwnd == *h) {
                preview(ui, w, ui.p.area(), false, None);
            }
            return;
        }
        What::Widget(i) => *i,
        _ => return,
    };
    match i {
        Island::Memory => {
            let s = &st.stats;
            let v = if s.mem_total > 0 { s.mem_used as f32 / s.mem_total as f32 } else { 0.0 };
            meter_title(ui, &mut a, i, tr("Memory"), &format!("{} / {}", bytes(s.mem_used), bytes(s.mem_total)));
            big(ui, &mut a, v, tr("in use"));
            top(ui, a, true);
        }
        Island::Cpu => {
            let running = st.stats.uptime.filter(|s| *s > 0).map(|s| {
                tr("Up for {}").replace("{}", &span(s))
            }).unwrap_or_default();
            let space = ui.p.measure(tr("Processor"), 15.0, 600) + ui.p.measure(&running, 12.5, 400) + 10.0;
            let label = if space <= a.w { &running } else { "" };
            meter_title(ui, &mut a, i, tr("Processor"), label);
            let mut r = a.cut_top(80.0);
            a.cut_top(12.0);
            ui.card(r);
            r = r.inset(14.0, 12.0);
            ui.text(&percent(st.stats.cpu), r.cut_left(86.0), 26.0, 600, c.text);
            let mut h: Vec<f32> = st.cpu.iter().copied().collect();
            while h.len() < 60 {
                h.insert(0, 0.0);
            }
            ui.p.chart(r, &h, 2.0, load_color(&c, st.stats.cpu), true);
            top(ui, a, false);
        }
        Island::Gpu => gpu(ui, a),
        Island::Network => {
            meter_title(ui, &mut a, i, tr("Network"), if st.net.name.is_empty() { tr("Not connected") } else { &st.net.name });
            let r = a.cut_top(138.0);
            a.cut_top(12.0);
            ui.card(r);
            if st.traffic.len()>=2 {
                let peak=st.traffic.iter().flat_map(|t|[t.0,t.1]).fold(64.0*1024.0,f32::max);
                for (k,col) in [(0,c.accent),(1,c.good)] {
                    let h:Vec<f32>=st.traffic.iter().map(|t|if k==0{t.0}else{t.1}/peak).collect();
                    ui.p.chart(r.inset(12.0,16.0),&h,2.0,col,k==0);
                }
                let scale_label=network_speed(st.cfg.bar.bits,Some(peak as f64)).unwrap_or_else(||tr("Awaiting refresh").into());
                ui.right(&scale_label,rect(r.x,r.y+5.0,r.w-10.0,14.0),10.5,400,c.faint);
            }else{ui.center(tr("Awaiting refresh"),r,12.0,400,c.dim);}
            for (r, (l, v, col)) in a.columns(2, 10.0).into_iter().zip([(tr("Download"), st.stats.down, c.accent), (tr("Upload"), st.stats.up, c.good)]) {
                ui.card(r);
                ui.p.circle(r.x + 17.0, r.y + 21.0, 4.0, col);
                ui.text(l, rect(r.x + 28.0, r.y + 11.0, r.w - 34.0, 18.0), 12.0, 400, c.dim);
                let (value,size)=network_speed(st.cfg.bar.bits,v).map(|v|(v,15.0)).unwrap_or_else(||(tr("Awaiting refresh").into(),12.0));
                ui.text(&value,rect(r.x+14.0,r.y+31.0,r.w-20.0,22.0),size,600,c.text);
            }
        }
        Island::Disk => {
            meter_title(ui, &mut a, i, tr("Disks"), "");
            a.cut_top(4.0);
            if st.stats.disks.is_empty() {
                let r = a.cut_top(72.0).inset(0.0, 4.0);
                ui.card(r);
                ui.center(tr("Awaiting refresh"), r, 12.0, 400, c.dim);
            }
            for d in &st.stats.disks {
                let r = a.cut_top(72.0).inset(0.0, 4.0);
                ui.card(r);
                let mut q = r.inset(14.0, 11.0);
                let name = if d.label.is_empty() { format!("{} {}:", tr("Disk"), d.letter) } else { format!("{} ({}:)", d.label, d.letter) };
                let mut t = q.cut_top(20.0);
                ui.right(&format!("{} {}", bytes(d.free), tr("free")), t.cut_right(110.0), 12.0, 400, c.dim);
                ui.text(&name, t, 13.0, 600, c.text);
                ui.text(&disk_activity(d.busy), q.cut_top(12.0), 10.5, 400, c.dim);
                let b = rect(q.x, q.bottom() - 10.0, q.w, 7.0);
                let v = 1.0 - d.free as f32 / d.total.max(1) as f32;
                ui.p.fill(b, 3.5, c.track);
                ui.p.fill(rect(b.x, b.y, (b.w * v).max(7.0), b.h), 3.5, load_color(&c, v));
                ui.spot(r, &name, 16.0, Act::Url(format!("{}:\\", d.letter)));
            }
            a.cut_top(6.0);
            ui.button(a.cut_top(34.0), None, tr("Free up space"), Kind::Normal, Act::Url("ms-settings:storagesense".into()));
        }
        Island::Ai => limits(ui, a),
        Island::Github => github(ui, a),
        Island::ScreenTime => screen(ui, a),
        Island::Wallpaper => {
            title(ui, &mut a, tr("Wallpaper"), "");
            a.cut_top(4.0);
            let foot = a.cut_bottom(34.0);
            a.cut_bottom(10.0);
            ui.button(foot, None, tr("Personalisation"), Kind::Normal, Act::Url("ms-settings:personalization-background".into()));
            ui.out.body = Some((a, st.wallpapers.len().div_ceil(3) as f32 * 88.0));
        }
        Island::Apps => {
            let tasks = st.tasks_on(ui.ctx.monitor);
            let rest = &tasks[ui.ctx.apps.min(tasks.len())..];
            for (n, t) in rest.iter().enumerate() {
                let r = rect(12.0 + (n % 5) as f32 * 84.0, 12.0 + (n / 5) as f32 * 86.0, 84.0, 86.0).inset(2.0, 2.0);
                let name = st.app_name(&t.id);
                let s = ui.spot(r, &name, 14.0, Act::App(t.id.clone()));
                s.alt = Act::Open(What::Menu(Menu::App(t.id.clone())));
                ui.picture(&IconRef::App(t.id.clone()), rect(r.cx() - 18.0, r.y + 12.0, 36.0, 36.0));
                ui.center(&name, rect(r.x + 4.0, r.bottom() - 26.0, r.w - 8.0, 18.0), 11.5, 400, c.text);
                if !t.windows.is_empty() {
                    let col = if st.alert(t) { c.warn } else { c.accent };
                    ui.p.fill(rect(r.cx() - 3.0, r.y + 51.0, 6.0, 3.0), 1.5, col);
                }
            }
        }
        _ => {}
    }
}

fn big(ui: &mut Ui, a: &mut Rect, v: f32, what: &str) {
    let c = ui.c;
    let r = a.cut_top(80.0);
    a.cut_top(12.0);
    ui.card(r);
    let mut q = r.inset(16.0, 0.0);
    let ring = q.cut_left(56.0);
    ui.p.ring(ring.cx(), ring.cy(), 24.0, 6.0, v, load_color(&c, v), c.track);
    q.cut_left(16.0);
    ui.text(&percent(v), rect(q.x, q.cy() - 25.0, q.w, 32.0), 26.0, 600, c.text);
    ui.text(what, rect(q.x, q.cy() + 7.0, q.w, 18.0), 12.5, 400, c.dim);
}

/// Small loads with a digit after the point, or everything would be 0%.
fn share(v: f32) -> String {
    let p = v * 100.0;
    let s = if p < 9.95 { format!("{p:.1}%") } else { format!("{p:.0}%") };
    if smooth_core::i18n::decimal_comma() {
        s.replace('.', ",")
    } else {
        s
    }
}
fn gpu(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let Some(card) = st.gpu.chosen() else {
        title(ui, &mut a, tr("Graphics card"), "");
        ui.center(tr("GPU data unavailable"), a, 13.0, 400, c.dim);
        return;
    };
    title(ui, &mut a, &card.name, "");
    let plot = a.cut_top(76.0);
    ui.card(plot);
    let mut inset = plot.inset(12.0, 8.0);
    let load = card.load.map(percent).unwrap_or_else(|| "—".into());
    ui.text(&load, inset.cut_left(80.0), 25.0, 600, c.text);
    let history = st.gpu_past.of(card.id.raw());
    if let Some(v) = card.load.filter(|_| history.len() >= 2) {
        let values: Vec<_> = history.iter().copied().collect();
        ui.p.chart(inset, &values, 2.0, load_color(&c, v), true);
    }
    ui.text(tr("Busiest reported GPU engine"),a.cut_top(18.0),11.5,400,c.dim);
    a.cut_top(4.0);
    let mem = a.cut_top(76.0);
    let (dedicated, shared) = card.memory.as_ref().map(|m| (bytes(m.dedicated),bytes(m.shared))).unwrap_or_else(|| ("—".into(),"—".into()));
    for (r, label, value) in [
        (mem.columns(2, 8.0)[0], tr("Dedicated GPU memory"), dedicated),
        (mem.columns(2, 8.0)[1], tr("Shared GPU memory"), shared),
    ] {
        ui.card(r);
        let mut r = r.inset(10.0, 10.0);
        ui.text(label,r.cut_top(18.0),11.5,400,c.dim);
        ui.text(&value,r,17.0,600,c.text);
    }
    if let Some(m)=&card.memory{
        ui.text(&format!("{}: {}",tr("Reported memory instance"),m.physical),a.cut_top(18.0),11.5,400,c.dim);
    }
    a.cut_top(8.0);
    ui.text(tr("Works the hardest"),a.cut_top(28.0),12.5,600,c.dim);
    if !st.gpu.top_available{
        ui.text(tr("Awaiting refresh"),a.cut_top(22.0),12.5,400,c.dim);
        return;
    }
    for (path, load) in st.gpu.top.iter().take(TOP) {
        if a.h < 38.0 { break; }
        let mut row = a.cut_top(38.0);
        ui.picture(&IconRef::App(path.clone()), row.cut_left(26.0).center(24.0, 24.0));
        row.cut_left(10.0);
        ui.right(&percent(*load), row.cut_right(74.0), 12.5, 600, c.text);
        ui.text(&st.app_name(path), row, 13.0, 400, c.text);
    }
}

fn top(ui: &mut Ui, mut a: Rect, memory: bool) {
    let (st, c) = (ui.st, ui.c);
    ui.text(if memory { tr("Takes the most memory") } else { tr("Works the hardest") }, a.cut_top(28.0), 12.5, 600, c.dim);
    a.cut_top(6.0);
    for (index,p) in st.top.iter().take(TOP).enumerate() {
        let row=a.cut_top(38.0);
        let mut r=row;
        ui.picture(&IconRef::App(p.exe.clone()), r.cut_left(26.0).center(24.0, 24.0));
        r.cut_left(10.0);
        let reading = if memory { p.memory.map(bytes) } else { p.cpu.map(share) };
        ui.right(&reading.unwrap_or_else(|| "—".into()), r.cut_right(74.0), 12.5, 600, c.text);
        let label=st.app_name(&p.exe);
        ui.text(&label, r, 13.0, 400, c.text);
        if let Some(receipt)=crate::metric_location::Row::at(st,memory,index){
            let spot=ui.spot(row,&label,6.,Act::None);spot.role=Role::Context;
            spot.alt=Act::Open(What::Menu(Menu::MetricLocation(receipt)));
        }
    }
}

fn weather(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let Some(w) = &st.weather else { return };
    let town = st.cfg.weather.town.as_ref().map_or("", |t| t.name.as_str());
    let mut h = a.cut_top(64.0);
    ui.p.text(sky_glyph(w.sky, w.day), h.cut_left(60.0), Ui::style(42.0, 400, c.text, smooth_compose::Align::Left));
    h.cut_left(8.0);
    ui.text(&degrees(st, w.temp), h.cut_left(84.0), 38.0, 600, c.text);
    ui.right(town, rect(h.x, h.y + 10.0, h.w, 22.0), 15.0, 600, c.text);
    ui.right(sky_name(w.sky), rect(h.x, h.y + 32.0, h.w, 18.0), 12.5, 400, c.dim);
    if let Some(target)=st.weather_detail.week_target(w){
        let label=tr(if st.weather_detail.expanded(){"Weather overview"}else{"7-day forecast"});
        let width=(ui.p.measure(label,11.0,500)+10.0).min(h.w);
        let hit=rect(h.right()-width,h.y+49.0,width,15.0);
        ui.right(label,rect(h.x,h.y+50.0,h.w,14.0),11.0,500,c.accent);
        ui.spot(hit,label,7.0,Act::ForecastWeek(target)).tip=Some(label.into());
    }
    a.cut_top(8.0);
    let row = a.cut_top(24.0).columns(3, 4.0);
    for (r, (l, v)) in row.into_iter().zip([(tr("Feels like"), degrees(st, w.feels)), (tr("Wind"), tr("{} km/h").replace("{}", &format!("{:.0}", w.wind))), (tr("Humidity"), format!("{:.0}%", w.humidity))]) {
        let lw = ui.p.measure(l, 12.0, 400) + 5.0;
        ui.text(l, r, 12.0, 400, c.faint);
        ui.text(&v, rect(r.x + lw, r.y, r.w - lw, r.h), 12.0, 600, c.dim);
    }
    a.cut_top(10.0);
    if st.weather_detail.expanded(){return weather_week(ui,a,w);}
    let hours = a.cut_top(92.0);
    ui.card(hours);
    let selected = st.weather_detail.selected();
    let mut detail = w.detail_hours(selected.unwrap_or(w.today));
    let readings = (0..7).map_while(|i| {
        if selected.is_some() { detail.next() } else { w.hours.get(i * 2) }
    });
    for (r, (h, t, s, rain)) in hours.inset(8.0, 8.0).columns(7, 0.0).into_iter().zip(readings) {
        let clock = st.clock(*h as i64 * 60);
        let size = if selected.is_some() {
            10.8 * (r.w / (ui.p.measure(&clock, 10.8, 400) + 2.0)).min(1.0)
        } else { 10.8 };
        ui.center(&clock, rect(r.x, r.y, r.w, 16.0), size, 400, c.faint);
        ui.p.text(sky_glyph(*s, (6..21).contains(h)), rect(r.x, r.y + 18.0, r.w, 24.0), Ui::style(17.0, 400, c.text, smooth_compose::Align::Center));
        ui.center(&degrees(st, *t), rect(r.x, r.y + 43.0, r.w, 18.0), 13.0, 600, c.text);
        ui.center(&if *rain >= 10.0 { format!("{rain:.0}%") } else { String::new() }, rect(r.x, r.y + 61.0, r.w, 14.0), 10.5, 400, c.accent);
    }
    a.cut_top(10.0);
    let shown = &w.days[..w.days.len().min(smooth_core::feeds::WEATHER_SHOWN_DAYS)];
    let (lo, hi) = shown.iter().fold((f32::MAX, f32::MIN), |m, d| (m.0.min(d.1), m.1.max(d.2)));
    for (index, (d, l, h, s)) in shown.iter().enumerate() {
        let mut r = a.cut_top(27.0);
        let name = if *d == w.today { tr("Today").to_string() } else { capital(weekday(d.weekday())) };
        if !shown[..index].iter().any(|row| row.0 == *d) {
            if let Some(target) = st.weather_detail.target(w, *d) {
                let active = selected == Some(*d);
                let row = rect(r.x - 6.0, r.y + 1.0, r.w + 12.0, r.h - 2.0);
                if active { ui.p.fill(row, 9.0, c.card); }
                let spot = ui.spot(row, &name, 9.0, Act::ForecastDay(target));
                spot.role = Role::Radio(active);
                spot.tip = Some(tr(if active { "Show upcoming hours" } else { "Show hourly forecast" }).into());
            }
        }
        ui.text(&name, r.cut_left(108.0), 13.0, 400, c.text);
        ui.p.text(sky_glyph(*s, true), r.cut_left(34.0), Ui::style(15.0, 400, c.text, smooth_compose::Align::Center));
        ui.right(&degrees(st, *l), r.cut_left(38.0), 12.5, 400, c.dim);
        ui.right(&degrees(st, *h), r.cut_right(36.0), 12.5, 600, c.text);
        let b = rect(r.x + 10.0, r.cy() - 2.5, r.w - 14.0, 5.0);
        let k = (hi - lo).max(1.0);
        ui.p.fill(b, 2.5, c.track);
        ui.p.fill_gradient(rect(b.x + b.w * (l - lo) / k, b.y, (b.w * (h - l) / k).max(5.0), 5.0), 2.5, &[(0.0, c.accent), (1.0, c.warn)], true);
    }
}
fn weather_week(ui:&mut Ui,mut a:Rect,w:&smooth_core::feeds::Weather){
    let (st,c)=(ui.st,ui.c);
    let selected=st.weather_detail.selected();
    fn chance(rain:Option<f32>)->String{rain.map_or_else(||"—".into(),|v|format!("{v:.0}%"))}
    fn uv(index:Option<f32>)->String{
        index.map_or_else(||"—".into(),|v|{
            let s=format!("{v:.1}");
            if smooth_core::i18n::decimal_comma(){s.replace('.',",")}else{s}
        })
    }
    for (date,low,high,sky) in w.week_days().take(7){
        let mut row=a.cut_top(26.0);
        let label=if *date==w.today{tr("Today").into()}else{capital(weekday(date.weekday()))};
        if let Some(target)=st.weather_detail.target(w,*date){
            let on=selected==Some(*date);
            let hit=rect(row.x-5.0,row.y+1.0,row.w+10.0,row.h-2.0);
            if on{ui.p.fill(hit,8.0,c.card);}
            let spot=ui.spot(hit,&label,8.0,Act::ForecastDay(target));
            spot.role=Role::Radio(on);
            if let Some(d)=w.daily_detail(*date){
                spot.tip=Some(format!("{} {} · {} {}",tr("Rain chance"),chance(d.rain),tr("Max UV index"),uv(d.uv)));
            }
        }
        let d=w.daily_detail(*date);
        ui.text(&label,row.cut_left(105.0),12.5,400,c.text);
        ui.p.text(sky_glyph(*sky,true),row.cut_left(30.0),Ui::style(15.0,400,c.text,smooth_compose::Align::Center));
        ui.right(&chance(d.and_then(|d|d.rain)),row.cut_right(54.0),12.0,500,c.accent);
        ui.center(&format!("UV {}",uv(d.and_then(|d|d.uv))),row.cut_right(63.0),11.5,400,c.dim);
        ui.center(&format!("{} / {}",degrees(st,*low),degrees(st,*high)),row,12.0,500,c.text);
    }
    a.cut_top(5.0);
    let extra=selected.and_then(|d|w.daily_detail(d));
    let detail=a.cut_top(46.0);
    ui.card(detail);
    let clock=|m:Option<u16>|m.map_or_else(||"—".into(),|m|st.clock(i64::from(m)));
    for (r,(label,value)) in detail.inset(4.0,3.0).columns(4,2.0).into_iter().zip([
        (tr("Rain chance"),chance(extra.and_then(|d|d.rain))),
        (tr("Max UV index"),uv(extra.and_then(|d|d.uv))),
        (tr("Sunrise"),clock(extra.and_then(|d|d.sunrise))),
        (tr("Sunset"),clock(extra.and_then(|d|d.sunset))),
    ]){
        let label_size=10.5*(r.w/(ui.p.measure(label,10.5,400)+2.0)).min(1.0);
        let value_size=13.0*(r.w/(ui.p.measure(&value,13.0,600)+2.0)).min(1.0);
        ui.center(label,rect(r.x,r.y,r.w,16.0),label_size,400,c.faint);
        ui.center(&value,rect(r.x,r.y+16.0,r.w,19.0),value_size,600,c.text);
    }
}

fn sky_name(s: smooth_core::feeds::Sky) -> &'static str {
    use smooth_core::feeds::Sky::*;
    match s {
        Clear => tr("Clear"),
        Partly => tr("Partly cloudy"),
        Cloudy => tr("Cloudy"),
        Fog => tr("Fog"),
        Rain => tr("Rain"),
        Snow => tr("Snow"),
        Storm => tr("Storm"),
    }
}

/// What a limit is on, in words.
pub fn window_name(w: &Window) -> String {
    match w.length / DAY {
        _ if !w.label.is_empty() => &w.label,
        _ if w.length == 0 => tr("Limit"),
        0 | 1 => tr("Session"),
        2..=10 => tr("Week"),
        _ => tr("Month"),
    }
    .to_string()
}
/// The accounts of the panel.
fn plans(st: &State) -> impl Iterator<Item = &Plan> {
    st.accounts.iter().zip(seats(&st.cfg.ai, &st.accounts)).filter(|x| x.1 != Seat::Hidden).map(|x| x.0)
}
const HEAD: f32 = 30.0;
const LIMIT: f32 = 44.0;
const LINE: f32 = 20.0;
/// The worst that is about to happen to an account.
fn trouble(p: &Plan, now: i64) -> Option<String> {
    if p.historical(){return None;}
    let soon = p.windows.iter().filter(|w| w.used < 99.5).filter_map(|w| Some((w.runs_out(now)?, w)));
    soon.min_by_key(|s| s.0).map(|(s, w)| format!("{}: {} {}", window_name(w), tr("at this pace runs out in"), span(s)))
}
fn plan_height(p: &Plan, now: i64) -> f32 {
    let lines = trouble(p, now).is_some() as u8 + (p.spare > 0) as u8  + 2 * p.historical() as u8;
    26.0 + HEAD + p.windows.len() as f32 * LIMIT + lines as f32 * LINE + 10.0
}
const GROUP_HEAD:f32=24.0;
const GROUP_ACCOUNT:f32=22.0;
const GROUP_LIMIT:f32=38.0;
const GROUP_NEXT:f32=6.0;
/// A dynamic pace warning can appear/disappear while a panel is scrolled.
/// Reserve its line in grouped accounts using static window evidence so
/// measuring and painting the compact group never disagree at a reset.
fn group_warning_slot(p:&Plan)->bool{
    !p.historical()&&p.windows.iter().any(|w|w.length>0&&w.resets_at>0
        &&w.observed().is_some_and(|used|used>1.0&&used<99.5))
}
fn grouped_height(group:&[&Plan],now:i64)->f32{
    let Some(first)=group.first()else{return 0.0;};
    if group.len()==1{return plan_height(first,now);}
    let accounts=group.iter().map(|p|{
        let notes=usize::from(group_warning_slot(p))+usize::from(p.spare>0);
        GROUP_ACCOUNT+p.windows.len() as f32*GROUP_LIMIT+notes as f32*LINE
    }).sum::<f32>();
    // Same trailing gap convention as the existing card layout.
    16.0+GROUP_HEAD+accounts+GROUP_NEXT*(group.len()-1) as f32+10.0
}
fn plans_height(st: &State) -> f32 {
    if !st.cfg.ai.grouped{return plans(st).map(|p|plan_height(p,utc(st))).sum();}
    let now=utc(st);
    panel_groups(&st.cfg.ai,&st.accounts).iter().map(|g|grouped_height(g,now)).sum()
}

fn limits(ui: &mut Ui, mut a: Rect) {
    let st = ui.st;
    let gear = rect(a.right() - 26.0, a.y - 3.0, 30.0, 30.0);
    let what = if st.cfg.ai.count == Count::Left { tr("what is left") } else { tr("what is used") };
    let w = ui.p.measure(tr("AI limits"), 15.0, 600) + 9.0;
    ui.text(what, rect(a.x + w, a.y + 1.0, a.w - w - 30.0, 24.0), 12.5, 400, ui.c.faint);
    title(ui, &mut a, tr("AI limits"), "");
    ui.icon_button(gear, g::SETTINGS, tr("Settings"), Act::Open(What::Settings(Page::Ai)));
    a.cut_top(4.0);
    if plans(st).next().is_none() {
        let foot = a.cut_bottom(36.0);
        ui.empty(a, g::BOLT, tr("No numbers yet"), tr("Choose where they should come from"));
        ui.button(foot, None, tr("Choose sources"), Kind::Normal, Act::Open(What::Settings(Page::Ai)));
        return;
    }
    ui.out.body = Some((a, plans_height(st)));
}
fn plan(ui: &mut Ui, r: Rect, p: &Plan) {
    let (st, c, now) = (ui.st, ui.c, utc(ui.st));
    ui.card(r);
    let mut q = r.inset(15.0, 13.0);
    let mut h = q.cut_top(HEAD).inset(0.0, 1.0);
    h.h = 22.0;
    // The program of that service lends its icon, if it is here.
    let app = st.apps.iter().find(|a| a.name.eq_ignore_ascii_case(&p.maker)).or_else(|| st.apps.iter().find(|a| a.name.starts_with(&p.maker)));
    let icon = h.cut_left(22.0);
    match app {
        Some(a) => ui.picture(&IconRef::App(a.id.clone()), icon),
        None => letter(ui.p, &c, &p.maker, icon),
    }
    h.cut_left(9.0);
    if !p.historical() && now - p.seen > 1800 {
        let old = format!("{} {}", tr("Last seen"), span(now - p.seen));
        let w = ui.p.measure(&old, 11.5, 400) + 4.0;
        ui.right(&old, h.cut_right(w), 11.5, 400, c.faint);
    }
    let w = ui.p.measure(&p.name, 14.0, 600).min(h.w) + 7.0;
    ui.text(&p.name, h.cut_left(w), 14.0, 600, c.text);
    if p.name != p.maker {
        ui.text(&p.maker, h, 12.0, 400, c.faint);
    }
    if p.historical(){
        ui.text(tr("Recorded usage, account unverified"),q.cut_top(LINE),11.5,400,c.faint);
        let old=format!("{} {}",tr("Last seen"),span(now.saturating_sub(p.seen).max(0)));
        ui.text(&old,q.cut_top(LINE),11.5,400,c.faint);
    }
    account_limits(ui,&mut q,p,now,LIMIT,false);
}

/// Read-only tooltip/accessibility label for long account/limit text in the
/// grouped view. It neither performs nor exposes a new action.
fn readonly_info(ui:&mut Ui,r:Rect,name:&str,detail:&str){
    let s=ui.spot(r,name,0.0,Act::None);
    s.role=Role::Label;
    s.glow=None;
    s.detail=detail.into();
    s.tip=Some(if detail.is_empty(){name.into()}else{format!("{name} · {detail}")});
}

/// The original full-width limit renderer, reused without changing its
/// old geometry, semantics, warnings or default action surface. In grouped
/// cards only the vertical row spacing and read-only labels are different.
fn account_limits(ui:&mut Ui,q:&mut Rect,p:&Plan,now:i64,row_height:f32,grouped:bool){
    let (st,c)=(ui.st,ui.c);
    for w in &p.windows {
        let row=q.cut_top(row_height);
        let mut l=row;
        let v = (if p.historical(){w.observed()}else{w.measured(now)}).map(|used| used / 100.0);
        let shown = v.map(|v| if p.historical(){v}else{st.cfg.ai.shown(v)});
        let mut t = l.cut_top(20.0);
        let value = shown.map(percent).unwrap_or_else(|| "—".into());
        let colour = v.map_or(c.dim, |v| if v > 0.8 { load_color(&c, v) } else { c.text });
        ui.right(&value, t.cut_right(42.0), 13.0, 600, colour);
        let left = w.resets_at - now;
        let when = if p.historical(){tr("Recorded used").into()}else if v.is_none() { tr("Awaiting refresh").into() } else {
            match left {
                _ if w.resets_at <= 0 => String::new(),
                1.. => format!("{} {}", tr("resets in"), span(left)),
                _ => String::new(),
            }
        };
        let long = ui.p.measure(&when, 12.0, 400) + 6.0;
        ui.right(&when, t.cut_right(long), 12.0, 400, c.faint);
        let name=window_name(w);
        ui.text(&name, t, 13.0, 400, c.dim);
        let bar = rect(l.x, l.y + 5.0, l.w, 7.0);
        ui.p.fill(bar, 3.5, v.map_or(c.track, |v| load_track(&c, v)));
        if let (Some(v), Some(shown)) = (v, shown.filter(|s| *s > 0.0)) {
            ui.p.fill(rect(bar.x, bar.y, (bar.w * shown.min(1.0)).max(7.0), 7.0), 3.5, load_color(&c, v));
        }
        // Only measured windows have a meaningful pace marker.
        if let Some(g) = v.filter(|_|!p.historical()).and_then(|_| w.gone(now)) {
            let x = bar.x + bar.w * st.cfg.ai.shown(g);
            ui.p.fill(rect(x.clamp(bar.x + 1.0, bar.right() - 3.0), bar.y - 2.0, 2.0, 11.0), 1.0, c.text.alpha(0.55));
        }
        if grouped{
            let count=if st.cfg.ai.count==Count::Left{tr("what is left")}else{tr("what is used")};
            let detail=format!("{count}: {value}{}",if when.is_empty(){String::new()}else{format!(" · {when}")});
            readonly_info(ui,row,&format!("{} · {name}",p.name),&detail);
        }
    }
    if let Some(t) = trouble(p, now) {
        let row=q.cut_top(LINE);
        ui.text(&t,row,12.0,400,c.warn);
        if grouped{readonly_info(ui,row,&p.name,&t);}
    }else if grouped&&group_warning_slot(p){
        q.cut_top(LINE);
    }
    if p.spare > 0 {
        let message=plural(p.spare as u64, "reset left to use", "resets left to use", ["reset do wykorzystania", "resety do wykorzystania", "resetów do wykorzystania"], ["доступный сброс", "доступных сброса", "доступных сбросов"]);
        let row=q.cut_top(LINE);
        ui.text(&message,row,12.0,400,c.dim);
        if grouped{readonly_info(ui,row,&p.name,&message);}
    }
}

/// One compact service card, each account still owns all its original
/// windows and status. Historical and single-account cards use plan().
fn group_plan(ui:&mut Ui,r:Rect,group:&[&Plan],now:i64){
    let Some(first)=group.first()else{return;};
    if group.len()==1{plan(ui,r,first);return;}
    let c=ui.c;
    ui.card(r);
    let mut q=r.inset(12.0,8.0);
    let service=q.cut_top(GROUP_HEAD);
    let mut head=service;
    let icon=head.cut_left(20.0).center(19.0,19.0);
    letter(ui.p,&c,&first.maker,icon);
    head.cut_left(8.0);
    ui.text(&first.maker,head,14.0,600,c.text);
    readonly_info(ui,service,&first.maker,"");
    for (n,p) in group.iter().enumerate(){
        let row=q.cut_top(GROUP_ACCOUNT);
        let mut h=row;
        let old=(p.seen>0&&now.saturating_sub(p.seen)>1800)
            .then(||format!("{} {}",tr("Last seen"),span(now.saturating_sub(p.seen))));
        if let Some(age)=old.as_ref(){
            let w=(ui.p.measure(age,11.5,400)+4.0).min(h.w*0.52);
            ui.right(age,h.cut_right(w),11.5,400,c.faint);
        }
        ui.text(&p.name,h,13.0,600,c.text);
        readonly_info(ui,row,&p.name,old.as_deref().unwrap_or(""));
        account_limits(ui,&mut q,p,now,GROUP_LIMIT,true);
        if n+1<group.len(){q.cut_top(GROUP_NEXT);}
    }
}

fn github(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let user = &st.cfg.feeds.github;
    title(ui, &mut a, "GitHub", user);
    if user.is_empty() || st.github.is_empty() {
        ui.empty(rect(a.x, a.y, a.w, a.h - 46.0), g::CODE, if user.is_empty() { tr("Whose contributions?") } else { tr("Nothing to show yet") }, tr("Enter a user name in settings"));
        ui.button(a.cut_bottom(36.0), None, tr("Open settings"), Kind::Normal, Act::Open(What::Settings(Page::Feeds)));
        return;
    }
    let today = st.today();
    let sum = |n: i64| st.github.iter().filter(|d| d.0 > today.add(-n) && d.0 <= today).map(|d| d.2 as u64).sum::<u64>();
    let row = a.cut_top(56.0).columns(3, 8.0);
    for (r, (l, v)) in row.into_iter().zip([(tr("Today"), sum(1)), (tr("Week"), sum(7)), (tr("Streak"), streak(st, today))]) {
        ui.card(r);
        ui.text(&v.to_string(), rect(r.x + 13.0, r.y + 7.0, r.w - 20.0, 24.0), 18.0, 600, c.text);
        ui.text(l, rect(r.x + 13.0, r.y + 31.0, r.w - 20.0, 16.0), 11.5, 400, c.dim);
    }
    a.cut_top(12.0);
    let weeks = 24;
    let first = today.week_start(st.cfg.general.week_starts_monday).add(-(weeks - 1) * 7);
    let cell = (a.w + 3.0) / weeks as f32;
    for d in &st.github {
        let n = d.0.days() - first.days();
        if n >= 0 && d.0 <= today {
            ui.p.fill(rect(a.x + (n / 7) as f32 * cell, a.y + (n % 7) as f32 * cell, cell - 3.0, cell - 3.0), 3.4, level_color(&c, d.1));
        }
    }
    let area = rect(a.x, a.y, a.w, 7.0 * cell);
    ui.spot(area, tr("Open profile"), 6.0, Act::Url(format!("https://github.com/{user}"))).glow = None;
}
fn streak(st: &State, today: Date) -> u64 {
    let n = |d: Date| st.github.iter().find(|x| x.0 == d).map_or(0, |x| x.2);
    // Today does not break the streak until it is over.
    let start = if n(today) > 0 { 0 } else { 1 };
    (start..400i64).take_while(|i| n(today.add(-i)) > 0).count() as u64
}

fn screen(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let today = st.today();
    let day = today.add(st.screen_day);
    let mut h = a.cut_top(34.0);
    a.cut_top(6.0);
    if st.screen_day < 0 {
        ui.icon_button(h.cut_right(30.0).center(28.0, 28.0), g::RIGHT, tr("Next day"), Act::ScreenDay(st.screen_day + 1));
    } else {
        h.cut_right(30.0);
    }
    ui.icon_button(h.cut_right(30.0).center(28.0, 28.0), g::LEFT, tr("Previous day"), Act::ScreenDay(st.screen_day - 1));
    let name = match st.screen_day {
        0 => tr("Today").to_string(),
        -1 => tr("Yesterday").to_string(),
        _ => smooth_core::i18n::long_date(day),
    };
    ui.text(tr("Screen time"), h, 15.0, 600, c.text);
    let mut t = a.cut_top(60.0);
    ui.text(&span(st.screen.total(day)), rect(t.x, t.y, t.w, 34.0), 28.0, 600, c.text);
    ui.text(&name, rect(t.x, t.y + 35.0, t.w, 18.0), 12.5, 400, c.dim);
    t = a.cut_top(118.0);
    a.cut_top(8.0);
    let first = day.week_start(st.cfg.general.week_starts_monday);
    let week: Vec<_> = (0..7).map(|i| first.add(i)).collect();
    let max = week.iter().map(|d| st.screen.total(*d)).max().unwrap_or(0).max(3600) as f32;
    for (d, r) in week.into_iter().zip(t.columns(7, 8.0)) {
        let v = st.screen.total(d) as f32 / max;
        let bar = rect(r.x + 4.0, r.y, r.w - 8.0, r.h - 24.0);
        ui.p.fill(bar, 8.0, c.card);
        let q = rect(bar.x, bar.bottom() - (bar.h * v).max(if v > 0.0 { 8.0 } else { 0.0 }), bar.w, (bar.h * v).max(8.0));
        if v > 0.0 {
            ui.p.fill(q, 8.0, if d == day { c.accent } else { c.accent.alpha(0.38) });
        }
        ui.center(
            weekday_short(d.weekday()).trim_end_matches('.'),
            rect(r.x - 4.0, r.bottom() - 19.0, r.w + 8.0, 16.0),
            11.0,
            if d == day { 600 } else { 400 },
            if d == day { c.text } else { c.faint },
        );
        if d <= today {
            ui.spot(r, &format!("{}: {}", weekday(d.weekday()), span(st.screen.total(d))), 9.0, Act::ScreenDay(d.days() - today.days())).role = Role::Radio(d == day);
        }
    }
    let top = st.screen.top(day, 6);
    if top.is_empty() {
        ui.text(tr("Nothing recorded that day"), a.cut_top(38.0), 13.0, 400, c.faint);
    }
    for (id, s) in top {
        let mut r = a.cut_top(38.0);
        ui.picture(&IconRef::App(id.clone()), r.cut_left(26.0).center(24.0, 24.0));
        r.cut_left(10.0);
        ui.right(&span(s), r.cut_right(74.0), 12.5, 600, c.text);
        ui.text(&st.app_name(&id), r, 13.0, 400, c.text);
    }
}

/// A preview represents the whole app. Never guess between two sessions or use the current player as a fallback.
fn preview_player<'a>(st: &'a State, id: &str, shown: &[&Win]) -> Option<&'a Player> {
    if shown.is_empty() || !st.cfg.home.media || st.players.is_empty() {
        return None;
    }
    let windows = st.wins.iter().filter_map(|w| Some((st.owner.get(&w.hwnd)?.as_str(), w.aumid.as_str(), w.exe.as_str())));
    let mut matches = st.players.iter().filter(|p| (!st.cfg.bar.spotify_only || smooth_platform::media::spotify_source(&p.app))
        && smooth_core::tasks::media_owner(&p.app, windows.clone()) == Some(id));
    let p = matches.next()?;
    (matches.next().is_none() && (p.can_prev || p.can_play_pause || p.can_next)).then_some(p)
}

/// Leave at least a usable picture under each 36-DIP title and keep the
/// transport row wide enough for all three 32-DIP targets.
fn transport_fits(area: Rect, rows: usize) -> bool {
    area.w >= 128.0 && area.h >= TRANSPORT + 62.0 * rows as f32 + BETWEEN * rows.saturating_sub(1) as f32
}

pub(crate) fn preview_command_is_current(st: &State, id: &str, monitor: isize, session: u64, button: Button) -> bool {
    preview_player(st, id, &st.windows_on(id, monitor)).filter(|p| p.key == session).is_some_and(|p| match button {
        Button::Previous => p.can_prev,
        Button::Next => p.can_next,
        Button::Play => !p.playing && p.can_play_pause,
        Button::Pause => p.playing && p.can_play_pause,
    })
}

/// The nominal preview height has a minimum thumbnail size. A constrained
/// actual glass can be smaller than that nominal size; require every native
/// title, close button and picture to fit its own row before using the grid.
/// The stock/full-monitor renderer continues to use its original policy.
pub(crate) fn preview_grid_fits(st:&State,ctx:Ctx,id:&str,glass:Rect)->bool {
    let list=st.windows_on(id,ctx.monitor);
    if list.is_empty(){return true;}
    let cols=geometry(list.len(),1.,ctx,st.cfg.bar.preview_size as f32).0;
    let rows=list.len().div_ceil(cols);
    let mut area=glass.inset(INSET,INSET);
    if preview_player(st,id,&list).is_some()&&transport_fits(area,rows){area.cut_bottom(TRANSPORT);}
    let w=(area.w+BETWEEN)/cols as f32-BETWEEN;
    let h=(area.h+BETWEEN)/rows as f32-BETWEEN;
    // Owner icon, title, close button and at least a 20-DIP picture.
    w.is_finite()&&h.is_finite()&&w>=76.&&h>=62.
}
const COMPACT_PREVIEW_ROW:f32=44.;
/// Give the existing explicitly opened preview a legible scroll body even
/// when the nominal grid was squeezed down to a single tiny thumbnail.
/// The already-admitted viewport owns the maximum pane size and placement.
pub(crate) fn restricted_preview_size(st:&State,ctx:Ctx,id:&str,stock:(f32,f32))->(f32,f32){
    let actual=rect(0.,0.,stock.0.min(ctx.w-16.),stock.1.min(ctx.h-16.));
    if preview_grid_fits(st,ctx,id,actual){return stock;}
    let list=st.windows_on(id,ctx.monitor);
    let transport=if preview_player(st,id,&list).is_some(){TRANSPORT}else{0.};
    (actual.w.max(320.).min(ctx.w-16.),actual.h.max(12.+transport+COMPACT_PREVIEW_ROW*list.len().max(1)as f32).min(ctx.h-16.))
}
/// On a genuinely restricted viewport keep the entire exact window list
/// scrollable instead of overlapping native pictures or silently dropping
/// the last rows. Unlike the thumbnail grid, no DWM picture can extend past
/// the actual body clip. Existing window/close and optional transport actions
/// keep their original app/session scope.
pub(crate) fn draw_compact_preview(ui:&mut Ui,id:&str){
    let(st,mut area)=(ui.st,ui.p.area().inset(INSET,INSET));
    let list=st.windows_on(id,ui.ctx.monitor);
    if list.is_empty()||area.w<88.||area.h<COMPACT_PREVIEW_ROW{return;}
    if let Some(p)=preview_player(st,id,&list).filter(|_|area.w>=128.&&area.h>=TRANSPORT+COMPACT_PREVIEW_ROW){
        let keys=area.cut_bottom(TRANSPORT);
        let cmd=|b|Cmd::Preview(p.key,b);
        let toggle=if p.playing{Button::Pause}else{Button::Play};
        super::home::transport_keys(ui,keys,p.playing,p.can_prev.then(||cmd(Button::Previous)),p.can_play_pause.then(||cmd(toggle)),p.can_next.then(||cmd(Button::Next)));
    }
    ui.out.body=Some((area,COMPACT_PREVIEW_ROW*list.len()as f32));
}
fn compact_preview_body(ui:&mut Ui,id:&str){
    let(st,c)=(ui.st,ui.c);let mut area=ui.p.area();
    let list=st.windows_on(id,ui.ctx.monitor);
    // Leave the actual scrollbar rail clear of every exact window target.
    area.cut_right(8.);
    for w in list{
        let r=area.cut_top(COMPACT_PREVIEW_ROW).inset(2.,2.);
        let on=w.hwnd==st.active;
        if on{ui.p.fill(r,12.,c.accent.alpha(0.12));}
        ui.spot(r,&w.title,12.,Act::Window(w.hwnd)).role=Role::Radio(on);
        let mut line=r.inset(6.,4.);
        let close=line.cut_right(26.).center(24.,24.);
        ui.icon_button(close,g::CLOSE,&format!("{} {}",tr("Close"),w.title),Act::CloseWindow(w.hwnd));
        if let Some(id)=st.owner.get(&w.hwnd){
            ui.picture(&IconRef::App(id.clone()),line.cut_left(20.).center(18.,18.));line.cut_left(6.);
        }
        ui.text(&w.title,line,12.5,if on{600}else{400},c.text);
    }
}

/// All windows of one app, as live pictures.
fn app_windows(ui: &mut Ui, id: &str) {
    let (st, c) = (ui.st, ui.c);
    let list = st.windows_on(id, ui.ctx.monitor);
    let mut area = ui.p.area().inset(INSET, INSET);
    let cols = geometry(list.len(), 1.0, ui.ctx, st.cfg.bar.preview_size as f32).0;
    let rows = list.len().max(1).div_ceil(cols);
    let player = preview_player(st, id, &list).filter(|_| transport_fits(area, rows));
    if let Some(p) = player {
        // Keep the 32-DIP hit spots fully inside their dedicated row; they
        // must never overlap a thumbnail or its close button on a tight screen.
        let keys = area.cut_bottom(TRANSPORT);
        let cmd = |b| Cmd::Preview(p.key, b);
        let toggle = if p.playing { Button::Pause } else { Button::Play };
        super::home::transport_keys(ui, keys, p.playing, p.can_prev.then(|| cmd(Button::Previous)), p.can_play_pause.then(|| cmd(toggle)), p.can_next.then(|| cmd(Button::Next)));
    }
    let dx = (area.w + BETWEEN) / cols as f32;
    let dy = (area.h + BETWEEN) / rows as f32;
    for (n, w) in list.iter().enumerate() {
        let r = rect(area.x + (n % cols) as f32 * dx, area.y + (n / cols) as f32 * dy, dx - BETWEEN, dy - BETWEEN);
        let on = w.hwnd == st.active;
        if on && list.len() > 1 {
            ui.p.fill(r, 15.0, c.accent.alpha(0.12));
        }
        ui.spot(r, &w.title, 15.0, Act::Window(w.hwnd)).role = Role::Radio(on);
        preview(ui, w, r, true, player);
    }
}
/// The name of a window and what it looks like now. `closes`: with a button for that.
fn preview(ui: &mut Ui, w: &Win, r: Rect, closes: bool, player: Option<&Player>) {
    let mut h = rect(r.x + 10.0, r.y + 4.0, r.w - 14.0, 28.0);
    let x = h.cut_right(26.0);
    if closes {
        ui.icon_button(x.center(24.0, 24.0), g::CLOSE, &format!("{} {}", tr("Close"), w.title), Act::CloseWindow(w.hwnd));
    }
    if let Some(id) = ui.st.owner.get(&w.hwnd) {
        ui.picture(&IconRef::App(id.clone()), h.cut_left(25.0).center(17.0, 17.0));
        h.cut_left(4.0);
    }
    ui.text(&w.title, h, 12.5, 600, ui.c.text);
    let box_ = rect(r.x + 6.0, r.y + 36.0, r.w - 12.0, (r.h - 42.0).max(1.0));
    let ratio = aspect(w);
    let shot = box_.center(box_.w.min(box_.h * ratio), box_.h.min(box_.w / ratio));
    ui.p.fill(shot, 10.0, ui.c.card);
    ui.p.stroke(shot.inset(-0.5, -0.5), 10.5, 1.0, ui.c.line);
    ui.out.thumbs.push((w.hwnd, shot));
    if let Some(id) = ui.st.owner.get(&w.hwnd).filter(|_| w.minimized) {
        if let (Some(p), Some(t), Some(cover)) = (player, &ui.st.track, &ui.st.cover) {
            if shot.h > 24.0 && p.app.eq_ignore_ascii_case(&t.app)
                && t.cover.as_ref().is_some_and(|pixels| std::sync::Arc::ptr_eq(pixels, &cover.0))
            {
                let side = (shot.h - 16.0).min(104.0);
                let tint = music_color(ui.st);
                ui.p.fill_gradient(shot, 9.0, &[(0.0, tint.alpha(0.26)), (1.0, tint.alpha(0.08))], true);
                ui.p.image(&cover.1, shot.center(side, side), 10.0, 1.0);
                return;
            }
        }
        ui.picture(&IconRef::App(id.clone()), shot.center(40.0, 40.0));
    }
}

pub fn body(ui: &mut Ui, w: &What) {
    if let What::Windows(id)=w{return compact_preview_body(ui,id);}
    let st = ui.st;
    let mut a = ui.p.area();
    if *w == What::Widget(Island::Ai) {
        if st.cfg.ai.grouped{
            let now=utc(st);
            for group in panel_groups(&st.cfg.ai,&st.accounts){
                let r=a.cut_top(grouped_height(&group,now));
                group_plan(ui,rect(r.x,r.y,r.w,r.h-10.0),&group,now);
            }
            return;
        }
        let all: Vec<_> = plans(st).cloned().collect();
        for p in &all {
            let r = a.cut_top(plan_height(p, utc(st)));
            plan(ui, rect(r.x, r.y, r.w, r.h - 10.0), p);
        }
        return;
    }
    if *w != What::Widget(Island::Wallpaper) {
        return;
    }
    for row in st.wallpapers.chunks(3) {
        for (p, r) in row.iter().zip(a.cut_top(88.0).columns(3, 8.0)) {
            let r = rect(r.x, r.y, r.w, r.h - 8.0);
            match st.icon(&format!("wall:{p}")) {
                Some(b) => ui.p.image(&b, r, 12.0, 1.0),
                None => ui.p.fill(r, 12.0, ui.c.card),
            }
            let name = smooth_platform::util::file_stem(p);
            ui.spot(r, &name, 12.0, Act::Wallpaper(p.clone()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> State {
        let mut st = State::new(Default::default(), smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En });
        st.owner.insert(1, "Player".into());
        st.wins.push(Win { extent:(1920,1080), hwnd: 1, title: "Other.exe".into(), aumid: "Player.Id".into(), exe: r"C:\Apps\Player.exe".into(), pid: 1, minimized: false, monitor: 1 });
        for (key, app) in [(1, "Other.exe"), (2, "player.EXE")] {
            st.players.push(Player { key, app: app.into(), playing: key == 1, can_play_pause: true, can_prev: false, can_next: false });
        }
        st
    }

    fn grouped_limits_fixture()->State{
        use smooth_core::usage::CLAUDE_HISTORY;
        let mut st=example();
        // A fixed age well inside an hourly bucket prevents Last seen text
        // from changing between offscreen comparisons across a few seconds.
        let seen=utc(&st)-30*DAY-2*3600-17*60;
        let win=|used,resets_at,length|Window{label:String::new(),used,resets_at,length};
        let p=|id:&str,name:&str,windows:Vec<Window>,spare|Plan{id:id.into(),name:name.into(),maker:"Same provider".into(),windows,seen,spare};
        st.accounts=vec![
            p("a","Account A",vec![win(25.0,0,18000),win(99.0,1,7*DAY)],1),
            p("b","Account B",vec![win(0.0,0,18000),win(-1.0,0,7*DAY)],0),
            p(CLAUDE_HISTORY,"Recorded history",vec![win(12.0,1,18000)],0),
            p("hidden","Hidden fixture",vec![win(50.0,0,18000)],0),
        ];
        st.cfg.ai.accounts.insert("hidden".into(),Seat::Hidden);
        st
    }

    #[test]
    fn grouped_height_is_compact_stable_and_keeps_standalone_history(){
        let mut st=grouped_limits_fixture();
        let before=plans_height(&st);
        st.cfg.ai.grouped=true;
        let groups=panel_groups(&st.cfg.ai,&st.accounts);
        assert_eq!(groups.iter().map(|g|g.len()).collect::<Vec<_>>(),[2,1]);
        let now=utc(&st);
        assert!(plans_height(&st)<before);
        assert_eq!(grouped_height(&groups[1],now),plan_height(groups[1][0],now));
        // Change only a provider observation for this synthetic geometry
        // fixture: a pace warning appears/disappears across reset without
        // moving the group's scroll extent or cutting off its last account.
        st.accounts[0].windows[0]=Window{label:String::new(),used:80.0,resets_at:18000,length:18000};
        let g=panel_groups(&st.cfg.ai,&st.accounts);
        assert!(trouble(g[0][0],9000).is_some());
        assert!(trouble(g[0][0],18000).is_none());
        assert_eq!(grouped_height(&g[0],9000),grouped_height(&g[0],18000));
        assert!(group_warning_slot(g[0][0]));
    }

    #[test]
    #[ignore="Windows native offscreen grouped panel and settings geometry"]
    fn grouped_ai_accounts_retain_every_window_label_and_restore_legacy_pixels()->windows::core::Result<()>{
        if crate::isolated_graphics_test(concat!(module_path!(),"::grouped_ai_accounts_retain_every_window_label_and_restore_legacy_pixels")){return Ok(());}
        use smooth_core::config::Lang;
        use windows::Win32::System::WinRT::*;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>() as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=smooth_compose::Gfx::new()?;
        let what=What::Widget(Island::Ai);
        for lang in [Lang::En,Lang::Ru,Lang::Pl]{
            smooth_core::i18n::set_language(lang);gfx.shared.set_locale(smooth_core::i18n::tag());
            let mut st=grouped_limits_fixture();
            let original=st.cfg.clone();
            for scale in [1.0_f32,1.5,2.0]{
                let ctx=Ctx{apps:0,monitor:1,w:860.,h:740.};
                let render_body=|st:&State|->windows::core::Result<_>{
                    let (w,h)=(368.0_f32,plans_height(st));
                    let pixels=gfx.offscreen((w*scale).ceil()as u32,(h*scale).ceil()as u32,scale,|p|{
                        let mut ui=Ui::new(p,st,ctx);body(&mut ui,&what);
                        if st.cfg.ai.grouped{
                            let spots=&ui.out.spots;
                            assert!(spots.iter().all(|s|matches!(s.act,Act::None)&&s.role==Role::Label&&s.glow.is_none()));
                            for account in ["Account A","Account B"]{
                                for label in [tr("Session"),tr("Week")]{
                                    let row=spots.iter().find(|s|s.label==format!("{account} · {label}")).unwrap();
                                    assert!(row.r.bottom()<=h);
                                    if label==tr("Week"){assert!(row.detail.contains(tr("Awaiting refresh"))&&row.detail.contains("—"));}
                                }
                            }
                            assert!(!spots.iter().any(|s|s.label.contains("Hidden fixture")));
                            assert!(spots.iter().any(|s|s.label=="Same provider"));
                        }else{assert!(ui.out.spots.is_empty());}
                    })?;
                    Ok((h,pixels))
                };
                let original_body=render_body(&st)?;
                st.cfg.ai.grouped=true;
                let compact_body=render_body(&st)?;
                assert!(compact_body.0<original_body.0);
                let (w,h)=size(&st,ctx,&what);
                gfx.offscreen((w*scale).ceil()as u32,(h*scale).ceil()as u32,scale,|p|{
                    let mut ui=Ui::new(p,&st,ctx);draw(&mut ui,&what);
                    assert_eq!(ui.out.body.unwrap().1,compact_body.0);
                    assert!(ui.out.spots.iter().any(|s|matches!(s.act,Act::Open(What::Settings(Page::Ai)))));
                })?;
                st.cfg.ai.grouped=false;
                let restored=render_body(&st)?;
                assert_eq!(restored.0,original_body.0);
                assert!(restored.1==original_body.1,"default card pixels must return unchanged");
                assert_eq!(st.cfg,original);
            }
            gfx.offscreen(440,1800,1.0,|p|{
                let mut ui=Ui::new(p,&st,Ctx{apps:0,monitor:1,w:860.,h:740.});
                crate::views::settings::body(&mut ui,Page::Ai);
                let toggle=ui.out.spots.iter().find(|s|s.label==tr("Accounts of one service together")).unwrap();
                assert_eq!(toggle.role,Role::Toggle(false));
            })?;
        }
        Ok(())
    }

    fn for_app<'a>(st: &'a State, id: &str) -> Option<&'a Player> {
        let shown = st.wins.iter().filter(|w| st.owner.get(&w.hwnd).is_some_and(|owner| owner == id)).collect::<Vec<_>>();
        preview_player(st, id, &shown)
    }

    #[test]
    fn empty_scope_and_tight_rows_have_no_transport() {
        let st = example();
        assert!(preview_player(&st, "Player", &[]).is_none());
        assert!(!transport_fits(rect(0.0, 0.0, 127.0, 200.0), 1));
        assert!(!transport_fits(rect(0.0, 0.0, 256.0, 110.0), 2));
        let mut area = rect(0.0, 0.0, 256.0, 110.0);
        assert!(transport_fits(area, 1));
        let keys = area.cut_bottom(TRANSPORT).center(128.0, 32.0);
        assert!(keys.y >= area.bottom());
    }

    #[test]
    fn shared_executable_does_not_target_another_profile() {
        let mut st = example();
        st.owner.insert(2, "Work".into());
        st.wins.push(Win { extent:(1920,1080), hwnd: 2, aumid: "Work.Id".into(), ..st.wins[0].clone() });
        assert!(for_app(&st, "Player").is_none());
        assert!(for_app(&st, "Work").is_none());
        st.players[1].app = "Work.Id".into();
        assert!(for_app(&st, "Player").is_none());
        assert_eq!(for_app(&st, "Work").unwrap().key, 2);
    }

    #[test]
    fn preview_targets_the_owner_even_when_paused() {
        let mut st = example();
        assert_eq!(for_app(&st, "Player").unwrap().key, 2);
        assert!(for_app(&st, "Unrelated").is_none());
        for name in ["PLAYER.ID", "player", r"C:\Apps\Player.exe"] {
            st.players[1].app = name.into();
            assert_eq!(for_app(&st, "Player").unwrap().key, 2);
        }
        st.players.pop();
        assert!(for_app(&st, "Player").is_none());
    }

    #[test]
    fn preview_has_no_controls_for_ambiguous_disabled_or_read_only_sessions() {
        let mut st = example();
        st.players[0].app = "Player.exe".into();
        assert!(for_app(&st, "Player").is_none());
        st.players.pop();
        st.cfg.home.media = false;
        assert!(for_app(&st, "Player").is_none());
        st.cfg.home.media = true;
        st.players[0].can_play_pause = false;
        assert!(for_app(&st, "Player").is_none());
        st.players[0].can_next = true;
        assert!(for_app(&st, "Player").is_some());
    }

    #[test]
    fn preview_reserves_one_row_per_app_and_respects_screen_height() {
        let mut st = example();
        st.tasks = vec![smooth_core::tasks::Task { id: "Player".into(), windows: vec![1], pinned: false }];
        let mut ctx = Ctx { w: 1366.0, h: 768.0, monitor: 1, apps: 1 };
        let what = What::Windows("Player".into());
        let height = size(&st, ctx, &what).1;
        st.cfg.home.media = false;
        assert_eq!(height, size(&st, ctx, &what).1 + TRANSPORT);
        st.cfg.home.media = true;
        ctx.h = 300.0;
        assert!(size(&st, ctx, &what).1 <= 210.0);
    }
}
