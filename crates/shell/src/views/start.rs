//! Start and search are one panel: typing turns the first into the second.
use crate::state::*;
use crate::ui::*;
use smooth_core::i18n::tr;
use smooth_core::{rect, Rect};

use smooth_core::start_geometry::{self,PAD,TILE,pin_columns,recent_columns};
pub const ROWS: usize = 7;
const ROW: f32 = 50.0;
/// The card next to the results: its picture, names and button, and a line for everything else that can be done.
const CARD: f32 = 198.0;
const LINE: f32 = 34.0;

/// A side preview needs room for both the result text and its actions. At high
/// DPI, a wide physical screen can still have a very short logical work area.
fn compact_search(ctx: Ctx) -> bool {
    800.0_f32.min(ctx.w - 24.0) < 680.0 || ctx.h - 24.0 < 540.0
}

fn result_menu(h: &Hit) -> Option<Menu> {
    crate::search_identity::menu_for_hit(h)
}

/// The input layer verifies a spot's label between press and release.
/// Include immutable app/file identity, not just its potentially duplicate
/// display name, so a late asynchronous result cannot retarget either button.
fn result_action_label(h: &Hit, menu: Option<&Menu>) -> String {
    match menu {
        Some(Menu::StartApp(id) | Menu::File(id)) => format!("{}. {} · {id}", h.title, h.kind),
        _ => format!("{}. {}", h.title, h.kind),
    }
}

/// Opening the visible context button selects the same immutable result as a
/// right-click. A late file-result update may move the row but never change
/// the menu's identity; preserve an already selected match first.
pub fn menu_result_index(st: &State, menu: &Menu) -> Option<usize> {
    if !searching(st) { return None; }
    let matches = |h: &Hit| result_menu(h).as_ref() == Some(menu);
    if st.results.get(st.selected).is_some_and(matches) { return Some(st.selected); }
    let mut found = st.results.iter().enumerate().filter(|(_, h)| matches(h));
    let (index, _) = found.next()?;
    found.next().is_none().then_some(index)
}

fn avatar_key(st: &State) -> Option<&str> {
    if !st.cfg.bar.avatar.is_empty() {
        Some(&st.cfg.bar.avatar)
    } else if st.current_user_picture && st.cfg.bar.account_photo {
        Some(crate::icons::ACCOUNT)
    } else {
        None
    }
}

/// What is pinned in Start: the native ordered snapshot, or the intact local fallback.
pub fn pinned(st: &State) -> Vec<String> {
    st.start_layout().pins
}
/// Exact currently observed launcher only. Never copy raw arguments into
/// the profile. A new launcher reusing an ID does not inherit the hide.
fn visibility_target(app:&smooth_platform::apps::App)->Option<smooth_core::start_visibility::Target>{
    let fields=app.catalog_identity();let fields=fields.each_ref().map(String::as_str);
    let bytes=smooth_core::start_visibility::identity_bytes(&fields)?;
    smooth_core::start_visibility::Target::new(app.id.clone(),smooth_platform::util::sha256(&bytes))
}
fn current_visibility_target(st:&State,id:&str)->Option<smooth_core::start_visibility::Target>{
    if st.catalog_partial||st.catalog_native_partial||unresolved_window(id)||st.known_browser_profile(id){return None;}
    visibility_target(st.app_action(id)?)
}
pub(crate) fn visibility_edit(st:&State,id:&str)->Option<smooth_core::start_visibility::Edit>{
    let target=current_visibility_target(st,id)?;
    smooth_core::start_visibility::Edit::offered(&st.cfg.search.start_hidden_apps,target,st.cfg.bar.all_apps)
}
pub(crate) fn visibility_edit_current(st:&State,edit:&smooth_core::start_visibility::Edit)->bool{
    visibility_edit(st,edit.target().id()).as_ref()==Some(edit)
}
pub(crate) fn apply_visibility_edit(st:&State,edit:&smooth_core::start_visibility::Edit)->Option<smooth_core::start_visibility::Hidden>{
    let current=current_visibility_target(st,edit.target().id())?;let mut list=st.cfg.search.start_hidden_apps.clone();
    edit.apply(&mut list,Some(&current),st.cfg.bar.all_apps).then_some(list)
}
/// Partial catalog refreshes keep the same exact retained launcher hidden,
/// but no preference can suppress a changed or unproved launcher identity.
fn listed(st:&State)->impl Iterator<Item=&smooth_platform::apps::App>{
    st.apps.iter().filter(|app|!st.cfg.search.start_hidden_apps.contains_key(&app.id)||
        !visibility_target(app).is_some_and(|t|t.hidden(&st.cfg.search.start_hidden_apps)))
}
pub(crate) fn hidden_management(st:&State)->Vec<(String,smooth_core::start_visibility::Edit)>{
    if st.cfg.search.start_hidden_apps.is_empty(){return vec![];}
    st.apps.iter().filter(|app|st.cfg.search.start_hidden_apps.contains_key(&app.id)).filter_map(|app|{
        let edit=visibility_edit(st,&app.id)?;(!edit.hides()).then(||(app.name.clone(),edit))
    }).collect()
}
// A folder occupies the slot of its first pinned member.
fn tiles(st: &State) -> Vec<(String, bool)> {
    if !st.cfg.bar.folders_enabled {
        return pinned(st).into_iter().map(|i| (i, false)).collect();
    }
    let layout = st.start_layout();
    let folders = &layout.folders;
    if let Some(ids) = st.folder.as_ref().and_then(|n| folders.get(n)) {
        return ids.iter().cloned().map(|id| (id, false)).collect();
    }
    let mut seen = std::collections::HashSet::new();
    layout.pins
        .into_iter()
        .filter_map(|id| match folders.iter().find(|(_, v)| v.contains(&id)) {
            Some((n, _)) => seen.insert(n).then(|| (n.clone(), true)),
            None => Some((id, false)),
        })
        .collect()
}
fn searching(st: &State) -> bool {
    st.browsing || !st.draft(Field::Search).trim().is_empty()
}
pub(crate) fn folder_links_visible(st:&State)->bool {
    st.cfg.search.start_folder_links && st.folder.is_none() && st.naming.is_none() && !searching(st)
}

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let pending=if st.config_save_pending{22.0}else{0.0};
    if searching(st) {
        // Keep the height steady while navigating or receiving async file
        // results. Compact search has a full-width scrollable result list.
        let list = if compact_search(ctx) { ROWS as f32 * ROW } else { CARD + 6.0 * LINE };
        return (800.0f32.min(ctx.w - 24.0), (PAD + 48.0 + 12.0 + 46.0 + list + 12.0 + 20.0 + PAD + pending).min(ctx.h - 24.0));
    }
    start_geometry::rest_size(st.cfg.search.start_size,(ctx.w,ctx.h),tiles(st).len(),recent(st),st.config_save_pending)
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    let mut top = a.cut_top(48.0);
    if st.naming.is_some() {
        let mut r = top;
        ui.icon_button(r.cut_right(42.0), g::CLOSE, tr("Cancel"), Act::Folder(st.folder.clone()));
        ui.button(r.cut_right(74.0).inset(4.0, 5.0), None, tr("Save"), Kind::Primary, Act::Submit(Field::FolderName));
        ui.field(r, Field::FolderName, tr("Folder name"), Some(g::FOLDER), 15.0);
    } else {
        if searching(st) && compact_search(ui.ctx) {
            // On small screens the rank selector can use the entire next row.
            let back = ui.icon_button(top.cut_left(36.0).center(36.0, 36.0), g::LEFT, tr("Back to pins"), Act::Folder(st.folder.clone()));
            back.tip = Some(tr("Back to pins").into());
            top.cut_left(6.0);
        }
        ui.field(top, Field::Search, tr("Search apps, files and the web"), Some(g::SEARCH), 15.0);
    }
    a.cut_top(12.0);
    if st.config_save_pending {
        ui.text(tr("Settings not saved. Retrying…"),a.cut_top(22.0),12.0,600,c.warn);
    }
    if searching(st) {
        return results(ui, a);
    }
    let mut foot = a.cut_bottom(40.0);
    a.cut_bottom(10.0);
    let columns = pin_columns(st.cfg.search.start_size,a.w);
    let extra = if st.cfg.bar.all_apps && st.folder.is_none() {
        let n=if st.cfg.search.start_hidden_apps.is_empty(){st.apps.len()}else{listed(st).count()};34.0+n.div_ceil(columns) as f32*TILE
    } else { 0.0 };
    let list = extra + 30.0 + tiles(st).len().div_ceil(columns).max(1) as f32 * TILE + if recent(st) > 0 { 34.0 + recent(st).div_ceil(recent_columns(a.w)) as f32 * 48.0 } else { 0.0 };
    ui.out.body = Some((a, list));

    // Keep the three original system actions exactly where they were in
    // old profiles. Only explicitly enabling places reserves more room.
    let places=folder_links_visible(st);
    let actions=if places {6.0}else{3.0};
    let action_width = 40.0_f32.min((foot.w - 34.0).max(0.0) / actions);
    let me = foot.cut_left(260.0_f32.min((foot.w - actions * action_width).max(0.0)));
    let pic = rect(me.x, me.cy() - 15.0, 30.0_f32.min(me.w), 30.0);
    ui.p.fill(pic, 15.0, c.accent);
    let name = if st.cfg.general.name.trim().is_empty() { &st.user } else { &st.cfg.general.name };
    let initial: String = name.chars().next().unwrap_or('S').to_uppercase().collect();
    if let Some(photo) = avatar_key(st).and_then(|key| st.icon(key)) {
        ui.p.image(&photo, pic, 15.0, 1.0);
    } else {
        ui.center(&initial, pic, 13.5, 600, c.on_accent);
    }
    if me.w > 40.0 {
        ui.text(name, rect(pic.right() + 10.0, me.y, me.w - 40.0, me.h), 13.0, 600, c.text);
    }
    let account = ui.spot(me.inset(0.0, 1.0), tr("Account settings"), 16.0, Act::Url("ms-settings:yourinfo".into()));
    account.tip = Some(name.clone());
    for (gl, l, act) in [
        // Behind a menu, so that no single click turns the computer off.
        (g::POWER, tr("Power"), Act::Open(What::Menu(Menu::Power))),
        (g::LOCK, tr("Lock"), Act::Session(Session::Lock)),
        (g::SETTINGS, tr("Windows settings"), Act::Url("ms-settings:".into())),
    ] {
        let b = foot.cut_right(action_width);
        ui.icon_button(b.center(36.0_f32.min(b.w), 36.0), gl, l, act).tip = Some(l.into());
    }
    if places {
        use smooth_platform::apps::StartFolder;
        for (glyph,label,folder) in [(g::PICTURE,tr("Pictures"),StartFolder::Pictures),
            (g::DOWNLOAD,tr("Downloads"),StartFolder::Downloads),(g::FILE,tr("Documents"),StartFolder::Documents)]{
            let r=foot.cut_right(action_width);
            ui.icon_button(r.center(36.0_f32.min(r.w),36.0),glyph,label,Act::OpenStartFolder(folder)).tip=Some(label.into());
        }
    }
}
fn recent(st: &State) -> usize {
    if st.folder.is_none() && st.cfg.search.recent {
        st.recent.len().min(6)
    } else {
        0
    }
}

fn tile(ui: &mut Ui, r: Rect, id: &str, draggable: bool) {
    let drag = draggable && ui.st.cfg.bar.folders_enabled && ui.st.local_start_folders() && (!ui.st.uses_native_start() || ui.st.folder.is_none());
    let name = ui.st.app_name(id);
    let q = r.inset(4.0, 3.0);
    let spot = ui.spot(q, &name, 14.0, Act::Launch(id.into()));
    if drag {
        spot.drag = Some(id.to_owned());
    }
    spot.tip = Some(name.clone());
    spot.alt = Act::Open(What::Menu(Menu::StartApp(id.into())));
    ui.picture(&IconRef::AppWithChoice(id.into()), rect(q.cx() - 16.0, q.y + 8.0, 32.0, 32.0));
    let mut style = Ui::style(11.7, 400, ui.c.text, smooth_compose::Align::Center);
    style.wrap = true;
    ui.p.text(&name, rect(q.x + 1.0, q.y + 44.0, q.w - 2.0, 32.0), style);
}

pub fn body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    if searching(st) {
        return result_rows(ui, a);
    }
    let mut header = a.cut_top(30.0);
    if let Some(name) = &st.folder {
        ui.icon_button(header.cut_left(32.0), g::LEFT, tr("Back"), Act::Folder(None));
        if st.local_start_folders() {
            ui.icon_button(header.cut_right(32.0), g::MORE, tr("Folder options"), Act::Open(What::Menu(Menu::Folder(name.clone()))));
        }
        ui.text(name, header, 14.0, 600, c.text);
    } else {
        ui.text(tr("Pinned"), header.inset(6.0, 0.0), 13.0, 600, c.dim);
    }
    let layout = st.start_layout();
    let columns = pin_columns(st.cfg.search.start_size,a.w);
    let pins = tiles(st);
    if pins.is_empty() {
        let note = if st.cfg.bar.native_start_pins { tr("Pin in Windows or right-click an app to pin it here") } else { tr("Right-click an app to pin it here") };
        ui.text(note, a.cut_top(TILE).inset(6.0, 0.0), 13.0, 400, c.faint);
    }
    for row in pins.chunks(columns) {
        for ((id, folder), r) in row.iter().zip(a.cut_top(TILE).columns(columns, 0.0)) {
            if let Some((src, x, y)) = &st.pin_drag {
                let q = r.inset(4.0, 3.0);
                if src != id && q.contains(*x, *y) {
                    if !folder && (*x - q.cx()).abs() > q.w * 0.32 {
                        if !st.uses_native_start() { ui.p.fill(rect(if *x > q.cx() { q.right() } else { q.x } - 1.5, q.y + 6.0, 3.0, q.h - 12.0), 1.5, c.accent); }
                    } else {
                        ui.p.fill(q, 14.0, c.accent.alpha(0.22));
                        ui.p.stroke(q, 14.0, 1.4, c.accent);
                    }
                }
            }
            if !folder {
                tile(ui, r, id, true);
                continue;
            }
            let q = r.inset(4.0, 3.0);
            let apps = &layout.folders[id];
            let s = ui.spot(q, id, 14.0, Act::Folder(Some(id.clone())));
            if st.local_start_folders() { s.alt = Act::Open(What::Menu(Menu::Folder(id.clone()))); }
            s.tip = Some(format!("{id} · {}", apps.len()));
            let face = rect(q.cx() - 20.0, q.y + 4.0, 40.0, 40.0);
            ui.p.fill(face, 11.0, c.accent.alpha(0.19));
            ui.p.stroke(face, 11.0, 1.0, c.line);
            for (i, key) in apps.iter().take(4).enumerate() {
                ui.picture(&IconRef::AppWithChoice(key.clone()), rect(face.x + 5.0 + (i % 2) as f32 * 16.0, face.y + 5.0 + (i / 2) as f32 * 16.0, 14.0, 14.0));
            }
            ui.center(id, rect(q.x, q.y + 43.0, q.w, 20.0), 11.7, 600, c.text);
        }
    }
    if recent(st) > 0 {
        ui.text(tr("Recent"), a.cut_top(34.0).inset(6.0, 0.0), 13.0, 600, c.dim);
        let columns = recent_columns(a.w);
        for row in st.recent[..recent(st)].chunks(columns) {
            for ((name, path), mut r) in row.iter().zip(a.cut_top(48.0).columns(columns, 6.0)) {
                r = r.inset(2.0, 2.0);
                ui.spot(r, name, 12.0, Act::Url(path.clone())).alt = Act::Open(What::Menu(Menu::File(path.clone())));
                r.cut_left(8.0);
                ui.picture(&IconRef::File(path.clone()), r.cut_left(28.0).center(26.0, 26.0));
                r.cut_left(10.0);
                ui.text(name, r, 12.5, 400, c.text);
            }
        }
    }
    if st.cfg.bar.all_apps && st.folder.is_none() {
        ui.text(tr("All apps"), a.cut_top(34.), 13., 600, c.dim);
        if st.cfg.search.start_hidden_apps.is_empty(){
            // Exact original path and order for all existing profiles.
            for row in st.apps.chunks(columns) {
                for (app,r) in row.iter().zip(a.cut_top(TILE).columns(columns,0.)){tile(ui,r,&app.id,false);}
            }
        }else{
            let apps:Vec<_>=listed(st).collect();
            for row in apps.chunks(columns){
                for (app,r) in row.iter().zip(a.cut_top(TILE).columns(columns,0.)){tile(ui,r,&app.id,false);}
            }
        }
    }
    if let Some((id, x, y)) = &st.pin_drag {
        let q = rect(x - 22.0, y - 22.0, 44.0, 44.0);
        ui.p.fill(q, 12.0, c.raised);
        ui.p.stroke(q, 12.0, 1.0, c.line);
        ui.picture(&IconRef::AppWithChoice(id.clone()), q.center(32.0, 32.0));
    }
}

fn rank_selector(ui: &mut Ui, r: Rect, compact: bool) {
    let c = ui.c;
    let ranks = [
        (tr("Relevance"), Rank::Relevant, g::SEARCH),
        (tr("Most opened"), Rank::Frequent, g::APPS),
        (tr("Newest"), Rank::Newest, g::CLOCK),
    ];
    if !compact {
        let from = ui.out.spots.len();
        ui.segments(r, &ranks.map(|(title, rank, _)| (title.into(), ui.st.rank == rank, Act::Rank(rank))));
        for s in &mut ui.out.spots[from..] { s.tip = Some(s.label.clone()); }
        return;
    }
    ui.p.fill(r, 12.0, c.well);
    for ((label, rank, glyph), cell) in ranks.into_iter().zip(r.inset(3.0, 3.0).columns(3, 3.0)) {
        let on = ui.st.rank == rank;
        if on { ui.p.fill(cell, 9.5, c.raised); }
        let text = if on { c.text } else { c.dim };
        let weight = if on { 600 } else { 400 };
        let q = cell.inset(4.0, 0.0);
        if ui.p.measure(label, 12.5, weight) <= q.w {
            ui.center(label, q, 12.5, weight, text);
        } else {
            let h = ui.p.height(label, 11.5, weight, q.w).ceil() + 1.0;
            if h <= q.h {
                let mut style = Ui::style(11.5, weight, text, smooth_compose::Align::Center);
                style.wrap = true;
                ui.p.text(label, rect(q.x, q.cy() - h / 2.0, q.w, h), style);
            } else {
                ui.p.icon(glyph, q, 15.0, text);
            }
        }
        let s = ui.spot(cell, label, 9.5, Act::Rank(rank));
        s.role = Role::Radio(on);
        s.tip = Some(label.into());
    }
}

fn results(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let compact = compact_search(ui.ctx);
    let mut side = if compact {
        None
    } else {
        let side = a.cut_right(a.w * 0.4);
        a.cut_right(14.0);
        Some(side)
    };
    let mut sort = a.cut_top(34.0);
    if !compact {
        ui.icon_button(sort.cut_left(36.0), g::LEFT, tr("Back to pins"), Act::Folder(st.folder.clone())).tip = Some(tr("Back to pins").into());
        sort.cut_left(10.0);
    }
    if st.draft(Field::Search).trim_start().starts_with('>') {
        ui.text(tr("Projects, profiles and settings"), sort.inset(6.,0.), 13., 600, c.dim);
    } else {
        rank_selector(ui, sort, compact);
    }
    a.cut_top(12.0);
    if st.results.is_empty() {
        ui.empty(a, g::SEARCH, tr("Nothing found"), st.draft(Field::Search));
        return;
    }
    ui.out.body = Some((a, st.results.len() as f32 * ROW));
    let Some(mut side) = side.take() else { return; };
    let Some(h) = st.results.get(st.selected) else { return };
    ui.card(side);
    side = side.inset(14.0, 16.0);
    let file = matches!(h.icon, IconRef::File(_));
    let pic = side.cut_top(if file { 76.0 } else { 62.0 });
    match &h.icon {
        IconRef::File(p) => ui.picture(&IconRef::File(format!("preview:{p}")), pic.center(110.0, 72.0)),
        i => ui.picture(i, pic.center(58.0, 58.0)),
    }
    side.cut_top(10.0);
    ui.center(&h.title, side.cut_top(24.0), 16.0, 600, c.text);
    ui.center(if h.sub.is_empty() { h.kind } else { &h.sub }, side.cut_top(20.0), 12.0, 400, c.dim);
    side.cut_top(12.0);
    let label = if let Act::OpenProject(_, target) = &h.act { target.label() } else { tr("Open") };
    ui.button(side.cut_top(36.0), None, label, Kind::Primary, crate::search_identity::primary(st, st.selected, true));
    for (gl, l, act) in crate::search::actions(st,h).iter() {
        if side.h < LINE { break; }
        side.cut_top(2.0);
        let mut r = side.cut_top(32.0);
        let bad = *gl == g::DELETE;
        let spot = ui.spot(r, l, 10.0, crate::search_identity::secondary(st, st.selected, act));
        spot.tip = Some((*l).into());
        r.cut_left(10.0);
        ui.p.icon(*gl, r.cut_left(18.0), 14.0, if bad { c.bad } else { c.dim });
        r.cut_left(10.0);
        ui.text(l, r, 13.0, 400, if bad { c.bad } else { c.text });
    }
}

fn result_rows(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let compact = compact_search(ui.ctx);
    // If a wide but height-constrained preview cannot hold all six actions,
    // expose the same complete app/file menu explicitly on the result row.
    let show_more = compact || ui.ctx.h - 24.0 < 580.0;
    // The scroll thumb/drag rail lives on the right edge of the body. Keep
    // the result and its explicit context button out of that input region.
    a.cut_right(8.0);
    for (i, h) in st.results.iter().enumerate() {
        let r = a.cut_top(ROW);
        let mut q = r.inset(0.0, 1.5);
        let menu = result_menu(h);
        let more = if show_more && menu.is_some() {
            let more = q.cut_right(40.0);
            q.cut_right(2.0);
            Some(more.center(36.0, 36.0))
        } else { None };
        let details = if h.sub.is_empty() { format!("{} · {}", h.title, h.kind) } else { format!("{} · {}\n{}", h.title, h.kind, h.sub) };
        if i == st.selected {
            ui.out.ring = Some((q, 13.0));
        }
        let label = result_action_label(h, menu.as_ref());
        let s = ui.spot(q, &label, 13.0, crate::search_identity::primary(st, i, false));
        s.role = Role::Radio(i == st.selected);
        s.tip = Some(details.clone());
        s.detail = h.sub.clone();
        s.alt = menu.as_ref().map_or(Act::None, |m| crate::search_identity::context(st, i, m));
        if let (Some(r), Some(menu)) = (more, menu) {
            let menu_label = format!("{}: {label}", tr("Result actions"));
            let spot = ui.icon_button(r, g::MORE, &menu_label, crate::search_identity::context(st, i, &menu));
            spot.tip = Some(format!("{} · {}", tr("Result actions"), h.title));
            spot.detail = details;
        }
        if !ui.p.sees(q) { continue; }
        let mut r = q.inset(10.0, 0.0);
        if compact && i == st.selected {
            // Keep the selected file's real image preview (when available)
            // within its row, rather than dropping preview information entirely.
            if let IconRef::File(path) = &h.icon {
                let image = r.cut_left(34.0).center(34.0, 34.0);
                if let Some(preview) = st.icon(&format!("preview:{path}")) {
                    ui.p.image_fit(&preview, image, 1.0);
                } else {
                    ui.picture(&h.icon, image);
                }
            } else {
                ui.picture(&h.icon, r.cut_left(30.0).center(28.0, 28.0));
            }
        } else {
            ui.picture(&h.icon, r.cut_left(30.0).center(28.0, 28.0));
        }
        r.cut_left(12.0);
        if compact {
            // Let the title keep the full line. The kind moves to the
            // subtitle for apps; file paths remain visible and in the tooltip.
            ui.text(&h.title, rect(r.x, r.y + 5.0, r.w, 20.0), 13.5, 600, c.text);
            let sub = if h.sub.is_empty() { h.kind } else { &h.sub };
            if !h.sub.is_empty() {
                let w = ui.p.measure(h.kind, 11.5, 400) + 8.0;
                if r.w - w >= 180.0 {
                    let kind = r.cut_right(w);
                    ui.right(h.kind, rect(kind.x, r.y + 24.0, kind.w, 17.0), 11.5, 400, c.faint);
                }
            }
            ui.text(sub, rect(r.x, r.y + 24.0, r.w, 17.0), 11.5, 400, c.dim);
        } else {
            let w = (ui.p.measure(h.kind, 11.5, 400) + 4.0).min((r.w - 80.0).max(0.0));
            if w >= 24.0 {
                ui.right(h.kind, r.cut_right(w), 11.5, 400, c.faint);
                r.cut_right(8.0);
            }
            if h.sub.is_empty() {
                ui.text(&h.title, r, 13.5, 600, c.text);
            } else {
                ui.text(&h.title, rect(r.x, r.y + 5.0, r.w, 20.0), 13.5, 600, c.text);
                ui.text(&h.sub, rect(r.x, r.y + 24.0, r.w, 17.0), 11.5, 400, c.dim);
            }
        }
    }
}

#[test]
fn duplicate_search_result_names_do_not_retarget_pressed_actions() {
    let hit = |id: &str| Hit { title: "Same title".into(), sub: String::new(), icon: IconRef::App(id.into()),
        act: Act::Launch(id.into()), identity: None, kind: "App", more: vec![], score: 10 };
    let a = hit("first-id");
    let b = hit("second-id");
    assert_ne!(result_action_label(&a, result_menu(&a).as_ref()), result_action_label(&b, result_menu(&b).as_ref()));
    let mut st = State::new(smooth_core::config::Config::default(), smooth_platform::util::system_look());
    st.browsing = true;
    st.results = vec![a, b];
    assert_eq!(menu_result_index(&st, &Menu::StartApp("second-id".into())), Some(1));
    st.results.swap(0, 1);
    assert_eq!(menu_result_index(&st, &Menu::StartApp("second-id".into())), Some(0));
    assert_eq!(menu_result_index(&st, &Menu::StartApp("vanished-id".into())), None);
}

#[test]
fn compact_search_changes_only_small_or_short_logical_desktops() {
    let ctx = |w, h| Ctx { apps: 0, monitor: 2, w, h };
    assert!(compact_search(ctx(440.0, 460.0)));
    assert!(compact_search(ctx(320.0, 720.0)));
    assert!(compact_search(ctx(950.0, 330.0)));
    assert!(!compact_search(ctx(960.0, 720.0)));
}

#[test]
#[ignore = "Windows native offscreen rendering; run alone"]
fn ui_polish_search_compact_keeps_launch_preview_and_complete_context_actions() -> windows::core::Result<()> {
    if crate::isolated_graphics_test(concat!(module_path!(), "::ui_polish_search_compact_keeps_launch_preview_and_complete_context_actions")) { return Ok(()); }
    use smooth_core::config::{Config, Lang};
    use smooth_core::removal::Remove;
    use smooth_platform::util::SystemLook;
    use windows::Win32::System::WinRT::*;
    unsafe { RoInitialize(RO_INIT_SINGLETHREADED)? };
    let _queue = unsafe { CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })? };
    let gfx = smooth_compose::Gfx::new()?;
    for language in [Lang::En, Lang::Ru, Lang::Pl] {
        smooth_core::i18n::set_language(language);
        let mut cfg = Config::default();
        cfg.bar.native_start_pins = false;
        cfg.bar.native_taskbar_pins = false;
        let mut st = State::new(cfg, SystemLook { dark: true, transparency: true, animations: false, h24: true, language });
        let app_id = "Mock.Package!Application";
        let file = r"C:\Preview\Long folder name\Selected image.png";
        st.apps = vec![smooth_platform::apps::App {
            id: app_id.into(), name: "Mock application with a long name".into(),
            target: r"C:\Preview\Mock.exe".into(), remove: Remove::Package("Mock.Package".into()),
            ..Default::default()
        }];
        st.drafts.insert(Field::Search, smooth_core::edit::TextBox::new("mock"));
        st.results = vec![
            Hit { title: st.apps[0].name.clone(), sub: String::new(), icon: IconRef::App(app_id.into()), act: Act::Launch(app_id.into()), identity: Some(crate::search_identity::Target::app(&st.apps[0])), kind: tr("App"), more: vec![], score: 100 },
            crate::search::file_hit(&smooth_platform::files::Hit { name: "Selected image.png".into(), path: file.into(), folder: false }),
        ];
        for i in 0..9 {
            st.results.push(Hit { title: format!("Mock web result {i}"), sub: "Long mock subtext".into(), icon: IconRef::Glyph(g::GLOBE),
                act: Act::Url("https://example.invalid".into()), identity: crate::search_identity::Target::plain(&Act::Url("https://example.invalid".into())), kind: tr("Web"), more: vec![], score: 20 });
        }
        st.selected = 1;
        for (w, h) in [(960.0, 720.0), (960.0, 570.0), (950.0, 330.0), (440.0, 460.0), (320.0, 400.0)] {
            let ctx = Ctx { apps: 0, monitor: 2, w, h };
            let (pw, ph) = size(&st, ctx);
            let compact = compact_search(ctx);
            st.wanted.borrow_mut().clear();
            gfx.offscreen(pw as u32, ph as u32, 1.0, |p| {
                let mut ui = Ui::new(p, &st, ctx);
                draw(&mut ui);
                assert_eq!(ui.out.spots.iter().filter(|s| matches!(s.act, Act::Rank(_)) && s.tip.is_some()).count(), 3);
                assert_eq!(ui.out.spots.iter().filter(|s| matches!(s.act, Act::Folder(_))).count(), 1);
                assert!(ui.out.spots.iter().all(|s| s.r.w > 0.0 && s.r.h > 0.0 && s.r.x >= 0.0 && s.r.y >= 0.0 && s.r.right() <= pw + 0.1 && s.r.bottom() <= ph + 0.1));
                let (area, total) = ui.out.body.expect("search list");
                assert_eq!(total, st.results.len() as f32 * ROW);
                assert!(area.w > 0.0 && area.h > 0.0);
                if compact { assert!(area.w >= pw - 2.0 * PAD - 0.1); }
                else { assert!(area.w < pw * 0.65); }
                assert_eq!(ui.out.spots.iter().any(|s| crate::search_identity::invocation(&s.act).is_some_and(|a| a.is_primary() && a.index_hint() == 1)), !compact);
                use crate::search_identity::{selected_arrow_control,ArrowResultControl};
                let card=ui.out.spots.iter().filter_map(|s|selected_arrow_control(&st,&s.act,s.role))
                    .any(|k|k==ArrowResultControl::Primary);
                assert_eq!(card,!compact);
                p.inner(rect(0.0, 0.0, area.w, total), |p| {
                    let mut ui = Ui::new(p, &st, ctx);
                    body(&mut ui);
                    let result: Vec<_> = ui.out.spots.iter().filter(|s| crate::search_identity::invocation(&s.act).is_some_and(|a| a.is_primary())).collect();
                    assert_eq!(result.len(), st.results.len());
                    assert_eq!(result.iter().filter(|s| s.role == Role::Radio(true)).count(), 1);
                    assert!(result[1].tip.as_ref().unwrap().contains(r"C:\Preview\Long folder name"));
                    let resolved = |act: &Act| crate::search_identity::invocation(act).and_then(|a| crate::search_identity::resolve(&st, a)).map(|(_, act)| act);
                    assert!(matches!(resolved(&result[0].alt), Some(Act::Open(What::Menu(Menu::StartApp(id)))) if id == app_id));
                    assert!(matches!(resolved(&result[1].alt), Some(Act::Open(What::Menu(Menu::File(path)))) if path == file));
                    let menus: Vec<_> = ui.out.spots.iter().filter(|s| crate::search_identity::invocation(&s.act).is_some_and(|a| a.is_context())).collect();
                    assert_eq!(menus.len(), if compact || h - 24.0 < 580.0 { 2 } else { 0 });
                    if !menus.is_empty() {
                        assert!(menus[0].label.contains(app_id));
                        assert!(menus[1].label.contains(file));
                        assert_eq!(selected_arrow_control(&st,&menus[0].act,menus[0].role),None);
                        assert_eq!(selected_arrow_control(&st,&menus[1].act,menus[1].role),Some(ArrowResultControl::Context));
                    }
                    for (i, spot) in ui.out.spots.iter().enumerate() {
                        let r = spot.r;
                        assert!(r.w > 0.0 && r.h > 0.0 && r.x >= 0.0 && r.y >= 0.0 && r.right() <= area.w - 8.0 + 0.1 && r.bottom() <= total + 0.1,
                            "{language:?} {w}x{h} {r:?}");
                        assert!(ui.out.spots[..i].iter().all(|s| s.r.right() <= r.x || s.r.x >= r.right() || s.r.bottom() <= r.y || s.r.y >= r.bottom()),
                            "overlapping result/menu hitboxes");
                    }
                    if compact {
                        assert!(st.wanted.borrow().iter().any(|k| k == &format!("preview:{file}")), "selected file preview not requested");
                    }
                });
            })?;
        }
        // The explicit more button reuses the exact existing menu types. Their
        // native hitboxes include every selected result action, not a partial list.
        for (i, menu) in [Menu::StartApp(app_id.into()), Menu::File(file.into())].into_iter().enumerate() {
            let actions = crate::search::actions(&st, &st.results[i]);
            let (w, h) = super::menu::size(&st, &gfx.shared, Ctx { apps:0, monitor:2,w:440.,h:460. }, &menu);
            gfx.offscreen(w.ceil() as u32, h.ceil() as u32, 1.0, |p| {
                let mut ui = Ui::new(p, &st, Ctx { apps: 0, monitor: 2, w: 440.0, h: 460.0 });
                super::menu::draw(&mut ui, &menu);
                for (_, label, _) in &actions {
                    assert!(ui.out.spots.iter().any(|s| &s.label == label), "missing context action: {label}");
                }
                if i == 0 {
                    assert!(ui.out.spots.iter().any(|s| matches!(&s.act, Act::Admin(id) if id == app_id)));
                    assert!(ui.out.spots.iter().any(|s| matches!(&s.act, Act::Open(What::Menu(Menu::Uninstall(id))) if id == app_id)));
                } else {
                    assert!(ui.out.spots.iter().any(|s| matches!(&s.act, Act::Copy(path) if path == file)));
                    assert!(ui.out.spots.iter().any(|s| matches!(&s.act, Act::Reveal(path) if path == file)));
                }
            })?;
        }
    }
    smooth_core::i18n::set_language(Lang::En);
    Ok(())
}

#[test]
fn exact_all_apps_filter_never_changes_pins_folders_search_or_running_projection(){
    use smooth_core::{config::{Config,Lang},pins::{NativePin,StartLayout},tasks::Task};
    use smooth_platform::util::SystemLook;
    let mut cfg=Config::default();cfg.bar.all_apps=true;cfg.bar.folders_enabled=true;
    cfg.bar.start_pins=Some(vec!["a".into(),"b".into()]);cfg.bar.pins=Some(vec!["a".into()]);
    cfg.bar.start_local_hidden=vec!["explicit-native-unpin".into()];cfg.bar.dock_unpinned=vec!["explicit-dock-unpin".into()];
    cfg.bar.folders.insert("Keep folder".into(),vec!["a".into(),"b".into()]);cfg.bar.native_start_pins=true;
    let mut st=State::new(cfg,SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
    let fixture=|id:&str|smooth_platform::apps::App{id:id.into(),name:"Fixture duplicate name".into(),
        native:NativePin{id:id.into(),model:format!("fixture-model-{id}"),target:"fixture.exe".into(),arguments:id.into(),..Default::default()},..Default::default()};
    st.apps=vec![fixture("a"),fixture("b"),fixture("c")];
    st.native_start_view=Some(StartLayout{pins:vec!["a".into(),"b".into()],folders:st.cfg.bar.folders.clone()});
    st.tasks=vec![Task{id:"a".into(),windows:vec![923],pinned:true}];
    let bar=st.cfg.bar.clone();let pins=pinned(&st);let tiles_before=tiles(&st);let layout=st.start_layout();let effective=st.effective_pins();let tasks=st.tasks.clone();
    let listed_ids=|st:&State|listed(st).map(|app|app.id.clone()).collect::<Vec<_>>();
    assert_eq!(listed_ids(&st),["a","b","c"]);
    let hide=visibility_edit(&st,"a").unwrap();assert!(hide.hides());
    st.cfg.search.start_hidden_apps=apply_visibility_edit(&st,&hide).unwrap();
    assert_eq!(listed_ids(&st),["b","c"]);assert_eq!(pinned(&st),pins);assert_eq!(tiles(&st),tiles_before);
    assert_eq!(st.start_layout(),layout);assert_eq!(st.effective_pins(),effective);assert_eq!(st.tasks,tasks);assert_eq!(st.cfg.bar,bar);
    let hits=crate::search::results(&st,"Fixture duplicate name");assert!(hits.iter().any(|h|matches!(&h.act,Act::Launch(id) if id=="a")));
    assert!(apply_visibility_edit(&st,&hide).is_none());
    let show=visibility_edit(&st,"a").unwrap();assert!(!show.hides());assert_eq!(hidden_management(&st).len(),1);
    assert_ne!(crate::search_identity::activation_key(&Act::StartListVisibility(hide.clone()),None),crate::search_identity::activation_key(&Act::StartListVisibility(show.clone()),None));
    st.catalog_native_partial=true;assert_eq!(listed_ids(&st),["b","c"]);assert!(visibility_edit(&st,"a").is_none());assert!(hidden_management(&st).is_empty());
    st.catalog_native_partial=false;st.apps[0].native.arguments="replacement".into();assert_eq!(listed_ids(&st),["a","b","c"]);assert!(apply_visibility_edit(&st,&show).is_none());
    st.apps[0]=fixture("a");st.cfg.bar.all_apps=false;let (_,show)=hidden_management(&st).pop().unwrap();
    st.cfg.search.start_hidden_apps=apply_visibility_edit(&st,&show).unwrap();assert!(st.cfg.search.start_hidden_apps.is_empty());
    assert_eq!(st.start_layout(),layout);assert_eq!(st.effective_pins(),effective);assert_eq!(st.tasks,tasks);
}

#[test]
fn narrow_start_adapts_tile_and_recent_columns() {
    assert_eq!(pin_columns(smooth_core::config::StartSize::Normal,692.0 - 2.0 * PAD), 8);
    assert_eq!(pin_columns(smooth_core::config::StartSize::Normal,440.0 - 24.0 - 2.0 * PAD), 5);
    assert_eq!(pin_columns(smooth_core::config::StartSize::Normal,320.0 - 24.0 - 2.0 * PAD), 3);
    assert_eq!(recent_columns(380.0), 1);
    assert_eq!(recent_columns(656.0), 2);
}

#[test]
#[ignore = "requires Windows native offscreen rendering; run alone"]
fn ui_polish_start_responsive_tiles_and_footer_stay_reachable() -> windows::core::Result<()> {
    if crate::isolated_graphics_test(concat!(module_path!(), "::ui_polish_start_responsive_tiles_and_footer_stay_reachable")) { return Ok(()); }
    use smooth_core::config::{Config, Lang};
    use smooth_platform::util::SystemLook;
    use windows::Win32::System::WinRT::*;
    unsafe { RoInitialize(RO_INIT_SINGLETHREADED)? };
    let _queue = unsafe { CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })? };
    let gfx = smooth_compose::Gfx::new()?;
    for language in [Lang::En, Lang::Ru, Lang::Pl] {
        smooth_core::i18n::set_language(language);
        let mut cfg = Config::default();
        cfg.bar.native_start_pins = false;
        cfg.bar.start_pins = Some((0..30).map(|i| format!("demo-{i}")).collect());
        cfg.bar.all_apps = false;
        cfg.bar.folders_enabled = false;
        cfg.search.recent = true;
        let mut st = State::new(cfg, SystemLook { dark: true, transparency: true, animations: false, h24: true, language });
        st.apps = (0..30).map(|i| smooth_platform::apps::App { id: format!("demo-{i}"), name: format!("Long application name {i}"), ..Default::default() }).collect();
        st.user = "A long mock account name".into();
        st.recent = (0..3).map(|i| (format!("Document {i}"), format!("preview-file-{i}"))).collect();
        for (w,h) in [(960.0, 720.0), (440.0, 460.0), (320.0, 400.0)] {
            let ctx = Ctx { apps: 0, monitor: 2, w, h };
            let (pw, ph) = size(&st, ctx);
            gfx.offscreen(pw as u32, ph as u32, 1.0, |p| {
                let mut ui = Ui::new(p, &st, ctx);
                draw(&mut ui);
                let footer: Vec<_> = ui.out.spots.iter().filter(|s| matches!(&s.act, Act::Open(What::Menu(Menu::Power)) | Act::Session(Session::Lock) | Act::Url(_))).map(|s| s.r).collect();
                assert_eq!(footer.len(), 4, "{language:?} {w}x{h}");
                for (i,r) in footer.iter().enumerate() {
                    assert!(r.w > 0.0 && r.h > 0.0 && r.x >= 0.0 && r.y >= 0.0 && r.right() <= pw && r.bottom() <= ph);
                    assert!(footer.iter().take(i).all(|b| b.right() <= r.x || b.x >= r.right() || b.bottom() <= r.y || b.y >= r.bottom()));
                }
                let (area, total) = ui.out.body.expect("Start scroll body");
                let cols = pin_columns(st.cfg.search.start_size,area.w);
                let want = 30.0 + 30usize.div_ceil(cols) as f32 * TILE + 34.0 + 3usize.div_ceil(recent_columns(area.w)) as f32 * 48.0;
                assert_eq!(total, want);
                p.inner(rect(0.0, 0.0, area.w, total), |p| {
                    let mut ui = Ui::new(p, &st, ctx);
                    body(&mut ui);
                    let pins: Vec<_> = ui.out.spots.iter().filter(|s| matches!(&s.act, Act::Launch(_))).collect();
                    assert_eq!(pins.len(), 30, "{language:?} {w}x{h}");
                    for spot in pins {
                        let r = spot.r;
                        assert!(r.w >= 60.0 && r.h >= 70.0 && r.x >= 0.0 && r.right() <= area.w + 0.1 && r.bottom() <= total);
                    }
                });
            })?;
        }
    }
    smooth_core::i18n::set_language(Lang::En);
    Ok(())
}

#[test]
#[ignore = "requires Windows native offscreen rendering; run alone"]
fn ui_polish_start_categories_hide_independently_without_repinning() -> windows::core::Result<()> {
    if crate::isolated_graphics_test(concat!(module_path!(), "::ui_polish_start_categories_hide_independently_without_repinning")) { return Ok(()); }
    use smooth_core::config::{Config, Lang};
    use smooth_platform::util::SystemLook;
    use windows::Win32::System::WinRT::*;
    unsafe { RoInitialize(RO_INIT_SINGLETHREADED)? };
    let _queue = unsafe { CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })? };
    let gfx = smooth_compose::Gfx::new()?;
    let mut cfg = Config::default();
    cfg.bar.native_start_pins = false;
    cfg.bar.start_pins = Some(vec!["keep".into(), "folder-app".into()]);
    cfg.bar.start_local_hidden = vec!["removed".into()];
    cfg.bar.folders_enabled = true;
    cfg.bar.folders.insert("Tools".into(), vec!["folder-app".into()]);
    let mut st = State::new(cfg, SystemLook { dark: true, transparency: true, animations: false, h24: true, language: Lang::En });
    st.apps = ["keep", "folder-app", "catalog-only", "removed"].into_iter().map(|id| {
        smooth_platform::apps::App { id: id.into(), name: id.into(), ..Default::default() }
    }).collect();
    st.recent = vec![("Fixture document".into(), "fixture-document".into())];
    let expected = tiles(&st);
    assert_eq!(expected, [("keep".into(), false), ("Tools".into(), true)]);
    let ctx = Ctx { apps: 0, monitor: 0, w: 960.0, h: 720.0 };
    for (recent, all) in [(false, false), (true, false), (false, true), (true, true), (false, false)] {
        st.cfg.search.recent = recent;
        st.cfg.bar.all_apps = all;
        gfx.offscreen(720, 440, 1.0, |p| {
            let mut ui = Ui::new(p, &st, ctx);
            body(&mut ui);
            assert!(ui.out.spots.iter().any(|s| matches!(&s.act, Act::Launch(id) if id=="keep")));
            assert_eq!(ui.out.spots.iter().any(|s| matches!(&s.act, Act::Launch(id) if id=="catalog-only")), all);
            assert_eq!(ui.out.spots.iter().any(|s| matches!(&s.act, Act::Url(path) if path=="fixture-document")), recent);
        })?;
        assert_eq!(tiles(&st), expected);
        assert_eq!(st.cfg.bar.start_pins.as_deref().unwrap(), ["keep", "folder-app"]);
        assert_eq!(st.cfg.bar.start_local_hidden, ["removed"]);
        assert_eq!(st.cfg.bar.folders["Tools"], ["folder-app"]);
    }
    Ok(())
}

#[test]
fn pins_grow_to_five_rows() {
    let mut st = State::new(smooth_core::config::Config::default(), smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En });
    let ctx = Ctx { apps: 0, monitor: 0, w: 2400.0, h: 1200.0 };
    let mut height = |count| {
        st.cfg.bar.start_pins = Some((0..count).map(|i| i.to_string()).collect());
        size(&st, ctx).1
    };
    let three = height(24);
    assert_eq!(height(25), three + TILE);
    assert_eq!(height(33), three + 2.0 * TILE);
    assert_eq!(height(60), three + 2.0 * TILE);
    st.cfg.bar.folders.insert("Tools".into(), vec!["0".into(), "1".into()]);
    assert_eq!(tiles(&st).len(), 59);
    st.folder = Some("Tools".into());
    assert_eq!(tiles(&st).len(), 2);
}

#[test]
fn windows_avatar_is_opted_in_only_for_real_shell_and_custom_overrides_win() {
    let mut st = State::new(smooth_core::config::Config::default(), smooth_platform::util::SystemLook { dark: false, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En });
    assert_eq!(avatar_key(&st), None); // demo/offscreen rendering cannot load the account photo
    st.current_user_picture = true;
    assert_eq!(avatar_key(&st), Some(crate::icons::ACCOUNT));
    st.cfg.bar.account_photo = false;
    assert_eq!(avatar_key(&st), None); // initials
    st.cfg.bar.avatar = "C:\\Example\\avatar.png".into();
    assert_eq!(avatar_key(&st), Some(st.cfg.bar.avatar.as_str()));
    st.cfg.bar.avatar.clear();
    assert_eq!(avatar_key(&st), None);
}


#[test]
fn actual_start_tiles_keep_three_groups_and_both_independent_pin_sources() {
    use smooth_core::pins::{NativePin, NativeStart, ReadStatus};
    let ids: Vec<_> = (0..28).map(|n| format!("old{n}")).collect();
    let mut cfg = smooth_core::config::Config::default();
    cfg.bar.start_pins = Some(ids.clone());
    cfg.bar.pins = Some(vec!["customDock".into()]);
    cfg.bar.native_taskbar_pins = false;
    cfg.bar.folders = std::collections::BTreeMap::from([("Art".into(), ids[0..7].to_vec()), ("Tools".into(), ids[7..10].to_vec()), ("Games".into(), ids[10..12].to_vec())]);
    let mut st = State::new(cfg.clone(), smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En });
    let mut ordered = vec!["newFirst".to_string(), "newSecond".to_string()];
    ordered.extend(ids); ordered.extend(["newLast1".into(), "newLast2".into()]);
    st.apps = ordered.iter().chain(["catalogOnly".to_string()].iter()).map(|id| smooth_platform::apps::App { id: id.clone(), ..Default::default() }).collect();
    let native = |ids: &[String]| NativeStart { pins: ids.iter().map(|id| NativePin { id: id.clone(), ..Default::default() }).collect(), folders: None };
    st.accept_native_start(Some(native(&ordered)), ReadStatus::Read);
    st.accept_native_taskbar(vec![("NativeDock1".into(), "".into()), ("NativeDock2".into(), "".into())], ReadStatus::Read);
    assert_eq!(pinned(&st), ordered);
    let tile = tiles(&st);
    assert_eq!(tile[..5], [("newFirst".into(), false), ("newSecond".into(), false), ("Art".into(), true), ("Tools".into(), true), ("Games".into(), true)]);
    assert_eq!(tile.len(), 23);
    assert_eq!(tile[tile.len()-2..], [("newLast1".into(), false), ("newLast2".into(), false)]);
    st.folder = Some("Art".into()); assert_eq!(tiles(&st).len(), 7); st.folder = None;
    assert_eq!(st.effective_pins(), ["customDock"]);
    st.cfg.bar.native_taskbar_pins = true;
    assert_eq!(st.effective_pins(), ["NativeDock1", "NativeDock2"]);
    assert!(st.effective_pins().iter().all(|id| !ordered.contains(id)));
    assert!(!st.following_start_pin("old0"));
    let previous = st.start_layout();
    st.accept_native_start(None, ReadStatus::Unavailable);
    st.accept_native_taskbar(vec![], ReadStatus::Partial);
    assert_eq!(st.start_layout(), previous);
    assert_eq!(st.effective_pins(), ["NativeDock1", "NativeDock2"]);
    let mut changed = ordered.clone(); changed.retain(|x| x != "old1"); changed.swap(0,1);
    st.accept_native_start(Some(native(&changed)), ReadStatus::Read);
    assert_eq!(pinned(&st), changed);
    st.folder = Some("Art".into()); assert_eq!(tiles(&st).len(), 6); st.folder = None;
    st.accept_native_taskbar(vec![("NativeDock2".into(), "".into()), ("NativeDock3".into(), "".into())], ReadStatus::Read);
    assert_eq!(st.effective_pins(), ["NativeDock2", "NativeDock3"]);
    assert_eq!(st.cfg.bar.start_pins, cfg.bar.start_pins);
    assert_eq!(st.cfg.bar.folders, cfg.bar.folders);
    assert_eq!(st.cfg.bar.pins, cfg.bar.pins);
    st.cfg.bar.native_start_pins = false; st.cfg.bar.native_taskbar_pins = false;
    assert_eq!(pinned(&st), cfg.bar.start_pins.unwrap()); assert_eq!(st.effective_pins(), ["customDock"]);
    st.cfg.bar.follow_start_pins = true;
    assert_eq!(st.effective_pins()[0], "customDock"); assert_eq!(st.effective_pins().len(), 29);
}

#[test]
fn pin_to_start_action_updates_visible_tiles_and_menu_even_during_native_sync() {
    use smooth_core::pins::{NativePin, NativeStart, ReadStatus};
    let mut cfg = smooth_core::config::Config::default();
    cfg.bar.start_pins = Some(vec!["old".into()]);
    cfg.bar.pins = Some(vec!["dock".into()]);
    let mut st = State::new(cfg, smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En });
    st.apps = ["old", "clicked", "fromWindows", "dock", "unrelated"].iter().map(|id|
        smooth_platform::apps::App { id: (*id).into(), name: (*id).into(), ..Default::default() }).collect();
    let native = |ids: &[&str]| NativeStart { pins: ids.iter().map(|id| NativePin { id: (*id).into(), ..Default::default() }).collect(), folders: None };
    let click = |st: &mut State, id: &str| {
        let (_, _, act) = crate::search::start_pin_action(st, id);
        let Act::StartPin(id, on) = act else { panic!("missing actionable Start pin") };
        let mut cfg = st.cfg.clone();
        st.change_start_pin(&mut cfg, &id, on);
        cfg.repair();
        st.cfg = cfg;
        st.rebuild_native_start();
    };
    // Existing profile, native read still pending: a click must not disappear
    // when the first native snapshot arrives.
    click(&mut st, "clicked");
    assert!(tiles(&st).contains(&("clicked".into(), false)));
    st.accept_native_start(Some(native(&["fromWindows", "old"])), ReadStatus::Read);
    assert_eq!(pinned(&st), ["fromWindows", "old", "clicked"]);
    assert_eq!(st.effective_pins(), ["dock"]);
    assert!(!pinned(&st).contains(&"unrelated".into()));
    // Both sorted native re-pin and local alias/unpin are reflected immediately.
    st.accept_native_start(Some(native(&["clicked", "old", "fromWindows"])), ReadStatus::Read);
    assert_eq!(pinned(&st), ["clicked", "old", "fromWindows"]);
    click(&mut st, "clicked");
    assert_eq!(pinned(&st), ["old", "fromWindows"]);
    click(&mut st, "clicked");
    assert_eq!(pinned(&st), ["clicked", "old", "fromWindows"]);
    click(&mut st, "unrelated");
    assert_eq!(tiles(&st).last(), Some(&("unrelated".into(), false)));
    let before = st.start_layout();
    st.accept_native_start(None, ReadStatus::Unavailable);
    assert_eq!(st.start_layout(), before);
    let cfg = st.cfg.clone();
    assert_eq!(cfg.bar.start_local_added, ["clicked", "unrelated"]);
    let mut restarted = State::new(cfg, st.look);
    restarted.apps = st.apps.clone();
    restarted.accept_native_start(Some(native(&["clicked", "old", "fromWindows"])), ReadStatus::Read);
    assert_eq!(restarted.start_layout(), before);
    assert_eq!(restarted.effective_pins(), ["dock"]);
}

#[test]
fn initial_import_never_flashes_known_deleted_apps_and_exclusions_survive_failed_reads_restart_and_repin() {
    use smooth_core::{config::Config, pins::{NativePin, NativeStart, ReadStatus}};
    let cfg = Config::parse("[bar]\npin_policy_version=1\nstart_pins=['keep','folderOne','folderTwo']\nstart_local_hidden=['removed1','removed2','removed3']\npins=['dock']\n[bar.folders]\nTools=['folderOne','folderTwo']\n");
    let mut st = State::new(cfg, smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En });
    let native = |ids: &[&str]| NativeStart { pins: ids.iter().map(|id| NativePin { id: (*id).into(), ..Default::default() }).collect(), folders: None };
    let snapshot = native(&["removed1", "folderTwo", "imported", "folderOne", "keep", "removed2", "removed3"]);
    st.accept_native_start(Some(snapshot.clone()), ReadStatus::Read);
    assert!(st.reconciled_start_config().is_none(), "wait until launch identities have arrived");
    assert_eq!(pinned(&st), ["keep", "folderOne", "folderTwo"]);
    st.apps = ["removed1", "removed2", "removed3", "folderOne", "folderTwo", "keep", "imported", "future", "dock"].iter().map(|s| smooth_platform::apps::App { id: (*s).into(), name: (*s).into(), ..Default::default() }).collect();
    let prior=st.cfg.clone();
    st.catalog_partial=true;
    assert!(st.reconciled_start_config().is_none(),"partial app identities must not consume migration or rewrite history");
    st.rebuild_native_start();
    assert_eq!(st.cfg,prior);
    assert_eq!(pinned(&st),["keep","folderOne","folderTwo"]);
    st.catalog_partial=false;
    let apply = |st: &mut State| {
        if let Some(cfg) = st.reconciled_start_config() { st.cfg = cfg; st.rebuild_native_start(); }
    };
    apply(&mut st);
    assert_eq!(pinned(&st), ["folderTwo", "imported", "folderOne", "keep"]);
    assert_eq!(tiles(&st), [("Tools".into(), true), ("imported".into(), false), ("keep".into(), false)]);
    assert_eq!(st.cfg.bar.start_local_hidden.len(), 3);
    assert_eq!(st.effective_pins(), ["dock"]);
    st.accept_native_start(None, ReadStatus::Partial);
    apply(&mut st);
    assert_eq!(st.cfg.bar.start_local_hidden.len(), 3);
    let mut reopened = State::new(st.cfg.clone(), st.look);
    reopened.apps = st.apps.clone();
    reopened.accept_native_start(Some(snapshot), ReadStatus::Read);
    apply(&mut reopened);
    assert_eq!(pinned(&reopened), ["folderTwo", "imported", "folderOne", "keep"]);

    // Genuine native additions after the baseline appear in native order.
    reopened.accept_native_start(Some(native(&["future", "removed1", "folderTwo", "imported", "folderOne", "keep", "removed2", "removed3"])), ReadStatus::Read);
    apply(&mut reopened);
    assert_eq!(pinned(&reopened), ["future", "folderTwo", "imported", "folderOne", "keep"]);

    // Pin to Start from Smooth explicitly restores an excluded entry, instead of
    // promising a Windows metadata change.
    let (_, _, Act::StartPin(id, true)) = crate::search::start_pin_action(&reopened, "removed2") else { panic!("pin action missing") };
    let mut edited = reopened.cfg.clone();
    reopened.change_start_pin(&mut edited, &id, true);
    reopened.cfg = edited; reopened.rebuild_native_start();
    assert!(pinned(&reopened).contains(&"removed2".into()));
    assert!(!pinned(&reopened).contains(&"removed3".into()));
    assert_eq!(reopened.effective_pins(), ["dock"]);

    // Manual-mode removal of a local-only pin, after a saved complete native
    // observation proved it was absent, cannot suppress a genuine future Pin
    // made in Windows. Removal of a known native pin does keep its exclusion.
    let mut manual_cfg = reopened.cfg.clone();
    manual_cfg.bar.native_start_pins = false;
    manual_cfg.bar.start_pins = Some(vec!["localOnly".into(), "keep".into()]);
    let manual = State::new(manual_cfg.clone(), reopened.look);
    manual.change_start_pin(&mut manual_cfg, "localOnly", false);
    manual.change_start_pin(&mut manual_cfg, "keep", false);
    assert!(!manual_cfg.bar.start_local_hidden.contains(&"localOnly".into()));
    assert!(manual_cfg.bar.start_local_hidden.contains(&"keep".into()));
}

#[test]
fn explicit_smooth_repin_while_native_history_is_stale_survives_the_fresh_snapshot() {
    use smooth_core::{config::Config, pins::{NativePin, NativeStart, ReadStatus}};
    let native = |ids: &[&str]| NativeStart { pins: ids.iter().map(|id| NativePin { id: (*id).into(), ..Default::default() }).collect(), folders: None };
    let mut cfg = Config::default();
    cfg.bar.start_pins = Some(vec!["other".into()]);
    cfg.bar.pins = Some(vec!["dock".into()]);
    // In the previous Smooth run desired had been locally unpinned while it
    // was still a native Windows pin. The persisted native observation is stale.
    cfg.bar.start_native_seen = Some(native(&["desired", "other"]).observations(&[]));
    cfg.bar.start_local_hidden = vec!["desired".into()];
    let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En };
    let mut st = State::new(cfg.clone(), look);
    st.apps = ["desired", "other"].iter().map(|id| smooth_platform::apps::App { id: (*id).into(), name: (*id).into(), ..Default::default() }).collect();
    let (_, _, Act::StartPin(id, true)) = crate::search::start_pin_action(&st, "desired") else { panic!("local repin action missing") };
    st.change_start_pin(&mut cfg, &id, true);
    st.cfg = cfg;
    st.rebuild_native_start();
    assert_eq!(pinned(&st), ["desired", "other"], "cached order remains authoritative until fresh news");

    // The app was unpinned natively while Smooth was closed: seeing an
    // old positive ID must not erase this new deliberate Smooth pin.
    st.accept_native_start(Some(native(&["other"])), ReadStatus::Read);
    if let Some(updated) = st.reconciled_start_config() { st.cfg = updated; st.rebuild_native_start(); }
    assert_eq!(pinned(&st), ["other", "desired"]);
    assert!(st.cfg.bar.start_local_added.contains(&"desired".into()));

    // If it later becomes native again, exactly one tile is shown, in Windows order.
    st.accept_native_start(Some(native(&["desired", "other"])), ReadStatus::Read);
    if let Some(updated) = st.reconciled_start_config() { st.cfg = updated; st.rebuild_native_start(); }
    assert_eq!(pinned(&st), ["desired", "other"]);
    assert_eq!(st.effective_pins(), ["dock"]);
}

#[test]
fn explicit_smooth_pin_is_durable_even_with_a_last_complete_native_positive() {
    use smooth_core::{config::Config, pins::{NativePin, NativeStart, ReadStatus}};
    let native = |ids: &[&str]| NativeStart { pins: ids.iter().map(|id| NativePin { id: (*id).into(), ..Default::default() }).collect(), folders: None };
    let mut cfg = Config::default();
    cfg.bar.start_pins = Some(vec!["other".into()]);
    cfg.bar.pins = Some(vec!["dock".into()]);
    cfg.bar.start_local_hidden = vec!["desired".into()];
    let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En };
    let mut st = State::new(cfg, look);
    st.apps = ["desired", "other", "nativeOnly"].iter().map(|id| smooth_platform::apps::App { id: (*id).into(), name: (*id).into(), ..Default::default() }).collect();
    let apply = |st: &mut State| {
        if let Some(cfg) = st.reconciled_start_config() { st.cfg = cfg; st.rebuild_native_start(); }
    };
    let click = |st: &mut State, name: &str| {
        let (_, _, Act::StartPin(id, on)) = crate::search::start_pin_action(st, name) else { panic!("pin action missing") };
        let mut cfg = st.cfg.clone();
        st.change_start_pin(&mut cfg, &id, on);
        st.cfg = cfg; st.rebuild_native_start();
    };
    st.accept_native_start(Some(native(&["desired", "other", "nativeOnly"])), ReadStatus::Read);
    apply(&mut st);
    assert_eq!(pinned(&st), ["other", "nativeOnly"]);
    // Even the last completed read is allowed to be stale at the exact moment
    // of a user click. Smooth Pin is an explicit, independent local intent.
    click(&mut st, "desired");
    assert_eq!(pinned(&st), ["desired", "other", "nativeOnly"]);
    st.accept_native_start(Some(native(&["other"])), ReadStatus::Read);
    apply(&mut st);
    assert_eq!(pinned(&st), ["other", "desired"]);
    assert!(st.cfg.bar.start_local_added.contains(&"desired".into()));
    assert!(!pinned(&st).contains(&"nativeOnly".into()));
    // A genuine later native pin does not append a duplicate, and explicit
    // local unpin means the existing native entry is excluded again.
    st.accept_native_start(Some(native(&["desired", "other"])), ReadStatus::Read);
    apply(&mut st);
    assert_eq!(pinned(&st), ["desired", "other"]);
    click(&mut st, "desired");
    assert_eq!(pinned(&st), ["other"]);
    assert!(st.cfg.bar.start_local_added.is_empty());
    assert_eq!(st.effective_pins(), ["dock"]);
}

#[test]
fn aliased_local_addition_keeps_saved_slot_and_folder_without_stale_manual_duplicate() {
    use smooth_core::{config::Config, pins::{NativePin, NativeStart, ReadStatus}};
    let mut cfg = Config::default();
    cfg.bar.start_pins = Some(vec!["oldApp".into(), "other".into()]);
    cfg.bar.start_local_added = vec!["oldApp".into()];
    cfg.bar.folders.insert("Tools".into(), vec!["oldApp".into(), "other".into()]);
    let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En };
    let mut st = State::new(cfg, look);
    let native = |raw: &str| NativeStart { pins: vec![NativePin { id: raw.into(), target: r"C:\App.exe".into(), ..Default::default() }, NativePin { id: "other".into(), ..Default::default() }], folders: None };
    let catalogue = |id: &str| vec![smooth_platform::apps::App { id: id.into(), name: id.into(), target: r"C:\App.exe".into(), ..Default::default() }, smooth_platform::apps::App { id: "other".into(), ..Default::default() }];
    let apply = |st: &mut State| {
        if let Some(cfg) = st.reconciled_start_config() { st.cfg = cfg; st.rebuild_native_start(); }
    };
    st.apps = catalogue("oldApp");
    st.accept_native_start(Some(native(r"C:\Old.lnk")), ReadStatus::Read);
    apply(&mut st);
    st.apps = catalogue("newApp");
    st.accept_native_start(Some(native(r"C:\Renamed.lnk")), ReadStatus::Read);
    apply(&mut st);
    assert_eq!(pinned(&st), ["newApp", "other"]);
    assert_eq!(st.cfg.bar.start_pins.as_ref().unwrap(), &["newApp", "other"]);
    assert_eq!(st.cfg.bar.folders["Tools"], ["newApp", "other"]);
    assert_eq!(tiles(&st), [("Tools".into(), true)]);
    let mut manual = st.cfg.clone();
    manual.bar.native_start_pins = false;
    st.change_start_pin(&mut manual, "newApp", false);
    st.cfg = manual; st.rebuild_native_start();
    assert_eq!(pinned(&st), ["other"]);
    assert!(st.cfg.bar.start_local_added.is_empty());
}

#[test]
fn exact_raw_start_pin_edits_preserve_unrelated_folders_across_cold_and_live_reads() {
    use smooth_core::{config::Config, pins::{NativePin, NativeStart, ReadStatus}};
    let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En };
    let first = NativePin { id: "rawA".into(), target: r"C:\A.exe".into(), ..Default::default() };
    let other = NativePin { id: "rawB".into(), model: "rawA".into(), target: r"C:\B.exe".into(), ..Default::default() };
    let native = NativeStart { pins: vec![first, other.clone()], folders: None };
    let absent = NativeStart { pins: vec![other], folders: None };
    let catalogue = vec![
        smooth_platform::apps::App { id: "canonicalA".into(), target: r"C:\A.exe".into(), ..Default::default() },
        smooth_platform::apps::App { id: "canonicalB".into(), target: r"C:\B.exe".into(), ..Default::default() },
        smooth_platform::apps::App { id: "before".into(), ..Default::default() },
        smooth_platform::apps::App { id: "after".into(), ..Default::default() },
    ];
    let ids = |xs: &[&str]| xs.iter().map(|s| (*s).into()).collect::<Vec<String>>();
    let mut cfg = Config::default();
    cfg.bar.start_pins = Some(ids(&["before", "rawA", "canonicalB", "after"]));
    cfg.bar.start_local_added = cfg.bar.start_pins.clone().unwrap();
    cfg.bar.folders.insert("A group".into(), ids(&["before", "rawA"]));
    cfg.bar.folders.insert("B group".into(), ids(&["canonicalB"]));
    cfg.bar.pins = Some(ids(&["dock"]));
    cfg.bar.start_native_seen = Some(native.observations(&catalogue.iter().map(|app| app.pin_identity()).collect::<Vec<_>>()));
    let path = std::env::temp_dir().join(format!("smooth-start-exact-raw-{}.toml", std::process::id()));
    let roundtrip = |cfg: &Config| {
        cfg.save(&path).unwrap();
        let saved = Config::load(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        saved
    };
    let apply = |st: &mut State| {
        if let Some(cfg) = st.reconciled_start_config() { st.cfg = cfg; st.cfg.repair(); st.rebuild_native_start(); }
    };
    // Before Windows exports anything new, an actual cold cached tile can be
    // unpinned; its exact raw slot/folder membership must be removed too.
    let mut cold = State::new(roundtrip(&cfg), look);
    assert_eq!(pinned(&cold), ["canonicalA", "canonicalB", "before", "after"]);
    assert_eq!(cold.start_layout().folders["A group"], ["canonicalA", "before"]);
    let (_, _, Act::StartPin(id, false)) = crate::search::start_pin_action(&cold, "canonicalA") else { panic!("expected unpin on the cached tile") };
    let edit = crate::acts::start_pin_edit(&cold, &id, false);
    edit(&mut cold.cfg);
    cold.cfg.repair(); cold.rebuild_native_start();
    assert_eq!(cold.cfg.bar.start_pins.as_deref().unwrap(), ["before", "canonicalB", "after"]);
    assert_eq!(cold.cfg.bar.start_local_added, ["before", "canonicalB", "after"]);
    assert_eq!(cold.cfg.bar.folders["A group"], ["before"]);
    assert_eq!(cold.cfg.bar.folders["B group"], ["canonicalB"]);
    let mut restarted = State::new(roundtrip(&cold.cfg), look);
    restarted.apps = catalogue.clone();
    restarted.accept_native_start(None, ReadStatus::Partial);
    assert_eq!(pinned(&restarted), ["canonicalB", "before", "after"]);
    restarted.accept_native_start(Some(absent.clone()), ReadStatus::Read);
    apply(&mut restarted);
    assert_eq!(pinned(&restarted), ["canonicalB", "before", "after"]);
    assert!(restarted.cfg.bar.start_local_hidden.is_empty());
    assert_eq!(restarted.start_layout().folders["B group"], ["canonicalB"]);
    // A real subsequent Windows re-pin is new intent, not the old local slot.
    restarted.accept_native_start(Some(native.clone()), ReadStatus::Read);
    apply(&mut restarted);
    assert_eq!(pinned(&restarted), ["canonicalA", "canonicalB", "before", "after"]);
    assert_eq!(restarted.cfg.bar.start_pins.as_deref().unwrap(), ["before", "canonicalB", "after"]);

    // A profile retaining the explicit raw local pin migrates that exact
    // slot (not an unrelated group or the dock). This also works when first
    // fresh export after upgrade is already missing native A.
    for first_export in [native.clone(), absent.clone()] {
        let mut kept = State::new(roundtrip(&cfg), look);
        kept.apps = catalogue.clone();
        kept.accept_native_start(Some(first_export), ReadStatus::Read);
        apply(&mut kept);
        assert_eq!(kept.cfg.bar.start_pins.as_deref().unwrap(), ["before", "canonicalA", "canonicalB", "after"]);
        assert_eq!(kept.cfg.bar.start_local_added, ["before", "canonicalA", "canonicalB", "after"]);
        assert_eq!(kept.cfg.bar.folders["A group"], ["before", "canonicalA"]);
        assert_eq!(kept.cfg.bar.folders["B group"], ["canonicalB"]);
        assert_eq!(kept.effective_pins(), ["dock"]);
        kept.accept_native_start(Some(absent.clone()), ReadStatus::Read);
        apply(&mut kept);
        assert_eq!(pinned(&kept), ["canonicalB", "before", "canonicalA", "after"]);
        assert_eq!(kept.start_layout().folders["A group"], ["before", "canonicalA"]);
        let (_, _, Act::StartPin(id, false)) = crate::search::start_pin_action(&kept, "canonicalA") else { panic!("expected unpin on the still-local tile") };
        let edit = crate::acts::start_pin_edit(&kept, &id, false);
        edit(&mut kept.cfg);
        kept.cfg.repair(); kept.rebuild_native_start();
        assert_eq!(pinned(&kept), ["canonicalB", "before", "after"]);
        assert_eq!(kept.cfg.bar.folders["A group"], ["before"]);
        assert_eq!(kept.cfg.bar.folders["B group"], ["canonicalB"]);
    }
}

#[test]
fn native_only_raw_folder_membership_does_not_move_a_distinct_pin_or_create_local_addition() {
    use smooth_core::{config::Config, pins::{NativePin, NativeStart, ReadStatus}};
    let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En };
    let before = NativeStart { pins: vec![
        NativePin { id: "rawA".into(), target: r"C:\A.exe".into(), ..Default::default() },
        NativePin { id: "rawB".into(), model: "rawA".into(), target: r"C:\B.exe".into(), ..Default::default() },
    ], folders: None };
    let absent = NativeStart { pins: vec![before.pins[1].clone()], folders: None };
    let catalogue = vec![
        smooth_platform::apps::App { id: "canonicalA".into(), target: r"C:\A.exe".into(), ..Default::default() },
        smooth_platform::apps::App { id: "canonicalB".into(), target: r"C:\B.exe".into(), ..Default::default() },
    ];
    let mut cfg = Config::default();
    cfg.bar.start_pins = Some(vec!["rawA".into(), "canonicalB".into()]);
    cfg.bar.folders.insert("A group".into(), vec!["rawA".into()]);
    cfg.bar.folders.insert("B group".into(), vec!["canonicalB".into()]);
    cfg.bar.start_native_seen = Some(before.observations(&catalogue.iter().map(|app| app.pin_identity()).collect::<Vec<_>>()));
    for first_export in [before.clone(), absent.clone()] {
        let mut st = State::new(cfg.clone(), look);
        assert_eq!(tiles(&st), [("A group".into(), true), ("B group".into(), true)]);
        st.apps = catalogue.clone();
        let apply = |st: &mut State| {
            if let Some(cfg) = st.reconciled_start_config() { st.cfg = cfg; st.cfg.repair(); st.rebuild_native_start(); }
        };
        st.accept_native_start(Some(first_export), ReadStatus::Read);
        apply(&mut st);
        assert_eq!(st.cfg.bar.start_pins.as_deref().unwrap(), ["canonicalA", "canonicalB"]);
        assert_eq!(st.cfg.bar.folders["A group"], ["canonicalA"]);
        assert_eq!(st.cfg.bar.folders["B group"], ["canonicalB"]);
        assert!(st.cfg.bar.start_local_added.is_empty());
        st.accept_native_start(Some(absent.clone()), ReadStatus::Read);
        apply(&mut st);
        assert_eq!(pinned(&st), ["canonicalB"]);
        assert_eq!(tiles(&st), [("B group".into(), true)]);
        assert!(st.cfg.bar.start_local_added.is_empty());
        let mut restarted = State::new(st.cfg.clone(), look);
        assert_eq!(tiles(&restarted), [("B group".into(), true)]);
        restarted.apps = catalogue.clone();
        restarted.accept_native_start(Some(before.clone()), ReadStatus::Read);
        apply(&mut restarted);
        assert_eq!(tiles(&restarted), [("A group".into(), true), ("B group".into(), true)]);
        assert!(restarted.cfg.bar.start_local_added.is_empty());
    }
}

/// Optional on-host software test. Reads Windows 11's actual supported pinnedList export
/// and taskbar metadata; never activates a window or changes native pins/config. A caller can
/// supply a sanitized pin-only profile path; only aggregates are printed, no app IDs or settings.
#[test]
#[ignore = "requires an interactive Windows 11 (22000+) user's native pin metadata; read-only"]
fn windows_native_pin_snapshot_read_only() {
    use smooth_core::pins::{ReadStatus, resolve_native};
    use smooth_platform::apps;
    assert!(apps::start_pin_json_supported(), "this fixture explicitly requires the Windows 11 Start JSON reader");
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    let path = std::env::var_os("SMOOTH_QA_PIN_PROFILE");
    let original = path.as_ref().map(|p| std::fs::read(p).expect("read explicitly supplied QA profile"));
    let cfg = original.as_ref().map(|b| smooth_core::config::Config::parse(std::str::from_utf8(b).unwrap())).unwrap_or_default();
    let mut st = State::new(cfg.clone(), smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En });
    st.apps = apps::installed();
    let (source, read) = apps::start_pin_snapshot();
    assert_eq!(read, ReadStatus::Read);
    let source = source.expect("recognized native export");
    let catalog: Vec<_> = st.apps.iter().map(|a| a.pin_identity()).collect();
    let known = source.pins.iter().filter(|p| catalog.iter().any(|a| a.id == resolve_native(p, &catalog))).count();
    let count = source.pins.len();
    let exact_groups = source.folders.is_some();
    let resolved = source.resolved(&catalog);
    let old = cfg.bar.start_pins.as_deref().unwrap_or(&[]);
    let old_positions: Vec<_> = old.iter().filter_map(|id| resolved.iter().position(|(_, aliases)| aliases.iter().any(|a| a.eq_ignore_ascii_case(id)))).collect();
    let new_positions: Vec<_> = (0..resolved.len()).filter(|i| !old_positions.contains(i)).map(|i| i + 1).collect();
    let old_in_order = old_positions.windows(2).all(|p| p[0] < p[1]);
    st.accept_native_start(Some(source), read);
    assert!(st.cfg == cfg, "reading native metadata must not mutate the current config");
    if let Some(updated) = st.reconciled_start_config() { st.cfg = updated; st.rebuild_native_start(); }
    let (dock, status) = apps::taskbar_pin_snapshot();
    let dock_count = dock.len();
    st.accept_native_taskbar(dock, status);
    let layout = st.start_layout();
    let known_members: usize = layout.folders.values().map(Vec::len).sum();
    let saved_members: usize = cfg.bar.folders.values().map(Vec::len).sum();
    println!("native Start entries={count}, catalog exact={known}, rendered app pins={}, rendered tiles={}, groups={}, known local members={known_members}/{saved_members}, structured folder evidence={exact_groups}, native taskbar={} ({status:?}), effective dock={}", layout.pins.len(), tiles(&st).len(), layout.folders.len(), dock_count, st.effective_pins().len());
    if !old.is_empty() { println!("saved Start identities matched={}/{}, old order preserved={old_in_order}, new source slots (1-based)={new_positions:?}", old_positions.len(), old.len()); }
    assert_eq!(st.cfg.bar.pins, cfg.bar.pins);
    assert_eq!(st.cfg.bar.start_pins, cfg.bar.start_pins);
    assert_eq!(st.cfg.bar.folders, cfg.bar.folders);
    println!("legacy exclusions protected={}, source observation recorded={}", st.cfg.bar.start_local_hidden.len(), st.cfg.bar.start_native_seen.is_some());
    if let Ok(names) = std::env::var("SMOOTH_QA_EXPECT_EXCLUDED") {
        let expected: Vec<String> = serde_json::from_str(&names).expect("explicit expected display names");
        let raw = st.native_start.as_ref().unwrap().layout(&catalog, &cfg.bar.folders);
        for name in &expected {
            let candidate: Vec<_> = raw.pins.iter().filter(|id| st.app_name(id).eq_ignore_ascii_case(name)).collect();
            assert_eq!(candidate.len(), 1, "expected native item must be unambiguous");
            assert!(!layout.pins.contains(candidate[0]), "expected removed native entry reappeared");
        }
        println!("explicit expected exclusions verified={}", expected.len());
    }
    if let (Some(path), Some(before)) = (path, original) { assert!(std::fs::read(path).unwrap() == before, "QA profile changed"); }
}

#[test]
fn observed_windows_pins_survive_cold_restart_and_failed_export_without_reviving_exclusions() {
    use smooth_core::{config::Config, pins::{NativePin, NativeStart, ReadStatus}};
    let cfg = Config::parse("[bar]\npin_policy_version=1\nstart_pins=['keep','folderOne','folderTwo']\nstart_local_hidden=['removed']\npins=['dock']\n[bar.folders]\nTools=['folderOne','folderTwo']\n");
    let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En };
    let native = |ids: &[&str]| NativeStart {
        pins: ids.iter().map(|id| NativePin { id: (*id).into(), ..Default::default() }).collect(), folders: None
    };
    let app_list = ["removed", "folderOne", "folderTwo", "keep", "future", "localNew", "dock"].iter()
        .map(|id| smooth_platform::apps::App { id: (*id).into(), name: (*id).into(), ..Default::default() }).collect::<Vec<_>>();
    let apply = |st: &mut State| {
        if let Some(cfg) = st.reconciled_start_config() { st.cfg = cfg; st.rebuild_native_start(); }
    };
    let click = |st: &mut State, id: &str, expected_on: bool| {
        let (_, _, Act::StartPin(id, on)) = crate::search::start_pin_action(st, id) else { panic!("missing Start action") };
        assert_eq!(on, expected_on);
        let mut cfg = st.cfg.clone();
        st.change_start_pin(&mut cfg, &id, on);
        cfg.repair();
        st.cfg = cfg;
        st.rebuild_native_start();
    };
    let path = std::env::temp_dir().join(format!("smooth-start-cache-fixture-{}.toml", std::process::id()));
    let roundtrip = |cfg: &Config| {
        cfg.save(&path).unwrap();
        let result = Config::load(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        result
    };

    let mut st = State::new(cfg, look);
    st.apps = app_list.clone();
    st.accept_native_start(Some(native(&["removed", "folderTwo", "folderOne", "keep"])), ReadStatus::Read);
    apply(&mut st);
    st.accept_native_start(Some(native(&["future", "removed", "folderTwo", "folderOne", "keep"])), ReadStatus::Read);
    apply(&mut st);
    assert_eq!(pinned(&st), ["future", "folderTwo", "folderOne", "keep"]);
    assert_eq!(st.cfg.bar.start_pins.as_deref().unwrap(), ["keep", "folderOne", "folderTwo"]);
    let saved = roundtrip(&st.cfg);

    // Native-only pins observed after migration must not disappear while the
    // next process waits for a fresh export (or if that export fails).
    let mut reopened = State::new(saved, look);
    assert_eq!(pinned(&reopened), ["future", "folderTwo", "folderOne", "keep"]);
    assert_eq!(tiles(&reopened), [("future".into(), false), ("Tools".into(), true), ("keep".into(), false)]);
    assert!(reopened.uses_native_start());
    assert_ne!(reopened.native_start_status, ReadStatus::Read, "cache isn't a fresh read");
    reopened.apps = app_list.clone();
    reopened.accept_native_start(None, ReadStatus::Unavailable);
    assert_eq!(pinned(&reopened), ["future", "folderTwo", "folderOne", "keep"]);
    assert!(reopened.reconciled_start_config().is_none(), "failure cannot write history");
    reopened.accept_native_start(None, ReadStatus::Partial);
    assert_eq!(pinned(&reopened), ["future", "folderTwo", "folderOne", "keep"]);
    click(&mut reopened, "future", false);
    click(&mut reopened, "localNew", true);
    assert_eq!(pinned(&reopened), ["folderTwo", "folderOne", "keep", "localNew"]);
    assert_eq!(reopened.effective_pins(), ["dock"]);
    assert!(reopened.cfg.bar.start_local_hidden.contains(&"future".into()));
    let mut restarted = State::new(roundtrip(&reopened.cfg), look);
    assert_eq!(pinned(&restarted), ["folderTwo", "folderOne", "keep", "localNew"]);
    restarted.apps = app_list;
    restarted.accept_native_start(Some(native(&["future", "removed", "folderTwo", "folderOne", "keep"])), ReadStatus::Read);
    apply(&mut restarted);
    assert_eq!(pinned(&restarted), ["folderTwo", "folderOne", "keep", "localNew"]);
    click(&mut restarted, "future", true);
    assert_eq!(pinned(&restarted), ["future", "folderTwo", "folderOne", "keep", "localNew"]);
    assert!(!pinned(&restarted).contains(&"removed".into()));
    restarted.accept_native_start(Some(native(&["keep"])), ReadStatus::Read);
    apply(&mut restarted);
    assert_eq!(pinned(&restarted), ["keep", "localNew", "future"]);
    let mut manual = State::new(roundtrip(&restarted.cfg), look);
    let fallback = manual.cfg.bar.start_pins.clone().unwrap();
    manual.cfg.bar.native_start_pins = false;
    manual.rebuild_native_start();
    assert_eq!(pinned(&manual), fallback);
}

#[test]
fn v2_upgrade_restores_only_one_complete_native_import_and_protects_new_edits() {
    use smooth_core::{config::Config, pins::{NativePin, NativeStart, ReadStatus}};
    let native = |ids: &[&str]| NativeStart {
        pins: ids.iter().map(|id| NativePin { id: (*id).into(), ..Default::default() }).collect(), folders: None
    };
    let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En };
    let app_list = ["restore", "protectNew", "alreadyVisible", "folderOne", "folderTwo", "manualOnly", "later", "dock", "missingOther"].iter()
        .map(|id| smooth_platform::apps::App { id: (*id).into(), name: (*id).into(), ..Default::default() }).collect::<Vec<_>>();
    let path = std::env::temp_dir().join(format!("smooth-start-v2-restore-fixture-{}.toml", std::process::id()));
    let roundtrip = |cfg: &Config| {
        cfg.save(&path).unwrap();
        let result = Config::load(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        result
    };
    let click = |st: &mut State, name: &str, expected_on: bool| {
        let (_, _, Act::StartPin(id, on)) = crate::search::start_pin_action(st, name) else { panic!("missing Start action") };
        assert_eq!(on, expected_on);
        let mut cfg = st.cfg.clone();
        st.change_start_pin(&mut cfg, &id, on);
        cfg.repair();
        st.cfg = cfg;
        st.rebuild_native_start();
    };
    let former = native(&["restore", "protectNew", "alreadyVisible", "folderTwo", "folderOne"]);
    let mut old = Config::default();
    old.bar.pin_policy_version = 2;
    old.bar.start_pins = Some(vec!["folderOne".into(), "folderTwo".into(), "manualOnly".into()]);
    old.bar.folders.insert("Tools".into(), vec!["folderOne".into(), "folderTwo".into()]);
    old.bar.pins = Some(vec!["dock".into()]);
    old.bar.start_local_added = vec!["manualOnly".into()];
    old.bar.start_native_seen = Some(former.observations(&[]));
    old.bar.start_local_hidden = vec!["restore".into(), "protectNew".into(), "missingOther".into()];
    let mut st = State::new(roundtrip(&old), look);
    assert_eq!(st.cfg.bar.pin_policy_version, 3);
    assert_eq!(st.cfg.bar.start_restore_v2_once.as_deref().unwrap(), ["restore", "protectNew", "missingOther"]);
    assert_eq!(pinned(&st), ["alreadyVisible", "folderTwo", "folderOne", "manualOnly"]);
    // A failed/partial exporter, or a source without the catalogue, cannot
    // consume the pending list or restore hidden applications.
    st.accept_native_start(None, ReadStatus::Partial);
    assert!(st.reconciled_start_config().is_none());
    st.accept_native_start(None, ReadStatus::Unavailable);
    assert_eq!(pinned(&st), ["alreadyVisible", "folderTwo", "folderOne", "manualOnly"]);
    st.accept_native_start(Some(former.clone()), ReadStatus::Read);
    assert!(st.reconciled_start_config().is_none(), "wait for catalogue");
    assert_eq!(pinned(&st), ["alreadyVisible", "folderTwo", "folderOne", "manualOnly"]);
    // Deliberate new actions during the pending period cannot be undone by
    // the one-time restore, whether the app was an eligible hidden candidate
    // or visible in the earlier native cache.
    click(&mut st, "protectNew", true);
    click(&mut st, "protectNew", false);
    click(&mut st, "alreadyVisible", false);
    let fallback_after_edits = st.cfg.bar.start_pins.clone();
    let mut saved = roundtrip(&st.cfg);
    assert_eq!(saved.bar.start_restore_v2_once.as_deref().unwrap(), ["restore", "missingOther"]);
    saved.bar.native_start_pins = false;
    let mut manual = State::new(roundtrip(&saved), look);
    manual.apps = app_list.clone();
    let fresh = native(&["folderTwo", "restore", "protectNew", "alreadyVisible", "folderOne", "later"]);
    manual.accept_native_start(Some(fresh.clone()), ReadStatus::Read);
    assert!(manual.reconciled_start_config().is_none(), "manual mode doesn't migrate");
    assert_eq!(pinned(&manual), fallback_after_edits.clone().unwrap());
    assert!(manual.cfg.bar.start_restore_v2_once.is_some());
    manual.cfg.bar.native_start_pins = true;
    manual.rebuild_native_start();
    manual.cfg = manual.reconciled_start_config().unwrap();
    manual.rebuild_native_start();
    assert_eq!(pinned(&manual), ["folderTwo", "restore", "folderOne", "later", "manualOnly"]);
    assert_eq!(tiles(&manual), [("Tools".into(), true), ("restore".into(), false), ("later".into(), false), ("manualOnly".into(), false)]);
    assert_eq!(manual.cfg.bar.start_pins, fallback_after_edits);
    assert_eq!(manual.cfg.bar.folders, old.bar.folders);
    assert_eq!(manual.cfg.bar.start_local_added, old.bar.start_local_added);
    assert_eq!(manual.effective_pins(), ["dock"]);
    assert!(manual.cfg.bar.start_restore_v2_once.is_none());
    assert!(manual.cfg.bar.start_local_hidden.contains(&"missingOther".into()), "absent exclusion isn't restored");
    assert!(manual.cfg.bar.start_local_hidden.contains(&"protectNew".into()));
    assert!(manual.cfg.bar.start_local_hidden.contains(&"alreadyVisible".into()));
    click(&mut manual, "restore", false);
    let mut restarted = State::new(roundtrip(&manual.cfg), look);
    assert_eq!(pinned(&restarted), ["folderTwo", "folderOne", "later", "manualOnly"]);
    restarted.apps = app_list;
    restarted.accept_native_start(None, ReadStatus::Unavailable);
    assert_eq!(pinned(&restarted), ["folderTwo", "folderOne", "later", "manualOnly"]);
    restarted.accept_native_start(Some(fresh), ReadStatus::Read);
    assert!(restarted.reconciled_start_config().is_none(), "same complete read doesn't rearm migration");
    assert_eq!(pinned(&restarted), ["folderTwo", "folderOne", "later", "manualOnly"]);
    assert!(restarted.cfg.bar.start_restore_v2_once.is_none());
}

#[test]
fn cached_native_folder_evidence_survives_restart_and_only_complete_sources_replace_it() {
    use smooth_core::{config::Config, pins::{NativePin, NativeStart, ReadStatus}};
    let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En };
    let mut cfg = Config::default();
    cfg.bar.start_pins = Some(vec!["saved".into()]);
    cfg.bar.pins = Some(vec!["dock".into()]);
    cfg.bar.folders.insert("Local".into(), vec!["saved".into()]);
    let mut st = State::new(cfg, look);
    st.apps = ["canonical", "other", "saved"].iter().map(|id| smooth_platform::apps::App { id: (*id).into(), ..Default::default() }).collect();
    let source = NativeStart {
        pins: ["other", "canonical"].iter().map(|id| NativePin { id: (*id).into(), ..Default::default() }).collect(),
        folders: Some(std::collections::BTreeMap::from([("Native".into(), vec!["canonical".into(), "other".into()])])),
    };
    st.accept_native_start(Some(source.clone()), ReadStatus::Read);
    st.cfg = st.reconciled_start_config().unwrap();
    st.rebuild_native_start();
    assert_eq!(pinned(&st), ["other", "canonical"]);
    let mut cold = State::new(st.cfg.clone(), look);
    assert_eq!(tiles(&cold), [("Native".into(), true)]);
    assert!(!cold.local_start_folders());
    cold.accept_native_start(None, ReadStatus::Partial);
    assert_eq!(tiles(&cold), [("Native".into(), true)]);
    assert_eq!(cold.cfg.bar.start_native_folders_seen, source.folders);
    let empty = NativeStart { pins: Vec::new(), folders: None };
    cold.accept_native_start(Some(empty), ReadStatus::Read);
    assert_eq!(tiles(&cold), [("Native".into(), true)], "before catalogue cache is still earlier");
    cold.apps = st.apps.clone();
    cold.cfg = cold.reconciled_start_config().unwrap();
    cold.rebuild_native_start();
    assert!(pinned(&cold).is_empty());
    assert!(cold.cfg.bar.start_native_folders_seen.is_none());
    let next = State::new(cold.cfg, look);
    assert!(pinned(&next).is_empty(), "intentionally empty native cache is not missing history");
    assert_eq!(next.cfg.bar.start_pins.unwrap(), ["saved"]);
}

#[test]
fn v2_restore_cannot_undo_post_upgrade_unpin_of_renamed_launcher_before_export() {
    use smooth_core::{config::Config, pins::{NativePin, NativeStart, ReadStatus}};
    let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En };
    let launcher = |raw: &str| NativeStart {
        pins: vec![NativePin { id: raw.into(), target: r"C:\Example\same.exe".into(), arguments: "--same".into(), ..Default::default() }],
        folders: None,
    };
    let former = launcher("oldRaw");
    let fresh = launcher("newRaw");
    let old_app = [NativePin { id: "oldCanonical".into(), target: r"C:\Example\same.exe".into(), arguments: "--same".into(), ..Default::default() }];
    let mut cfg = Config::default();
    cfg.bar.start_pins = Some(Vec::new());
    cfg.bar.native_start_pins = false;
    cfg.bar.start_native_seen = Some(former.observations(&old_app));
    cfg.bar.start_local_hidden = vec!["oldRaw".into()];
    cfg.bar.start_restore_v2_once = Some(vec!["oldRaw".into()]);
    let mut st = State::new(cfg, look);
    // The new installed catalogue has a different canonical launcher identity
    // before Windows has exported its renamed native shortcut.
    st.apps = vec![smooth_platform::apps::App {
        id: "newCanonical".into(), name: "New name".into(), target: r"C:\Example\same.exe".into(),
        native: NativePin { arguments: "--same".into(), ..Default::default() }, ..Default::default()
    }];
    let act = |st: &mut State, on: bool| {
        let (_, _, Act::StartPin(id, action)) = crate::search::start_pin_action(st, "newCanonical") else { panic!("missing pin action") };
        assert_eq!(action,on);
        // Use the same config transaction closure as the production menu's
        // App::set call, including its repair step (not a direct State clone).
        let edit = crate::acts::start_pin_edit(st, &id, action);
        edit(&mut st.cfg);
        st.cfg.repair();
        st.rebuild_native_start();
    };
    act(&mut st,true);
    act(&mut st,false);
    assert!(pinned(&st).is_empty());
    // The new policy has not consumed the old, unrelated-by-name queue before
    // this action. Its later launch evidence must not override that new unpin.
    let path = std::env::temp_dir().join(format!("smooth-start-restore-rename-{}.toml", std::process::id()));
    st.cfg.save(&path).unwrap();
    let saved = Config::load(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let mut restarted = State::new(saved.clone(), look);
    restarted.apps = st.apps.clone();
    restarted.cfg.bar.native_start_pins = true;
    restarted.accept_native_start(Some(fresh), ReadStatus::Read);
    restarted.cfg = restarted.reconciled_start_config().unwrap();
    restarted.rebuild_native_start();
    assert!(pinned(&restarted).is_empty(), "late one-time restore revived a post-upgrade unpin");

    // The installed app can also be renamed a second time, or uninstalled
    // before the complete export. Only its unique exact launch evidence can
    // still connect the explicit edit to the stale native shortcut.
    let mut renamed_again = State::new(saved, look);
    renamed_again.apps = st.apps;
    renamed_again.apps[0].id = "finalCanonical".into();
    renamed_again.cfg.bar.native_start_pins = true;
    renamed_again.accept_native_start(Some(launcher("finalRaw")), ReadStatus::Read);
    renamed_again.cfg = renamed_again.reconciled_start_config().unwrap();
    renamed_again.rebuild_native_start();
    assert!(pinned(&renamed_again).is_empty(), "second catalogue identity churn revived prior unpin");
    assert!(renamed_again.cfg.bar.start_restore_v2_edits.is_empty());
}

#[test]
fn hidden_pending_uninstall_and_real_group_delete_commit_migration_intent() {
    use smooth_core::{config::Config, pins::{NativePin, NativeStart, ReadStatus}};
    let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En };
    let native = NativeStart { pins: ["hidden", "memberOne", "memberTwo"].iter().map(|id| NativePin { id: (*id).into(), ..Default::default() }).collect(), folders: None };
    let catalogue = ["hidden", "memberOne", "memberTwo"].iter().map(|id| smooth_platform::apps::App { id: (*id).into(), ..Default::default() }).collect::<Vec<_>>();
    let mut cfg = Config::default();
    cfg.bar.start_native_seen = Some(native.observations(&[]));
    cfg.bar.start_local_hidden = vec!["hidden".into()];
    cfg.bar.start_restore_v2_once = Some(vec!["hidden".into()]);
    let mut st = State::new(cfg, look);
    st.apps = catalogue.clone();
    let mut edited = st.cfg.clone();
    st.note_uninstalled_start(&mut edited, "hidden");
    assert!(edited.bar.start_pins.is_none(), "hidden search uninstall can't seed manual pins");
    assert!(edited.bar.start_restore_v2_once.as_ref().unwrap().is_empty());
    assert_eq!(edited.bar.start_restore_v2_edits[0].key, "hidden");
    assert!(!edited.bar.start_restore_v2_edits[0].on);
    st.cfg = edited;
    st.cfg.bar.start_pins = Some(vec!["memberOne".into(), "memberTwo".into()]);
    st.cfg.bar.folders.insert("Tools".into(), vec!["memberOne".into(), "memberTwo".into()]);
    st.cfg.bar.pins = Some(vec!["dock".into()]);
    st.rebuild_native_start();
    let delete_group = crate::acts::remove_start_group_edit(&st, "Tools");
    delete_group(&mut st.cfg);
    st.cfg.repair();
    assert!(st.cfg.bar.folders.is_empty());
    assert_eq!(st.cfg.bar.start_restore_v2_edits.len(), 3);
    assert!(st.cfg.bar.start_restore_v2_edits.iter().all(|edit| !edit.on));
    let mut restarted = State::new(st.cfg, look);
    restarted.apps = catalogue;
    restarted.accept_native_start(Some(native), ReadStatus::Read);
    restarted.cfg = restarted.reconciled_start_config().unwrap();
    restarted.rebuild_native_start();
    assert!(pinned(&restarted).is_empty());
    assert_eq!(restarted.effective_pins(), ["dock"]);
    assert!(restarted.cfg.bar.start_restore_v2_once.is_none());
    assert!(restarted.cfg.bar.start_restore_v2_edits.is_empty());
}

#[test]
#[ignore = "requires isolated Windows offscreen Start rendering; never opens a folder"]
fn start_folder_shortcuts_are_explicit_and_keep_pin_geometry_and_power_controls() -> windows::core::Result<()> {
    if crate::isolated_graphics_test(concat!(module_path!(), "::start_folder_shortcuts_are_explicit_and_keep_pin_geometry_and_power_controls")) { return Ok(()); }
    use smooth_core::config::{Config,Lang};
    use smooth_platform::{apps::StartFolder,util::SystemLook};
    use windows::Win32::System::WinRT::*;
    unsafe {RoInitialize(RO_INIT_SINGLETHREADED)?;}
    let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{
        dwSize:size_of::<DispatcherQueueOptions>() as u32,threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA,
    })?};
    let gfx=smooth_compose::Gfx::new()?;
    let mut cfg=Config::default();
    cfg.bar.native_start_pins=false;cfg.bar.start_pins=Some(vec!["fixture".into()]);
    let mut st=State::new(cfg,SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
    let pins=pinned(&st);
    for (w,scale) in [(692u32,1.0f32),(320,1.5),(220,2.0)]{
        let ctx=Ctx{apps:1,monitor:1,w:w as f32+24.0,h:650.0};
        let h=420u32;
        let mut old=None;
        let mut old_power=None;
        for enabled in [false,true]{
            st.cfg.search.start_folder_links=enabled;
            gfx.offscreen((w as f32*scale).ceil() as u32,(h as f32*scale).ceil() as u32,scale,|p|{
                let mut ui=Ui::new(p,&st,ctx);draw(&mut ui);
                let body=ui.out.body.expect("ordinary pinned Start geometry");
                let power=ui.out.spots.iter().find(|s|matches!(&s.act,Act::Open(What::Menu(Menu::Power)))).expect("power stays available").r;
                if !enabled{old=Some(body);old_power=Some(power);}
                assert_eq!(Some(body),old);
                if w>=400{assert_eq!(Some(power),old_power);}
                let mut found=Vec::new();
                for s in &ui.out.spots{
                    if let Act::OpenStartFolder(folder)=&s.act{
                        assert!(crate::ui::action_available(&st,&s.act));
                        assert!(s.r.w>0.0&&s.r.x>=0.0&&s.r.right()<=w as f32+1.0);
                        assert_eq!(s.role,Role::Button);
                        found.push(*folder);
                    }
                }
                let expected=if enabled{vec![StartFolder::Pictures,StartFolder::Downloads,StartFolder::Documents]}else{vec![]};
                assert_eq!(found,expected);
            })?;
        }
    }
    assert_eq!(pinned(&st),pins);
    st.browsing=true;assert!(!folder_links_visible(&st));st.browsing=false;
    st.folder=Some("Fixture folder".into());assert!(!folder_links_visible(&st));
    Ok(())
}

#[test]
#[ignore = "Windows native offscreen rendering; run alone"]
fn optional_start_geometry_keeps_every_old_action_and_safe_local_fallback()->windows::core::Result<()> {
    if crate::isolated_graphics_test(concat!(module_path!(), "::optional_start_geometry_keeps_every_old_action_and_safe_local_fallback")){return Ok(());}
    use smooth_core::config::{Config,Edge,Lang,StartAt,StartSize};
    use smooth_platform::util::SystemLook;
    use windows::Win32::System::WinRT::*;
    unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
    let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>() as u32,
        threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
    let gfx=smooth_compose::Gfx::new()?;
    let ids:Vec<_>=(0..60).map(|i|format!("fixture-{i}")).collect();
    let mut cfg=Config::default();cfg.bar.native_start_pins=false;cfg.bar.native_taskbar_pins=false;
    cfg.bar.start_pins=Some(ids.clone());cfg.bar.start_local_hidden=vec!["fixture-removed".into()];
    cfg.bar.folders_enabled=true;cfg.bar.folders.insert("Tools".into(),ids[..4].to_vec());
    cfg.search.recent=true;cfg.bar.all_apps=true;cfg.search.start_folder_links=true;
    let mut st=State::new(cfg,SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
    st.apps=ids.iter().cloned().chain(["catalog-only".into()]).map(|id|smooth_platform::apps::App{id:id.clone(),name:id,..Default::default()}).collect();
    st.recent=(0..6).map(|i|(format!("Document {i}"),format!("fixture-file-{i}"))).collect();
    st.config_save_pending=true; // includes the existing warning in every measured shape
    let old_bar=st.cfg.bar.clone();let old_tiles=tiles(&st);
    let mut original_actions:Option<Vec<String>>=None;
    for (language,view,scale) in [(Lang::En,(1600.,1200.),1.25),(Lang::Ru,(440.,460.),2.0)] {
        smooth_core::i18n::set_language(language);
        let ctx=Ctx{apps:1,monitor:9,w:view.0,h:view.1};
        let mut available=ctx;available.h-=crate::layout::strip(&st);
        st.cfg.search.start_size=StartSize::Normal;let original=size(&st,available);
        st.browsing=true;let search_size=size(&st,available);st.browsing=false;
        for mode in [StartSize::Normal,StartSize::Small,StartSize::Large] {
            st.cfg.search.start_size=mode;
            let shape=size(&st,available);
            if view.0<600.{assert_eq!(shape,original);}
            else {assert_eq!(shape.0,match mode{StartSize::Small=>420.,StartSize::Large=>800.,StartSize::Normal=>692.});}
            st.browsing=true;assert_eq!(size(&st,available),search_size);st.browsing=false;
            gfx.offscreen((shape.0*scale).round() as u32,(shape.1*scale).round() as u32,scale,|p|{
                let mut ui=Ui::new(p,&st,ctx);draw(&mut ui);
                let foot:Vec<_>=ui.out.spots.iter().filter(|s|matches!(&s.act,Act::Open(What::Menu(Menu::Power))|Act::Session(Session::Lock)|Act::Url(_)|Act::OpenStartFolder(_))).map(|s|s.r).collect();
                assert_eq!(foot.len(),7);
                for (i,r) in foot.iter().enumerate(){
                    assert!(r.w>0.0&&r.h>0.0&&r.x>=0.0&&r.y>=0.0&&r.right()<=shape.0+1.0&&r.bottom()<=shape.1+1.0);
                    assert!(foot.iter().take(i).all(|b|b.right()<=r.x||b.x>=r.right()||b.bottom()<=r.y||b.y>=r.bottom()));
                }
                let (area,total)=ui.out.body.expect("scrollable Start body");
                assert!(area.h>0.0&&total>area.h);
                p.inner(rect(0.,0.,area.w,total),|p|{
                    let mut ui=Ui::new(p,&st,ctx);body(&mut ui);
                    let mut exact=Vec::new();
                    for s in &ui.out.spots{
                        let key=match &s.act{Act::Launch(id)=>format!("app:{id}"),Act::Folder(Some(id))=>format!("folder:{id}"),Act::Url(path)=>format!("recent:{path}"),_=>continue};
                        assert!(s.r.w>0.0&&s.r.h>0.0&&s.r.x>=0.0&&s.r.y>=0.0&&s.r.right()<=area.w+0.1&&s.r.bottom()<=total+0.1);
                        exact.push(key);
                    }
                    assert_eq!(exact.len(),old_tiles.len()+st.recent.len()+st.apps.len());
                    assert!(exact.contains(&"folder:Tools".into()));assert!(exact.contains(&"app:catalog-only".into()));
                    if let Some(old)=&original_actions{assert_eq!(&exact,old);}else{original_actions=Some(exact);}
                });
            })?;
            // Placement is independent from size; verify actual current top
            // and bottom strip, absence of anchor and old default fallback.
            for edge in [Edge::Top,Edge::Bottom]{
                st.cfg.bar.edge=edge;
                let band=crate::layout::strip(&st);
                use smooth_core::start_geometry::DockSide;
                let side=if edge==Edge::Top{DockSide::Top}else{DockSide::Bottom};
                let anchor=rect(50.,if edge==Edge::Top{4.0}else{ctx.h-band+4.0},36.,32.);
                let old=crate::layout::start(&st,ctx,shape);
                for at in [StartAt::Legacy,StartAt::Pill,StartAt::Button,StartAt::Middle]{
                    st.cfg.search.start_at=at;
                    let placed=crate::layout::start_at(&st,ctx,shape,side,band,Some(anchor));
                    if at==StartAt::Legacy{assert_eq!(placed,old);}
                    else {assert!(placed.x>=8.0&&placed.right()<=ctx.w-8.0+0.1);
                        if edge==Edge::Top{assert!(placed.y>=band+10.0);}else{assert!(placed.bottom()<=ctx.h-band-10.0+0.1);}}
                }
                st.cfg.search.start_at=StartAt::Button;
                assert_eq!(crate::layout::start_at(&st,ctx,shape,side,band,None),old);
            }
        }
        st.cfg.bar.edge=old_bar.edge;
    }
    smooth_core::i18n::set_language(Lang::En);
    assert_eq!(st.cfg.bar,old_bar);assert_eq!(tiles(&st),old_tiles);assert_eq!(pinned(&st),ids);
    assert!(st.cfg.search.recent&&st.cfg.search.start_folder_links&&st.cfg.bar.all_apps);
    Ok(())
}
