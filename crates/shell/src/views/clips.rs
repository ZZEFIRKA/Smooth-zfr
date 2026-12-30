//! What was copied: the list under Win+V with a closer look at what is selected, and the card of a
//! screenshot that was just taken.
use super::home::ago;
use crate::icons::BIG;
use crate::state::*;
use crate::ui::*;
use smooth_compose::{Align, TextStyle};
use smooth_core::i18n::{plural, tr};
use smooth_core::config::Lang;
use std::time::Instant;
use smooth_core::stash::{Sort, StashItem, StashKind};
use smooth_core::{rect, Rect};

const PAD: f32 = 18.0;
const TOP: f32 = 44.0;
const LIST: f32 = 440.0;
const ROW: f32 = 56.0;
const HEAD: f32 = 28.0;
/// Pictures stand next to each other when there is nothing else in the list.
pub const COLS: usize = 4;
const CELL: f32 = 138.0;
/// How many rows Page Up and Page Down go.
pub const PAGE: usize = 6;

pub fn size(ctx: Ctx) -> (f32, f32) {
    (800.0f32.min(ctx.w - 24.0), (PAD + TOP + 12.0 + LIST + PAD).min(ctx.h - 24.0))
}
fn grid(st: &State) -> bool {
    st.sort == Sort::Pictures
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    let mut top = a.cut_top(TOP);
    let sorts: Vec<_> = Sort::ALL.iter().map(|s| (sort_name(*s).to_string(), *s == st.sort, Act::Sort(*s))).collect();
    let w: f32 = sorts.iter().map(|s| ui.p.measure(&s.0, 12.5, 600) + 26.0).fold(0.0, f32::max) * sorts.len() as f32;
    ui.segments(top.cut_right(w.min(top.w * 0.55)), &sorts);
    top.cut_right(10.0);
    // The full unfiltered list is the only place where a clear-all-unpinned
    // affordance cannot surprise the user by removing a hidden filter result.
    if top.w >= 144.0 {
        if let Some(ids)=clear_snapshot(st,Instant::now()){
            let r=top.cut_left(36.0).center(34.0,34.0);
            top.cut_left(6.0);
            let label=clear_label(smooth_core::i18n::language());
            ui.p.fill(r,12.0,c.well);
            ui.icon_button(r,g::DELETE,label,Act::StashClearSnapshot(ids)).tip=Some(label.into());
        }
    }
    ui.field(top, Field::Clips, tr("Search what you copied"), Some(g::SEARCH), 15.0);
    a.cut_top(12.0);

    if st.clips.is_empty() {
        if !st.draft(Field::Clips).trim().is_empty() {
            return ui.empty(a, g::SEARCH, tr("Nothing found"), st.draft(Field::Clips));
        }
        if !st.cfg.feeds.clipboard {
            ui.empty(rect(a.x, a.y, a.w, a.h - 40.0), g::STASH, tr("What you copy is not remembered"), tr("You decide that in the settings, under Privacy"));
            ui.button(rect(a.cx() - 80.0, a.cy() + 26.0, 160.0, 32.0), None, tr("Open settings"), Kind::Normal, Act::Open(What::Settings(Page::Privacy)));
            return;
        }
        return ui.empty(a, g::STASH, tr("Nothing here yet"), tr("What you copy waits here for you"));
    }
    if grid(st) {
        ui.out.body = Some((a, st.clips.len().div_ceil(COLS) as f32 * CELL));
        return;
    }
    let side = a.cut_right(a.w * 0.42);
    a.cut_right(14.0);
    let pins = pins(st);
    ui.out.body = Some((a, st.clips.len() as f32 * ROW + if pins > 0 { HEAD * if pins < st.clips.len() { 2.0 } else { 1.0 } } else { 0.0 }));
    if let Some(i) = st.clips.get(st.selected).and_then(|id| st.stash.fresh(*id,Instant::now())) {
        closer(ui, i, side);
    }
}

/// All actual live unpinned history, never a filtered subset. The complete
/// sorted ID snapshot is part of the rendered action and must still match.
pub(crate) fn clear_snapshot(st:&State,now:Instant)->Option<Vec<u64>> {
    if st.sort!=Sort::All || !st.draft(Field::Clips).trim().is_empty(){return None;}
    let mut displayed=st.clips.clone();
    displayed.sort_unstable();
    if displayed!=st.stash.live_snapshot(now)?{return None;}
    if !st.clips.iter().any(|id| st.stash.fresh(*id,now).is_some_and(|i|!i.pinned||!i.can_keep())){
        return None;
    }
    st.stash.clear_snapshot()
}
/// Fork-only, explicit label. Keep the original/upstream catalogs and each
/// established translation exact; use English for new locales where absent.
fn clear_label(lang:Lang)->&'static str {
    match lang {
        Lang::Auto|Lang::En=>"Clear unpinned history",
        Lang::Ru=>"Очистить незакреплённое",
        Lang::Pl=>"Wyczyść nieprzypiętą historię",
        Lang::De=>"Nicht angehefteten Verlauf leeren",
        Lang::Fr=>"Effacer l’historique non épinglé",
        Lang::Es=>"Borrar historial no fijado",
        Lang::It=>"Cancella cronologia non fissata",
        Lang::Pt=>"Limpar histórico não fixado",
        Lang::Cs=>"Vymazat nepřipnutou historii",
        Lang::Hu=>"Nem rögzített előzmények törlése",
        Lang::Tr=>"Sabitlenmemiş geçmişi temizle",
        Lang::Vi=>"Xóa lịch sử chưa ghim",
        Lang::Ja=>"固定していない履歴を消去",
        Lang::Ko=>"고정하지 않은 기록 지우기",
        Lang::ZhCn=>"清除未固定的历史记录",
        Lang::ZhTw=>"清除未釘選的歷程記錄",
        _=>"Clear unpinned history",
    }
}

fn sort_name(s: Sort) -> &'static str {
    match s {
        Sort::All => tr("All"),
        Sort::Pictures => tr("Pictures"),
        Sort::Texts => tr("Texts"),
        Sort::Files => tr("Files"),
    }
}
/// How many of those in the list are kept for good; they come first.
fn pins(st: &State) -> usize {
    st.clips.iter().take_while(|id| st.stash.get(**id).is_some_and(|i| i.pinned)).count()
}

pub fn body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    let now=Instant::now();
    if grid(st) {
        for (n, row) in st.clips.chunks(COLS).enumerate() {
            for (k, (id, r)) in row.iter().zip(a.cut_top(CELL).columns(COLS, 10.0)).enumerate() {
                if let Some(i) = st.stash.fresh(*id,now) {
                    cell(ui, i, r, n * COLS + k);
                }
            }
        }
        return;
    }
    let pins = pins(st);
    for (n, id) in st.clips.iter().enumerate() {
        if pins > 0 && (n == 0 || n == pins) {
            ui.text(if n == 0 { tr("Kept") } else { tr("Recent") }, a.cut_top(HEAD).inset(6.0, 0.0), 12.0, 600, c.faint);
        }
        let r = a.cut_top(ROW);
        if let Some(i) = st.stash.fresh(*id,now) {
            row(ui, i, r, n);
        }
    }
}

/// Makes a place in the list behave: choose, copy, menu, drag.
fn choice(ui: &mut Ui, i: &StashItem, q: Rect, radius: f32, n: usize) {
    let on = n == ui.st.selected;
    if on {
        ui.out.ring = Some((q, radius));
    }
    let label = format!("{}, {}", title(i,ui.st.cfg.alerts.mask_codes), ago(ui.st, i.at));
    let s = ui.spot(q, &label, radius, Act::StashCopy(i.id));
    s.role = Role::Radio(on);
    s.alt = Act::Open(What::Menu(Menu::Stash(i.id)));
    s.take = i.can_keep().then_some(i.id);
}
// Fixed per-row geometry, independent of hover/selection and kept state.
// The small list keeps its existing detail/context and keyboard controls.
const ROW_ACTIONS:f32=2.0*46.0;
fn row_action_strip(q:Rect)->Option<[Rect;2]> {
    (q.w>=310.0 && q.h>=32.0).then(||{
        let x=q.right()-5.0-ROW_ACTIONS;
        std::array::from_fn(|i|rect(x+i as f32*46.0,q.y,46.0,q.h).center(46.,q.h.min(48.)))
    })
}
fn row_commands(i:&StashItem)->[Option<Act>;2] {
    let open=match &i.kind {StashKind::Image(p)=>Some(Act::Url(p.clone())),_=>None};
    [open,Some(Act::StashDelete(i.id))]
}
fn row_actions(ui:&mut Ui,i:&StashItem,areas:[Rect;2],n:usize){
    let names=[(g::WINDOW,tr("Open")),(g::DELETE,tr("Delete"))];
    for ((area,name),act) in areas.into_iter().zip(names).zip(row_commands(i)){
        if let Some(act)=act{
            let button=ui.icon_button(area,name.0,name.1,act);
            button.tip=Some(name.1.into());
            button.detail=format!("#{}",n+1); // accessible row context, never clipboard contents
        }
    }
}
fn row(ui: &mut Ui, i: &StashItem, r: Rect, n: usize) {
    let (st, c) = (ui.st, ui.c);
    let q = r.inset(2.0, 1.5);
    choice(ui, i, q, 14.0, n);
    let actions=row_action_strip(q);
    // Above the primary row hit, but never part of its drag/reveal target.
    // These are normal distinct UIA buttons; their positions do not move
    // when the cheap ring-only hover refresh changes selection.
    if let Some(areas)=actions{row_actions(ui,i,areas,n);}
    if !ui.p.sees(q) {
        return;
    }
    let mut r = q.inset(5.0, 0.0);
    tile(ui, i, r.cut_left(44.0).center(43.0, 43.0), 10.0);
    r.cut_left(12.0);
    r.cut_right(5.0);
    if actions.is_some(){
        r.cut_right(ROW_ACTIONS+2.0);
    }else if i.pinned {
        ui.p.icon(g::PIN, r.cut_right(18.0), 12.0, c.accent);
    }
    ui.text(&title(i,ui.st.cfg.alerts.mask_codes), rect(r.x, r.y + 8.0, r.w, 20.0), 13.0, if matches!(i.kind, StashKind::Text(_)) { 400 } else { 600 }, c.text);
    let sub = [ago(st, i.at), about(i,ui.st.cfg.alerts.mask_codes)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
    ui.text(&sub, rect(r.x, r.y + 28.0, r.w, 17.0), 11.5, 400, c.dim);
}
fn cell(ui: &mut Ui, i: &StashItem, r: Rect, n: usize) {
    let (st, c) = (ui.st, ui.c);
    let q = rect(r.x + 2.0, r.y + 2.0, r.w - 4.0, r.h - 6.0);
    choice(ui, i, q, 15.0, n);
    if !ui.p.sees(q) {
        return;
    }
    let mut a = q.inset(5.0, 5.0);
    let line = a.cut_bottom(20.0);
    tile(ui, i, a, 11.0);
    if i.pinned {
        let b = rect(a.right() - 25.0, a.y + 5.0, 20.0, 20.0);
        ui.p.fill(b, 10.0, c.accent);
        ui.p.icon(g::PIN, b, 10.0, c.on_accent);
    }
    let when = ago(st, i.at);
    let w = ui.p.measure(&when, 11.0, 400) + 3.0;
    let mut line = line.inset(4.0, 0.0);
    ui.right(&when, line.cut_right(w), 11.0, 400, c.faint);
    ui.text(&title(i,ui.st.cfg.alerts.mask_codes), line, 11.5, 400, c.dim);
}

fn base(path: &str) -> &str {
    path.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or(path)
}
/// What a copied thing is called.
pub fn title(i: &StashItem,mask:bool) -> String {
    match &i.kind {
        StashKind::Text(_) => match i.link() {
            Some(l) => l.split_once("://").map_or(l, |x| x.1).trim_start_matches("www.").trim_end_matches('/').to_string(),
            None => i.line(),
        },
        StashKind::Files(f) => {
            let first = f.first().map(|f| base(f)).unwrap_or_default();
            if f.len() > 1 {
                format!("{first} +{}", f.len() - 1)
            } else {
                first.to_string()
            }
        }
        StashKind::Image(_) if i.shot() => tr("Screenshot").into(),
        StashKind::Image(_) => tr("Picture").into(),
        StashKind::Code { code, .. } => super::bar::spaced(if mask{"******"}else{code}),
    }
}
/// A few words more.
pub fn about(i: &StashItem,mask:bool) -> String {
    match &i.kind {
        StashKind::Image(_) => i.picture.map_or(String::new(), |p| format!("{} × {}", p.w, p.h)),
        StashKind::Code { from, .. } => if mask {String::new()}else{format!("{} {from}", tr("Code from"))},
        StashKind::Text(t) => match t.chars().filter(|c| !c.is_whitespace()).count() {
            n if n > 60 && i.link().is_none() => plural(n as u64, "character", "characters", ["znak", "znaki", "znaków"], ["символ", "символа", "символов"]),
            _ => String::new(),
        },
        StashKind::Files(f) => f.first().and_then(|f| f.rsplit_once(['\\', '/'])).map(|(dir, _)| base(dir).to_string()).unwrap_or_default(),
    }
}
/// The small picture of it: itself, its icon, its colour, or a sign.
pub fn tile(ui: &Ui, i: &StashItem, r: Rect, radius: f32) {
    let c = ui.c;
    if !ui.p.sees(r) {
        return;
    }
    let sign = match &i.kind {
        _ if i.face().is_some() => match i.face().and_then(|p| ui.st.icon(&format!("preview:{p}"))) {
            Some(b) => {
                ui.p.image(&b, r, radius, 1.0);
                return ui.p.stroke(r, radius, 1.0, c.line);
            }
            None => g::PICTURE,
        },
        StashKind::Text(_) if i.link().is_some() => g::LINK,
        StashKind::Text(_) => match i.color() {
            Some(col) => {
                ui.p.fill(r, radius, col);
                return ui.p.stroke(r, radius, 1.0, c.line);
            }
            None => g::TEXT,
        },
        StashKind::Code { .. } => g::KEY,
        StashKind::Files(f) => {
            let s = (r.h * 0.74).min(34.0);
            return ui.picture(&IconRef::File(f.first().cloned().unwrap_or_default()), r.center(s, s));
        }
        StashKind::Image(_) => g::PICTURE,
    };
    ui.p.fill(r, radius, c.track);
    ui.p.icon(sign, r, (r.h * 0.4).min(22.0), c.dim);
}

/// A closer look at what is selected, and all that can be done with it.
fn closer(ui: &mut Ui, i: &StashItem, a: Rect) {
    let (st, c) = (ui.st, ui.c);
    ui.card(a);
    let mut a = a.inset(12.0, 12.0);
    let mut row = a.cut_bottom(48.0);
    for (act,(glyph,label)) in row_commands(i).into_iter().zip([(g::WINDOW,tr("Open")),(g::DELETE,tr("Delete"))]).rev() {
        if let Some(act)=act {
            ui.icon_button(row.cut_right(50.0).center(48.0,48.0),glyph,label,act).tip=Some(label.into());
        }
    }
    if row.w >= 44.0 && st.cfg.feeds.clipboard {
        if let Some(target) = crate::clips::QrTarget::for_item(i) {
            let on = target.active(st);
            let name = if on { tr("Hide QR code") } else { tr("Show link as QR code") };
            ui.icon_button(row.cut_left(42.0).center(38.0, 38.0), '\u{ED14}', name, Act::StashQr(target, !on))
                .tip = Some(name.into());
        }
    }
    if row.w>=44.0&&st.cfg.feeds.clipboard{
        use smooth_core::image_ocr::{Command,Display,Outcome,Target};
        if let Some(target)=Target::from_item(&smooth_platform::util::data_dir().join("stash"),i){
            if let Some(p)=st.clip_ocr.preview.as_ref().filter(|p|p.target==target){
                let label=tr("Hide recognized text");
                ui.icon_button(row.cut_left(42.0).center(38.0,38.0),g::CLOSE,label,Act::StashOcr(target.clone(),Command::Hide(p.stamp))).tip=Some(label.into());
                if row.w>=44.0&&matches!(&p.display,Display::Ready(Outcome::Text(_))){
                    let label=tr("Copy recognized text");
                    ui.icon_button(row.cut_left(42.0).center(38.0,38.0),g::COPY,label,Act::StashOcr(target,Command::Copy(p.stamp))).tip=Some(label.into());
                }
            }else if st.clip_ocr.available(){
                let label=tr("Read text in picture");
                ui.icon_button(row.cut_left(42.0).center(38.0,38.0),g::TEXT,label,Act::StashOcr(target,Command::Start(st.clip_ocr.stamp()))).tip=Some(label.into());
            }
        }
    }
    a.cut_bottom(10.0);

    let mut facts = vec![ago(st, i.at), about(i,ui.st.cfg.alerts.mask_codes)];
    if let Some(p) = i.picture.filter(|p| p.bytes > 0) {
        facts.push(bytes(p.bytes));
    }
    facts.retain(|f| !f.is_empty());
    ui.center(&facts.join(" · "), a.cut_bottom(18.0), 11.5, 400, c.dim);
    if !matches!(i.kind, StashKind::Text(_)) {
        ui.center(&title(i,ui.st.cfg.alerts.mask_codes), a.cut_bottom(22.0), 14.0, 600, c.text);
    }
    a.cut_bottom(8.0);

    if let Some(p)=st.clip_ocr.preview.as_ref().filter(|p|p.target.matches(i)&&st.cfg.feeds.clipboard){
        use smooth_core::image_ocr::{Display,Outcome};
        match &p.display{
            Display::Pending=>ui.center(tr("Reading text on this PC…"),a,13.0,400,c.dim),
            Display::Ready(Outcome::Text(text))=>{
                let text_area=a.cut_top((a.h-24.0).max(0.0));
                if text_area.h>10.0{
                    ui.p.clip(text_area);
                    ui.p.text(text,text_area,TextStyle{size:13.0,weight:400,align:Align::Left,color:c.text,wrap:true});
                    ui.p.unclip();
                }
                ui.center(tr("Preview · Copy recognized text"),a,11.0,400,c.dim);
            }
            Display::Ready(Outcome::Empty)=>ui.center(tr("No text was found"),a,13.0,400,c.dim),
            Display::Ready(Outcome::Blocked)=>ui.center(tr("Possible authentication text was not shown"),a,13.0,400,c.dim),
            Display::Ready(Outcome::TooLong)=>ui.center(tr("The recognized text is too long"),a,13.0,400,c.dim),
            Display::Ready(Outcome::Unavailable)=>ui.center(tr("Text recognition is unavailable for this picture"),a,13.0,400,c.dim)
        }
        return;
    }
    if let Some(preview) = st.clip_qr.as_ref().filter(|p| p.target.active(st)) {
        draw_qr(ui, &preview.code, a);
        return;
    }
    if let Some(p) = i.face() {
        // The small one stands in until the large one is there.
        let large = st.icon(&format!("{BIG}{p}"));
        match large.or_else(|| st.icon(&format!("preview:{p}"))) {
            Some(b) => framed(ui, &b, a),
            None => ui.p.icon(g::PICTURE, a, 34.0, c.faint),
        }
        return;
    }
    match &i.kind {
        StashKind::Text(t) => match i.color() {
            Some(col) => {
                ui.p.fill(a, 12.0, col);
                let ink = if col.luminance() > 0.4 { smooth_core::color::Color::BLACK } else { smooth_core::color::Color::WHITE };
                ui.center(t.trim(), a, 22.0, 600, ink);
            }
            None if i.link().is_some() => {
                let (t, w) = (t.trim(), a.w - 24.0);
                let h = ui.p.height(t, 12.5, 400, w).min(120.0);
                let mut a = a.center(w, 72.0 + 16.0 + 24.0 + 4.0 + h);
                tile(ui, i, a.cut_top(72.0).center(72.0, 72.0), 20.0);
                a.cut_top(16.0);
                let site = title(i,ui.st.cfg.alerts.mask_codes);
                ui.center(site.split(['/', '?', '#']).next().unwrap_or(&site), a.cut_top(24.0), 17.0, 600, c.text);
                a.cut_top(4.0);
                ui.p.clip(a);
                ui.p.text(t, a, TextStyle { size: 12.5, weight: 400, align: Align::Center, color: c.accent, wrap: true });
                ui.p.unclip();
            }
            // A few words get the whole place.
            None if t.trim().chars().count() <= 90 && t.trim().lines().count() <= 3 => {
                let (t, w) = (t.trim(), a.w - 24.0);
                let h = ui.p.height(t, 19.0, 400, w).min(a.h);
                ui.p.text(t, a.center(w, h + 2.0), TextStyle { size: 19.0, weight: 400, align: Align::Center, color: c.text, wrap: true });
            }
            None => {
                let a = a.inset(3.0, 2.0);
                let t: String = t.trim_matches(['\r', '\n']).replace('\t', "    ").chars().take(1600).collect();
                ui.p.clip(a);
                ui.p.text(&t, a, TextStyle { size: 13.0, weight: 400, align: Align::Left, color: c.text, wrap: true });
                ui.p.unclip();
            }
        },
        StashKind::Files(f) if f.len() > 1 => {
            for f in f {
                if a.h < 30.0 {
                    break;
                }
                let mut r = a.cut_top(30.0);
                ui.picture(&IconRef::File(f.clone()), r.cut_left(24.0).center(22.0, 22.0));
                r.cut_left(9.0);
                ui.text(base(f), r, 12.5, 400, c.text);
            }
        }
        _ => tile(ui, i, a.center(96.0, 96.0), 22.0),
    }
}
/// Keep the entire four-module quiet zone and use the same integer-sized
/// squares in light and dark themes. Do not show an unreadably small pattern.
fn draw_qr(ui: &mut Ui, code: &smooth_core::qr::Code, a: Rect) {
    use smooth_core::color::Color;
    let width = (code.size + 8) as f32;
    let cell = (a.w.min(a.h).min(300.0) / width).floor();
    if cell < 2.0 {
        ui.center(tr("Not enough room for a readable QR code"), a, 12.5, 400, ui.c.dim);
        return;
    }
    let area = a.center(cell * width, cell * width);
    ui.p.fill(area, 0.0, Color::WHITE);
    for y in 0..code.size {
        let mut x = 0;
        while x < code.size {
            let run = (x..code.size).take_while(|x| code.dark(*x, y)).count();
            if run > 0 {
                ui.p.fill(rect(area.x + (x + 4) as f32 * cell, area.y + (y + 4) as f32 * cell,
                    run as f32 * cell, cell), 0.0, Color::BLACK);
            }
            x += run + 1;
        }
    }
}

/// A picture as large as fits, but a small one is not blown up much.
fn framed(ui: &Ui, b: &smooth_compose::Bitmap, a: Rect) {
    let (w, h) = (b.w as f32, b.h as f32);
    let k = (a.w / w).min(a.h / h).min(2.0);
    let r = a.center((w * k).round(), (h * k).round());
    let q = 12.0f32.min(r.w.min(r.h) / 4.0);
    ui.p.image(b, r, q, 1.0);
    ui.p.stroke(r, q, 1.0, ui.c.line);
}

const SHOT_W: f32 = 380.0;
const SHOT_PAD: f32 = 10.0;
const SHOT_FOOT: f32 = 52.0;

fn shot_item(st: &State) -> Option<&StashItem> {
    st.stash.get(st.shot?.id)
}
pub fn shot_size(st: &State) -> (f32, f32) {
    let shape = shot_item(st).and_then(|i| i.picture).map_or(0.6, |p| p.h as f32 / p.w.max(1) as f32);
    (SHOT_W, SHOT_PAD + ((SHOT_W - 2.0 * SHOT_PAD) * shape).clamp(96.0, 250.0).round() + 8.0 + SHOT_FOOT + SHOT_PAD)
}
/// The screenshot preview, ready to drag away, draw on, keep or delete.
pub fn shot(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let Some(i) = shot_item(st) else { return };
    let Some(p) = i.face() else { return };
    let mut a = ui.p.area().inset(SHOT_PAD, SHOT_PAD);
    let mut foot = a.cut_bottom(SHOT_FOOT);
    a.cut_bottom(8.0);
    ui.p.fill(a, 18.0, c.well);
    if let Some(b) = st.icon(&format!("{BIG}{p}")) {
        let (w, h) = (b.w as f32, b.h as f32);
        let k = (a.w / w).min(a.h / h).min(2.0);
        let r = a.center(w * k, h * k);
        ui.p.image(&b, r, if r.h > a.h - 2.0 && r.w > a.w - 2.0 { 18.0 } else { 6.0 }, 1.0);
    }
    let s = ui.spot(a, &format!("{}: {}", tr("Screenshot"), tr("Edit a copy")), 18.0, Act::Edit(p.into()));
    s.alt = Act::Open(What::Menu(Menu::Stash(i.id)));
    s.take = Some(i.id);
    // Light over it would only dull the picture.
    s.glow = None;
    for (glyph, label, act) in [
        (g::DELETE, tr("Delete"), Act::StashDelete(i.id)),
        (g::WINDOW,tr("Open"),Act::Url(p.into())),
        (g::FOLDER, tr("Show in folder"), Act::Reveal(p.into())),
        (g::EDIT, tr("Edit a copy"), Act::Edit(p.into())),
    ] {
        ui.icon_button(foot.cut_right(48.0).center(46.0, 48.0), glyph, label, act);
    }
    foot.cut_left(8.0);
    foot.cut_right(4.0);
    ui.text(tr("Drag it anywhere"), rect(foot.x, foot.y + 3.0, foot.w, 19.0), 13.0, 600, c.text);
    ui.text(&about(i,ui.st.cfg.alerts.mask_codes), rect(foot.x, foot.y + 21.0, foot.w, 16.0), 11.5, 400, c.dim);
}

#[cfg(test)]
mod row_review_tests {
    use super::*;
    use smooth_core::config::Config;
    use smooth_platform::util::SystemLook;
    fn state()->State{
        State::new(Config::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En})
    }
    fn item(kind:StashKind,pinned:bool)->StashItem{
        StashItem{id:19,at:1,pinned,kind,picture:None}
    }

    #[test]
    fn stable_strip_has_fixed_nonoverlapping_targets_and_narrow_fallback(){
        assert!(row_action_strip(rect(0.0,0.0,309.0,50.0)).is_none());
        assert!(row_action_strip(rect(0.0,0.0,400.0,30.0)).is_none());
        let q=rect(14.0,20.0,410.0,50.0);
        let buttons=row_action_strip(q).unwrap();
        for r in buttons{
            assert!(r.w==46.0 && r.h==48.0 && r.x>=q.x && r.right()<=q.right() && r.y>=q.y && r.bottom()<=q.bottom());
        }
        assert!(buttons[0].right()<=buttons[1].x );
        for p in [false,true]{
            let ordinary=item(StashKind::Text("fixture".into()),p);
            assert!(matches!(row_commands(&ordinary),[None,Some(Act::StashDelete(19))]));
        }
        let otp=item(StashKind::Code{code:"fixture".into(),from:"fixture".into()},true);
        assert!(matches!(row_commands(&otp),[None,Some(Act::StashDelete(19))]));
        let image=item(StashKind::Image("image.png".into()),false);
        assert!(matches!(row_commands(&image),[Some(Act::Url(_)),Some(Act::StashDelete(19))]));
    }

    #[test]
    fn clear_button_is_only_a_live_complete_unfiltered_history_snapshot(){
        let mut st=state();
        let now=Instant::now();
        st.stash.push(StashKind::Text("kept fixture".into()),1,None);
        let keep=st.stash.items[0].id;
        assert!(st.stash.set_pinned(keep,true));
        st.stash.push(StashKind::Text("recent fixture".into()),2,None);
        let recent=st.stash.items[0].id;
        st.clips=st.stash.find("",Sort::All);
        assert_eq!(clear_snapshot(&st,now),Some(vec![recent]));
        let complete=st.clips.clone();
        st.clips.retain(|id|*id!=keep);
        assert!(clear_snapshot(&st,now).is_none(),"even a hidden kept row invalidates a supposedly complete All view");
        st.clips=complete.clone();st.clips.push(recent);
        assert!(clear_snapshot(&st,now).is_none(),"duplicate displayed ID");
        st.clips=complete;
        let command=Act::StashClearSnapshot(vec![recent]);
        assert!(action_available(&st,&command));
        st.sort=Sort::Texts;
        assert!(clear_snapshot(&st,now).is_none());
        assert!(!action_available(&st,&command));
        st.sort=Sort::All;
        st.drafts.insert(Field::Clips,smooth_core::edit::TextBox::new("fixture"));
        assert!(clear_snapshot(&st,now).is_none());
        st.drafts.remove(&Field::Clips);
        st.stash.push(StashKind::Text("new fixture".into()),3,None);
        let added=st.stash.items[0].id;
        st.clips=st.stash.find("",Sort::All);
        assert!(!action_available(&st,&command),"a newly copied item invalidates the rendered clear");
        st.clips.retain(|id|*id!=added);
        assert!(clear_snapshot(&st,now).is_none(),"a live unpinned item hidden by stale list cannot be swept");
        st.stash.set_pinned(recent,true);
        st.stash.set_pinned(added,true);
        st.clips=st.stash.find("",Sort::All);
        assert!(clear_snapshot(&st,now).is_none());
        let (code,_)=st.stash.offer_notification_code("fixture-auth".into(),"fixture".into(),4,4,now,false).unwrap();
        st.clips=st.stash.find("",Sort::All);
        assert_eq!(clear_snapshot(&st,now),Some(vec![code]));
        assert!(clear_snapshot(&st,now+smooth_core::stash::Stash::CODE_TTL).is_none());
        for &lang in Lang::ALL {assert!(!clear_label(lang).is_empty());}
        assert_eq!(clear_label(Lang::Ru),"Очистить незакреплённое");
    }

    #[test]
    fn duplicate_legacy_id_disables_shared_copy_delete_pin_and_menu(){
        let mut st=state();
        st.stash.push(StashKind::Text("kept fixture".into()),1,None);
        let id=st.stash.items[0].id;
        st.stash.set_pinned(id,true);
        let mut same=st.stash.items[0].clone();
        same.kind=StashKind::Text("other fixture".into());same.pinned=false;
        st.stash.items.push(same);
        st.clips=vec![id];
        for act in [Act::StashCopy(id),Act::Paste(id),Act::StashDelete(id),Act::StashPin(id),
            Act::StashSetPinned(id,false),Act::Open(What::Menu(Menu::Stash(id)))]{
            assert!(!action_available(&st,&act));
        }
        assert!(clear_snapshot(&st,Instant::now()).is_none());
        assert!(st.stash.live_items(Instant::now()).is_empty());
    }

    #[test]
    #[ignore="Windows native offscreen QR preview and controls; run alone"]
    fn clipboard_qr_adds_only_a_bound_button_to_the_existing_link_detail() -> windows::core::Result<()> {
        if crate::isolated_graphics_test(concat!(module_path!(), "::clipboard_qr_adds_only_a_bound_button_to_the_existing_link_detail")) { return Ok(()); }
        use windows::Win32::System::WinRT::*;
        unsafe { RoInitialize(RO_INIT_SINGLETHREADED)?; }
        let _queue = unsafe { CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })? };
        let gfx = smooth_compose::Gfx::new()?;
        let mut st = state();
        let link = "https://example.test/fixture";
        st.stash.push(StashKind::Text(link.into()), 1, None);
        let id = st.stash.items[0].id;
        st.clips = vec![id];
        st.selected = 0;
        let target = crate::clips::QrTarget::for_item(st.stash.get(id).unwrap()).unwrap();
        let mut old = None;
        for (enabled, show) in [(false, false), (true, false), (true, true), (false, true)] {
            st.cfg.feeds.clipboard = enabled;
            st.clip_qr = show.then(|| crate::clips::QrPreview { target: target.clone(), code: smooth_core::qr::code(link).unwrap() });
            gfx.offscreen(340, 380, 1.0, |p| {
                let mut ui = Ui::new(p, &st, Ctx { apps: 0, monitor: 0, w: 340.0, h: 380.0 });
                closer(&mut ui, st.stash.get(id).unwrap(), rect(0.0, 0.0, 320.0, 360.0));
                let delete = ui.out.spots.iter().find(|s| matches!(s.act, Act::StashDelete(i) if i == id)).unwrap().r;
                if let Some(before) = old {
                    assert_eq!((delete.x, delete.y, delete.w, delete.h), before);
                } else {
                    old = Some((delete.x, delete.y, delete.w, delete.h));
                }
                let button = ui.out.spots.iter().find(|s| matches!(&s.act, Act::StashQr(k, on) if k == &target && *on != show));
                assert_eq!(button.is_some(), enabled);
                if let Some(button) = button {
                    assert!(button.r.right() <= delete.x && !button.label.contains(link));
                    assert!(crate::search_identity::activation_key(&button.act, None).is_some());
                }
            })?;
        }
        Ok(())
    }

    #[test]
    #[ignore="Windows native offscreen clipboard row geometry; run alone"]
    fn private_clipboard_row_controls_and_clear_geometry()->windows::core::Result<()>{
        if crate::isolated_graphics_test(concat!(module_path!(),"::private_clipboard_row_controls_and_clear_geometry")){return Ok(());}
        use smooth_compose::Gfx;
        use windows::Win32::System::WinRT::*;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>() as u32,threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=Gfx::new()?;
        let mut st=state();
        st.stash.push(StashKind::Text("ordinary synthetic fixture".into()),1,None);
        let id=st.stash.items[0].id;
        let (code,_)=st.stash.offer_notification_code("synthetic-offer".into(),"fixture".into(),2,2,Instant::now(),false).unwrap();
        st.clips=st.stash.find("",Sort::All);
        st.selected=0;
        for (width,wide) in [(450,true),(290,false)]{
            gfx.offscreen(width,220,1.0,|p|{
                let mut ui=Ui::new(p,&st,Ctx{apps:0,monitor:0,w:width as f32,h:220.0});
                body(&mut ui);
                let normal=ui.out.spots.iter().find(|s|matches!(s.act,Act::StashCopy(x) if x==id)).unwrap();
                let otp=ui.out.spots.iter().find(|s|matches!(s.act,Act::StashCopy(x) if x==code)&&matches!(s.role,Role::Radio(_))).unwrap();
                assert_eq!(normal.take,Some(id));assert!(otp.take.is_none());
                let controls:Vec<_>=ui.out.spots.iter().filter(|s|matches!(s.act,Act::StashCopy(_)|Act::StashSetPinned(..)|Act::StashDelete(_)) && s.role==Role::Button).collect();
                assert_eq!(controls.len(),if wide{2}else{0});
                for button in controls{
                    assert!(button.take.is_none() && button.drag.is_none());
                    assert!(button.detail.starts_with('#'));
                    let parent=match &button.act{
                        Act::StashCopy(x)|Act::StashDelete(x) if *x==code=>otp,
                        _=>normal,
                    };
                    assert!(button.r.x>=parent.r.x && button.r.right()<=parent.r.right() && button.r.y>=parent.r.y && button.r.bottom()<=parent.r.bottom());
                    assert!(!matches!(button.act,Act::StashSetPinned(x,_) if x==code));
                }
            })?;
        }
        gfx.offscreen(800,620,1.0,|p|{
            let mut ui=Ui::new(p,&st,Ctx{apps:0,monitor:0,w:800.0,h:620.0});
            draw(&mut ui);
            let ids=st.stash.clear_snapshot().unwrap();
            let controls:Vec<_>=ui.out.spots.iter().filter(|s|matches!(&s.act,Act::StashClearSnapshot(x) if x==&ids)).collect();
            assert_eq!(controls.len(),1);
            assert_eq!(controls[0].role,Role::Button);
            assert_eq!(controls[0].label,clear_label(smooth_core::i18n::language()));
            let field=ui.out.edits.iter().find(|x|x.0==Field::Clips).unwrap();
            assert!(controls[0].r.right()<field.1.x,"clear and search cannot overlap");
        })?;
        Ok(())
    }
}
