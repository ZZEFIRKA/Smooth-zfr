//! The bar: the islands and the pill at rest.
use super::device_battery;
use crate::state::*;
use crate::ui::*;
use smooth_compose::painter::Shared;
use smooth_compose::Align;
use smooth_core::agents::Phase;
use smooth_core::color::{Color, Palette};
use smooth_core::config::{Ai, BarLimits, Count, Detail, DiskShows, Island, Meters, APP_ICON_MIN, APP_ICON_MAX};
use smooth_core::meter_model as meter;
use smooth_core::usage::{LimitSample,Plan};
use smooth_core::date::{countdown, minutes, span, Date};
use smooth_core::feeds::Sky;
use smooth_core::i18n::{plural, tr};
use smooth_core::{rect, Rect};
use smooth_core::status_order::Item as StatusItem;

pub fn height(st: &State) -> f32 {
    if st.cfg.look.compact {
        40.0
    } else {
        46.0
    }
}
pub fn pill_rest(st: &State) -> f32 {
    height(st)
}
pub const SLOT: f32 = 42.0;

/// The sprite of the mark, among those of the apps.
const START: &str = "start:";
/// The picture of a screenshot in the pill.
const SHOT_H: f32 = 34.0;
const SHOT_GAP: f32 = 6.0;
pub const SHOT_ROUND: f32 = 10.0;
pub const CODE_SIZE: (f32, f32) = (400.0, 196.0);

/// Lays things out from left to right. Without a painter it only measures.
struct Flow<'u, 'a, 'p> {
    ui: Option<&'u mut Ui<'a, 'p>>,
    sh: &'u Shared,
    c: Palette,
    x: f32,
    down: bool,
    rows: bool,
    y: f32,
    widest: f32,
    h: f32,
}
impl<'a, 'p> Flow<'_, 'a, 'p> {
    fn add(&mut self, w: f32, f: impl FnOnce(&mut Ui<'a, 'p>, Rect)) {
        let r = if self.down {rect(0.,self.x,self.h,w)}else{rect(self.x,self.y,w,self.h)};
        if let Some(ui) = &mut self.ui {
            f(ui, r);
        }
        self.x += w;
    }
    fn next_row(&mut self){
        if self.rows && self.x>6. {
            self.widest=self.widest.max(self.x+6.);
            self.y+=self.h;
            self.x=6.;
        }
    }
    fn gap(&mut self, w: f32) {
        self.x += w;
    }
    fn text(&mut self, s: &str, size: f32, weight: u16, col: Color) {
        self.sized(s, s, size, weight, col);
    }
    /// Text in the space `like` would take, so that the island does not twitch with every digit.
    fn sized(&mut self, s: &str, like: &str, size: f32, weight: u16, col: Color) {
        let w = self.sh.measure(s, size, weight, None).0.max(self.sh.measure(like, size, weight, None).0).ceil() + 1.0;
        self.add(w, |ui, r| ui.text(s, r, size, weight, col));
    }
    fn icon(&mut self, glyph: char, size: f32, col: Color) {
        self.add(size + 2.0, |ui, r| ui.p.icon(glyph, r, size, col));
    }
}

fn column(side:bool,i:Island)->(bool,bool){
    // Native tray glyphs and detached status controls share a panel. Stack
    // complete upright rows, not their inner text/icon pieces, so paint and
    // the typed hit rectangles are always in the same orientation.
    (side && i==Island::Apps, side && matches!(i,Island::Status|Island::TrayGroup(_)))
}
pub fn size(st: &State, sh: &Shared, ctx: Ctx, i: Island) -> (f32, f32) {
    size_for(st,sh,ctx,i,crate::layout::vertical(st,ctx))
}
/// Measure the requested orientation before granting side-bar authority.
/// No configuration or effective monitor orientation is changed here.
pub(crate) fn size_for(st:&State,sh:&Shared,ctx:Ctx,i:Island,side:bool)->(f32,f32){
    let h=if i==Island::Pill{pill_height(st)}else{height(st)};
    // Keep the full existing player/timer/agenda pill; an unfit width declines side admission.
    let (down,rows)=column(side,i);
    let mut f = Flow { ui: None, sh, c: st.pal, x: 0.0, h, down,rows,y:0.,widest:0. };
    island(&mut f, st, ctx, i, side);
    let width = if i == Island::Pill && !matches!(st.pill(), Pill::Toast|Pill::Resume) { st.cfg.bar.player_width.clamp(224, 320) as f32 } else { f.x.ceil() };
    if down{(h,width)}else if rows{(width.max(f.widest),if width==0.{0.}else{f.y+h})}else{(width,h)}
}
/// Measure the same strip we draw, with or without the optional controls,
/// using the caller's existing per-display task list.
pub(crate) fn horizontal_apps_width(st: &State, sh: &Shared, ctx: Ctx, tasks: &[smooth_core::tasks::Task], voice: Option<crate::discord::Voice>) -> f32 {
    let mut f = Flow {
        ui: None, sh, c: st.pal, x: 0.0, down: false, rows: false, y: 0.0,
        widest: 0.0, h: height(st),
    };
    app_strip(&mut f, st, ctx, tasks, voice);
    f.x.ceil()
}
pub fn pill_height(st: &State) -> f32 {
    match st.pill() {
        Pill::Toast => 62.0,
        _ => pill_rest(st),
    }
}
pub fn draw(ui: &mut Ui, i: Island) {
    ui.c = ui.st.island_palette();
    let (st, ctx, c, h) = (ui.st, ui.ctx, ui.c, ui.p.area().h);
    let sh = ui.p.shared();
    let side=crate::layout::vertical(st,ctx);
    if let Some(whole) = whole(st, i) {
        let a = ui.p.area();
        let glow=if side{a.h.min(a.w)}else{a.h}/2.;
        let s = ui.spot(a, &whole.0, glow, whole.1);
        s.alt = Act::Open(What::Menu(match i {
            Island::TrayGroup(id) => Menu::TrayGroup(id),
            _ => Menu::Bar,
        }));
        // Compact meter styles are horizontal only; use the actual admitted orientation.
        let compact=st.cfg.bar.meters_for(i,!side)!=Meters::Full;
        s.detail=if compact{compact_reading(st,i).map_or_else(||detail(st,i),|r|r.detail())}else{detail(st,i)};
        s.take = st.shot.map(|s| s.id).filter(|_| i == Island::Pill && st.pill() == Pill::Shot);
        // Without words on it, it says them when pointed at.
        s.tip = if compact{Some(format!("{} · {}",s.label,s.detail))}
            else if i == Island::Clipboard { Some(format!("{}  ·  Win + V", tr("Stash"))) }
            else if i==Island::Ai&&alternate_ai(&st.cfg.ai){(!s.detail.is_empty()).then(||s.detail.clone())}
            else { (i == Island::Ai && st.cfg.ai.detail == Detail::Rings).then(|| s.detail.clone()) };
    }
    let (down,rows)=column(side,i);
    let h=if down||rows{height(st)}else{h};
    island(&mut Flow { ui: Some(ui), sh, c, x: 0.0, h,down,rows,y:0.,widest:0. }, st, ctx, i, side);
}

/// What an island says, in words.
fn detail(st: &State, i: Island) -> String {
    let s = &st.stats;
    match i {
        Island::Memory if s.mem_total > 0 => format!("{}, {}", percent(s.mem_used as f32 / s.mem_total as f32), bytes(s.mem_used)),
        Island::Cpu => percent(s.cpu),
        Island::Gpu => st.gpu.chosen().map_or_else(
            || tr("GPU data unavailable").into(),
            |card| {
                let quantity=match st.cfg.bar.gpu_shows{
                    smooth_core::config::GpuShows::Load=>tr("Busiest reported GPU engine"),
                    smooth_core::config::GpuShows::Memory=>tr("Reported dedicated GPU memory"),
                };
                format!("{} · {}: {}",card.name,quantity,gpu_value(st))
            },
        ),
        Island::Disk => st.disk_bar_sample().map_or_else(|| if st.disk_activity_selected().is_some(){tr("Selected disk unavailable").into()}else{tr("Awaiting refresh").into()}, |d| match st.cfg.bar.disk {
            DiskShows::Free => format!("{}: {} {}", d.letter, bytes(d.free), tr("free")),
            DiskShows::Activity => format!("{}: {}", d.letter, disk_activity(d.busy)),
        }),
        Island::Network if st.cfg.bar.bits=>CompactReading::Rates{
            down:s.down,up:s.up,bits:true,
        }.detail(),
        Island::Network => if let (Some(down),Some(up))=(network_speed(false,s.down),network_speed(false,s.up)) {
            format!("{} {}, {} {}",tr("Download"),down,tr("Upload"),up)
        }else{tr("Awaiting refresh").into()},
        Island::Ai if alternate_ai(&st.cfg.ai) => alternate_ai_detail(st),
        Island::Ai => {
            let all: Vec<_> = on_bar(st).map(|(p, w)| format!("{} {}", p.name,
                w.measured(utc(st)).map(|used| percent(st.cfg.ai.shown(used / 100.0)))
                    .unwrap_or_else(|| tr("Awaiting refresh").into()))).collect();
            let what = if st.cfg.ai.count == Count::Left && !all.is_empty() { format!("{} ", tr("Left:")) } else { String::new() };
            what + &all.join(", ")
        }
        Island::ScreenTime => span(st.screen.total(Date::of(st.now))),
        _ => String::new(),
    }
}

/// Islands that are one big button: what they are called and what they open.
fn whole(st: &State, i: Island) -> Option<(String, Act)> {
    let w = |s: &'static str| Some((tr(s).to_string(), Act::Toggle(What::Widget(i))));
    match i {
        Island::Pill => Some(match st.pill() {
            Pill::Toast => {
                let t = st.toast.as_ref()?;
                let shown=st.display_note(&t.note);
                (
                    format!("{}: {}. {}", st.note_label(&t.note), shown.title, shown.body),
                    match &t.to {
                        To::Sender => Act::NoteOpen(t.note.key(), t.native_lease),
                        To::Activity => Act::NoteDismiss(t.note.key(), None),
                        To::Thread(id) => Act::Agent(id.clone()),
                        To::Calendar(key) => Act::CalendarNotice(key.clone()),
                        To::Tour=>Act::ReleaseTour(true),
                        To::Update => Act::Open(What::Update),
                    },
                )
            }
            Pill::Resume=>(tr("Pick up where you left off?").into(),Act::None),
            Pill::Agents => match st.busy_agents()[..] {
                [a] => (format!("{}: {}", a.title, doing(a.phase)), Act::Agent(a.id.clone())),
                _ => ("T3 Code".into(), st.t3().map_or(Act::Toggle(What::Home), |a| Act::FocusApp(a.id.clone()))),
            },
            Pill::Shot => (tr("Screenshot").into(), Act::Open(What::Shot)),
            Pill::Code => (format!("{}: {}", tr("Copy"), if st.cfg.alerts.mask_codes {"******"}else{&st.code.as_ref()?.digits}), Act::CopyCode(st.code.as_ref()?.id)),
            Pill::Media => if let Some(t)=&st.track {
                (format!("{} – {}",t.title,t.artist),Act::Toggle(if st.cfg.bar.classic_home{What::Home}else{What::Music}))
            }else{
                let d=st.pill_connect()?;
                (format!("{} – {} · Spotify Connect ({})",d.title,d.artist,d.name),Act::Toggle(What::Music))
            },
            Pill::Timer => (tr("Timer").into(), Act::Toggle(What::Home)),
            // Like the existing volume hint this does not change the usual
            // player/Home target and cannot toggle a keyboard lock state.
            Pill::LockKey(kind,on)=>(format!("{} · {}",lock_key_name(kind),tr(if on{"On"}else{"Off"})),Act::Toggle(if st.cfg.bar.classic_home{What::Home}else{What::Music})),
            Pill::LayoutLanguage(code)=>(format!("{} · {code}",tr("Keyboard layout")),Act::Toggle(if st.cfg.bar.classic_home{What::Home}else{What::Music})),
            Pill::Next(_) => (tr("Calendar").into(), Act::Toggle(if st.cfg.bar.classic_home { What::Home } else { What::Calendar })),
            _ => (tr("Music").to_string(), Act::Toggle(if st.cfg.bar.classic_home { What::Home } else { What::Music })),
        }),
        Island::Clipboard => Some((format!("{} · Win + V", tr("Stash")), Act::Toggle(What::Clips))),
        Island::Memory => w("Memory"),
        Island::Cpu => w("Processor"),
        Island::Gpu => w("Graphics card"),
        Island::Disk => w("Disks"),
        Island::Network => w("Network"),
        Island::Ai => w("AI limits"),
        Island::Github => w("GitHub"),
        Island::ScreenTime => w("Screen time"),
        Island::Wallpaper => w("Wallpaper"),
        Island::TrayGroup(_) => Some((tr("Background apps").into(), Act::None)),
        Island::Status | Island::Apps => None,
    }
}

/// The AI accounts on the bar, each with the limit that stands for it.
fn on_bar(st: &State) -> impl Iterator<Item = (&smooth_core::usage::Plan, smooth_core::usage::Window)> {
    let seats = smooth_core::usage::seats(&st.cfg.ai, &st.accounts);
    st.accounts.iter().zip(seats).filter(|x| x.1 == smooth_core::config::Seat::Bar).filter_map(|(p, _)| Some((p, p.main(st.cfg.ai.number, utc(st))?)))
}

/// The classic source/render path remains byte-for-byte unchanged unless
/// the user explicitly chooses one of the new compact visual controls.
fn alternate_ai(ai:&Ai)->bool{ai.both||ai.bar_limits!=BarLimits::Legacy}
struct AiReading{
    label:String,
    sample:LimitSample,
}
fn alternate_ai_accounts(st:&State)->impl Iterator<Item=(&Plan,Vec<AiReading>)>{
    let ai=&st.cfg.ai;
    st.accounts.iter().zip(smooth_core::usage::seats(ai,&st.accounts))
        .filter(|(p,seat)|*seat==smooth_core::config::Seat::Bar&&!p.historical()&&!p.windows.is_empty())
        .filter_map(move |(p,_)|{
            let now=utc(st);
            let readings=if ai.both{
                let pair=p.bar_pair(now);
                vec![AiReading{label:tr("Session").into(),sample:pair.session},
                    AiReading{label:tr("Week").into(),sample:pair.week}]
            }else{
                let w=p.main(ai.number,now)?;
                vec![AiReading{label:super::widgets::window_name(&w),sample:LimitSample::from_window(&w,now)}]
            };
            Some((p,readings))
        })
}
fn alternate_ai_detail(st:&State)->String{
    let ai=&st.cfg.ai;
    let all:Vec<_>=alternate_ai_accounts(st).map(|(p,limits)|{
        let readings=limits.iter().map(|r|{
            let value=match r.sample{
                LimitSample::Absent=>tr("Not reported").into(),
                LimitSample::Unmeasured=>tr("Awaiting refresh").into(),
                LimitSample::Measured(used)=>limit(ai,used),
            };
            format!("{}: {value}",r.label)
        }).collect::<Vec<_>>().join(", ");
        let mut line=format!("{} · {readings}",p.name);
        if p.seen>0&&utc(st).saturating_sub(p.seen)>1800{
            line.push_str(&format!(" · {} {}",tr("Last seen"),span(utc(st).saturating_sub(p.seen))));
        }
        line
    }).collect();
    if all.is_empty(){String::new()}else{
        format!("{} — {}",if ai.count==Count::Left{tr("What is left")}else{tr("What is used")},all.join(" · "))
    }
}
/// An account's short text mark is only a visual shorthand for the name
/// already shown in the tooltip/panel, never a provider identity guess or
/// a request to load a different program's icon.
fn account_mark(name:&str)->String{
    name.chars().find(|c|c.is_alphanumeric()).map_or_else(||"·".into(),|c|c.to_string())
}
fn alternate_ai_island(f:&mut Flow,st:&State){
    let ai=&st.cfg.ai;let c=f.c;
    let marks=ai.bar_limits!=BarLimits::Legacy;
    let names=ai.bar_limits==BarLimits::Legacy&&ai.detail==Detail::Names;
    let numbers=match ai.bar_limits{
        BarLimits::Apart=>false,BarLimits::Marks=>true,
        BarLimits::Legacy=>ai.detail!=Detail::Rings,
    };
    let size=if marks&&ai.both{30.0}else if marks||ai.both{26.0}else{24.0};
    let edge=(f.h-size)/2.0;
    let mut any=false;
    for (p,readings) in alternate_ai_accounts(st){
        if any{f.gap(if numbers{12.0}else{8.0});}else if !numbers{f.gap(edge);}
        any=true;
        let mark=account_mark(&p.name);
        f.add(size,|ui,r|{
            let mut unknown=false;
            for (i,reading) in readings.iter().enumerate(){
                let radius=size/2.0-1.6-4.1*i as f32;
                if let Some(used)=reading.sample.used().map(|p|p/100.0){
                    let color=if !numbers&&used<=0.8{c.dim}else{load_color(&c,used)};
                    ui.p.ring(r.cx(),r.cy(),radius,2.3,ai.shown(used),color,load_track(&c,used));
                }else{
                    unknown=true;
                    ui.p.ring(r.cx(),r.cy(),radius,2.3,0.0,c.dim,c.track);
                }
            }
            if unknown&&!numbers{ui.center("?",r,10.0,600,c.dim);}
            else if marks{ui.center(&mark,r,if ai.both{9.5}else{12.0},600,c.text);}
        });
        if numbers{
            f.gap(7.0);
            if names{f.text(&p.name,12.5,400,c.dim);f.gap(5.0);}
            let value=|r:&AiReading|r.sample.used().map(|u|percent(ai.shown(u/100.0))).unwrap_or_else(||"—".into());
            if readings.len()==2{
                // Both windows remain visually named even when the island
                // is compact. Stable two-line widths avoid digit jitter.
                let reserve=percent(1.0);
                let lines:Vec<_>=readings.iter().map(|r|{
                    let text=format!("{} {}",r.label,value(r));
                    let like=format!("{} {reserve}",r.label);
                    (text,like,r.sample.used().is_some())
                }).collect();
                let width=lines.iter().map(|(text,like,_)|f.sh.measure(text,11.0,600,None).0.max(f.sh.measure(like,11.0,600,None).0)).fold(0.0_f32,f32::max).ceil()+1.0;
                f.add(width,|ui,r|{
                    for (n,(text,_,known)) in lines.iter().enumerate(){
                        ui.text(text,rect(r.x,r.cy()-14.0+14.0*n as f32,r.w,14.0),11.0,600,if *known{c.text}else{c.dim});
                    }
                });
            }else if let Some(r)=readings.first(){
                f.sized(&value(r),&percent(1.0),13.0,600,if r.sample.used().is_some(){c.text}else{c.dim});
            }
        }
    }
    if any&&!numbers{f.gap(edge);}
    if !any{
        f.icon(g::BOLT,14.0,c.dim);f.gap(7.0);f.text(tr("AI limits"),12.5,400,c.dim);
    }
}

fn gpu_value(st: &State) -> String {
    use smooth_core::config::GpuShows;
    st.gpu.chosen().and_then(|card| match st.cfg.bar.gpu_shows {
        GpuShows::Load => card.load.map(percent),
        GpuShows::Memory => card.memory.as_ref().map(|m| bytes(m.dedicated)),
    }).unwrap_or_else(|| "—".into())
}

pub fn percent(v: f32) -> String {
    smooth_core::i18n::percent((v.clamp(0.0, 1.0) * 100.0).round() as u32)
}
fn activity_sample(value: Option<f32>) -> Option<f32> {
    value.filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
}
pub(super) fn disk_activity(value: Option<f32>) -> String {
    activity_sample(value).map_or_else(|| tr("Awaiting refresh").into(), |v| format!("{} {}", percent(v), tr("active")))
}
pub fn load_color(c: &Palette, v: f32) -> Color {
    if v > 0.92 {
        c.bad
    } else if v > 0.8 {
        c.warn
    } else {
        c.accent
    }
}
/// The empty part next to it. That is all there is to see of a limit with nothing left, so it has to say so.
pub fn load_track(c: &Palette, v: f32) -> Color {
    if v > 0.8 {
        load_color(c, v).alpha(0.3)
    } else {
        c.track
    }
}
/// How far a limit is used, in words.
pub fn limit(ai: &Ai, used: f32) -> String {
    let p = percent(ai.shown(used / 100.0));
    match ai.count {
        Count::Left => tr("{} left").replace("{}", &p),
        Count::Used => p,
    }
}
pub fn speed(v: f64) -> String {
    tr("{}/s").replace("{}", &bytes(v as u64))
}
/// An already observed network rate. Keep the existing default byte
/// formatter verbatim for valid samples; only the selected SI text changes.
pub(super) fn network_speed(bits:bool,value:Option<f64>)->Option<String>{
    if bits{
        let r=smooth_core::network_rate::bits(value,smooth_core::i18n::decimal_comma())?;
        Some(format!("{} {}",r.number,tr(r.unit.key())))
    }else{
        meter::observed_rate(value).map(speed)
    }
}
fn network_reserve(bits:bool)->String{
    if bits{network_speed(true,Some(11_100_000.0)).unwrap_or_default()}
    else{speed(88.8*1024.0*1024.0)}
}


fn gauge(f: &mut Flow, v: f32, glyph: char) {
    let c = f.c;
    f.add(24.0, |ui, r| {
        ui.p.ring(r.cx(), r.cy(), 11.0, 2.4, v, load_color(&c, v), c.track);
        ui.p.icon(glyph, r, 10.0, c.dim);
    });
}

/// Optional display data for the exact four existing metric kinds. Neither
/// measuring nor painting this readout can poll a provider or enable a bar.
enum CompactReading{
    Gauge{glyph:char,load:Option<f32>,value:String,reserve:String,detail:String},
    Rates{down:Option<f64>,up:Option<f64>,bits:bool},
}
impl CompactReading{
    fn detail(&self)->String{
        match self{
            Self::Gauge{detail,..}=>detail.clone(),
            Self::Rates{down,up,bits}=>{
                let text=|v:Option<f64>|network_speed(*bits,v).unwrap_or_else(||tr("Awaiting refresh").into());
                format!("{} {}, {} {}",tr("Download"),text(*down),tr("Upload"),text(*up))
            }
        }
    }
}
fn compact_reading(st:&State,i:Island)->Option<CompactReading>{
    let s=&st.stats;
    let missing=||tr("Awaiting refresh").to_owned();
    let percent_reading=|glyph,load:Option<f32>,detail:Option<String>|{
        let value=load.map(percent).unwrap_or_else(||"—".into());
        CompactReading::Gauge{glyph,load,value:value.clone(),reserve:percent(1.0),
            detail:detail.unwrap_or_else(||if load.is_some(){value}else{missing()})}
    };
    Some(match i{
        Island::Cpu=>percent_reading(g::CPU,meter::observed_fraction(s.cpu_observed),None),
        Island::Memory=>{
            let load=meter::fraction(s.mem_used,s.mem_total);
            let detail=load.map(|v|format!("{} · {} / {}",percent(v),bytes(s.mem_used),bytes(s.mem_total)));
            percent_reading(g::MEMORY,load,detail)
        }
        Island::Disk=>{
            let disk=st.disk_bar_sample();
            match st.cfg.bar.disk{
                DiskShows::Free=>{
                    let load=disk.and_then(|d|meter::used_from_free(d.free,d.total));
                    let value=disk.filter(|_|load.is_some()).map(|d|bytes(d.free)).unwrap_or_else(||"—".into());
                    // Keep the actual free-space value's width, just as
                    // the earlier full mode; do not reserve an unused total.
                    let reserve=value.clone();
                    let detail=disk.filter(|_|load.is_some()).map_or_else(missing,|d|format!("{}: {} {} / {}",d.letter,value,tr("free"),bytes(d.total)));
                    CompactReading::Gauge{glyph:g::DISK,load,value,reserve,detail}
                }
                DiskShows::Activity=>{
                    let load=disk.and_then(|d|meter::observed_fraction(d.busy));
                    if let Some(target)=st.disk_activity_selected(){
                        let prefix=format!("{}:",target.letter());
                        let value=load.map_or_else(||"—".to_owned(),percent);
                        let detail=disk.map_or_else(||tr("Selected disk unavailable").into(),|d|format!("{}: {}",d.letter,disk_activity(load)));
                        CompactReading::Gauge{glyph:g::DISK,load,value:format!("{prefix} {value}"),reserve:format!("{prefix} {}",percent(1.0)),detail}
                    }else{
                        let detail=disk.map(|d|format!("{}: {}",d.letter,disk_activity(load)));
                        percent_reading(g::DISK,load,detail)
                    }
                }
            }
        }
        Island::Network=>CompactReading::Rates{down:meter::observed_rate(s.down),up:meter::observed_rate(s.up),bits:st.cfg.bar.bits},
        _=>return None,
    })
}
fn compact_metric_island(f:&mut Flow,mode:Meters,reading:CompactReading){
    let c=f.c;
    let paired=matches!(&reading,CompactReading::Rates{..});
    f.gap(if mode==Meters::Compact||paired{8.0}else{10.0});
    match reading{
        CompactReading::Gauge{glyph,load,value,reserve,..}=>{
            if mode==Meters::Compact{
                if let Some(v)=load{
                    gauge(f,v,glyph);
                }else{
                    // No fake empty ring for an unmeasured adapter/drive.
                    f.add(24.0,|ui,r|ui.p.icon(glyph,r,13.0,c.dim));
                }
                f.gap(6.0);
            }
            let col=match load{
                Some(v) if mode==Meters::Number&&v>0.8=>load_color(&c,v),
                Some(_)=>c.text,None=>c.dim,
            };
            f.sized(&value,&reserve,13.0,600,col);
        }
        CompactReading::Rates{down,up,bits}=>{
            // There is no measured link-capacity denominator. Never invent
            // a network ring: retain both actual directions in two short rows
            // for either compact presentation.
            let line=|v:Option<f64>|network_speed(bits,v).unwrap_or_else(||"—".into());
            let lines=[("↑",line(up),up.is_some()),("↓",line(down),down.is_some())];
            let reserve=network_reserve(bits);
            let width=lines.iter().map(|(_,text,_)|f.sh.measure(text,11.5,400,None).0)
                .fold(f.sh.measure(&reserve,11.5,400,None).0,f32::max).ceil()+1.0;
            f.add(13.0+width,|ui,r|{
                for (n,(arrow,text,known)) in lines.iter().enumerate(){
                    let row=rect(r.x,r.cy()-14.0+14.0*n as f32,r.w,14.0);
                    ui.text(arrow,rect(row.x,row.y,13.0,row.h),11.5,600,c.accent);
                    ui.text(text,rect(row.x+13.0,row.y,width,row.h),11.5,400,if *known{c.text}else{c.dim});
                }
            });
        }
    }
    f.gap(if mode==Meters::Compact||paired{11.0}else{10.0});
}

pub fn sky_glyph(s: Sky, day: bool) -> &'static str {
    match s {
        Sky::Clear if day => "☀️",
        Sky::Clear => "🌙",
        Sky::Partly if day => "⛅",
        Sky::Partly | Sky::Cloudy => "☁️",
        Sky::Fog => "🌫️",
        Sky::Rain => "🌧️",
        Sky::Snow => "🌨️",
        Sky::Storm => "⛈️",
    }
}
pub fn degrees(st: &State, t: f32) -> String {
    let t = if st.cfg.weather.units == smooth_core::config::Units::Fahrenheit { t * 1.8 + 32.0 } else { t };
    format!("{}°", t.round() as i32)
}
pub fn net_glyph(st: &State) -> char {
    let n = &st.net;
    if n.name.is_empty() {
        g::OFFLINE
    } else if n.wireless {
        g::WIFI[n.bars.min(4) as usize]
    } else {
        g::ETHERNET
    }
}
pub fn volume_glyph(st: &State) -> char {
    let s = &st.sound;
    match (s.volume * 100.0) as u32 {
        _ if s.muted => g::MUTE,
        0 => g::VOLUME[0],
        1..=33 => g::VOLUME[1],
        34..=66 => g::VOLUME[2],
        _ => g::VOLUME[3],
    }
}
pub fn battery_glyph(b: &smooth_platform::power::Battery) -> char {
    let i = (b.percent as usize + 5) / 10;
    if b.plugged {
        g::CHARGING[i.min(10)]
    } else {
        g::BATTERY[i.min(10)]
    }
}

fn island(f: &mut Flow, st: &State, ctx: Ctx, i: Island, side:bool) {
    let c = f.c;
    let day = Date::of(st.now);
    match i {
        Island::Clipboard => {
            f.add(42.0, |ui, r| {
                // A simple, centred glyph; older saved badge options no longer draw a dot.
                ui.p.icon(g::STASH, r, 18.0, c.text);
            });
            return;
        }
        Island::Pill => return pill(f, st, ctx),
        Island::Apps => return apps(f, st, ctx),
        Island::TrayGroup(id) => return background_apps(f, st, id,ctx),
        Island::Status => {
            f.gap(6.0);
            if st.time_only(ctx.monitor) {
                let clock=st.bar_clock();
                let width=bar_clock_width(st,f.sh,&clock,13.5,600).ceil()+18.0;
                f.add(width, |ui,r| {
                    ui.center(&clock,r,13.5,600,c.text);
                    let spot=ui.spot(r,tr("Calendar"),16.,Act::Toggle(What::Calendar));
                    spot.alt=Act::Open(What::Menu(Menu::Bar));
                });
            } else { controls(f, st, None,ctx); }
            if f.x == 6.0 { f.x = 0.0; return; }
            f.gap(6.0);
            return;
        }
        _ => {}
    }
    let meter_mode=st.cfg.bar.meters_for(i,!side);
    if meter_mode!=Meters::Full{
        if let Some(reading)=compact_reading(st,i){
            compact_metric_island(f,meter_mode,reading);
            return;
        }
    }
    f.gap(10.0);
    match i {
        Island::Memory => {
            let s = &st.stats;
            let v = if s.mem_total > 0 { s.mem_used as f32 / s.mem_total as f32 } else { 0.0 };
            gauge(f, v, g::MEMORY);
            f.gap(8.0);
            f.sized(&percent(v), "88%", 13.0, 600, c.text);
            f.gap(6.0);
            f.sized(&bytes(s.mem_used), &bytes(s.mem_total), 12.5, 400, c.dim);
        }
        Island::Cpu => {
            let v = st.stats.cpu;
            f.icon(g::CPU, 15.0, c.dim);
            f.gap(7.0);
            f.sized(&percent(v), "88%", 13.0, 600, c.text);
            f.gap(8.0);
            f.add(52.0, |ui, r| {
                let mut h: Vec<f32> = st.cpu.iter().copied().collect();
                while h.len() < 30 {
                    h.insert(0, 0.0);
                }
                ui.p.chart(rect(r.x, 11.0, r.w, r.h - 22.0), &h[h.len() - 30..], 1.6, load_color(&c, v), true);
            });
        }
        Island::Gpu => {
            f.icon(g::SCREEN, 15.0, c.dim);
            f.gap(7.0);
            let value = gpu_value(st);
            f.sized(&value, if st.cfg.bar.gpu_shows == smooth_core::config::GpuShows::Memory { "888.8 GB" } else { "100%" }, 13.0, 600, c.text);
            if st.cfg.bar.gpu_shows == smooth_core::config::GpuShows::Load {
                f.gap(8.0);
                f.add(52.0, |ui, r| {
                    let Some(card) = st.gpu.chosen() else { return };
                    let values = st.gpu_past.of(card.id.raw());
                    if let Some(load) = card.load.filter(|_| values.len() >= 2) {
                        let history: Vec<_> = values.iter().skip(values.len().saturating_sub(30)).copied().collect();
                        ui.p.chart(rect(r.x, 11.0, r.w, r.h - 22.0), &history, 1.6, load_color(&c, load), true);
                    }
                });
            }
        }
        Island::Disk => {
            let d = st.disk_bar_sample().cloned().unwrap_or_default();
            match st.cfg.bar.disk {
                DiskShows::Free => {
                    if d.total > 0 {
                        gauge(f, 1.0 - d.free as f32 / d.total as f32, g::DISK);
                    } else {
                        f.add(24.0, |ui, r| ui.p.icon(g::DISK, r, 13.0, c.dim));
                    }
                    f.gap(8.0);
                    f.text(&if d.total > 0 { bytes(d.free) } else { "—".into() }, 13.0, 600, c.text);
                    f.gap(5.0);
                    f.text(tr("free"), 12.5, 400, c.dim);
                }
                DiskShows::Activity => {
                    let sample = activity_sample(d.busy);
                    if let Some(v) = sample {
                        gauge(f, v, g::DISK);
                    } else {
                        // Absent telemetry is not an idle drive.
                        f.add(24.0, |ui, r| ui.p.icon(g::DISK, r, 13.0, c.dim));
                    }
                    f.gap(8.0);
                    let reading = sample.map_or_else(|| "—".into(), percent);
                    if let Some(target)=st.disk_activity_selected(){
                        f.text(&format!("{}:",target.letter()),12.5,400,c.dim);f.gap(4.0);
                    }
                    f.sized(&reading, "100%", 13.0, 600, c.text);
                }
            }
        }
        Island::Network => {
            let bits=st.cfg.bar.bits;
            let reserve=network_reserve(bits);
            for (glyph, v) in [('↓', st.stats.down), ('↑', st.stats.up)] {
                f.text(&glyph.to_string(), 13.0, 600, c.accent);
                f.gap(4.0);
                f.sized(&network_speed(bits,v).unwrap_or_else(||"—".into()),&reserve,12.5,400,c.text);
                f.gap(if glyph == '↓' { 8.0 } else { 0.0 });
            }
        }
        Island::Ai if alternate_ai(&st.cfg.ai) => alternate_ai_island(f,st),
        Island::Ai => {
            let mut any = false;
            let cfg = &st.cfg.ai;
            if cfg.detail == Detail::Rings && on_bar(st).next().is_some() {
                // One small thing, quiet until a limit is nearly used up. The rest is a click away.
                f.x = (f.h - 24.0) / 2.0;
                f.add(24.0, |ui, r| {
                    let mut unknown = false;
                    for (i, (_, w)) in on_bar(st).take(3).enumerate() {
                        let radius = 10.6 - 3.7 * i as f32;
                        if let Some(used) = w.measured(utc(st)) {
                            let v = used / 100.0;
                            ui.p.ring(r.cx(), r.cy(), radius, 2.3, cfg.shown(v), if v > 0.8 { load_color(&c, v) } else { c.dim }, load_track(&c, v));
                        } else {
                            unknown = true;
                            ui.p.ring(r.cx(), r.cy(), radius, 2.3, 0.0, c.dim, c.track);
                        }
                    }
                    if unknown { ui.center("?", r, 10.0, 600, c.dim); }
                });
                f.x += (f.h - 24.0) / 2.0;
                return;
            }
            for (p, w) in on_bar(st) {
                let v = w.measured(utc(st)).map(|used| used / 100.0);
                let shown = v.map(|v| cfg.shown(v));
                f.gap(if any { 12.0 } else { 0.0 });
                any = true;
                f.add(20.0, |ui, r| {
                    if let (Some(v), Some(shown)) = (v, shown) {
                        ui.p.ring(r.cx(), r.cy(), 8.5, 3.0, shown, load_color(&c, v), load_track(&c, v));
                    } else {
                        ui.p.ring(r.cx(), r.cy(), 8.5, 3.0, 0.0, c.dim, c.track);
                    }
                });
                f.gap(7.0);
                if cfg.detail == Detail::Names {
                    f.text(&p.name, 12.5, 400, c.dim);
                    f.gap(5.0);
                }
                f.sized(&shown.map(percent).unwrap_or_else(|| "—".into()), "88%", 13.0, 600, if shown.is_some() { c.text } else { c.dim });
            }
            if !any {
                f.icon(g::BOLT, 14.0, c.dim);
                f.gap(7.0);
                f.text(tr("AI limits"), 12.5, 400, c.dim);
            }
        }
        Island::Github => {
            let today = st.github.iter().find(|d| d.0 == day).map_or(0, |d| d.2);
            f.icon(g::CODE, 14.0, c.dim);
            f.gap(8.0);
            f.text(&today.to_string(), 13.0, 600, c.text);
            f.gap(5.0);
            f.text(tr("today"), 12.5, 400, c.dim);
            f.gap(9.0);
            for i in (0..7).rev() {
                let level = st.github.iter().find(|d| d.0 == day.add(-i)).map_or(0, |d| d.1);
                f.add(10.0, |ui, r| ui.p.fill(r.center(10.0, 10.0), 3.0, level_color(&c, level)));
                f.gap(if i > 0 { 3.0 } else { 0.0 });
            }
        }
        Island::ScreenTime => {
            for (id, _) in st.screen.top(day, 3) {
                f.add(20.0, |ui, r| ui.picture(&IconRef::App(id), r.center(20.0, 20.0)));
                f.gap(3.0);
            }
            f.gap(5.0);
            f.text(&span(st.screen.total(day)), 13.0, 600, c.text);
        }
        Island::Wallpaper => {
            f.x = 5.0;
            f.add(74.0, |ui, r| {
                let r = r.inset(0.0, 5.0);
                match &st.wallpaper {
                    Some(b) => ui.p.image(b, r, r.h / 2.0, 1.0),
                    None => ui.p.fill(r, r.h / 2.0, c.track),
                }
            });
            f.gap(5.0);
            return;
        }
        _ => {}
    }
    f.gap(14.0);
}

/// Seconds since 1970 in UTC; the state keeps local time.
pub fn utc(_: &State) -> i64 {
    smooth_platform::util::now()
}
pub fn level_color(c: &Palette, level: u8) -> Color {
    match level {
        0 => c.track,
        n => c.accent.alpha([0.35, 0.55, 0.78, 1.0][(n as usize - 1).min(3)]),
    }
}

/// Reserve the widest possible digit/suffix sample at this font size, even
/// with a custom face that does not support tabular figures. Measuring the
/// actual text too prevents clipping without changing the disabled layout.
pub(super) fn current_clock_width(st: &State, sh: &Shared, text: &str, size: f32, weight: u16) -> f32 {
    let width = |text: &str| sh.measure(text, size, weight, None).0;
    let mut widest = width(text);
    if st.cfg.general.clock_seconds {
        for d in '0'..='9' {
            let sample = format!("{d}{d}:{d}{d}:{d}{d}");
            if st.h24() { widest = widest.max(width(&sample)); }
            else {
                widest = widest.max(width(&format!("{sample} AM"))).max(width(&format!("{sample} PM")));
            }
        }
    }
    widest
}

/// Native numerals may have non-tabular fallback glyphs. Reserve the widest
/// measured value for each digit and both half-day templates in the actual
/// chosen locale, but keep the historical minute-only width when disabled.
fn bar_clock_width(st:&State,sh:&Shared,text:&str,size:f32,weight:u16)->f32{
    let Some(set)=st.bar_digits() else{return current_clock_width(st,sh,text,size,weight);};
    let width=|text:&str|sh.measure(text,size,weight,None).0;
    let mut widest=width(text);
    for seconds in [10*3600,22*3600]{
        let template=smooth_core::date::wall_clock(seconds,st.h24(),st.cfg.general.clock_seconds);
        for d in '0'..='9'{
            let sample=template.chars().map(|c|if c.is_ascii_digit(){d}else{c}).collect::<String>();
            widest=widest.max(width(&set.show(&sample)));
        }
    }
    widest
}

/// The clock can be a status control or moved to its own background group.
pub fn clock_island_on(st: &State, island:Island, monitor:isize)->bool {
    st.bar_shows(monitor,island) && (island==Island::Status && st.time_only(monitor) || clock_island(st,island))
}
/// Configured, potentially visible pinned receiver control. The explicit pin
/// supplies consent; a profile that hides that control does not request it.
pub fn headset_control_on(st:&State,island:Island,monitor:isize)->bool {
    if !st.bar_shows(monitor,island){return false;}
    let b=&st.cfg.bar;
    match island {
        Island::Status=>!st.time_only(monitor)&&control_visible(b,"control:headset",None),
        Island::TrayGroup(id)=>control_visible(b,"control:headset",Some("control:headset"))&&
            b.tray_group(id).is_some_and(|g|g.icons.iter().any(|k|k=="control:headset")),
        _=>false,
    }
}
fn clock_island(st: &State, island: Island) -> bool {
    let bar = &st.cfg.bar;
    match island {
        Island::Status => control_visible(bar, "control:clock", None),
        Island::TrayGroup(id) => control_visible(bar, "control:clock", Some("control:clock")) &&
            bar.tray_group(id).is_some_and(|group| group.icons.iter().any(|key| key == "control:clock")),
        _ => false,
    }
}

fn control_visible(bar:&smooth_core::config::Bar,key:&str,only:Option<&str>)->bool {
    !bar.hidden_controls.iter().any(|k| k==key) && match only {
        Some(k)=>k==key,
        None=>!bar.tray_groups.iter().any(|g|g.icons.iter().any(|k| k==key)),
    }
}

/// The native tray icon itself and the legacy WirelessBattery status badge
/// are different visible owners. Moving control:headset does not pin the
/// WirelessBattery icon in that group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BarTraySource {
    NativeGroup(u16),
    Headset(Island),
}

fn tray_source_from_facts(bar: &smooth_core::config::Bar, island: Island, idx: usize,
    marker: Option<&str>, key: &str, native_group: Option<u16>, fallback: Option<usize>,
    icon_visible: bool, windows_icon: bool) -> Option<BarTraySource> {
    if windows_icon { return None; }
    if marker == Some("control:headset") {
        // The fallback is an *ungrouped* native tray icon shown as the
        // existing badge. Never substitute any other control or measurement.
        if fallback != Some(idx) || native_group.is_some() { return None; }
        let visible = match island {
            Island::Status => control_visible(bar, "control:headset", None),
            Island::TrayGroup(id) => control_visible(bar, "control:headset", Some("control:headset"))
                && bar.tray_group(id).is_some_and(|g| g.icons.iter().any(|k| k == "control:headset")),
            _ => false,
        };
        return visible.then_some(BarTraySource::Headset(island));
    }
    if !icon_visible || marker != Some(key) { return None; }
    match island {
        Island::TrayGroup(id) if native_group == Some(id) => Some(BarTraySource::NativeGroup(id)),
        _ => None,
    }
}

/// Validate the marker of an actual rendered tray spot against the same
/// fallback and control visibility used by controls(). Does not edit pins.
pub(crate) fn tray_source(st: &State, island: Island, idx: usize, marker: Option<&str>) -> Option<BarTraySource> {
    let icon = st.tray.get(idx)?;
    let key = st.tray_keys.get(idx)?;
    if st.tray_keys.index(key) != Some(idx) { return None; }
    let fallback = if marker == Some("control:headset") && st.cfg.bar.battery_pins.is_empty() {
        super::quick::wireless_headset(st).map(|(n, _)| n)
    } else { None };
    tray_source_from_facts(&st.cfg.bar, island, idx, marker, key,
        st.tray_keys.group_of(&st.cfg.bar, key), fallback,
        !icon.hidden || st.cfg.bar.show_hidden_tray, icon.of_windows())
}

fn voice_buttons(f:&mut Flow,st:&State,v:crate::discord::Voice,draggable:bool,status:Option<StatusItem>){
    let grouped=st.cfg.bar.discord_voice_grouped;
    if grouped&&(st.cfg.bar.discord_mic||st.cfg.bar.discord_ears){f.next_row();}
    for ears in [false,true] {voice_button(f,st,v,ears,draggable,status.clone(),!grouped);}
}
fn voice_button(f:&mut Flow,st:&State,v:crate::discord::Voice,ears:bool,draggable:bool,status:Option<StatusItem>,new_row:bool){
    if !(if ears{st.cfg.bar.discord_ears}else{st.cfg.bar.discord_mic}) {return}
    let value=v.value(ears);
    let caption=match (ears,value){
        (_,None)=>tr("Discord controls unavailable"),
        (true,Some(true))=>tr("Undeafen"),(true,_)=>tr("Deafen"),
        (false,Some(true))=>tr("Unmute microphone"),(false,_)=>tr("Mute microphone"),
    };
    if new_row{f.next_row();}
    f.add(30.,|ui,r|{
        let c=ui.c;
        let col=match value{Some(true)=>c.bad,Some(false)=>c.text,None=>c.faint};
        ui.p.icon(if ears{g::HEADPHONES}else{g::MIC},r,16.,col);
        if !ears && value==Some(true){
            ui.p.segment((r.cx()-7.,r.cy()+7.),(r.cx()+7.,r.cy()-7.),2.,c.bad);
        }
        // A vertical Apps row is only 30 DIP tall; do not overlap its neighbour.
        let hit=r.center(30.0f32.min(r.w),34.0f32.min(r.h));
        let s=ui.spot(hit,caption,10.,if value.is_some(){Act::Discord(v,ears)}else{Act::None});
        s.tip=Some(format!("{} · {caption}",tr("Discord Voice")));
        if draggable {s.drag=Some("control:voice".into());s.alt=Act::Open(What::Menu(Menu::Bar));}
        s.status=status;
    });
}
fn controls(f:&mut Flow,st:&State,only:Option<&str>,ctx:Ctx) {
    use StatusItem::*;
    let bar=&st.cfg.bar;
    let c=f.c;
    let day=Date::of(st.now);
    let defaults=bar.default_status_order();
    let ordered=if only.is_none(){st.display_profiles.status_order(bar,ctx.monitor).complete(&defaults)}else{defaults};
    let accessories=control_visible(bar,"control:headset",only);
    let badges=if accessories {device_battery::pinned(st)} else {Vec::new()};
    let badge_key=|badge:&device_battery::Badge<'_>|StatusItem::battery(badge.pin.id.as_deref(),&badge.pin.name);
    let (value_width,shown)=if badges.is_empty(){(0.,0)}else{
        // An update from 99% to 100% (or back to unavailable) must not
        // change another pinned device's admission or move its hit target.
        let value_width=f.sh.percentage_width(12.5,500).ceil()+1.0;
        let each=6.0+19.0+2.0+value_width;
        let overflow=f.sh.measure(&format!("+{}",badges.len()),12.5,500,None).0.ceil()+1.0+18.0+16.0+4.0;
        (value_width,device_battery::visible_badges(badges.len(),(ctx.w*0.32).max(overflow),each,overflow))
    };
    let visible_badges:std::collections::HashMap<_,_>=if shown==0{Default::default()}else{
        let by_key:std::collections::HashMap<_,_>=badges.iter().map(|b|(badge_key(b),b)).collect();
        ordered.iter().filter_map(|key|by_key.get(key).map(|&b|(key.clone(),b))).take(shown).collect()
    };
    let voice=st.discord.filter(|_|bar.discord_enabled);
    let network_visible=control_visible(bar,"control:network",None);
    for item in &ordered {
        if *item==VirtualDesktop {
            if only.is_none()&&bar.virtual_desktop_indicator {
                let position=st.desktop_index.and_then(|r|r.position());
                let shown=position.map_or_else(||"–".into(),|p|format!("{}/{}",p.current,p.count));
                let detail=position.map_or_else(||tr("Desktop number unavailable").into(),|p|
                    tr("Desktop {current} of {count}").replace("{current}",&p.current.to_string()).replace("{count}",&p.count.to_string()));
                f.next_row();let from=f.x;f.gap(6.);f.icon(g::APPS,14.,c.text);f.gap(3.);
                f.sized(&shown,"888/888",12.5,500,if position.is_some(){c.text}else{c.dim});f.gap(6.);
                let r=rect(from,f.y+4.,f.x-from,f.h-8.);
                if let Some(ui)=&mut f.ui{
                    let spot=ui.spot(r,tr("Virtual desktop indicator"),0.,Act::None);
                    spot.status=Some(VirtualDesktop);spot.role=Role::Label;spot.glow=None;
                    spot.detail=detail.clone();spot.tip=Some(format!("{detail} · {}",tr("Win + Tab: Task View")));
                    spot.alt=Act::Open(What::Menu(Menu::Bar));
                }
            }
            continue;
        }
        let key=item.detach_key().unwrap_or("control:headset");
        if !control_visible(bar,key,only){continue;}
        let chunk = |f:&mut Flow,label:&str,detail:String,act:Act,draw:&mut dyn FnMut(&mut Flow)| {
            f.next_row();
            let from=f.x;
            let pad=if key=="control:headset"{3.0}else{6.0};
            f.gap(pad);draw(f);f.gap(pad);
            let r=rect(from,f.y+4.0,f.x-from,f.h-8.0);
            if let Some(ui)=&mut f.ui{
                let spot=ui.spot(r,label,16.0,act);
                spot.alt=Act::Open(What::Menu(Menu::Bar));
                spot.detail=detail;
                // Detached groups use their existing generic accessory key;
                // inside Status these spots have an independent typed slot.
                spot.drag=Some(key.into());
                if only.is_none(){spot.status=Some(item.clone());}
            }
        };
        match item {
            VirtualDesktop=>{}, // separate read-only typed status marker above
            Notes=>{
                // Keep the original icon, click, tooltip and hit geometry.
                // A detached Notes control stays in the generic tray path.
                f.next_row();let from=f.x;f.gap(6.);f.icon(g::EDIT,16.,c.text);f.gap(6.);
                let r=rect(from,f.y+4.,f.x-from,f.h-8.);
                if let Some(ui)=&mut f.ui{
                    let s=ui.spot(r,tr("Notes"),12.,Act::Toggle(What::Notebook));
                    s.drag=Some(key.into());s.tip=Some(tr("Notes").into());
                    if only.is_none(){s.status=Some(Notes);}
                }
            },
            Weather=>if let Some(w)=&st.weather{
                chunk(f,tr("Weather"),degrees(st,w.temp),Act::Toggle(What::Weather),&mut |f|{
                    if !st.cfg.weather.temperature_only {
                        f.text(sky_glyph(w.sky,w.day),14.0,400,c.text);f.gap(5.0);
                    }
                    f.text(&degrees(st,w.temp),13.0,600,c.text);
                });
            },
            Desktop=>if bar.desktop_button{
                chunk(f,tr("Show desktop"),String::new(),Act::ShowDesktop,&mut |f|f.icon('\u{E7F4}',15.0,c.text));
            },
            DiscordMic|DiscordEars=>if let Some(v)=voice.filter(|_|bar.discord_mode==0&&!bar.discord_voice_grouped){
                voice_button(f,st,v,*item==DiscordEars,true,only.is_none().then(||item.clone()),true);
            },
            DiscordVoice=>if let Some(v)=voice.filter(|_|bar.discord_mode==0&&bar.discord_voice_grouped){
                voice_buttons(f,st,v,true,only.is_none().then_some(DiscordVoice));
            },
            Discord=>if let Some(v)=voice{
                let label=match v.muted{Some(false)=>tr("Unmuted"),Some(true)=>tr("Muted"),None=>tr("Discord controls unavailable")};
                chunk(f,tr("Discord status dot"),label.into(),Act::None,&mut |f|{
                    f.add(17.,|ui,r|{
                        let (x,y)=(r.cx(),r.cy());
                        ui.p.circle(x,y,7.5,match v.muted{
                            Some(true)=>c.bad,Some(false) if st.discord_speaking=>c.good,_=>c.faint,
                        });

                    });
                });
            },
            Layout=>chunk(f,tr("Keyboard layout"),st.layout_code.clone(),Act::SwitchLayout,&mut |f|{
                f.add(28.,|ui,r|ui.center(&st.layout_code,r,12.5,600,c.text));
            }),
            Tray=>chunk(f,tr("Tray"),String::new(),Act::Toggle(What::Quick(Quick::Tray)),&mut |f|f.icon('\u{E70E}',14.0,c.text)),
            Power=>{
                let battery=st.battery.as_ref().map(|b|format!("{}%",b.percent));
                chunk(f,tr("Power"),battery.clone().unwrap_or_default(),Act::Toggle(What::Quick(Quick::Power)),&mut |f|{
                    if let Some(b)=&st.battery{
                        f.icon(battery_glyph(b),17.0,if b.percent<=10&&!b.plugged{c.bad}else{c.text});
                        f.gap(3.0);f.sized(battery.as_deref().unwrap_or_default(),"88%",12.5,400,c.dim);
                    }else{f.icon(if st.mode==Some(smooth_platform::power::Mode::Efficiency){g::LEAF}else{g::POWER},14.0,c.text);}
                });
            },
            Battery(_)|LegacyBattery(_)=>if let Some(badge)=visible_badges.get(item){
                let value=badge.charge.map_or_else(||"–".into(),device_battery::Charge::text);
                let label=format!("{}: {}",tr("Device battery"),badge.name);
                chunk(f,&label,badge.detail(),Act::Toggle(What::Quick(Quick::Bluetooth)),&mut |f|{
                    let col=match badge.charge{
                        Some(charge) if charge.last_known=>c.dim,
                        Some(charge) if charge.charging=>c.good,
                        Some(charge) if charge.percent<=15=>c.bad,
                        Some(_)=>c.text,None=>c.dim,
                    };
                    f.add(19.0,|ui,r|if badge.radio{device_battery::bar_icon(ui,r,badge.kind,badge.charge)}else{
                        ui.p.icon(g::HEADPHONES,r,14.0,col);
                    });
                    f.gap(2.0);f.add(value_width,|ui,r|ui.text(&value,r,12.5,500,col));
                });
            },
            MoreBatteries=>if shown<badges.len(){
                let more=format!("+{}",badges.len()-shown);
                chunk(f,tr("More device batteries"),more.clone(),Act::Toggle(What::Quick(Quick::Bluetooth)),&mut |f|{
                    f.icon(g::MORE,14.0,c.dim);f.gap(4.0);f.sized(&more,&format!("+{}",badges.len()),12.5,500,c.text);
                });
            },
            HeadsetFallback=>if bar.battery_pins.is_empty(){
                if let Some((n,level))=super::quick::wireless_headset(st){
                    chunk(f,tr("Headset battery"),format!("{level}%"),Act::Tray(n),&mut |f|f.add(23.,|ui,r|super::quick::tray_art(ui,n,r)));
                }
            },
            Network=>{
                let now=format!("{}, {}",if st.net.name.is_empty(){tr("Not connected")}else{&st.net.name},percent(st.sound.volume));
                chunk(f,tr("Quick settings"),now,Act::Toggle(What::Quick(Quick::Main)),&mut |f|{
                    if !st.in_use.microphone.is_empty(){f.icon(g::MIC,13.0,c.warn);f.gap(7.0);}
                    if !st.in_use.camera.is_empty(){f.icon(g::CAMERA,13.0,c.good);f.gap(7.0);}
                    f.icon(net_glyph(st),15.0,if st.net.online{c.text}else{c.dim});
                    if !bar.split_controls&&control_visible(bar,"control:sound",None){f.gap(8.0);f.icon(volume_glyph(st),15.0,c.text);}
                });
            },
            Sound=>if bar.split_controls||only.is_some()||!network_visible{
                chunk(f,tr("Sound"),percent(st.sound.volume),Act::Toggle(What::Quick(Quick::Sound)),&mut |f|f.icon(volume_glyph(st),15.0,if st.sound.muted{c.dim}else{c.text}));
            },
            Clock=>{
                let clock=st.bar_clock();
                let now=st.bar_number_text(smooth_core::i18n::long_date(day))+", "+&clock;
                chunk(f,tr("Calendar"),now,Act::Toggle(if bar.classic_home{What::Home}else{What::Calendar}),&mut |f|{
                    let date = st.status_date();
                    if !date.is_empty() {
                        f.text(&date,13.0,400,c.dim);f.gap(7.0);
                    }
                    if st.cfg.general.clock_seconds||st.bar_digits().is_some(){
                        let w=bar_clock_width(st,f.sh,&clock,13.5,600).ceil()+1.0;
                        f.add(w,|ui,r|ui.text(&clock,r,13.5,600,c.text));
                    }else{f.sized(&clock,&st.clock(20*60),13.5,600,c.text);}
                });
            },
        }
    }
}
fn background_apps(f: &mut Flow, st: &State, id: u16,ctx:Ctx) {
    let icons = super::quick::tray_group(st, id);
    let Some(group)=st.cfg.bar.tray_group(id) else {return};
    // Wide empty ends give the island a separate drag/menu target from its tray icons.
    let pad=if f.rows{6.0}else{10.0};
    f.gap(pad);
    for saved in &group.icons {
        if saved.starts_with("control:") {
            controls(f,st,Some(saved),ctx);
            continue;
        }
        let Some(n)=st.tray_keys.index(st.tray_keys.resolve(saved)).filter(|i|icons.contains(i)) else {continue};
        let icon = &st.tray[n];
        let label = if icon.tip.is_empty() { tr("App in the background").into() } else { icon.tip.replace(['\r', '\n'], " ") };
        f.next_row();
        f.add(36.0, |ui, r| {
            let q = r.center(34.0, 34.0);
            let s = ui.spot(q, &label, 11.0, Act::Tray(n));
            s.drag = st.tray_keys.get(n).cloned();
            s.alt = Act::TrayMenu(n);
            s.tip = Some(label);
            super::quick::tray_art(ui,n,q);
        });
    }
    if f.x==pad&&f.y==0. {f.x=0.0;} else {f.gap(pad);}
}

fn app_icon_size(st: &State) -> f32 {
    f32::from(st.cfg.bar.icon_size.clamp(APP_ICON_MIN, APP_ICON_MAX))
}

pub(crate) fn inline_app_voice(st: &State, ctx: Ctx) -> Option<crate::discord::Voice> {
    let b = &st.cfg.bar;
    st.discord.filter(|v| b.discord_enabled && (b.discord_mic || b.discord_ears) && match b.discord_mode {
        1 => st.discord_hover == Some(ctx.monitor),
        2 => v.call,
        _ => false,
    })
}

fn apps(f: &mut Flow, st: &State, ctx: Ctx) {
    let tasks = st.tasks_on(ctx.monitor);
    let voice = inline_app_voice(st, ctx).filter(|v| f.down || f.ui.as_ref().is_none_or(|ui|
        horizontal_apps_width(st, f.sh, ctx, &tasks, Some(*v)) <= ui.p.area().w));
    app_strip(f, st, ctx, &tasks, voice);
}

fn app_strip(f: &mut Flow, st: &State, ctx: Ctx, tasks: &[smooth_core::tasks::Task], voice: Option<crate::discord::Voice>) {
    let size = app_icon_size(st);
    let c = f.c;
    f.gap(5.0);
    if !st.hide_start(ctx.monitor) { f.add(SLOT, |ui, r| {
        let a = r.center(36.0, 32.0);
        ui.out.sprites.push(Sprite { key: START.into(), r: a.center((size + 4.0).min(34.0), (size + 4.0).min(34.0)), draw: Drawn::Mark, magnify: true });
        let s = ui.spot(a, tr("Start"), 11.0, Act::Toggle(What::Start));
        s.alt = Act::Open(What::Menu(Menu::Power));
        s.pic = Some(START.into());
    }); }
    let n = tasks.len().min(ctx.apps);
    for t in &tasks[..n] {
        f.add(SLOT, |ui, r| {
            let name = st.app_name(&t.id);
            let on = t.windows.contains(&st.active);
            let alert = st.alert(t);
            let open = if t.windows.is_empty() { String::new() } else { format!(", {}", plural(t.windows.len() as u64, "window", "windows", ["okno", "okna", "okien"], ["окно", "окна", "окон"])) };
            let s = ui.spot(r.center(38.0, 34.0), &format!("{name}{open}"), 11.0, Act::App(t.id.clone()));
            s.alt = Act::Open(What::Menu(Menu::App(t.id.clone())));
            s.tip = Some(name.clone());
            if !st.cfg.bar.native_taskbar_pins && !unresolved_window(&t.id) { s.drag = Some(t.id.clone()); }
            s.pic = Some(t.id.clone());
            let icon = rect(r.cx() - size / 2.0, r.cy() - size / 2.0 - 1.0, size, size);
            let draw = match ui.st.app_icon(&t.id) {
                Some(b) => Drawn::Icon(b, 1.0),
                None => Drawn::Letter(name),
            };
            ui.out.sprites.push(Sprite { key: t.id.clone(), r: icon, draw, magnify: true });
            if let Some(w)=st.cfg.bar.app_marks.width(t.windows.len(),on,alert,size) {
                let col = if alert {
                    c.warn
                } else if on {
                    c.accent
                } else {
                    c.faint
                };
                ui.out.sprites.push(Sprite { key: format!("dot:{}", t.id), r: rect(r.cx() - w / 2.0, r.bottom() - 4.7, w, 3.0), draw: Drawn::Dot(col), magnify: false });
            }
        });
        if let Some(v) = voice.filter(|v| t.windows.contains(&v.hwnd)) {
            voice_buttons(f, st, v, false, None);
        }
    }
    if n < tasks.len() {
        f.add(SLOT, |ui, r| {
            let alert = tasks[n..].iter().any(|t| st.alert(t));
            ui.p.icon(g::MORE, r, 16.0, if alert { c.warn } else { c.dim });
            ui.spot(r.center(36.0, 32.0), tr("More apps"), 11.0, Act::Toggle(What::Widget(Island::Apps)));
        });
    }
    // Measurement deliberately never includes this optional append. The
    // overlay allocated one whole extra slot without changing the base row.
    if st.cfg.bar.recycle_bin && f.ui.as_ref().is_some_and(|ui| {
        let area=ui.p.area();
        let along=if f.down{area.h}else{area.w};
        along>=f.x+5.0+SLOT
    }) {
        f.add(SLOT,|ui,r|{
            let label=tr("Recycle Bin");
            let spot=ui.spot(r.center(36.0,32.0),label,11.0,Act::OpenRecycleBin);
            spot.tip=Some(label.into());
            ui.p.icon(g::DELETE,r,17.0,c.text);
        });
    }
    f.gap(5.0);
}

/// What an agent is up to.
pub fn doing(p: Phase) -> &'static str {
    match p {
        Phase::Question => tr("Waiting for your answer"),
        Phase::Approval => tr("Waiting for your permission"),
        Phase::Failed => tr("Stopped by an error"),
        Phase::Done => tr("Finished"),
        Phase::Working | Phase::Idle => tr("At work"),
    }
}
pub fn greeting(st: &State) -> String {
    let hello = match minutes(st.now) / 60 {
        5..=11 => tr("Good morning"),
        12..=17 => tr("Good afternoon"),
        18..=22 => tr("Good evening"),
        _ => tr("Good night"),
    };
    let name = if st.cfg.general.name.is_empty() { st.user.split(' ').next().unwrap_or("") } else { &st.cfg.general.name };
    if name.is_empty() {
        hello.into()
    } else {
        format!("{hello}, {name}")
    }
}
/// The colour of the album cover, if that is wanted and there is one.
pub fn music_color(st: &State) -> Color {
    st.cover.as_ref().and_then(|c| c.2).filter(|_| st.cfg.look.album_colour).unwrap_or(st.pal.accent)
}

/// Where the picture of a screenshot sits in the pill.
pub fn shot_place(st: &State) -> Option<Rect> {
    let p = st.stash.get(st.shot?.id)?.picture?;
    let max = (st.cfg.bar.player_width.clamp(224, 320) as f32 - 140.0).clamp(SHOT_H, 112.0);
    let w = (SHOT_H * p.w.max(1) as f32 / p.h.max(1) as f32).clamp(14.0, max).round();
    Some(rect(SHOT_GAP, (pill_rest(st) - SHOT_H) / 2.0, w, SHOT_H))
}

fn lock_key_name(kind:smooth_platform::keys::LockKind)->&'static str{
    match kind{smooth_platform::keys::LockKind::Caps=>"Caps Lock",smooth_platform::keys::LockKind::Num=>"Num Lock"}
}
/// New resting choices never become a different scene. Retain the old
/// whole-pills hit area and fixed width, including an upcoming event that
/// would already have appeared in the legacy idle presentation.
fn idle_alternative(ui:&mut Ui,r:Rect,mode:smooth_core::config::IdlePill){
    use smooth_core::config::IdlePill;
    let (st,c)=(ui.st,ui.c);
    let body=r.inset(13.,3.);
    match mode{
        IdlePill::Legacy=>{},
        IdlePill::Greeting=>ui.center(&greeting(st),body,13.5,600,c.text),
        IdlePill::Date=>{
            let day=st.today();let label=smooth_core::i18n::weekday(day.weekday());
            ui.center(label,rect(body.x,body.cy()-18.,body.w,18.),13.5,600,c.text);
            ui.center(&st.bar_number_text(day.key()),rect(body.x,body.cy(),body.w,17.),11.5,400,c.dim);
        }
        IdlePill::Weather=>{
            // Reuse only the already-selected town and its recent, accepted
            // forecast sample. This setting neither chooses a town nor
            // introduces a request or polling cadence.
            let weather=st.weather.as_ref().zip(st.cfg.weather.town.as_ref()).filter(|(w,_)|w.temp.is_finite()&&
                st.diagnostics.weather.and_then(|seen|std::time::Instant::now().checked_duration_since(seen))
                    .is_some_and(|age|age<std::time::Duration::from_secs(3600)));
            if let Some((w,town))=weather{
                let mut area=body;let icon=area.cut_left(34.);
                ui.p.text(sky_glyph(w.sky,w.day),icon,Ui::style(19.,400,c.text,Align::Center));
                ui.center(&degrees(st,w.temp),rect(area.x,area.cy()-18.,area.w,18.),13.5,600,c.text);
                ui.center(&IdlePill::text(&town.name),rect(area.x,area.cy(),area.w,17.),11.5,400,c.dim);
            }else{
                ui.center(tr("Weather unavailable"),body,13.,500,c.dim);
            }
        }
        IdlePill::Words=>{
            let text=IdlePill::text(&st.cfg.bar.idle_pill_text);
            if text.is_empty(){ui.center(&greeting(st),body,13.5,600,c.text);}
            else{ui.center(&text,body,13.5,600,c.text);}
        }
        IdlePill::Dot=>ui.p.circle(r.cx(),r.cy(),3.5,c.accent),
        IdlePill::Blank=>{},
    }
}

// Only the title allocation changes while pointed at. Keeping the wave
// and progress line avoids changing any existing native observation demand.
fn pill_hover_layout(shown:f32)->(f32,f32,f32){
    let title=shown-96.;
    if title>=72.{(title,6.,0.)}
    else{let gap=(shown-90.)/2.;(0.,gap,gap)}
}
#[test]
fn hover_controls_keep_exact_title_allocation_and_existing_pill_width(){
    for width in 224..=320{
        let shown=width as f32-104.;
        let (title,left,right)=pill_hover_layout(shown);
        assert!(title>=0.&&left>=0.&&right>=0.);
        assert_eq!(title+left+90.+right,shown);
        assert!(title==0.||title>=72.);
        assert_eq!(48.+shown+14.+26.+16.,width as f32);
    }
}
fn pill(f: &mut Flow, st: &State, ctx:Ctx) {
    let c = f.c;
    match st.pill() {
        Pill::Resume=>{
            let names=st.resume.ids.iter().map(|id|st.app_name(id)).collect::<Vec<_>>().join(", ");
            f.gap(12.);
            f.add(62.,|ui,r|{
                for (i,id) in st.resume.ids.iter().take(3).enumerate(){
                    if let Some(b)=st.icon(id){
                        let icon=rect(r.x+i as f32*14.,r.cy()-12.,24.,24.);
                        ui.p.fill(icon.inset(-2.,-2.),8.,c.solid);
                        ui.p.image(&b,icon,6.,1.);
                    }
                }
                ui.spot(r,&names,8.,Act::None).tip=Some(names.clone());
            });
                f.text(tr("Pick up where you left off?"),13.,600,c.text);
                f.gap(12.);
                for (title,yes) in [(tr("Yes"),true),(tr("No"),false)]{
                    f.add(54.,|ui,r|{ui.button(r.center(50.,30.),None,title,if yes{Kind::Primary}else{Kind::Normal},Act::RestoreApps(yes,st.resume.revision())).tip=Some(names.clone());});
                }
            f.gap(12.);
        }
        Pill::Idle => {
            f.add(st.cfg.bar.player_width.clamp(224, 320) as f32, |ui, r| {
                let day=st.today();
                let next=st.agenda(day).into_iter().find(|e| !e.all_day && e.start>=st.now);
                let mode=st.cfg.bar.idle_pill.when_idle(next.is_some());
                if mode!=smooth_core::config::IdlePill::Legacy{
                    idle_alternative(ui,r,mode);return;
                }
                let mut box_ = r.inset(13.0, 3.0);
                let ring = box_.cut_left(32.0);
                let first = Date::new(day.y, 1, 1).days();
                let count = day.days() - first + 1;
                let total = Date::new(day.y + 1, 1, 1).days() - first;
                ui.p.ring(ring.cx() - 3.0, ring.cy(), 10.5, 2.5, count as f32 / total as f32, c.accent, c.track);
                let (title, sub) =
                    next.map_or_else(
                        || (greeting(st), format!("{}   ·   {}", day.y, tr("Day {count} of {total}").replace("{count}", &count.to_string()).replace("{total}", &total.to_string()))),
                        |e| (e.title.to_string(), format!("{}   ·   {}", tr("Up next"), st.clock(smooth_core::date::minutes(e.start)))),
                    );
                ui.text(&title, box_.cut_top(18.0), 13.0, 600, c.text);
                ui.text(&sub, box_, 11.5, 400, c.dim);
            });
        }
        Pill::Agents => {
            let list = st.busy_agents();
            let Some(a) = list.first() else { return };
            let waits = a.phase.waits();
            f.gap(11.0);
            f.add(26.0, |ui, r| match st.t3() {
                Some(a) => ui.picture(&IconRef::App(a.id.clone()), r.center(26.0, 26.0)),
                None => ui.p.icon(g::CODE, r, 16.0, c.dim),
            });
            f.gap(10.0);
            let n = list.len() as u64;
            let title = match n {
                1 => a.title.clone(),
                _ if waits => plural(n, "agent waits for you", "agents wait for you", ["agent czeka na Ciebie", "agenci czekają na Ciebie", "agentów czeka na Ciebie"], ["агент ждёт вас", "агента ждут вас", "агентов ждут вас"]),
                _ => plural(n, "agent at work", "agents at work", ["agent pracuje", "agenci pracują", "agentów pracuje"], ["агент работает", "агента работают", "агентов работают"]),
            };
            let w = f.sh.measure(&title, 13.0, 600, None).0.ceil() + 2.0;
            f.add(w.clamp(60.0, 208.0), |ui, r| {
                if n > 1 {
                    return ui.text(&title, r, 13.0, 600, if waits { c.warn } else { c.text });
                }
                ui.text(&title, rect(r.x, r.cy() - 17.0, r.w, 18.0), 13.0, 600, c.text);
                ui.text(doing(a.phase), rect(r.x, r.cy(), r.w, 16.0), 11.5, 400, if waits { c.warn } else { c.dim });
            });
            f.gap(18.0);
        }
        Pill::Media => {
            let native=st.track.as_ref();let connect=st.pill_connect();
            let (title,artist)=if let Some(t)=native{(t.title.as_str(),t.artist.as_str())}
                else if let Some(d)=connect{(d.title.as_str(),if d.artist.is_empty(){tr("Spotify Connect")}else{d.artist.as_str()})}
                else{return;};
            if let Some(progress)=st.pill_progress(std::time::Instant::now()).and_then(|p|p.fraction(std::time::Instant::now())){
                f.add(0.0,|ui,_|{
                    // Inside the existing straight bottom edge; zero flow
                    // width, no extra hit target or layout reservation.
                    let a=ui.p.area();
                    let margin=a.h*0.5;
                    if a.w>2.0*margin&&a.h>=12.0{
                        let line=rect(a.x+margin,a.bottom()-3.5,a.w-2.0*margin,1.5);
                        ui.p.fill(line,0.75,c.track);
                        if progress>0.0{ui.p.fill(rect(line.x,line.y,line.w*progress,line.h),0.75,music_color(st));}
                    }
                });
            }
            f.gap(8.0);
            f.add(30.0, |ui, r| {
                let r = r.center(30.0, 30.0);
                if let Some(t)=native{
                    match &st.cover{Some(k)=>ui.p.image(&k.1,r,9.0,1.0),None=>ui.picture(&IconRef::App(t.app.clone()),r)};
                }else{ui.p.icon(g::PLAY,r,15.0,c.dim);}

            });
            f.gap(10.0);
            let shown = st.cfg.bar.player_width.clamp(224, 320) as f32 - 104.0;
            let title_draw=|ui:&mut Ui,r:Rect| {
                let (title_rect, artist_rect) = if artist.is_empty() { (r, None) } else { (rect(r.x, r.cy() - 17.0, r.w, 18.0), Some(rect(r.x, r.cy(), r.w, 16.0))) };
                let style = Ui::style(13.0, 600, c.text, Align::Left);
                ui.p.text(title,title_rect,style);
                if let Some(a)=artist_rect{ui.text(artist,a,11.5,400,c.dim);}
            };
            if let Some(hover)=crate::pill_hover::rendered(st,ctx.monitor){
                use smooth_platform::media::PillButton;
                let (text,left,right)=pill_hover_layout(shown);
                if text>0.{f.add(text,title_draw);}
                f.gap(left);
                let playing=native.is_some_and(|t|t.playing);
                let middle=if playing{(PillButton::Pause,g::PAUSE,tr("Pause"))}else{(PillButton::Play,g::PLAY,tr("Play"))};
                for (button,glyph,label) in [(PillButton::Prev,g::PREV,tr("Previous")),middle,(PillButton::Next,g::NEXT,tr("Next"))]{
                    f.add(30.,|ui,r|{
                        let r=r.center(28.,28.);
                        let act=crate::pill_hover::action(st,hover,button);
                        let spot=if matches!(&act,Act::None){
                            ui.p.icon(glyph,r,15.,c.faint);
                            let s=ui.spot(r,label,0.,Act::None);s.glow=None;s
                        }else{ui.icon_button(r,glyph,label,act)};
                        spot.alt=Act::Open(What::Menu(Menu::Bar));
                        spot.tip=Some(label.into());
                    });
                }
                f.gap(right);
            }else{f.add(shown,title_draw);}
            f.gap(14.0);
            f.add(26.0,|ui,r|if native.is_some()&&!st.pause_wave_for_saver(){
                ui.out.wave=Some((r.center(26.0,20.0),music_color(st)));
            }else{
                // Same reserved media-pillar slot and click surface. In
                // saver mode native playback only loses its live decorative
                // waveform, not its title, cover, progress or control.
                let playing=native.map(|t|t.playing).unwrap_or_else(||connect.is_some_and(|d|d.playing));
                ui.p.icon(if playing{g::PLAY}else{g::PAUSE},r,14.0,c.dim);
            });
            f.gap(16.0);
        }
        Pill::Timer => {
            let Some(t) = &st.timer else { return };
            let (shown, full) = t.shown();
            f.gap(10.0);
            f.add(28.0, |ui, r| {
                ui.p.ring(r.cx(), r.cy(), 12.0, 3.0, full, c.accent, c.track);
                ui.p.icon(if t.focus { g::FOCUS } else { g::TIMER }, r, 11.0, c.dim);
            });
            f.gap(10.0);
            let like = if t.counts_up() { shown.replace(|c: char| c.is_ascii_digit(), "0") } else { countdown(t.total) };
            f.sized(&shown, &like, 15.0, 600, c.text);
            f.gap(8.0);
            f.text(
                if t.paused.is_some() {
                    tr("Paused")
                } else if t.focus {
                    tr("Focus")
                } else if t.counts_up() {
                    tr("Stopwatch")
                } else {
                    tr("Timer")
                },
                12.5,
                400,
                c.dim,
            );
            f.gap(10.0);
            f.add(30.0, |ui, r| {
                let r = r.center(30.0, 30.0);
                let (gl, l) = if t.paused.is_some() { (g::PLAY, tr("Resume")) } else { (g::PAUSE, tr("Pause")) };
                ui.icon_button(r, gl, l, Act::TimerPause);
            });
            f.gap(8.0);
        }
        Pill::Toast => {
            let Some(Toast { note: original, native_lease, to, .. }) = &st.toast else { return };
            let n=&*st.display_note(original);
            f.gap(16.0);
            f.add(32.0, |ui, r| match smooth_core::color::Color::parse(&n.body) {
                _ if !n.aumid.is_empty() || n.face.is_some() => ui.sender(n, r.center(34.0, 34.0)),
                Some(picked) => ui.p.fill(r.center(30.0, 30.0), 9.0, picked),
                None if n.app == smooth_core::APP => super::welcome::mark(ui, r.center(26.0, 26.0)),
                None if matches!(to, To::Calendar(_)) => ui.p.icon(g::CALENDAR, r, 20.0, c.dim),
                None => ui.p.icon(g::BELL, r, 20.0, c.dim),
            });
            f.gap(13.0);
            let body = n.body.replace('\n', " · ");
            let w = f.sh.measure(&n.title, 13.5, 600, None).0.max(f.sh.measure(&body, 12.5, 400, None).0).clamp(210.0, 330.0).ceil() + 2.0;
            f.add(w, |ui, r| {
                ui.text(if n.title.is_empty() { st.note_label(n) } else { &n.title }, rect(r.x, 11.0, r.w, 20.0), 13.5, 600, c.text);
                ui.text(if body.is_empty() { st.note_label(n) } else { &body }, rect(r.x, 31.0, r.w, 18.0), 12.5, 400, c.dim);
            });
            if st.toast.as_ref().is_some_and(|t|t.to==To::Tour){
                f.add(34.,|ui,r|{ui.icon_button(r.center(30.,30.),g::RIGHT,tr("See what is new"),Act::ReleaseTour(true));});
                f.add(34.,|ui,r|{ui.icon_button(r.center(30.,30.),g::BELL,tr("Stop update tips"),Act::ReleaseTour(false)).tip=Some(tr("Stop update tips").into());});
            }
            f.gap(8.0);
            f.add(30.0, |ui, r| {
                let action=if let To::Calendar(key)=to{Act::CalendarNoticeDismiss(key.clone())}
                    else{Act::NoteDismiss(original.key(),*native_lease)};
                ui.icon_button(r.center(28.0, 28.0), g::CLOSE, tr("Dismiss"), action);
            });
            f.gap(12.0);
        }
        Pill::Shot => {
            let Some((shot, item, place)) = st.shot.and_then(|s| Some((s, st.stash.get(s.id)?, shot_place(st)?))) else { return };
            f.gap(SHOT_GAP);
            f.add(place.w, |ui, r| {
                let r = r.center(place.w, place.h);
                match item.face().and_then(|p| st.icon(&format!("{}{p}", crate::icons::BIG))) {
                    Some(b) if !shot.away => {
                        ui.p.image(&b, r, SHOT_ROUND, 1.0);
                        ui.p.stroke(r, SHOT_ROUND, 1.0, c.line);
                    }
                    // Its place, until it is there.
                    _ => ui.p.fill(r, SHOT_ROUND, c.track),
                }
            });
            f.gap(11.0);
            let (title, sub) = (tr("Screenshot"), tr("Drag it anywhere"));
            // The outer pill never changes width, and the caption uses only the space left by the picture.
            let w = (st.cfg.bar.player_width.clamp(224, 320) as f32 - SHOT_GAP - place.w - 11.0 - 16.0).max(1.0);
            f.add(w, |ui, r| {
                ui.text(title, rect(r.x, r.cy() - 17.0, r.w, 18.0), 13.0, 600, c.text);
                ui.text(sub, rect(r.x, r.cy(), r.w, 16.0), 11.5, 400, c.dim);
            });
            f.gap(16.0);
        }
        Pill::Code => {
            let Some(k) = &st.code else { return };
            f.gap(18.0);
            f.icon(g::KEY, 14.0, c.dim);
            f.gap(9.0);
            f.text(&spaced(if st.cfg.alerts.mask_codes{"******"}else{&k.digits}), 16.0, 600, c.text);
            f.gap(10.0);
            f.icon(if k.copied { g::CHECK } else { g::COPY }, 14.0, if k.copied { c.good } else { c.dim });
            f.gap(18.0);
        }
        Pill::LockKey(kind,on) => {
            f.gap(16.0);f.icon(g::KEYBOARD,16.0,c.text);f.gap(10.0);
            f.text(lock_key_name(kind),13.0,600,c.text);f.gap(10.0);
            f.text(tr(if on{"On"}else{"Off"}),12.5,500,if on{c.good}else{c.dim});f.gap(16.0);
        }
        Pill::LayoutLanguage(code)=>{
            f.add(st.cfg.bar.player_width.clamp(224,320)as f32,|ui,r|{
                let mut row=r.inset(14.0,0.0);
                ui.p.icon(g::KEYBOARD,row.cut_left(18.0),16.0,c.text);row.cut_left(8.0);
                ui.right(&code,row.cut_right(36.0),15.0,600,c.accent);row.cut_right(8.0);
                let label=tr("Keyboard layout");let size=12.5*(row.w/(ui.p.measure(label,12.5,500)+2.0)).min(1.0);
                ui.text(label,row,size,500,c.text);
            });
        }
        Pill::Volume => {
            let v = if st.sound.muted { 0.0 } else { st.sound.volume };
            f.gap(16.0);
            f.icon(volume_glyph(st), 16.0, c.text);
            f.gap(12.0);
            f.add(130.0, |ui, r| {
                let b = rect(r.x, r.cy() - 3.0, r.w, 6.0);
                ui.p.fill(b, 3.0, c.track);
                ui.p.fill(rect(b.x, b.y, (b.w * v).max(if v > 0.0 { 6.0 } else { 0.0 }), b.h), 3.0, c.accent);
            });
            f.gap(12.0);
            f.sized(&percent(v), "100%", 13.0, 600, c.text);
            f.gap(16.0);
        }
        Pill::Next(i) => {
            let Some((title,delta))=smooth_core::calendar_entries::summary(i,&st.events,&st.own,st.now,st.now_utc) else{return};
            let min=(delta+59)/60;
            f.gap(16.0);
            f.icon(g::CALENDAR, 15.0, c.accent);
            f.gap(10.0);
            let w=f.sh.measure(title,13.0,600,None).0.min(148.0).ceil()+1.0;
            f.add(w,|ui,r|ui.text(title,r,13.0,600,c.text));
            f.gap(8.0);
            f.text(&if min > 0 { tr("in {} min").replace("{}", &min.to_string()) } else { tr("now").to_string() }, 12.5, 400, c.dim);
            f.gap(18.0);
        }
    }
}

/// `482913` → `482 913`.
pub fn spaced(d: &str) -> String {
    let n = d.chars().count();
    if n < 5 || d.contains(['-', ' ']) {
        return d.into();
    }
    d.chars().take(n / 2).chain([' ']).chain(d.chars().skip(n / 2)).collect()
}

/// A one-time code from a notification.
pub fn code(ui: &mut Ui) {
    let Some(k) = &ui.st.code else { return };
    let c = ui.c;
    let mut a = ui.p.area().inset(22.0, 20.0);
    let mut head = a.cut_top(22.0);
    ui.icon_button(head.cut_right(24.0), g::CLOSE, tr("Close"), Act::Close);
    ui.p.icon(g::KEY, head.cut_left(18.0), 14.0, c.dim);
    head.cut_left(8.0);
    ui.text(&if ui.st.cfg.alerts.mask_codes {tr("Copy").into()}else{format!("{} {}", tr("Code from"), k.from)}, head, 13.0, 400, c.dim);
    a.cut_top(16.0);
    let row = a.cut_top(60.0);
    let digits=if ui.st.cfg.alerts.mask_codes {"******"}else{&k.digits};
    let n = digits.chars().count();
    let half = if n >= 5 { n / 2 } else { n };
    let (w, gap, mid) = (((row.w - 16.0) / n as f32 - 6.0).min(48.0), 6.0, 14.0);
    let total = n as f32 * w + (n as f32 - 1.0) * gap + if half < n { mid - gap } else { 0.0 };
    let mut x = row.cx() - total / 2.0;
    for (i, ch) in digits.chars().enumerate() {
        let r = rect(x, row.y, w, row.h);
        ui.p.fill(r, 13.0, if k.copied { c.good.alpha(0.22) } else { c.card });
        ui.center(&ch.to_string(), r, 28.0, 600, if k.copied { c.good } else { c.text });
        x += w + if i + 1 == half { mid } else { gap };
    }
    let b = a.cut_bottom(38.0);
    let (gl, l) = if k.copied { (g::CHECK, tr("Copied")) } else { (g::COPY, tr("Copy")) };
    ui.button(b, Some(gl), l, if k.copied { Kind::Normal } else { Kind::Primary }, Act::CopyCode(k.id));
}

#[cfg(test)]
mod tests {
    use super::*;
    use smooth_core::stash::{Picture, StashKind};
    use smooth_platform::{media::Track, util::SystemLook};
    use std::time::{Duration, Instant};

    #[test]
    fn wireless_headset_fallback_tracks_the_control_not_a_native_group_pin() {
        let mut bar = smooth_core::config::Bar::default();
        let marker = Some("control:headset");
        let key = "guid:fixture";
        let idx = 3;
        let status = Island::Status;
        assert_eq!(tray_source_from_facts(&bar, status, idx, marker, key, None, Some(idx), false, false),
            Some(BarTraySource::Headset(status)), "the rendered status badge may show an ungrouped hidden tray icon");
        let id = bar.place_tray_icon("control:headset".into(), None, None).unwrap();
        let detached = Island::TrayGroup(id);
        assert_eq!(tray_source_from_facts(&bar, detached, idx, marker, key, None, Some(idx), false, false),
            Some(BarTraySource::Headset(detached)), "moving the control never pins its native icon");
        assert_eq!(tray_source_from_facts(&bar, status, idx, marker, key, None, Some(idx), true, false), None);
        let other = Island::TrayGroup(bar.place_tray_icon("control:clock".into(), None, None).unwrap());
        for (island, drag, grouped, fallback, windows) in [
            (other, marker, None, Some(idx), false),
            (Island::Apps, marker, None, Some(idx), false),
            (detached, Some("control:clock"), None, Some(idx), false),
            (detached, marker, None, Some(idx + 1), false),
            (detached, marker, None, None, false), // pinned measured badge, missing or different fallback
            (detached, marker, Some(id), Some(idx), false), // explicitly pinned native icon
            (detached, marker, None, Some(idx), true),
        ] { assert_eq!(tray_source_from_facts(&bar, island, idx, drag, key, grouped, fallback, true, windows), None); }
        assert_eq!(tray_source_from_facts(&bar, detached, idx, Some(key), key, Some(id), None, true, false),
            Some(BarTraySource::NativeGroup(id)), "ordinary native group access unchanged");
        assert_eq!(tray_source_from_facts(&bar, detached, idx, Some("guid:other"), key, Some(id), None, true, false), None);
        bar.hidden_controls.push("control:headset".into());
        assert_eq!(tray_source_from_facts(&bar, detached, idx, marker, key, None, Some(idx), true, false), None);
    }

    fn limit_fixture()->State{
        use smooth_core::{config::{Lang,Seat},usage::{Plan,Window,CODEX_HISTORY}};
        let mut st=State::new(Default::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
        let seen=utc(&st);
        let p=|id:&str,name:&str|Plan{id:id.into(),name:name.into(),maker:name.into(),seen,
            windows:vec![Window{label:String::new(),used:25.0,resets_at:i64::MAX,length:18000},
                Window{label:String::new(),used:99.0,resets_at:1,length:7*smooth_core::date::DAY}],spare:0};
        st.accounts=vec![p("shown","Visible fixture"),p("hidden","Hidden fixture"),p(CODEX_HISTORY,"History fixture")];
        st.cfg.ai.accounts.insert("shown".into(),Seat::Bar);
        st.cfg.ai.accounts.insert("hidden".into(),Seat::Hidden);
        st.cfg.ai.accounts.insert(CODEX_HISTORY.into(),Seat::Bar);
        st
    }

    #[test]
    fn alternative_ai_render_model_uses_only_visible_current_account_windows(){
        let mut st=limit_fixture();
        let original=st.cfg.clone();
        assert!(!alternate_ai(&st.cfg.ai));
        st.cfg.ai.both=true;st.cfg.ai.bar_limits=BarLimits::Marks;
        let accounts:Vec<_>=alternate_ai_accounts(&st).collect();
        assert_eq!(accounts.len(),1);
        assert_eq!(accounts[0].0.id,"shown");
        assert_eq!(accounts[0].1.iter().map(|r|r.sample).collect::<Vec<_>>(),
            [LimitSample::Measured(25.0),LimitSample::Unmeasured]);
        let detail=alternate_ai_detail(&st);
        assert!(detail.contains("Visible fixture")&&detail.contains(tr("Awaiting refresh")));
        assert!(!detail.contains("Hidden fixture")&&!detail.contains("History fixture"));
        assert!(!detail.contains("99%")&&!detail.contains("1%"));
        assert_eq!(original.ai.detail,st.cfg.ai.detail);
        assert_eq!(original.ai.accounts,st.cfg.ai.accounts);
        assert_eq!(original.bar,st.cfg.bar);
    }

    #[test]
    #[ignore="Windows native offscreen rendering; run alone"]
    fn alternate_ai_displays_and_restores_classic_without_changing_click_or_seats()->windows::core::Result<()>{
        if crate::isolated_graphics_test(concat!(module_path!(),"::alternate_ai_displays_and_restores_classic_without_changing_click_or_seats")){return Ok(());}
        use smooth_core::config::Lang;
        use windows::Win32::System::WinRT::*;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>()as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=smooth_compose::Gfx::new()?;
        for lang in [Lang::En,Lang::Ru,Lang::Pl]{
            smooth_core::i18n::set_language(lang);
            gfx.shared.set_locale(smooth_core::i18n::tag());
            let mut st=limit_fixture();
            let original=st.cfg.clone();
            for scale in [1.0_f32,1.5,2.0]{
                let ctx=Ctx{apps:0,monitor:1,w:860.,h:740.};
                let render=|st:&State|->windows::core::Result<_>{
                    let (w,h)=size(st,&gfx.shared,ctx,Island::Ai);
                    assert!(w>0.0&&w<ctx.w);
                    let pixels=gfx.offscreen((w*scale).ceil()as u32,(h*scale).ceil()as u32,scale,|p|{
                        let mut ui=Ui::new(p,st,ctx);draw(&mut ui,Island::Ai);
                        let spot=ui.out.spots.iter().find(|s|matches!(s.act,Act::Toggle(What::Widget(Island::Ai)))).unwrap();
                        assert!(spot.detail.contains("Visible fixture")&&!spot.detail.contains("Hidden fixture")&&!spot.detail.contains("History fixture"));
                        if st.cfg.ai.both{
                            assert!(spot.detail.contains(tr("Session"))&&spot.detail.contains(tr("Week")));
                            assert!(spot.detail.contains(tr("Awaiting refresh")));
                            assert_eq!(spot.tip.as_deref(),Some(spot.detail.as_str()));
                        }
                    })?;
                    Ok((w,h,pixels))
                };
                let original_render=render(&st)?;
                for mode in BarLimits::ALL{
                    for both in [false,true]{
                        st.cfg.ai.bar_limits=*mode;st.cfg.ai.both=both;
                        let _=render(&st)?;
                        assert_eq!(st.cfg.ai.accounts,original.ai.accounts);
                        assert_eq!(st.cfg.bar,original.bar);
                    }
                }
                st.cfg.ai.bar_limits=BarLimits::Legacy;st.cfg.ai.both=false;
                let restored=render(&st)?;
                assert_eq!((restored.0,restored.1),(original_render.0,original_render.1));
                assert!(restored.2==original_render.2,"the original AI island pixels return unchanged");
                assert_eq!(st.cfg,original);
            }
            gfx.offscreen(440,1600,1.0,|p|{
                let mut ui=Ui::new(p,&st,Ctx{apps:0,monitor:1,w:860.,h:740.});
                crate::views::settings::body(&mut ui,Page::Ai);
                let choices:Vec<_>=ui.out.spots.iter().filter(|s|matches!(s.role,Role::Radio(_))&&s.detail==tr("Compact account display")).collect();
                assert_eq!(choices.len(),3);
                let pair=ui.out.spots.iter().find(|s|s.label==tr("Session and week together")).unwrap();
                assert_eq!(pair.role,Role::Toggle(false));
            })?;
        }
        Ok(())
    }

    fn meters_fixture()->State{
        use smooth_core::config::Lang;
        let mut st=State::new(Default::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
        st.stats.cpu=0.41;st.stats.cpu_observed=Some(0.41);
        st.stats.mem_used=27*1024*1024*1024;st.stats.mem_total=32*1024*1024*1024;
        st.stats.disks=vec![smooth_platform::stats::Disk{letter:'C',label:"Fixture".into(),activity_identity:None,free:296*1024*1024*1024,
            total:953*1024*1024*1024,busy:Some(0.72)}];
        st.stats.down=Some(1.4e6);st.stats.up=Some(92_000.0);
        st.cpu.extend([0.3,0.2,0.45,0.41]);
        st
    }

    #[test]
    fn activity_selector_is_session_only_and_missing_or_reused_volume_never_falls_back(){
        use crate::disk_activity_choice::Pick;
        use crate::search_identity::{pointer_key,keyboard_key};
        use crate::overlay::Slot;
        use crate::uia::{Ask,spot_key};
        use smooth_platform::stats::{ActivityVolume,Disk};
        let volume=|letter,last|{
            let name=format!(r"\\?\Volume{{c4fe346d-151a-4daf-a0ec-43229a267b9{last}}}\");
            ActivityVolume::from_observed_name(letter,&name.encode_utf16().chain([0]).collect::<Vec<_>>()).unwrap()
        };
        let (a,b,reused)=(volume('C','1'),volume('D','2'),volume('D','3'));
        let disk=|id:ActivityVolume,busy:f32|Disk{letter:id.letter(),label:"Same label".into(),free:30,total:100,busy:Some(busy),activity_identity:Some(id)};
        let mut st=meters_fixture();st.cfg.bar.order.push(Island::Disk);st.cfg.bar.disk=DiskShows::Activity;
        st.display_profiles.replace(vec![(11,"DISPLAY1".into()),(22,"DISPLAY2".into())]);st.disk_choice.update_scope(Some(8));
        st.stats.disks=vec![disk(a,0.2),disk(b,0.8)];let original=st.cfg.clone();
        let reading=|st:&State|match compact_reading(st,Island::Disk).unwrap(){CompactReading::Gauge{load,value,detail,..}=>(load,value,detail),_=>unreachable!()};
        assert_eq!(st.disk_bar_sample().unwrap().letter,'C');assert_eq!(reading(&st).1,percent(0.2));
        let edit=st.disk_activity_edit(11,Pick::Volume(b)).unwrap();let rows=st.disk_activity_rows().collect::<Vec<_>>();
        assert!(st.disk_choice.apply(edit,rows.into_iter()));assert_eq!(st.disk_bar_sample().unwrap().letter,'D');
        assert_eq!(reading(&st).0,Some(0.8));assert_eq!(reading(&st).1,format!("D: {}",percent(0.8)));assert_eq!(st.cfg,original);
        assert!(detail(&st,Island::Disk).starts_with("D:"));
        // A rendered choice for D: must not retarget a replacement D: even
        // when the label stays the same and all old positions are reused.
        let reset=st.disk_activity_edit(11,Pick::First).unwrap();let rows=st.disk_activity_rows().collect::<Vec<_>>();st.disk_choice.apply(reset,rows.into_iter());
        let old=st.disk_activity_edit(11,Pick::Volume(b)).unwrap();let fixture=|edit|Spot{native_tray:None,r:rect(0.,0.,40.,30.),act:Act::DiskActivitySelect(edit),alt:Act::None,
            label:"D: Same label".into(),detail:String::new(),role:Role::Toggle(false),glow:None,value:0.,tip:None,drag:None,status:None,take:None,pic:None};
        let lhs=fixture(old);let slot=Slot::Sheet;
        let pointer=pointer_key(&st,11,slot,&lhs,None).unwrap();let keyboard=keyboard_key(&st,11,slot,&lhs,None).unwrap();
        let ask=Ask::Press(spot_key(&st,11,slot,&lhs,None),Role::Toggle(false));
        let rows=st.disk_activity_rows().collect::<Vec<_>>();assert!(st.disk_choice.apply(old,rows.into_iter()));
        st.stats.disks=vec![disk(a,0.2),disk(reused,0.9)];st.disk_choice.retire();
        assert!(st.disk_bar_sample().is_none());assert_eq!(reading(&st).0,None);assert_eq!(reading(&st).1,"D: —");
        assert_eq!(detail(&st,Island::Disk),tr("Selected disk unavailable"));
        let rhs=fixture(st.disk_activity_edit(11,Pick::Volume(reused)).unwrap());assert_eq!(lhs.label,rhs.label);
        assert_ne!(Some(pointer),pointer_key(&st,11,slot,&rhs,None));assert_ne!(Some(keyboard),keyboard_key(&st,11,slot,&rhs,None));
        assert!(!ask.matches(&spot_key(&st,11,slot,&rhs,None),Role::Toggle(false)));
        assert!(!crate::ui::action_available(&st,&lhs.act));
        st.cfg.bar.disk=DiskShows::Free;assert!(st.disk_activity_edit(11,Pick::Volume(reused)).is_none());
        assert_eq!(st.disk_bar_sample().unwrap().letter,'C');assert_eq!(reading(&st).1,bytes(30));
        st.cfg.bar.disk=DiskShows::Activity;st.disk_choice.clear_selection();assert_eq!(st.disk_bar_sample().unwrap().letter,'C');
    }

    #[test]
    fn network_unit_text_is_consistent_localized_and_keeps_unknown_separate(){
        use smooth_core::config::Lang;
        for lang in [Lang::En,Lang::Ru,Lang::Pl]{
            smooth_core::i18n::set_language(lang);
            let observed=11_100_000.0;
            assert_eq!(network_speed(false,Some(observed)),Some(speed(observed)));
            let fraction=if smooth_core::i18n::decimal_comma(){"88,8"}else{"88.8"};
            let expected=format!("{fraction} {}",tr("Mbit/s"));
            assert_eq!(network_speed(true,Some(observed)),Some(expected.clone()));
            assert_eq!(tr("Mbit/s"),if lang==Lang::Ru{"Мбит/с"}else{"Mbit/s"});
            assert_eq!(network_speed(true,Some(0.0)),Some(format!("0 {}",tr("bit/s"))));
            for bits in [false,true]{
                assert!(network_speed(bits,None).is_none());
                assert!(network_speed(bits,Some(f64::NAN)).is_none());
                assert!(network_speed(bits,Some(-1.0)).is_none());
            }
            let mut st=meters_fixture();let original=st.cfg.clone();
            st.stats.down=Some(observed);st.stats.up=None;st.cfg.bar.bits=true;
            let words=detail(&st,Island::Network);
            assert!(words.contains(&expected)&&words.contains(tr("Awaiting refresh")));
            assert_eq!(compact_reading(&st,Island::Network).unwrap().detail(),words);
            assert_eq!(st.cfg.bar.order,original.bar.order);
            assert_eq!(st.cfg.bar.displays,original.bar.displays);
        }
    }

    #[test]
    #[ignore="Windows native offscreen network unit forms and settings geometry"]
    fn network_bit_unit_labels_cover_full_short_and_panel_then_restore_legacy()->windows::core::Result<()>{
        if crate::isolated_graphics_test(concat!(module_path!(),"::network_bit_unit_labels_cover_full_short_and_panel_then_restore_legacy")){return Ok(());}
        use smooth_core::config::Lang;
        use windows::Win32::System::WinRT::*;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>() as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=smooth_compose::Gfx::new()?;
        for lang in [Lang::En,Lang::Ru,Lang::Pl]{
            smooth_core::i18n::set_language(lang);gfx.shared.set_locale(smooth_core::i18n::tag());
            let mut st=meters_fixture();st.stats.down=Some(1_400_000.0);st.stats.up=Some(92_000.0);
            st.traffic.extend([(500_000.0,12_000.0),(900_000.0,40_000.0),(1_400_000.0,92_000.0)]);
            let original=st.cfg.clone();
            for scale in [1.0_f32,1.5,2.0]{
                let ctx=Ctx{apps:0,monitor:1,w:860.,h:740.};
                let bar=|st:&State|->windows::core::Result<_>{
                    let (w,h)=size(st,&gfx.shared,ctx,Island::Network);
                    let pixels=gfx.offscreen((w*scale).ceil()as u32,(h*scale).ceil()as u32,scale,|p|{
                        let mut ui=Ui::new(p,st,ctx);draw(&mut ui,Island::Network);
                        let spot=ui.out.spots.iter().find(|s|matches!(s.act,Act::Toggle(What::Widget(Island::Network)))).unwrap();
                        let down=network_speed(st.cfg.bar.bits,st.stats.down).unwrap();
                        let up=network_speed(st.cfg.bar.bits,st.stats.up).unwrap();
                        assert!(spot.detail.contains(&down)&&spot.detail.contains(&up));
                        assert!(matches!(spot.alt,Act::Open(What::Menu(Menu::Bar))));
                    })?;
                    Ok((w,h,pixels))
                };
                for mode in Meters::ALL{
                    st.cfg.bar.meters=*mode;
                    st.cfg.bar.bits=false;let previous=bar(&st)?;
                    st.cfg.bar.bits=true;let bit=bar(&st)?;
                    assert_eq!(bit.1,previous.1);
                    st.cfg.bar.bits=false;let restored=bar(&st)?;
                    assert_eq!((restored.0,restored.1),(previous.0,previous.1));
                    assert!(restored.2==previous.2);
                    assert_eq!(st.cfg.bar.order,original.bar.order);
                }
                st.cfg.bar.meters=original.bar.meters;
                let panel=|st:&State|->windows::core::Result<_>{
                    let what=What::Widget(Island::Network);
                    let (w,h)=crate::views::widgets::size(st,ctx,&what);
                    gfx.offscreen((w*scale).ceil()as u32,(h*scale).ceil()as u32,scale,|p|{
                        let mut ui=Ui::new(p,st,ctx);crate::views::widgets::draw(&mut ui,&what);
                    })
                };
                st.cfg.bar.bits=false;let previous=panel(&st)?;
                st.cfg.bar.bits=true;let bit=panel(&st)?;
                assert!(bit!=previous,"network panel labels use the selected unit");
                st.cfg.bar.bits=false;assert!(panel(&st)?==previous);
                assert_eq!(st.cfg,original);
            }
            st.drafts.insert(Field::SettingsSearch,smooth_core::edit::TextBox::new(tr("Network speeds")));
            gfx.offscreen(440,1800,1.0,|p|{
                let mut ui=Ui::new(p,&st,Ctx{apps:0,monitor:1,w:860.,h:740.});
                crate::views::settings::body(&mut ui,Page::Bar);
                let choices:Vec<_>=ui.out.spots.iter().filter(|s|matches!(s.role,Role::Radio(_))&&s.detail==tr("Network speeds")).collect();
                assert_eq!(choices.len(),2);
            })?;
        }
        Ok(())
    }

    #[test]
    fn compact_metric_renderer_never_calls_an_unmeasured_value_zero(){
        let mut st=meters_fixture();
        let sample=|st:&State,i|match compact_reading(st,i).unwrap(){
            CompactReading::Gauge{load,value,detail,..}=>(load,value,detail),
            _=>panic!("expected a sampled scalar"),
        };
        // The legacy first/failure scalar is zero, but it is not an observed CPU interval.
        st.stats.cpu=0.0;st.stats.cpu_observed=None;
        assert_eq!(sample(&st,Island::Cpu),(None,"—".into(),tr("Awaiting refresh").into()));
        st.stats.cpu_observed=Some(0.0);
        assert_eq!(sample(&st,Island::Cpu).0,Some(0.0));
        assert_eq!(sample(&st,Island::Cpu).1,percent(0.0));
        st.stats.mem_total=0;st.stats.mem_used=0;
        assert_eq!(sample(&st,Island::Memory).0,None);
        st.stats.mem_total=8;st.stats.mem_used=9;
        assert_eq!(sample(&st,Island::Memory).1,"—");
        let d=&mut st.stats.disks[0];d.total=0;d.free=0;
        assert_eq!(sample(&st,Island::Disk).0,None);
        st.cfg.bar.disk=DiskShows::Activity;st.stats.disks[0].busy=None;
        assert_eq!(sample(&st,Island::Disk).1,"—");
        st.stats.disks[0].busy=Some(0.0);
        assert_eq!(sample(&st,Island::Disk).0,Some(0.0));
        st.stats.down=Some(1234.0);st.stats.up=Some(f64::NAN);
        let rates=compact_reading(&st,Island::Network).unwrap();
        assert!(matches!(&rates,CompactReading::Rates{down:Some(v),up:None,..} if *v==1234.0));
        assert!(rates.detail().contains(&speed(1234.0))&&rates.detail().contains(tr("Awaiting refresh")));
        assert!(compact_reading(&st,Island::Ai).is_none());
    }

    #[test]
    #[ignore="Windows native offscreen metric forms and settings geometry"]
    fn compact_meters_are_smaller_keep_existing_click_and_restore_full_pixels()->windows::core::Result<()>{
        if crate::isolated_graphics_test(concat!(module_path!(),"::compact_meters_are_smaller_keep_existing_click_and_restore_full_pixels")){return Ok(());}
        use smooth_core::config::Lang;
        use windows::Win32::System::WinRT::*;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>() as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=smooth_compose::Gfx::new()?;
        for lang in [Lang::En,Lang::Ru,Lang::Pl]{
            smooth_core::i18n::set_language(lang);gfx.shared.set_locale(smooth_core::i18n::tag());
            let mut st=meters_fixture();
            let original=st.cfg.clone();
            for scale in [1.0_f32,1.5,2.0]{
                let ctx=Ctx{apps:0,monitor:1,w:860.,h:740.};
                let render=|st:&State,i:Island|->windows::core::Result<_>{
                    let (w,h)=size(st,&gfx.shared,ctx,i);
                    assert!(w>0.0&&w<ctx.w);
                    let pixels=gfx.offscreen((w*scale).ceil()as u32,(h*scale).ceil()as u32,scale,|p|{
                        let mut ui=Ui::new(p,st,ctx);draw(&mut ui,i);
                        let spot=ui.out.spots.iter().find(|s|matches!(s.act,Act::Toggle(What::Widget(old)) if old==i)).unwrap();
                        assert!(matches!(spot.alt,Act::Open(What::Menu(Menu::Bar))));
                        if st.cfg.bar.meters!=Meters::Full{
                            assert_eq!(spot.detail,compact_reading(st,i).unwrap().detail());
                            assert!(spot.tip.as_ref().is_some_and(|t|t.contains(&spot.detail)));
                        }else{assert!(spot.tip.is_none());}
                    })?;
                    Ok((w,h,pixels))
                };
                for (i,disk) in [(Island::Cpu,DiskShows::Free),(Island::Memory,DiskShows::Free),
                    (Island::Disk,DiskShows::Free),(Island::Disk,DiskShows::Activity),(Island::Network,DiskShows::Free)]{
                    st.cfg.bar.disk=disk;
                    st.cfg.bar.meters=Meters::Full;let full=render(&st,i)?;
                    st.cfg.bar.meters=Meters::Compact;let compact=render(&st,i)?;
                    st.cfg.bar.meters=Meters::Number;let number=render(&st,i)?;
                    assert!(compact.0<full.0,"{i:?} {disk:?} {lang:?}: {} < {}",compact.0,full.0);
                    if i==Island::Network{assert_eq!(number.0,compact.0);}else{assert!(number.0<compact.0);}
                    assert_eq!(compact.1,full.1);assert_eq!(number.1,full.1);
                    st.cfg.bar.meters=Meters::Full;let restored=render(&st,i)?;
                    assert_eq!((restored.0,restored.1),(full.0,full.1));
                    assert!(restored.2==full.2,"{i:?} original pixels restored");
                    assert_eq!(st.cfg.bar.order,original.bar.order);
                    assert_eq!(st.cfg.bar.displays,original.bar.displays);
                }
            }
            st.cfg=original;
            st.drafts.insert(Field::SettingsSearch,smooth_core::edit::TextBox::new(tr("Metric display")));
            gfx.offscreen(440,1800,1.0,|p|{
                let mut ui=Ui::new(p,&st,Ctx{apps:0,monitor:1,w:860.,h:740.});
                crate::views::settings::body(&mut ui,Page::Bar);
                let choices:Vec<_>=ui.out.spots.iter().filter(|s|matches!(s.role,Role::Radio(_))&&s.detail==tr("Metric display")).collect();
                assert_eq!(choices.len(),3);
            })?;
        }
        Ok(())
    }

    #[test]
    fn application_icon_renderer_honors_both_settings_limits() {
        let mut st = State::new(Default::default(), SystemLook { dark: true, transparency: true, animations: false, h24: true, language: smooth_core::config::Lang::En });
        let (min, max, _) = SettingSlider::IconSize.range();
        assert_eq!((min, max), (16, 32));
        for (requested, shown) in [(0, 16.0), (16, 16.0), (17, 17.0), (31, 31.0), (32, 32.0), (100, 32.0)] {
            st.cfg.bar.icon_size = requested;
            st.cfg.repair();
            assert_eq!(app_icon_size(&st), shown);
        }
    }

    #[test]
    fn time_only_clock_topics_and_receiver_controls_are_monitor_scoped() {
        use crate::views::{live_topics,topic};
        let mut st=State::new(Default::default(),smooth_platform::util::SystemLook{dark:true,transparency:true,animations:false,h24:true,language:smooth_core::config::Lang::En});
        st.main=1;st.display_profiles.replace(vec![(1,"one".into()),(2,"two".into())]);
        let group=st.cfg.bar.place_tray_icon("control:clock".into(),None,None).unwrap();
        st.cfg.bar.displays.insert("two".into(),smooth_core::config::DisplayPanels::apps_and_time());
        assert!(!clock_island_on(&st,Island::Status,1));assert!(clock_island_on(&st,Island::Status,2));
        assert!(clock_island_on(&st,Island::TrayGroup(group),1));assert!(!clock_island_on(&st,Island::TrayGroup(group),2));
        assert_eq!(live_topics(&st,&What::Island(Island::Status),1)&topic::CLOCK_SECONDS,0);
        assert_ne!(live_topics(&st,&What::Island(Island::Status),2)&topic::CLOCK_SECONDS,0);
        assert!(headset_control_on(&st,Island::Status,1));assert!(!headset_control_on(&st,Island::Status,2));
    }
    #[test]
    fn seconds_only_refresh_actual_clock_island_or_current_time_header() {
        use crate::views::{live_topics, topic};
        use smooth_core::config::{Clock, Lang};
        let mut st = State::new(Default::default(), SystemLook { dark: true, transparency: true, animations: false, h24: true, language: Lang::En });
        st.now = 13 * 3600 + 5 * 60 + 7;
        st.cfg.general.clock = Clock::Auto;
        assert_eq!(st.current_clock(), "13:05");
        st.cfg.general.clock_seconds = true;
        assert_eq!(st.current_clock(), "13:05:07");
        assert_eq!(st.clock(13 * 60 + 5), "13:05", "event formatter never gains seconds");
        st.look.h24 = false;
        assert_eq!(st.current_clock(), "1:05:07 PM");
        st.cfg.general.clock = Clock::H24;
        assert_eq!(st.current_clock(), "13:05:07");
        let seconds = |st: &State, what| live_topics(st, &what, st.main) & topic::CLOCK_SECONDS != 0;
        assert!(seconds(&st, What::Island(Island::Status)));
        assert!(seconds(&st, What::Home));
        assert!(seconds(&st, What::Calendar));
        assert!(!seconds(&st, What::Island(Island::Pill)));
        assert!(!seconds(&st, What::Clips));
        assert!(!seconds(&st, What::Island(Island::Ai)));
        let clock = st.cfg.bar.place_tray_icon("control:clock".into(), None, None).unwrap();
        let unrelated = st.cfg.bar.place_tray_icon("control:layout".into(), None, None).unwrap();
        assert!(!seconds(&st, What::Island(Island::Status)));
        assert!(seconds(&st, What::Island(Island::TrayGroup(clock))));
        assert!(!seconds(&st, What::Island(Island::TrayGroup(unrelated))));
        st.cfg.bar.hidden_controls.push("control:clock".into());
        assert!(!seconds(&st, What::Island(Island::TrayGroup(clock))));
    }

    #[test]
    #[ignore = "Windows native offscreen rendering; run alone"]
    fn seconds_clock_status_detached_and_setting_fit_every_locale_and_dpi() -> windows::core::Result<()> {
        if crate::isolated_graphics_test(concat!(module_path!(), "::seconds_clock_status_detached_and_setting_fit_every_locale_and_dpi")) { return Ok(()); }
        use smooth_core::config::{Clock, Lang};
        use windows::Win32::System::WinRT::*;
        unsafe { RoInitialize(RO_INIT_SINGLETHREADED)? };
        let _queue = unsafe { CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA
        })? };
        let gfx = smooth_compose::Gfx::new()?;
        for language in [Lang::En, Lang::Ru, Lang::Pl] {
            smooth_core::i18n::set_language(language);
            let mut st = State::new(Default::default(), SystemLook { dark: true, transparency: true, animations: false, h24: true, language });
            for mode in [Clock::H24, Clock::H12] {
                st.cfg.general.clock = mode;
                for detached in [false, true] {
                    let group = detached.then(|| st.cfg.bar.place_tray_icon("control:clock".into(), None, None).unwrap());
                    let island = group.map_or(Island::Status, Island::TrayGroup);
                    let ctx = Ctx { apps: 0, monitor: 2, w: 880.0, h: 620.0 };
                    st.cfg.general.clock_seconds = false;
                    st.now = 13 * 3600 + 5 * 60 + 7;
                    let baseline = size(&st, &gfx.shared, ctx, island).0;
                    st.cfg.general.clock_seconds = true;
                    let expected = size(&st, &gfx.shared, ctx, island).0;
                    assert!(expected > baseline);
                    for now in [0, 9 * 3600 + 9 * 60 + 9, 12 * 3600, 13 * 3600 + 5 * 60 + 7, 86_399] {
                        st.now = now;
                        let (w, h) = size(&st, &gfx.shared, ctx, island);
                        assert!((w - expected).abs() <= 1.0, "clock width jitter {language:?} {mode:?} {detached} {now}");
                        assert!(w > 0.0 && w < ctx.w);
                        for scale in [1.0f32, 1.5, 2.0] {
                            gfx.offscreen((w * scale).ceil() as u32, (h * scale).ceil() as u32, scale, |p| {
                                let mut ui = Ui::new(p, &st, ctx);
                                draw(&mut ui, island);
                                let clock = ui.out.spots.iter().find(|s| s.drag.as_deref() == Some("control:clock")).unwrap();
                                assert!(matches!(clock.act, Act::Toggle(What::Home | What::Calendar)));
                                assert!(clock.detail.ends_with(&st.current_clock()));
                                assert!(clock.r.w >= current_clock_width(&st, &gfx.shared, &st.current_clock(), 13.5, 600));
                                assert!(clock.r.x >= 0.0 && clock.r.right() <= w + 0.1 && clock.r.h > 15.0);
                            })?;
                        }
                    }
                    if let Some(id) = group { st.cfg.bar.remove_tray_group(id); }
                }
                // In a compact Settings render the actual toggle persists the
                // same General option; the translated label and hit target fit.
                for enabled in [false, true] {
                    st.cfg.general.clock_seconds = enabled;
                    let (w,h) = (308.0f32, 1300.0f32);
                    let ctx = Ctx { apps: 0, monitor: 2, w: 440.0, h: 380.0 };
                    gfx.offscreen((w * 1.5) as u32, (h * 1.5) as u32, 1.5, |p| {
                        let mut ui = Ui::new(p, &st, ctx);
                        crate::views::settings::body(&mut ui, Page::General);
                        let toggle = ui.out.spots.iter().find(|s| s.label == tr("Show seconds")).expect("localized seconds toggle");
                        assert_eq!(toggle.role, Role::Toggle(enabled));
                        assert!(toggle.r.w > 15.0 && toggle.r.x >= 0.0 && toggle.r.right() <= w + 0.1);
                        let Act::Set(set) = &toggle.act else { panic!("seconds setting missing config action") };
                        let mut cfg = st.cfg.clone();
                        set(&mut cfg);
                        assert_eq!(cfg.general.clock_seconds, !enabled);
                        assert_eq!(cfg.general.clock, mode);
                    })?;
                }
            }
        }
        smooth_core::i18n::set_language(Lang::En);
        Ok(())
    }

    #[test]
    fn regional_numerals_only_apply_to_matching_explicit_bar_option(){
        use smooth_core::{clock_digits::RegionalClockDigits,config::{Lang,Clock}};
        let language=Lang::Bn;smooth_core::i18n::set_language(language);
        let mut st=State::new(Default::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language});
        st.now=Date::new(2026,12,24).at(13*60+5)+7;st.cfg.general.clock=Clock::H24;
        st.cfg.general.clock_seconds=true;
        let set=RegionalClockDigits::from_windows("bn","2","০১২৩৪৫৬৭৮৯").unwrap();
        st.regional_clock_digits=Some(set);
        assert_eq!(st.bar_clock(),"13:05:07");let old_date=st.status_date();
        st.cfg.general.regional_clock_digits=true;
        assert_eq!(st.bar_clock(),"১৩:০৫:০৭");assert_eq!(st.status_date(),set.show(&old_date));
        assert_eq!(st.current_clock(),"13:05:07");assert_eq!(st.clock(13*60+5),"13:05");
        st.regional_clock_digits=None;assert_eq!(st.bar_clock(),"13:05:07");assert_eq!(st.status_date(),old_date);
        st.regional_clock_digits=Some(set);st.cfg.general.language=Lang::Hi;
        assert_eq!(st.bar_clock(),"13:05:07","old observation never follows the new explicit language");
        st.cfg.general.language=Lang::Auto;st.look.language=Lang::Hi;assert_eq!(st.bar_clock(),"13:05:07");
        st.regional_clock_digits=RegionalClockDigits::from_windows("hi","2","०१२३४५६७८९");
        assert_eq!(st.bar_clock(),"१३:०५:०७");
        st.cfg.general.regional_clock_digits=false;assert_eq!(st.bar_clock(),"13:05:07");
        smooth_core::i18n::set_language(Lang::En);
    }

    #[test]
    #[ignore="Windows synthetic side renderer: actual detached target geometry and safe fallback"]
    fn admitted_side_keeps_exact_status_detached_hits_and_failed_fit_keeps_old_horizontal()->windows::core::Result<()> {
        if crate::isolated_graphics_test(concat!(module_path!(),"::admitted_side_keeps_exact_status_detached_hits_and_failed_fit_keeps_old_horizontal")){return Ok(());}
        use smooth_core::config::{Mount,DisplayPanels,Lang};
        use windows::Win32::System::WinRT::*;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>() as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=smooth_compose::Gfx::new()?;
        smooth_core::i18n::set_language(Lang::En);
        let mut st=State::new(Default::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
        st.cfg.bar.mount=Mount::Left;st.cfg.bar.virtual_desktop_indicator=true;
        st.cfg.general.clock_seconds=true;
        st.display_profiles.replace(vec![(1,"side".into()),(2,"other".into())]);st.main=1;
        st.cfg.bar.displays.insert("other".into(),DisplayPanels{mount:Mount::Horizontal,..Default::default()});
        let group=st.cfg.bar.place_tray_icon("control:clock".into(),None,None).unwrap();
        st.cfg.bar.place_tray_icon("control:sound".into(),Some(group),None);
        st.cfg.bar.place_tray_icon("control:notes".into(),Some(group),None);
        let saved=st.cfg.clone();let island=Island::TrayGroup(group);
        let mut ctx=Ctx{apps:0,monitor:1,w:1280.,h:1000.};
        let plan=crate::layout::next_side_layout(&st,&gfx.shared,ctx).unwrap();st.side_layouts.insert(ctx.monitor,plan);
        assert!(crate::layout::vertical(&st,ctx));assert!(!crate::layout::vertical(&st,Ctx{monitor:2,..ctx}));
        let places=crate::layout::islands(&st,&gfx.shared,&mut ctx,None);
        assert_eq!(size(&st,&gfx.shared,ctx,Island::Pill),size_for(&st,&gfx.shared,ctx,Island::Pill,false));
        let band=crate::layout::edge_strip(&st,ctx);
        for (i,r) in &places{assert!(r.x>=band.x&&r.right()<=band.right()+0.01&&r.y>=0.&&r.bottom()<=ctx.h+0.01,"{i:?} {r:?}");}
        for scope in [Island::Status,island]{
            let (w,h)=size(&st,&gfx.shared,ctx,scope);
            for k in [1.0,1.25,1.5,2.0]{gfx.offscreen((w*k).ceil() as u32,(h*k).ceil() as u32,k,|p|{
                let mut ui=Ui::new(p,&st,ctx);draw(&mut ui,scope);
                let hits:Vec<_>=ui.out.spots.iter().filter(|s|s.drag.is_some()||s.status.is_some()).collect();
                assert!(!hits.is_empty());
                for s in &hits{assert!(s.r.x>=0.&&s.r.y>=0.&&s.r.right()<=w+0.1&&s.r.bottom()<=h+0.1,"{scope:?} {:?} {:?}",s.label,s.r);}
                if scope==island{
                    for key in ["control:clock","control:sound","control:notes"]{assert!(hits.iter().any(|s|s.drag.as_deref()==Some(key)));}
                    let mut rows:Vec<_>=hits.iter().map(|s|s.r).collect();rows.sort_by(|a,b|a.y.total_cmp(&b.y));
                    assert!(rows.windows(2).all(|p|p[0].bottom()<=p[1].y+0.1));
                }
            })?;}
        }
        assert_eq!(st.cfg,saved);
        // A short display cannot contain the same status, tray, dock and pill.
        // It keeps the original horizontal controls rather than dropping a fixed panel.
        let mut small=Ctx{h:180.,..ctx};let failed=crate::layout::next_side_layout(&st,&gfx.shared,small).unwrap();
        st.side_layouts.insert(small.monitor,failed);assert!(!crate::layout::vertical(&st,small));assert!(crate::layout::side_fallback(&st,small.monitor));
        let fallback=crate::layout::islands(&st,&gfx.shared,&mut small,None);assert_eq!(st.cfg,saved);
        st.cfg.bar.mount=Mount::Shared;let mut original=small;
        assert_eq!(crate::layout::islands(&st,&gfx.shared,&mut original,None),fallback);
        st.cfg=saved;Ok(())
    }

    #[test]
    #[ignore="Windows synthetic composed vertical + compact/GPU measurement"]
    fn combined_upright_metrics_retain_full_width_and_gpu_ignores_compact_mode()->windows::core::Result<()>{
        if crate::isolated_graphics_test(concat!(module_path!(),"::combined_upright_metrics_retain_full_width_and_gpu_ignores_compact_mode")){return Ok(());}
        use smooth_core::config::{Mount,Lang};
        use windows::Win32::System::WinRT::*;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>() as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=smooth_compose::Gfx::new()?;
        smooth_core::i18n::set_language(Lang::En);
        let mut st=meters_fixture();
        st.cfg.bar.mount=Mount::Left;
        for island in [Island::Cpu,Island::Gpu]{if !st.cfg.bar.order.contains(&island){st.cfg.bar.order.push(island);}}
        st.display_profiles.replace(vec![(1,"side".into())]);st.main=1;
        let ctx=Ctx{apps:0,monitor:1,w:1440.,h:1600.};
        let plan=crate::layout::next_side_layout(&st,&gfx.shared,ctx).unwrap();
        st.side_layouts.insert(ctx.monitor,plan);
        assert!(crate::layout::vertical(&st,ctx));
        st.cfg.bar.meters=Meters::Full;
        let cpu_full=size_for(&st,&gfx.shared,ctx,Island::Cpu,false);
        let gpu_full=size_for(&st,&gfx.shared,ctx,Island::Gpu,false);
        st.cfg.bar.meters=Meters::Number;
        assert!(size_for(&st,&gfx.shared,ctx,Island::Cpu,false).0<cpu_full.0);
        assert_eq!(size(&st,&gfx.shared,ctx,Island::Cpu),cpu_full);
        assert_eq!(size(&st,&gfx.shared,ctx,Island::Gpu),gpu_full);
        assert_ne!(gpu_value(&st),"0%");
        for (island,(w,h)) in [(Island::Cpu,cpu_full),(Island::Gpu,gpu_full)]{
            let scale=1.5;
            let (pw,ph)=((w*scale).ceil()as u32,(h*scale).ceil()as u32);
            let verify=|p:&mut smooth_compose::Painter<'_>,area:Rect|{
                assert_eq!(p.area(),area,"paint area for {island:?}");
                let mut ui=Ui::new(p,&st,ctx);draw(&mut ui,island);
                let mut targets=ui.out.spots.iter().filter(|s|matches!(&s.act,Act::Toggle(What::Widget(i)) if *i==island));
                assert_eq!(targets.next().map(|s|s.r),Some(area),"full native hit area for {island:?}");
                assert!(targets.next().is_none(),"duplicate widget action for {island:?}");
            };
            // The real Layer paints the nominal DIP area onto whole physical pixels.
            gfx.layer()?.paint(w,h,scale,|p|verify(p,rect(0.,0.,w,h)))?;
            // The test raster instead exposes its whole-pixel area back in DIPs.
            let raster=rect(0.,0.,pw as f32/scale,ph as f32/scale);
            let one_pixel=1./scale;
            assert!(raster.w>=w-0.001&&raster.h>=h-0.001&&raster.w-w<one_pixel+0.001&&raster.h-h<one_pixel+0.001);
            gfx.offscreen(pw,ph,scale,|p|verify(p,raster))?;
        }
        Ok(())
    }

    #[test]
    #[ignore="Windows synthetic regional clock glyphs, detached and compact monitors; run alone"]
    fn regional_clock_digits_fit_status_detached_and_time_only()->windows::core::Result<()> {
        if crate::isolated_graphics_test(concat!(module_path!(),"::regional_clock_digits_fit_status_detached_and_time_only")){return Ok(());}
        use smooth_core::{clock_digits::RegionalClockDigits,config::{Clock,Lang,DisplayPanels}};
        use windows::Win32::System::WinRT::*;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>() as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=smooth_compose::Gfx::new()?;
        for (language,region,digits) in [(Lang::Bn,"bn","০১২৩৪৫৬৭৮৯"),(Lang::Hi,"hi","०१२३४५६७८९"),(Lang::Th,"th","๐๑๒๓๔๕๖๗๘๙")]{
            smooth_core::i18n::set_language(language);gfx.shared.set_locale(smooth_core::i18n::tag());
            let mut st=State::new(Default::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language});
            st.cfg.general.regional_clock_digits=true;st.regional_clock_digits=RegionalClockDigits::from_windows(region,"2",digits);
            let set=st.bar_digits().unwrap();st.now=Date::new(2026,12,24).at(13*60+5)+7;
            let ctx=Ctx{apps:0,monitor:1,w:940.,h:620.};
            for detached in [false,true]{
                let group=detached.then(||st.cfg.bar.place_tray_icon("control:clock".into(),None,None).unwrap());
                let island=group.map_or(Island::Status,Island::TrayGroup);
                for clock in [Clock::H24,Clock::H12]{st.cfg.general.clock=clock;
                    for seconds in [false,true]{st.cfg.general.clock_seconds=seconds;
                        let expected=set.show(&st.current_clock());assert_eq!(st.bar_clock(),expected);
                        let (w,h)=size(&st,&gfx.shared,ctx,island);
                        gfx.offscreen((w*1.5).ceil() as u32,(h*1.5).ceil() as u32,1.5,|p|{
                            let mut ui=Ui::new(p,&st,ctx);draw(&mut ui,island);
                            let spot=ui.out.spots.iter().find(|s|s.drag.as_deref()==Some("control:clock")).unwrap();
                            assert!(spot.detail.ends_with(&expected));assert!(spot.r.right()<=w+0.1);
                            assert!(spot.r.w>=gfx.shared.measure(&expected,13.5,600,None).0);
                        })?;
                    }
                }
                if let Some(group)=group{st.cfg.bar.remove_tray_group(group);}
            }
            st.display_profiles.replace(vec![(2,"compact-fixture".into())]);st.cfg.bar.displays.insert("compact-fixture".into(),DisplayPanels::apps_and_time());
            let ctx=Ctx{monitor:2,..ctx};assert!(st.time_only(2));
            let (w,h)=size(&st,&gfx.shared,ctx,Island::Status);
            assert!(w>=bar_clock_width(&st,&gfx.shared,&st.bar_clock(),13.5,600));
            let pixels=gfx.offscreen(w.ceil() as u32,h.ceil() as u32,1.,|p|{
                let mut ui=Ui::new(p,&st,ctx);draw(&mut ui,Island::Status);
                assert!(ui.out.spots.iter().any(|s|matches!(s.act,Act::Toggle(What::Calendar))&&s.r.right()<=w+0.1));
            })?;assert!(pixels.chunks_exact(4).any(|p|p[3]>32));
            gfx.offscreen(416,1800,1.0,|p|{
                let mut ui=Ui::new(p,&st,ctx);crate::views::settings::body(&mut ui,Page::General);
                let row=ui.out.spots.iter().find(|s|s.label==tr("Native numerals on bar clock")).unwrap();
                assert_eq!(row.role,Role::Toggle(true));let Act::Set(edit)=&row.act else{panic!("not local Setting")};
                let mut after=st.cfg.clone();edit(&mut after);let mut expected=st.cfg.clone();expected.general.regional_clock_digits=false;assert_eq!(after,expected);
            })?;
        }
        smooth_core::i18n::set_language(Lang::En);Ok(())
    }

    #[test]
    #[ignore = "Windows native offscreen date format, clock and Settings fixture"]
    fn date_formats_keep_the_old_clock_layout_until_chosen() -> windows::core::Result<()> {
        if crate::isolated_graphics_test(concat!(module_path!(), "::date_formats_keep_the_old_clock_layout_until_chosen")) { return Ok(()); }
        use smooth_core::config::{Clock, DateShows, DisplayPanels, Lang};
        use windows::Win32::System::WinRT::*;
        unsafe { RoInitialize(RO_INIT_SINGLETHREADED)?; }
        let _queue = unsafe { CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA
        })? };
        let gfx = smooth_compose::Gfx::new()?;
        for language in [Lang::En, Lang::Ru, Lang::Pl] {
            smooth_core::i18n::set_language(language);
            let mut st = State::new(Default::default(), SystemLook { dark: true, transparency: true, animations: false, h24: true, language });
            let day = Date::new(2026, 12, 24);
            st.now = day.at(13 * 60 + 5) + 7;
            st.cfg.general.clock = Clock::H24;
            st.cfg.general.clock_seconds = true;
            let old_date = format!("{} {}", smooth_core::i18n::weekday_short(day.weekday()), day.d);
            let removed_width = gfx.shared.measure(&old_date, 13.0, 400, None).0.ceil() + 1.0 + 7.0;
            let ctx = Ctx { apps: 0, monitor: 1, w: 940.0, h: 620.0 };
            for detached in [false, true] {
                let group = detached.then(|| st.cfg.bar.place_tray_icon("control:clock".into(), None, None).unwrap());
                let island = group.map_or(Island::Status, Island::TrayGroup);
                st.cfg.general.status_date = DateShows::Day;
                assert_eq!(st.status_date(), old_date);
                let old_width = size(&st, &gfx.shared, ctx, island).0;
                for &mode in DateShows::ALL {
                    st.cfg.general.status_date = mode;
                    let (w, h) = size(&st, &gfx.shared, ctx, island);
                    if mode == DateShows::Off {
                        assert!((old_width - w - removed_width).abs() <= 1.0);
                    }
                    if mode == DateShows::Day { assert_eq!(w, old_width); }
                    gfx.offscreen((w * 1.5).ceil() as u32, (h * 1.5).ceil() as u32, 1.5, |p| {
                        let mut ui = Ui::new(p, &st, ctx);
                        draw(&mut ui, island);
                        let spot = ui.out.spots.iter().find(|s| s.drag.as_deref() == Some("control:clock")).unwrap();
                        assert!(matches!(spot.act, Act::Toggle(What::Home | What::Calendar)));
                        assert!(spot.detail.ends_with("13:05:07"));
                        assert!(spot.r.right() <= w + 0.1);
                    })?;
                }
                if let Some(id) = group { st.cfg.bar.remove_tray_group(id); }
            }
            // The preexisting secondary-monitor "apps & time" profile never
            // gains a date even if an opt-in format is chosen elsewhere.
            st.display_profiles.replace(vec![(2, "compact-fixture".into())]);
            st.cfg.bar.displays.insert("compact-fixture".into(), DisplayPanels::apps_and_time());
            let compact_ctx = Ctx { monitor: 2, ..ctx };
            assert!(st.time_only(2));
            let original = size(&st, &gfx.shared, compact_ctx, Island::Status);
            for &mode in DateShows::ALL {
                st.cfg.general.status_date = mode;
                assert_eq!(size(&st, &gfx.shared, compact_ctx, Island::Status), original);
                assert_eq!(st.clock(13 * 60 + 5), "13:05");
            }
            st.settings_choice = Some(SettingsChoice::StatusDate);
            for width in [260u32, 416, 612] {
                gfx.offscreen(width, 1800, 1.0, |p| {
                    let mut ui = Ui::new(p, &st, ctx);
                    crate::views::settings::body(&mut ui, Page::General);
                    let options: Vec<_> = ui.out.spots.iter().filter(|s| matches!(s.role, Role::Radio(_)) && s.detail == tr("Date format")).collect();
                    assert_eq!(options.len(), DateShows::ALL.len());
                    assert_eq!(options.iter().filter(|s| s.role == Role::Radio(true)).count(), 1);
                    for (&mode, s) in DateShows::ALL.iter().zip(options) {
                        assert!(s.r.x >= 0.0 && s.r.right() <= width as f32 + 0.1);
                        let Act::Set(set) = &s.act else { panic!("no date action") };
                        let mut cfg = st.cfg.clone();
                        set(&mut cfg);
                        let mut expected = st.cfg.clone();
                        expected.general.status_date = mode;
                        assert_eq!(cfg, expected);
                    }
                })?;
            }
        }
        smooth_core::i18n::set_language(Lang::En);
        Ok(())
    }

    #[test]
    #[ignore="Windows offscreen optional desktop position placeholder; no live desktop observation"]
    fn desktop_indicator_off_is_exact_and_opt_in_is_a_read_only_reorderable_status_slot()->windows::core::Result<()>{
        if crate::isolated_graphics_test(concat!(module_path!(),"::desktop_indicator_off_is_exact_and_opt_in_is_a_read_only_reorderable_status_slot")){return Ok(());}
        use smooth_core::config::Lang;
        use windows::Win32::System::WinRT::*;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>()as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=smooth_compose::Gfx::new()?;
        for lang in [Lang::En,Lang::Ru,Lang::Pl]{
            smooth_core::i18n::set_language(lang);
            let mut st=State::new(Default::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:lang});
            for scale in [1.0f32,1.5,2.0]{
                let ctx=Ctx{apps:0,monitor:1,w:860.,h:740.};
                let render=|st:&State|->windows::core::Result<_>{
                    let (w,h)=size(st,&gfx.shared,ctx,Island::Status);let mut hits=Vec::new();
                    let pixels=gfx.offscreen((w*scale).ceil()as u32,(h*scale).ceil()as u32,scale,|p|{
                        let mut ui=Ui::new(p,st,ctx);draw(&mut ui,Island::Status);
                        hits=ui.out.spots.iter().filter_map(|s|s.status.clone().map(|key|{
                            if key==StatusItem::VirtualDesktop{
                                assert!(matches!(s.act,Act::None));assert_eq!(s.role,Role::Label);
                                assert!(s.drag.is_none());assert_eq!(s.detail,tr("Desktop number unavailable"));
                                assert!(s.tip.as_deref().is_some_and(|t|t.contains(tr("Win + Tab: Task View"))));
                            }
                            (key,s.r,s.label.clone(),s.detail.clone())
                        })).collect();
                    })?;
                    Ok((w,h,hits,pixels))
                };
                let before=render(&st)?;assert!(before.2.iter().all(|(item,..)|*item!=StatusItem::VirtualDesktop));
                st.cfg.bar.virtual_desktop_indicator=true;
                let on=render(&st)?;assert!(on.0>before.0);assert_eq!(on.1,before.1);
                assert_eq!(on.2.iter().filter(|(item,..)|*item==StatusItem::VirtualDesktop).count(),1);
                assert!(on.2.iter().filter(|(item,..)|*item!=StatusItem::VirtualDesktop).map(|(key,_,label,detail)|(key,label,detail))
                    .eq(before.2.iter().map(|(key,_,label,detail)|(key,label,detail))));
                let visible=on.2.iter().map(|(key,..)|key.clone()).collect::<Vec<_>>();
                let defaults=st.cfg.bar.default_status_order();
                assert!(st.cfg.bar.status_order.move_before(&defaults,&visible,&StatusItem::VirtualDesktop,visible.first()));
                let moved=render(&st)?;assert_eq!(moved.2.first().map(|(item,..)|item),Some(&StatusItem::VirtualDesktop));
                st.cfg.bar.virtual_desktop_indicator=false;
                let after=render(&st)?;assert_eq!(after.0,before.0);assert_eq!(after.1,before.1);assert_eq!(after.2,before.2);
                assert!(after.3==before.3,"disabled optional desktop slot must not change rendered pixels");
                // Learned hidden slot may remain across scales, but never
                // influence old controls; reset fixture's learned placement.
                st.cfg.bar.status_order=Default::default();
            }
        }
        smooth_core::i18n::set_language(Lang::En);Ok(())
    }

    #[test]
    #[ignore="Windows native offscreen rendering; synthetic wireless batteries only"]
    fn multiple_device_battery_badges_render_and_overflow_on_small_displays()->windows::core::Result<()>{
        if crate::isolated_graphics_test(concat!(module_path!(),"::multiple_device_battery_badges_render_and_overflow_on_small_displays")){return Ok(());}
        use smooth_core::config::{BatteryPin,Lang};
        use smooth_platform::radio_battery::{Device,Kind,Source};
        use windows::Win32::System::WinRT::*;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>()as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=smooth_compose::Gfx::new()?;
        let mut st=State::new(Default::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
        st.radio_devices=Some((0..40).map(|id|Device{id:format!("receiver:{id}"),name:format!("Fixture {id}"),kind:Kind::Mouse,
            battery:(id!=2).then_some(78),charging:None,source:Source::Hidpp,container:None,estimated:true}).collect());
        for lang in [Lang::En,Lang::Ru,Lang::Pl]{
            smooth_core::i18n::set_language(lang);
            for (count,width,expect_overflow) in [(3,1920.0,false),(40,860.0,true)]{
                st.cfg.bar.battery_pins=st.radio_devices.as_ref().unwrap().iter().take(count).map(|d|BatteryPin{name:d.name.clone(),id:Some(d.id.clone())}).collect();
                let ctx=Ctx{apps:0,monitor:1,w:width,h:740.0};
                let (w,h)=size(&st,&gfx.shared,ctx,Island::Status);
                gfx.offscreen(w.ceil()as u32,h.ceil()as u32,1.0,|p|{
                    let mut ui=Ui::new(p,&st,ctx);draw(&mut ui,Island::Status);
                    let spots:Vec<_>=ui.out.spots.iter().filter(|s|s.drag.as_deref()==Some("control:headset")).collect();
                    assert!(!spots.is_empty());
                    assert_eq!(spots.iter().any(|s|s.label==tr("More device batteries")),expect_overflow);
                    if !expect_overflow{assert_eq!(spots.len(),count);}
                    else{assert!(spots.len()<count);}
                    assert!(spots.iter().all(|s|s.r.x>=0.0&&s.r.right()<=w+0.1&&matches!(s.act,Act::Toggle(What::Quick(Quick::Bluetooth)))));
                    assert!(spots.iter().all(|s|!s.detail.contains('≈')));
                })?;
                assert_eq!(st.cfg.bar.battery_pins.len(),count);
            }
        }
        smooth_core::i18n::set_language(Lang::En);Ok(())
    }

    #[test]
    #[ignore="Windows synthetic offscreen Discord voice layout; no account or native UIA"]
    fn discord_voice_is_one_ordered_item_with_two_distinct_icons_and_no_unavailable_action()->windows::core::Result<()>{
        if crate::isolated_graphics_test(concat!(module_path!(),"::discord_voice_is_one_ordered_item_with_two_distinct_icons_and_no_unavailable_action")){return Ok(());}
        use crate::discord::Voice;
        use smooth_core::config::Lang;
        use windows::Win32::System::WinRT::*;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>()as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=smooth_compose::Gfx::new()?;
        let mut st=State::new(Default::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
        let v=Voice{hwnd:10,pid:2,muted:Some(false),deaf:Some(true),call:true,instance:None};
        st.discord=Some(v);st.cfg.bar.discord_mic=true;st.cfg.bar.discord_ears=true;
        let ctx=Ctx{apps:1,monitor:1,w:1920.,h:1080.};
        let render=|st:&State,side:bool,island_id:Island|->windows::core::Result<Vec<Spot>>{
            let (w,h)=size_for(st,&gfx.shared,ctx,island_id,side);let mut spots=Vec::new();
            gfx.offscreen(w.ceil()as u32,h.ceil()as u32,1.,|p|{
                let mut ui=Ui::new(p,st,ctx);let (down,rows)=column(side,island_id);let row_h=height(st);
                island(&mut Flow{ui:Some(&mut ui),sh:&gfx.shared,c:st.island_palette(),x:0.,down,rows,y:0.,widest:0.,h:row_h},st,ctx,island_id,side);
                spots=ui.out.spots.into_iter().filter(|s|s.drag.as_deref()==Some("control:voice")).collect();
                assert!(spots.iter().all(|s|s.r.x>=0.&&s.r.y>=0.&&s.r.right()<=w+0.1&&s.r.bottom()<=h+0.1));
            })?;Ok(spots)
        };
        for side in [false,true]{
            st.cfg.bar.discord_voice_grouped=false;let old=render(&st,side,Island::Status)?;
            assert_eq!(old.iter().filter_map(|s|s.status.clone()).collect::<Vec<_>>(),[StatusItem::DiscordMic,StatusItem::DiscordEars]);
            st.cfg.bar.discord_voice_grouped=true;let grouped=render(&st,side,Island::Status)?;
            assert_eq!(grouped.len(),2);assert!(grouped.iter().all(|s|s.status==Some(StatusItem::DiscordVoice)));
            assert!(matches!(grouped[0].act,Act::Discord(x,false) if x==v));assert!(matches!(grouped[1].act,Act::Discord(x,true) if x==v));
            assert!(grouped[0].r.right()<=grouped[1].r.x+0.1&&grouped[0].r.y==grouped[1].r.y);
            st.discord=Some(Voice{muted:None,..v});let lost=render(&st,side,Island::Status)?;
            assert!(matches!(lost[0].act,Act::None)&&matches!(lost[1].act,Act::Discord(_,true)));
            assert_eq!(lost.iter().map(|s|s.r).collect::<Vec<_>>(),grouped.iter().map(|s|s.r).collect::<Vec<_>>());
            st.discord=Some(v);st.cfg.bar.discord_mic=false;let one=render(&st,side,Island::Status)?;assert_eq!(one.len(),1);
            assert!(matches!(one[0].act,Act::Discord(_,true)));st.cfg.bar.discord_mic=true;
            st.cfg.bar.hidden_controls.push("control:voice".into());assert!(render(&st,side,Island::Status)?.is_empty());
            st.cfg.bar.hidden_controls.retain(|k|k!="control:voice");
            let id=st.cfg.bar.place_tray_icon("control:voice".into(),None,None).unwrap();
            assert!(render(&st,side,Island::Status)?.is_empty());let detached=render(&st,side,Island::TrayGroup(id))?;
            assert_eq!(detached.len(),2);assert!(detached.iter().all(|s|s.status.is_none()));assert!(detached[0].r.right()<=detached[1].r.x+0.1);
            st.cfg.bar.remove_tray_group(id);
        }
        Ok(())
    }

    #[test]
    #[ignore="Windows native offscreen Notes status placement; no live shell or desktop"]
    fn notes_keeps_legacy_first_hit_and_reorders_only_the_current_resting_display()->windows::core::Result<()>{
        if crate::isolated_graphics_test(concat!(module_path!(),"::notes_keeps_legacy_first_hit_and_reorders_only_the_current_resting_display")){return Ok(());}
        use smooth_core::config::{Config,DisplayPanels,Lang};
        use windows::Win32::System::WinRT::*;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>()as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=smooth_compose::Gfx::new()?;
        let old=Config::parse("[bar]\nstatus_order=['clock','tray']\n");
        let mut st=State::new(old.clone(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
        st.display_profiles.replace(vec![(1,"first".into()),(2,"second".into())]);
        st.now=13*3600+5*60;
        for side in [false,true]{
            for scale in [1.0f32,1.5,2.0]{
                st.cfg=old.clone();
                let render=|st:&State,monitor,island_id|->windows::core::Result<_>{
                    let ctx=Ctx{apps:1,monitor,w:1200.,h:900.};
                    let (w,h)=size_for(st,&gfx.shared,ctx,island_id,side);
                    let mut spots=Vec::new();
                    let pixels=gfx.offscreen((w*scale).ceil()as u32,(h*scale).ceil()as u32,scale,|p|{
                        let mut ui=Ui::new(p,st,ctx);let (down,rows)=column(side,island_id);
                        island(&mut Flow{ui:Some(&mut ui),sh:&gfx.shared,c:st.island_palette(),x:0.,down,rows,y:0.,widest:0.,h:height(st)},
                            st,ctx,island_id,side);
                        spots=ui.out.spots;
                    })?;
                    Ok(((w,h),spots,pixels))
                };
                let (size,before,pixels)=render(&st,1,Island::Status)?;
                let note=before.first().unwrap();
                assert_eq!(note.status,Some(StatusItem::Notes));
                assert_eq!(note.r,rect(6.,4.,30.,height(&st)-8.));
                assert!(matches!(note.act,Act::Toggle(What::Notebook))&&matches!(note.alt,Act::None));
                assert_eq!(note.tip.as_deref(),Some(tr("Notes")));
                assert_eq!(note.drag.as_deref(),Some("control:notes"));
                let keys=|spots:&[Spot]|spots.iter().filter_map(|s|s.status.clone()).collect::<Vec<_>>();
                let previous=keys(&before);
                let mut local=st.cfg.bar.status_order.clone();
                assert!(local.move_before(&st.cfg.bar.default_status_order(),&previous,&StatusItem::Notes,None));
                st.cfg.bar.displays.insert("second".into(),DisplayPanels{status_order:Some(local),..Default::default()});
                let (shared_size,shared,shared_pixels)=render(&st,1,Island::Status)?;
                assert_eq!(shared_size,size);assert_eq!(keys(&shared),previous);
                assert!(shared_pixels==pixels,"local drag must not change the shared display");
                let (_,moved,_)=render(&st,2,Island::Status)?;
                assert_eq!(keys(&moved),previous[1..].iter().cloned().chain([StatusItem::Notes]).collect::<Vec<_>>());
                let note=moved.last().unwrap();
                assert!(matches!(note.act,Act::Toggle(What::Notebook))&&note.r!=before[0].r);
                let ordered=moved.iter().filter(|s|s.status.is_some()).collect::<Vec<_>>();
                assert!(ordered.windows(2).all(|p|if side{p[0].r.bottom()<=p[1].r.y+0.01}else{p[0].r.right()<=p[1].r.x+0.01}));
                st.cfg.bar.hidden_controls.push("control:notes".into());
                assert!(!keys(&render(&st,2,Island::Status)?.1).contains(&StatusItem::Notes));
                st.cfg.bar.hidden_controls.retain(|k|k!="control:notes");
                let id=st.cfg.bar.place_tray_icon("control:notes".into(),None,None).unwrap();
                assert!(!keys(&render(&st,2,Island::Status)?.1).contains(&StatusItem::Notes));
                let (_,detached,_)=render(&st,2,Island::TrayGroup(id))?;
                let note=detached.iter().find(|s|s.drag.as_deref()==Some("control:notes")).unwrap();
                assert!(note.status.is_none()&&matches!(note.act,Act::Toggle(What::Notebook)));
                st.cfg.bar.remove_tray_group(id);
                assert_eq!(keys(&render(&st,2,Island::Status)?.1),keys(&moved));
                st.cfg.bar.displays.get_mut("second").unwrap().time_only=true;
                assert!(!keys(&render(&st,2,Island::Status)?.1).contains(&StatusItem::Notes));
            }
        }
        Ok(())
    }

    #[test]
    #[ignore="Windows native offscreen rendering; no real desktop or wireless devices"]
    fn reordered_status_keeps_individual_battery_and_clock_actions_across_scales()->windows::core::Result<()>{
        if crate::isolated_graphics_test(concat!(module_path!(),"::reordered_status_keeps_individual_battery_and_clock_actions_across_scales")){return Ok(());}
        use smooth_core::{config::{BatteryPin,Lang},feeds::Weather};
        use smooth_platform::radio_battery::{Device,Kind,Source};
        use windows::Win32::System::WinRT::*;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>()as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=smooth_compose::Gfx::new()?;
        let mut st=State::new(Default::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
        st.weather=Some(Weather{today:smooth_core::date::Date::new(2026,12,24),temp:1.,feels:1.,wind:0.,humidity:0.,sky:Sky::Clear,day:true,hours:vec![],days:vec![],drilldown:vec![],daily_details:vec![]});
        st.radio_devices=Some(vec![("receiver:a",Kind::Mouse),("receiver:b",Kind::Headset)].into_iter().map(|(id,kind)|Device{
            id:id.into(),name:"Same name".into(),kind,battery:Some(75),charging:Some(true),source:Source::Hidpp,container:None,estimated:false,
        }).collect());
        st.cfg.bar.battery_pins=st.radio_devices.as_ref().unwrap().iter().map(|d|BatteryPin{name:d.name.clone(),id:Some(d.id.clone())}).collect();
        let (a,b)=(StatusItem::Battery("receiver:a".into()),StatusItem::Battery("receiver:b".into()));
        let default=st.cfg.bar.default_status_order();
        let prior=[StatusItem::Weather,StatusItem::Layout,StatusItem::Tray,a.clone(),b.clone(),StatusItem::Sound,StatusItem::Clock];
        assert!(st.cfg.bar.status_order.move_before(&default,&prior,&b,Some(&StatusItem::Weather)));
        let mut expected=vec![StatusItem::Notes,b.clone()];expected.extend(prior.into_iter().filter(|i|i!=&b));
        for scale in [1.0f32,1.5,2.0]{
            let ctx=Ctx{apps:0,monitor:1,w:1920.0,h:1080.0};
            let (w,h)=size(&st,&gfx.shared,ctx,Island::Status);
            gfx.offscreen((w*scale).ceil()as u32,(h*scale).ceil()as u32,scale,|p|{
                let mut ui=Ui::new(p,&st,ctx);draw(&mut ui,Island::Status);
                let spots:Vec<_>=ui.out.spots.iter().filter(|p|p.status.is_some()).collect();
                assert_eq!(spots.iter().filter_map(|s|s.status.clone()).collect::<Vec<_>>(),expected);
                assert!(spots.windows(2).all(|p|p[0].r.right()<=p[1].r.x+0.01));
                for key in [&a,&b] {
                    let spot=spots.iter().find(|p|p.status.as_ref()==Some(key)).unwrap();
                    assert!(matches!(spot.act,Act::Toggle(What::Quick(Quick::Bluetooth))));
                    assert!(spot.detail.contains("75%")&&spot.detail.contains(tr("Charging")));
                }
                assert!(matches!(spots.last().unwrap().act,Act::Toggle(What::Home|What::Calendar)));
            })?;
        }
        Ok(())
    }
    #[test]
    #[ignore="Windows synthetic offscreen battery measurements; no real desktop or wireless devices"]
    fn battery_percentage_changes_preserve_status_order_overflow_and_geometry()->windows::core::Result<()>{
        if crate::isolated_graphics_test(concat!(module_path!(),"::battery_percentage_changes_preserve_status_order_overflow_and_geometry")){return Ok(());}
        use smooth_core::config::{BatteryPin,Lang};
        use smooth_platform::radio_battery::{Device,Kind,Source};
        use windows::Win32::System::WinRT::*;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>()as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=smooth_compose::Gfx::new()?;
        let mut st=State::new(Default::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
        st.now=13*3600+5*60;
        let total=8usize;
        st.radio_devices=Some((0..total).map(|id|Device{id:format!("receiver:{id}"),name:format!("Fixture {id}"),
            kind:Kind::Mouse,battery:Some(99),charging:None,source:Source::Hidpp,container:None,estimated:false}).collect());
        st.cfg.bar.battery_pins=st.radio_devices.as_ref().unwrap().iter().map(|d|BatteryPin{name:d.name.clone(),id:Some(d.id.clone())}).collect();
        let cfg=st.cfg.clone();
        let measure=|text:&str|gfx.shared.measure(text,12.5,500,None).0;
        let width99=["–","88%","99%"].into_iter().map(measure).fold(0.0,f32::max).ceil()+1.0;
        let width100=width99.max(measure("100%").ceil()+1.0);
        assert!(width100>width99,"the default tabular font needs a third digit at 100%");
        let each=|width|6.0+19.0+2.0+width;
        let overflow=measure(&format!("+{total}")).ceil()+1.0+18.0+16.0+4.0;
        // Exact old admission admitted all eight at 99% but ejected an
        // unrelated battery at 100%; choose a budget between those limits.
        let ctx=Ctx{apps:0,monitor:1,w:(total as f32*(each(width99)+each(width100))*0.5)/0.32,h:1080.0};
        let budget=(ctx.w*0.32).max(overflow);
        assert_eq!(device_battery::visible_badges(total,budget,each(width99),overflow),total);
        assert!(device_battery::visible_badges(total,budget,each(width100),overflow)<total);
        let admitted=device_battery::visible_badges(total,budget,each(gfx.shared.percentage_width(12.5,500).ceil()+1.0),overflow);
        assert!(admitted>0&&admitted<total);
        for scale in [1.0f32,1.5,2.0]{
            let mut expected=None;
            for level in [None,Some(99),Some(100),Some(7)]{
                st.radio_devices.as_mut().unwrap()[0].battery=level;
                let (w,h)=size_for(&st,&gfx.shared,ctx,Island::Status,false);
                let mut spots=Vec::new();
                gfx.offscreen((w*scale).ceil()as u32,(h*scale).ceil()as u32,scale,|p|{
                    let mut ui=Ui::new(p,&st,ctx);draw(&mut ui,Island::Status);
                    spots=ui.out.spots.iter().filter_map(|s|s.status.clone().map(|key|(key,s.r))).collect();
                    assert_eq!(spots.iter().filter(|(k,_)|matches!(k,StatusItem::Battery(_))).count(),admitted);
                    assert_eq!(spots.iter().filter(|(k,_)|*k==StatusItem::MoreBatteries).count(),1);
                    let first=ui.out.spots.iter().find(|s|s.status.as_ref()==Some(&StatusItem::Battery("receiver:0".into()))).unwrap();
                    assert!(matches!(first.act,Act::Toggle(What::Quick(Quick::Bluetooth))));
                    if let Some(level)=level{assert!(first.detail.contains(&format!("{level}%")));}
                    else{assert!(first.detail.contains(tr("Battery level unavailable")));}
                })?;
                let layout=(w,h,spots);
                if let Some(previous)=&expected{assert_eq!(previous,&layout);}
                else{expected=Some(layout);}
            }
        }
        assert_eq!(st.cfg,cfg);
        Ok(())
    }

    #[test]
    #[ignore="Windows synthetic offscreen layout-lock preservation; no live shell or devices"]
    fn locked_bar_keeps_status_dock_and_detached_hit_maps_unchanged()->windows::core::Result<()>{
        if crate::isolated_graphics_test(concat!(module_path!(),"::locked_bar_keeps_status_dock_and_detached_hit_maps_unchanged")){return Ok(());}
        use smooth_core::{config::{BatteryPin,DisplayPanels,IslandAnchor,IslandPosition,Lang},tasks::Task};
        use smooth_platform::radio_battery::{Device,Kind,Source};
        use windows::Win32::System::WinRT::*;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>()as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=smooth_compose::Gfx::new()?;
        let mut st=State::new(Default::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
        st.now=13*3600+5*60;st.main=1;
        st.display_profiles.replace(vec![(1,"first".into()),(2,"second".into())]);
        st.cfg.bar.displays.insert("second".into(),DisplayPanels{anchor_overrides:vec![IslandPosition{island:Island::Status,anchor:IslandAnchor::Left}],..Default::default()});
        st.radio_devices=Some(vec![Device{id:"receiver:exact".into(),name:"Battery fixture".into(),kind:Kind::Mouse,battery:Some(75),
            charging:None,source:Source::Hidpp,container:None,estimated:false}]);
        st.cfg.bar.battery_pins=vec![BatteryPin{name:"Battery fixture".into(),id:Some("receiver:exact".into())}];
        let group=Island::TrayGroup(st.cfg.bar.place_tray_icon("control:clock".into(),None,None).unwrap());
        st.cfg.bar.pins=Some(vec!["fixture-dock".into()]);st.cfg.repair();
        st.tasks=vec![Task{id:"fixture-dock".into(),windows:vec![],pinned:true},Task{id:"fixture-running".into(),windows:vec![101],pinned:false}];
        st.order=st.tasks.iter().map(|t|t.id.clone()).collect();
        let original=st.cfg.clone();
        for (monitor,width,scale) in [(1,1920.,1.0f32),(2,960.,1.5f32),(2,960.,2.0f32)]{
            let render=|st:&State|->windows::core::Result<_>{
                let mut ctx=Ctx{apps:0,monitor,w:width,h:740.};
                let positions=crate::layout::islands(st,&gfx.shared,&mut ctx,None);
                assert_eq!(ctx.apps,2);
                let mut images=Vec::new();
                for island in [Island::Apps,Island::Status,group]{
                    let (w,h)=size(st,&gfx.shared,ctx,island);let mut hits=Vec::new();let mut sprites=Vec::new();
                    let pixels=gfx.offscreen((w*scale).ceil()as u32,(h*scale).ceil()as u32,scale,|p|{
                        let mut ui=Ui::new(p,st,ctx);draw(&mut ui,island);
                        let spots=&ui.out.spots;
                        match island{
                            Island::Apps=>{
                                for id in ["fixture-dock","fixture-running"]{
                                    let spot=spots.iter().find(|s|matches!(&s.act,Act::App(key) if key==id)).unwrap();
                                    assert!(matches!(&spot.alt,Act::Open(What::Menu(Menu::App(key))) if key==id));
                                    assert_eq!(spot.navigation_role(st),Role::Button);
                                }
                            }
                            Island::Status=>{
                                let battery=spots.iter().find(|s|s.status.as_ref()==Some(&StatusItem::Battery("receiver:exact".into()))).unwrap();
                                assert!(matches!(battery.act,Act::Toggle(What::Quick(Quick::Bluetooth))));
                                assert_eq!(battery.navigation_role(st),Role::Button);
                            }
                            _=>{
                                let clock=spots.iter().find(|s|s.drag.as_deref()==Some("control:clock")).unwrap();
                                assert!(matches!(clock.act,Act::Toggle(What::Calendar|What::Home)));
                                assert_eq!(clock.navigation_role(st),Role::Button);
                            }
                        }
                        hits=spots.iter().map(|s|(s.r,s.status.clone(),s.drag.clone(),s.label.clone(),s.detail.clone(),s.navigation_role(st),s.tip.clone())).collect();
                        sprites=ui.out.sprites.iter().map(|sprite|(sprite.key.clone(),sprite.r)).collect();
                    })?;
                    images.push((island,pixels,hits,sprites));
                }
                Ok((positions,images))
            };
            st.cfg.bar.locked=false;let unlocked=render(&st)?;
            st.cfg.bar.locked=true;let locked=render(&st)?;
            assert_eq!(locked.0,unlocked.0,"per-monitor arrangement must stay unchanged");
            for (a,b) in locked.1.iter().zip(&unlocked.1){
                assert_eq!(a.0,b.0);assert!(a.1==b.1,"pixel change in locked {:?}",a.0);
                assert_eq!(a.2,b.2,"hit identity change in {:?}",a.0);assert_eq!(a.3,b.3,"sprite change in {:?}",a.0);
            }
        }
        st.cfg.bar.locked=false;assert_eq!(st.cfg,original);
        Ok(())
    }

    #[test]
    #[ignore="Windows synthetic offscreen task mark preservation; no live shell or windows"]
    fn open_app_mark_style_preserves_dock_geometry_and_warning()->windows::core::Result<()>{
        if crate::isolated_graphics_test(concat!(module_path!(),"::open_app_mark_style_preserves_dock_geometry_and_warning")){return Ok(());}
        use smooth_core::{config::{AppMarks,Lang},tasks::Task};
        use windows::Win32::System::WinRT::*;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>()as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=smooth_compose::Gfx::new()?;
        let mut st=State::new(Default::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
        st.main=1;st.display_profiles.replace(vec![(1,"first".into()),(2,"second".into())]);
        st.tasks=vec![Task{id:"fixture-closed".into(),windows:vec![],pinned:true},
            Task{id:"fixture-active".into(),windows:vec![101],pinned:true},
            Task{id:"fixture-group".into(),windows:vec![102,103],pinned:false},
            Task{id:"fixture-alert".into(),windows:vec![104],pinned:false}];
        st.order=st.tasks.iter().map(|t|t.id.clone()).collect();st.active=101;st.attention.insert(104);
        assert_eq!(st.cfg.bar.app_marks,AppMarks::Dots);
        let old=st.cfg.clone();
        for (monitor,scale) in [(1,1.0f32),(2,1.5),(2,2.0)]{
            let ctx=Ctx{apps:4,monitor,w:1200.,h:760.};
            let (w,h)=size(&st,&gfx.shared,ctx,Island::Apps);
            let mut original=None;
            for marks in AppMarks::ALL {
                st.cfg.bar.app_marks=*marks;
                assert_eq!(size(&st,&gfx.shared,ctx,Island::Apps),(w,h));
                gfx.offscreen((w*scale).ceil()as u32,(h*scale).ceil()as u32,scale,|p|{
                    let mut ui=Ui::new(p,&st,ctx);draw(&mut ui,Island::Apps);
                    let hits=ui.out.spots.iter().map(|s|(s.r,s.label.clone(),s.drag.clone(),s.tip.clone())).collect::<Vec<_>>();
                    let icons=ui.out.sprites.iter().filter(|s|!s.key.starts_with("dot:")).map(|s|(s.key.clone(),s.r,s.magnify)).collect::<Vec<_>>();
                    if let Some(baseline)=&original{assert_eq!(baseline,&(hits,icons));}else{original=Some((hits,icons));}
                    for (id,windows,active,alert) in [("fixture-closed",0,false,false),("fixture-active",1,true,false),
                        ("fixture-group",2,false,false),("fixture-alert",1,false,true)]{
                        let item=ui.out.spots.iter().find(|s|matches!(&s.act,Act::App(i) if i==id)).unwrap();
                        assert!(matches!(&item.alt,Act::Open(What::Menu(Menu::App(i))) if i==id));
                        let mark=ui.out.sprites.iter().find(|s|s.key==format!("dot:{id}"));
                        assert_eq!(mark.map(|s|s.r.w),marks.width(windows,active,alert,app_icon_size(&st)));
                        if let Some(mark)=mark{assert!(!mark.magnify);if alert{assert!(matches!(&mark.draw,Drawn::Dot(col) if *col==st.pal.warn));}}
                    }
                })?;
            }
        }
        st.cfg.bar.app_marks=AppMarks::Dots;assert_eq!(st.cfg,old);
        Ok(())
    }

    #[test]
    #[ignore="Windows synthetic offscreen passive language hint; no actual keyboard observations"]
    fn keyboard_language_hint_preserves_pill_size_and_existing_priority()->windows::core::Result<()>{
        if crate::isolated_graphics_test(concat!(module_path!(),"::keyboard_language_hint_preserves_pill_size_and_existing_priority")){return Ok(());}
        use smooth_core::config::Lang;
        use windows::Win32::System::WinRT::*;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>()as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=smooth_compose::Gfx::new()?;
        let mut st=State::new(Default::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
        let now=std::time::Instant::now();
        st.layout_hint.observe(true,0x409,"EN",now);st.layout_hint.observe(true,0x419,"RU",now);
        assert!(!st.cfg.general.layout_language_hint);
        assert!(!matches!(st.pill(),Pill::LayoutLanguage(_)));
        for width in [224,254,320]{for (language,scale) in [(Lang::En,1.0f32),(Lang::Ru,1.5),(Lang::Pl,2.0)]{
            smooth_core::i18n::set_language(language);gfx.shared.set_locale(smooth_core::i18n::tag());st.cfg.general.language=language;
            st.cfg.bar.player_width=width;let ctx=Ctx{apps:0,monitor:1,w:1000.,h:760.};
            // Refresh only the synthetic model, because an isolated native
            // graphics fixture can take longer than the real 1.5s notice.
            let now=std::time::Instant::now();st.layout_hint.reset();
            st.layout_hint.observe(true,0x409,"EN",now);st.layout_hint.observe(true,0x419,"RU",now);
            st.cfg.general.layout_language_hint=false;let (w,h)=size(&st,&gfx.shared,ctx,Island::Pill);
            st.cfg.general.layout_language_hint=true;
            assert_eq!(size(&st,&gfx.shared,ctx,Island::Pill),(w,h));
            gfx.offscreen((w*scale).ceil()as u32,(h*scale).ceil()as u32,scale,|p|{
                let mut ui=Ui::new(p,&st,ctx);draw(&mut ui,Island::Pill);
                assert!(ui.out.spots.iter().any(|spot|spot.label.contains("RU")&&matches!(spot.act,Act::Toggle(What::Music|What::Home))));
            })?;
        }}
        let now=std::time::Instant::now();st.layout_hint.reset();
        st.layout_hint.observe(true,0x409,"EN",now);st.layout_hint.observe(true,0x419,"RU",now);
        st.timer=Some(Timer::stopwatch(now));assert_eq!(st.pill(),Pill::Timer);
        st.volume_until=Some(now+std::time::Duration::from_secs(3));assert_eq!(st.pill(),Pill::Volume);
        smooth_core::i18n::set_language(Lang::En);Ok(())
    }

    #[test]
    fn clock_can_detach_dock_and_return() {
        let mut st=State::new(Default::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:smooth_core::config::Lang::En});
        let sh=smooth_compose::Gfx::fonts().unwrap();
        let ctx=Ctx{apps:0,monitor:0,w:3440.,h:1440.};
        let before=size(&st,&sh,ctx,Island::Status).0;
        let id=st.cfg.bar.place_tray_icon("control:clock".into(),None,None).unwrap();
        let group=Island::TrayGroup(id);
        st.cfg.bar.set_anchor(group,smooth_core::config::IslandAnchor::Right);
        st.cfg.repair();
        assert!(size(&st,&sh,ctx,Island::Status).0<before);
        assert!(size(&st,&sh,ctx,group).0>60.);
        let placed=crate::layout::islands(&st,&sh,&mut ctx.clone(),None);
        assert_eq!(placed.iter().find(|(i,_)|*i==group).unwrap().1.right(),ctx.w-crate::layout::MARGIN);
        st.cfg.bar.remove_tray_group(id);
        assert_eq!(size(&st,&sh,ctx,Island::Status).0,before);
    }
    #[test]
    fn screenshot_keeps_player_width_and_height() {
        let mut st = State::new(Default::default(), SystemLook { dark: true, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En });
        let sh = smooth_compose::Gfx::fonts().unwrap();
        let ctx = Ctx { apps: 0, monitor: 0, w: 1920.0, h: 1080.0 };
        st.track = Some(Track { app: "Example".into(), title: "An intentionally long title".into(), artist: "Artist".into(), cover: None, playing: true, position: 0.0, duration: 100.0, at: Instant::now(), pill_progress:None, can_next: true, can_prev: true,can_toggle:true,pill_explicit_play:None, can_seek: true, sources: 1 });
        st.stash.push(StashKind::Image("synthetic.png".into()), 10, Some(Picture { w: 3440, h: 1440, shot: true, ..Default::default() }));
        let id = st.stash.items[0].id;
        for compact in [true, false] {
            st.cfg.look.compact = compact;
            for width in [224, 254, 320] {
                st.cfg.bar.player_width = width;
                st.shot = None;
                assert_eq!(st.pill(), Pill::Media);
                let player = size(&st, &sh, ctx, Island::Pill);
                assert_eq!(player, (f32::from(width), pill_rest(&st)));
                let now=Instant::now();
                st.media_source=1;
                st.track.as_mut().unwrap().pill_progress=smooth_platform::media::ProgressObservation::native(25.,100.,0.,true,Some(1.),now,now);
                st.cfg.bar.song_progress=true;
                assert_eq!(size(&st,&sh,ctx,Island::Pill),player);
                assert!(st.pill_progress(now).is_some());
                st.cfg.bar.song_progress=false;
                assert!(st.pill_progress(now).is_none());
                st.shot = Some(Shot { id, until: Instant::now() + Duration::from_secs(5), away: true });
                assert_eq!(st.pill(), Pill::Shot);
                assert_eq!(size(&st, &sh, ctx, Island::Pill), player);
                assert!(shot_place(&st).unwrap().w <= f32::from(width) - 140.0);
                st.shot.as_mut().unwrap().away = false;
                assert_eq!(size(&st, &sh, ctx, Island::Pill), player);
            }
        }
    }

    fn saver_wave_fixture()->State{
        let mut st=State::new(Default::default(),SystemLook{dark:true,transparency:true,animations:true,h24:true,language:smooth_core::config::Lang::En});
        st.cfg.bar.player_width=224;st.media_source=1;
        let now=Instant::now();
        st.track=Some(Track{app:"Synthetic".into(),title:"Synthetic track".into(),artist:"Artist".into(),cover:None,
            playing:false,position:30.,duration:100.,at:now,can_next:true,can_prev:true,can_toggle:true,pill_explicit_play:None,can_seek:true,sources:1,
            pill_progress:smooth_platform::media::ProgressObservation::native(30.,100.,0.,false,None,now,now)});
        st
    }

    #[test]
    fn saver_wave_policy_does_not_change_pill_priority_controls_or_progress(){
        let mut st=saver_wave_fixture();let now=Instant::now();
        st.cfg.bar.song_progress=true;st.power_saver=Some(true);
        assert!(!st.pause_wave_for_saver());
        let before=st.pill_progress(now).unwrap().fraction(now);
        assert!(before.is_some());
        st.cfg.general.pause_wave_on_saver=true;
        assert!(st.pause_wave_for_saver());assert_eq!(st.pill(),Pill::Media);
        assert_eq!(st.pill_progress(now).unwrap().fraction(now),before);
        let t=st.track.as_ref().unwrap();
        assert!(t.can_next&&t.can_prev&&t.can_toggle&&t.can_seek);
        st.timer=Some(Timer::stopwatch(now));assert_eq!(st.pill(),Pill::Timer);
        st.toast=Some(Toast{note:smooth_platform::notify::Note{link:None,id:0,app:"Smooth".into(),aumid:String::new(),
            title:"Synthetic notification".into(),body:String::new(),at:1,arrival_ticks:0,face:None},
            native_lease:None,until:now+Duration::from_secs(60),to:To::Sender});
        assert_eq!(st.pill(),Pill::Toast);
        st.volume_until=Some(now+Duration::from_secs(60));assert_eq!(st.pill(),Pill::Volume);
        for saver in [None,Some(false)]{
            st.power_saver=saver;assert!(!st.pause_wave_for_saver());assert_eq!(st.pill(),Pill::Volume);
        }
    }

    #[test]
    #[ignore="Windows native offscreen saver visualization and settings; run alone"]
    fn saver_pauses_only_media_wave_and_restores_existing_pill_pixels()->windows::core::Result<()>{
        if crate::isolated_graphics_test(concat!(module_path!(),"::saver_pauses_only_media_wave_and_restores_existing_pill_pixels")){return Ok(());}
        use smooth_core::config::Lang;
        use windows::Win32::System::WinRT::*;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>() as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=smooth_compose::Gfx::new()?;
        for lang in [Lang::En,Lang::Ru,Lang::Pl]{
            smooth_core::i18n::set_language(lang);gfx.shared.set_locale(smooth_core::i18n::tag());
            let mut st=saver_wave_fixture();st.power_saver=Some(true);
            let original=st.cfg.clone();
            for scale in [1.0_f32,1.5,2.0]{
                let ctx=Ctx{apps:0,monitor:1,w:860.,h:740.};
                let render=|st:&State|->windows::core::Result<_>{
                    let (w,h)=size(st,&gfx.shared,ctx,Island::Pill);
                    let mut click=None;
                    let image=gfx.offscreen((w*scale).ceil()as u32,(h*scale).ceil()as u32,scale,|p|{
                        let mut ui=Ui::new(p,st,ctx);draw(&mut ui,Island::Pill);
                        assert_eq!(ui.out.wave.is_some(),!st.pause_wave_for_saver());
                        assert_eq!(ui.out.spots.len(),1);
                        let spot=&ui.out.spots[0];
                        let pane=if st.cfg.bar.classic_home{What::Home}else{What::Music};
                        assert!(matches!(&spot.act,Act::Toggle(current) if current==&pane));
                        assert!(matches!(&spot.alt,Act::Open(What::Menu(Menu::Bar))));
                        click=Some((spot.r,spot.role,spot.label.clone()));
                    })?;
                    Ok((w,h,click,image))
                };
                st.cfg.general.pause_wave_on_saver=false;let default=render(&st)?;
                st.cfg.general.pause_wave_on_saver=true;let paused=render(&st)?;
                assert_eq!((paused.0,paused.1,&paused.2),(default.0,default.1,&default.2));
                assert!(paused.3!=default.3,"static indicator replaces only the optional wave");
                st.power_saver=None;let restored=render(&st)?;
                assert_eq!((restored.0,restored.1,&restored.2),(default.0,default.1,&default.2));
                assert!(restored.3==default.3);
                st.power_saver=Some(false);assert!(render(&st)?.3==default.3);
                st.power_saver=Some(true);st.cfg.general.pause_wave_on_saver=false;
                assert_eq!(st.cfg,original);
            }
            st.cfg.general.pause_wave_on_saver=true;
            st.drafts.insert(Field::SettingsSearch,smooth_core::edit::TextBox::new(tr("Pause music visualization in battery saver")));
            gfx.offscreen(440,1600,1.0,|p|{
                let mut ui=Ui::new(p,&st,Ctx{apps:0,monitor:1,w:860.,h:740.});
                crate::views::settings::body(&mut ui,Page::Look);
                let toggle=ui.out.spots.iter().find(|s|s.label==tr("Pause music visualization in battery saver")).unwrap();
                assert_eq!(toggle.role,Role::Toggle(true));
            })?;
        }
        Ok(())
    }

    #[test]
    #[ignore="Windows native offscreen pill progress; run alone"]
    fn optional_progress_paints_only_the_existing_pill_bottom_without_an_action()->windows::core::Result<()>{
        if crate::isolated_graphics_test(concat!(module_path!(),"::optional_progress_paints_only_the_existing_pill_bottom_without_an_action")){return Ok(());}
        use windows::Win32::System::WinRT::*;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>() as u32,threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=smooth_compose::Gfx::new()?;
        let mut st=State::new(Default::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:smooth_core::config::Lang::En});
        st.cfg.bar.player_width=224;st.media_source=1;
        let now=Instant::now();
        st.track=Some(Track{app:"Synthetic".into(),title:"Synthetic track".into(),artist:"Artist".into(),cover:None,
            playing:false,position:30.,duration:100.,at:now,can_next:false,can_prev:false,can_toggle:false,pill_explicit_play:None,can_seek:false,sources:1,
            pill_progress:smooth_platform::media::ProgressObservation::native(30.,100.,0.,false,None,now,now)});
        let ctx=Ctx{apps:0,monitor:0,w:800.,h:600.};
        let (w,h)=size(&st,&gfx.shared,ctx,Island::Pill);
        let mut spots=None;
        let mut before:Option<Vec<u8>>=None;
        for enabled in [false,true]{
            st.cfg.bar.song_progress=enabled;
            assert_eq!(size(&st,&gfx.shared,ctx,Island::Pill),(w,h));
            let pixels=gfx.offscreen(w as u32,h as u32,1.,|p|{
                let mut ui=Ui::new(p,&st,ctx);draw(&mut ui,Island::Pill);
                assert_eq!(ui.out.spots.len(),1,"progress never adds a hit target");
                let spot=&ui.out.spots[0];
                let pane=if st.cfg.bar.classic_home{What::Home}else{What::Music};
                assert!(matches!(&spot.act,Act::Toggle(current) if current==&pane));
                assert!(matches!(&spot.alt,Act::Open(What::Menu(Menu::Bar))));
                let current=(spot.r,spot.role,spot.label.clone());
                if let Some(old)=&spots{assert_eq!(&current,old);}else{spots=Some(current);}
            })?;
            if let Some(old)=&before{
                assert!(old!=&pixels);
                let limit=(w as usize)*(h as usize-5)*4;
                assert_eq!(&old[..limit],&pixels[..limit]);
            }else{before=Some(pixels);}
        }
        st.track.as_mut().unwrap().pill_progress=None;
        let missing=gfx.offscreen(w as u32,h as u32,1.,|p|{
            let mut ui=Ui::new(p,&st,ctx);draw(&mut ui,Island::Pill);
        })?;
        assert_eq!(Some(missing),before);
        Ok(())
    }

    #[test]
    #[ignore="Windows native offscreen resting pill choices; run alone"]
    fn idle_pill_choices_preserve_existing_geometry_and_active_content()->windows::core::Result<()>{
        if crate::isolated_graphics_test(concat!(module_path!(),"::idle_pill_choices_preserve_existing_geometry_and_active_content")){return Ok(());}
        use smooth_core::{config::{IdlePill,Lang},store::OwnEvent,feeds::{Town,Weather}};
        use std::time::{Duration,Instant};
        use windows::Win32::System::WinRT::*;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>()as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=smooth_compose::Gfx::new()?;
        let ctx=Ctx{apps:0,monitor:0,w:800.,h:600.};
        let day=Date::new(2026,12,29);
        for lang in [Lang::En,Lang::Ru,Lang::Pl]{
            smooth_core::i18n::set_language(lang);
            let mut st=State::new(Default::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:lang});
            st.now=day.at(8*60);st.now_utc=st.now;
            st.cfg.bar.idle_pill_text="Synthetic idle message".into();
            assert_eq!(st.pill(),Pill::Idle);
            for compact in [true,false]{
                st.cfg.look.compact=compact;
                for width in [224,320]{
                    st.cfg.bar.player_width=width;
                    let (w,h)=(f32::from(width),pill_rest(&st));
                    let render=|st:&State|->windows::core::Result<Vec<u8>>{
                        assert_eq!(size(st,&gfx.shared,ctx,Island::Pill),(w,h));
                        gfx.offscreen(w as u32,h as u32,1.,|p|{
                            let mut ui=Ui::new(p,st,ctx);draw(&mut ui,Island::Pill);
                            let whole=&ui.out.spots[0];
                            assert_eq!(whole.r,rect(0.,0.,w,h));
                            assert!(matches!(whole.alt,Act::Open(What::Menu(Menu::Bar))));
                            if matches!(st.pill(),Pill::Idle){
                                assert_eq!(ui.out.spots.len(),1);
                                assert!(matches!(whole.act,Act::Toggle(What::Music|What::Home)));
                            }
                        })
                    };
                    st.cfg.bar.idle_pill=IdlePill::Legacy;
                    let before=render(&st)?;
                    assert_eq!(crate::views::live_topics(&st,&What::Island(Island::Pill),0)&crate::views::topic::WEATHER,0);
                    for &mode in IdlePill::ALL.iter().skip(1){
                        st.cfg.bar.idle_pill=mode;
                        assert_ne!(render(&st)?,before,"{lang:?} {mode:?}");
                    }
                    st.own.push(OwnEvent::on_day("Synthetic later agenda".into(),day,Some(12*60)));
                    assert_eq!(st.pill(),Pill::Idle);
                    let later=render(&st)?; // blank mode still keeps the original later agenda
                    st.cfg.bar.idle_pill=IdlePill::Legacy;assert_eq!(render(&st)?,later);
                    st.own[0].start=st.now+300;
                    assert!(matches!(st.pill(),Pill::Next(_)));
                    let upcoming=render(&st)?;
                    st.cfg.bar.idle_pill=IdlePill::Blank;assert_eq!(render(&st)?,upcoming);
                    st.own.clear();
                    let now=Instant::now();let mut timer=Timer::stopwatch(now);timer.toggle_pause(now);
                    st.timer=Some(timer);assert_eq!(st.pill(),Pill::Timer);
                    let running=render(&st)?;
                    st.cfg.bar.idle_pill=IdlePill::Greeting;assert_eq!(render(&st)?,running);
                    st.timer=None;
                    st.cfg.bar.idle_pill=IdlePill::Weather;
                    assert_eq!(crate::views::live_topics(&st,&What::Island(Island::Pill),0)&crate::views::topic::WEATHER,crate::views::topic::WEATHER);
                    let unavailable=render(&st)?;
                    st.cfg.weather.town=Some(Town{name:"Synthetic town".into(),region:String::new(),lat:1.,lon:2.});
                    st.weather=Some(Weather{today:day,temp:12.,feels:12.,wind:1.,humidity:50.,sky:Sky::Clear,day:true,hours:vec![],days:vec![],drilldown:vec![],daily_details:vec![]});
                    st.diagnostics.weather=Some(now);assert_ne!(render(&st)?,unavailable);
                    st.diagnostics.weather=now.checked_sub(Duration::from_secs(3601));assert_eq!(render(&st)?,unavailable);
                    st.cfg.weather.town=None;st.weather=None;st.diagnostics.weather=None;
                }
            }
        }
        smooth_core::i18n::set_language(Lang::En);Ok(())
    }

    #[test]
    fn codes_are_split_in_half() {
        assert_eq!(super::spaced("482913"), "482 913");
        assert_eq!(super::spaced("1234"), "1234");
        assert_eq!(super::spaced("AB-12-CD"), "AB-12-CD");
    }
}


#[cfg(test)]
mod activity_tests {
    use super::activity_sample;

    #[test]
    fn unavailable_disk_activity_is_distinct_from_idle() {
        assert_eq!(activity_sample(Some(0.0)), Some(0.0));
        assert_eq!(activity_sample(Some(0.42)), Some(0.42));
        for v in [None, Some(f32::NAN), Some(f32::INFINITY), Some(-0.2), Some(1.01)] {
            assert_eq!(activity_sample(v), None);
        }
    }
}
