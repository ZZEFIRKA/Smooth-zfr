use crate::{
    notebook::{task, Action as A, Mode, COLORS},
    state::{Act, Field},
    ui::*,
};
use smooth_core::{
    color::Color,
    date::{minutes, Date},
    i18n::tr,
    rect, Rect,
};
use Field::*;
fn act(a: A) -> Act {
    Act::Book(a)
}
fn edit(ui: &mut Ui, r: Rect, f: Field, hint: &str, size: f32) {
    let s = ui.spot(r, hint, 7., Act::Field(f));
    s.role = Role::Field;
    s.glow = None;
    ui.edit(r, f, hint, size);
}
fn prompt(ui: &mut Ui, a: Rect) {
    let c = ui.c;
    let mut r = a.center(440f32.min(a.w - 40.), 192.);
    ui.p.fill(r, 24., c.well);
    r = r.inset(20., 18.);
    ui.text(tr("Move note to .trash?"), r.cut_top(36.), 21., 600, c.text);
    ui.text(ui.st.draft(NoteTitle), r.cut_top(40.), 16., 400, c.dim);
    let mut row = r.cut_bottom(44.);
    ui.button(row.cut_right(130.), None, tr("Delete"), Kind::Primary, act(A::Confirm));
    ui.button(row.cut_right(110.), None, tr("Cancel"), Kind::Quiet, act(A::Cancel));
    ui.text(&ui.st.book.status, r, 13., 400, c.dim);
}
fn reminder(ui: &mut Ui, mut row: Rect) {
    use smooth_core::i18n::{month_year, weekday_short};
    let (st, c) = (ui.st, ui.c);
    let date = st.book.date.unwrap_or(st.today());
    let origin = row;
    ui.icon_button(row.cut_right(42.), g::CLOSE, tr("Cancel"), act(A::Cancel));
    ui.icon_button(row.cut_right(42.), g::CHECK, tr("Save"), act(A::Confirm));
    ui.field(row.cut_right(78.), NotePrompt, "12:00", None, 15.);
    row.cut_right(6.);
    ui.button(row, None, &date.key(), Kind::Normal, act(A::Calendar));
    let Some(month) = st.book.month else { return };
    let w = origin.w.min(302.);
    let mut a = rect(origin.x, origin.y - 244., w, 238.);
    ui.spot(ui.p.area(), tr("Close"), 0., act(A::Calendar)).glow = None;
    ui.p.fill(a, 16., c.raised);
    a = a.inset(8., 6.);
    let mut header = a.cut_top(36.);
    ui.icon_button(header.cut_left(36.), g::LEFT, tr("Earlier"), act(A::Month(-1)));
    ui.icon_button(header.cut_right(36.), g::RIGHT, tr("Later"), act(A::Month(1)));
    ui.center(&month_year(month), header, 15., 600, c.text);
    let first = Date::new(month.y, month.m, 1).week_start(st.cfg.general.week_starts_monday);
    let cell = a.w / 7.;
    for col in 0..7 {
        ui.center(weekday_short(first.add(col).weekday()).trim_end_matches('.'), rect(a.x + col as f32 * cell, a.y, cell, 21.), 12., 400, c.dim);
    }
    a.cut_top(21.);
    for i in 0..42 {
        let d = first.add(i);
        let r = rect(a.x + (i % 7) as f32 * cell, a.y + (i / 7) as f32 * 28., cell, 28.);
        if d == date {
            ui.p.fill(r.center(28., 28.), 14., c.accent);
        }
        ui.center(
            &d.d.to_string(),
            r,
            14.,
            500,
            if d == date {
                c.on_accent
            } else if d.m == month.m {
                c.text
            } else {
                c.dim
            },
        );
        ui.spot(r, &d.key(), 10., act(A::Day(d)));
    }
}
pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let b = &st.book;
    let area = ui.p.area();
    let (w, h) = (area.w, area.h);
    if b.mode == Mode::Delete {
        prompt(ui, area);
        return;
    }
    let (a, d) = b.columns(w);
    let x = a + 10.;
    let e = a + d + 18.;
    ui.text(tr("Notes"), rect(20., 12., a - 28., 36.), 19., 600, c.text);
    ui.field(rect(x, 12., d - 44., 36.), NoteSearch, tr("Search every note"), Some(g::SEARCH), 14.);
    let plus = rect(x + d - 37., 12., 36., 36.);
    ui.p.circle(plus.cx(), plus.cy(), 18., c.accent);
    ui.p.icon(g::ADD, plus, 16., c.on_accent);
    ui.spot(plus, tr("New note"), 21., act(A::New));
    let mut y = 57.;
    for (i, folder) in b.index.folders.iter().enumerate().skip(b.offsets[0]) {
        if y + 37. > h - if b.mode == Mode::Folder { 108. } else { 54. } {
            break;
        }
        let r = rect(14., y, a - 14., 35.);
        let name = if folder.is_empty() { tr("Notes") } else { folder };
        if *folder == b.folder {
            ui.p.fill(r, 14., c.raised);
        }
        let ink = b.prefs["Colors"][b.color_key(folder)].as_str().and_then(Color::parse).or_else(|| Color::parse(COLORS[i % COLORS.len()])).unwrap_or(c.accent);
        ui.p.icon(g::EDIT, rect(22., y, 24., 35.), 17., ink);
        ui.text(name, rect(56., y, a - 89., 35.), 14., 600, c.text);
        let n = b.index.notes.iter().filter(|n| n.folder == *folder).count();
        ui.right(&n.to_string(), rect(a - 37., y, 26., 35.), 13., 400, c.dim);
        ui.spot(r, name, 14., act(A::Folder(folder.clone())));
        y += 37.;
    }
    if b.mode == Mode::Folder {
        ui.field(rect(13., y, a - 14., 42.), NotePrompt, tr("Folder name"), None, 14.);
        ui.icon_button(rect(13., y + 44., 42., 42.), g::CHECK, tr("Save"), act(A::Confirm));
        ui.icon_button(rect(59., y + 44., 42., 42.), g::CLOSE, tr("Cancel"), act(A::Cancel));
        ui.text(&b.status, rect(14., y + 86., a - 16., 22.), 12., 400, c.dim);
    } else {
        ui.button(rect(13., y, a - 14., 40.), Some(g::ADD), tr("New notebook"), Kind::Quiet, act(A::NewFolder));
    }
    let mut y = 57.;
    for n in b.rows(st.draft(NoteSearch)).skip(b.offsets[1]) {
        if y + 48. > h - 12. {
            break;
        }
        let r = rect(x, y, d, 48.);
        let chosen = Some(&n.path) == b.active.as_ref();
        if chosen {
            ui.p.fill(r, 15., c.raised);
        }
        let title = if chosen { st.draft(NoteTitle) } else { &n.title };
        let first = if chosen { st.draft(NoteBody).lines().next().unwrap_or("") } else { &n.first };
        let day = Date::of(n.created);
        let time = if st.now - n.created < 60 {
            tr("Now").into()
        } else if day == st.today() {
            st.clock(minutes(n.created))
        } else if day == st.today().add(-1) {
            tr("Yesterday").into()
        } else {
            day.key()
        };
        let tw = ui.p.measure(&time, 12., 400).min(d * 0.45) + 4.;
        ui.right(&time, rect(x + d - tw - 12., y + 3., tw, 20.), 12., 400, c.dim);
        ui.text(title, rect(x + 13., y + 3., d - tw - 30., 20.), 14., 600, c.text);
        let (done, total) = if chosen { st.draft(NoteBody).lines().filter_map(task).fold((0, 0), |(d, n), (_, on)| (d + on as usize, n + 1)) } else { n.progress };
        if total > 0 {
            ui.p.ring(x + d - 53., y + 34., 6., 2.4, done as f32 / total as f32, c.good, c.track);
            ui.right(&format!("{done}/{total}"), rect(x + d - 45., y + 23., 35., 23.), 13., 600, c.text);
        }
        ui.text(crate::notebook::visible(first), rect(x + 13., y + 23., d - if total > 0 { 79. } else { 26. }, 22.), 13., 400, c.dim);
        ui.spot(r, title, 15., act(A::Pick(n.path.clone())));
        y += 51.;
    }
    let mut r = rect(e, 14., w - e - 14., h - 28.);
    ui.p.fill(r, 24., c.well);
    r = r.inset(14., 12.);
    if b.active.is_none() {
        ui.center(if b.status.is_empty() { tr("New note") } else { &b.status }, r, 16., 500, c.dim);
        ui.spot(r, tr("New note"), 18., act(A::New));
    } else {
        edit(ui, r.cut_top(36.), NoteTitle, tr("Title"), 21.);
        let mut tools = r.cut_bottom(44.);
        let bottom = tools;
        if b.mode != Mode::Reminder {
            if tools.w >= 390. {
                ui.button(tools.cut_left(128.), Some(g::TODO), tr("Checklist"), Kind::Normal, act(A::Check));
                tools.cut_left(6.);
                ui.button(tools.cut_left(150.), Some(g::BELL), tr("Remind me"), Kind::Normal, act(A::Reminder));
            } else {
                ui.icon_button(tools.cut_left(48.), g::TODO, tr("Checklist"), act(A::Check));
                ui.icon_button(tools.cut_left(48.), g::BELL, tr("Remind me"), act(A::Reminder));
            }
            ui.icon_button(tools.cut_left(48.), g::COPY, tr("Copy"), act(A::Copy));
            ui.icon_button(tools.cut_left(48.), g::DELETE, tr("Delete"), act(A::Delete));
        }
        if b.mode == Mode::Reminder || b.status.chars().count() > 13 || tools.w < 55. {
            let mut line = r.cut_bottom(25.);
            if b.modified && !b.status.is_empty() && b.status != tr("Saving…") {
                ui.button(line.cut_right(90.), None, tr("Reload"), Kind::Quiet, act(A::Reload));
            }
            ui.text(&b.status, line, 12., 400, c.dim);
        } else {
            ui.right(&b.status, tools, 12., 400, c.dim);
        }
        body(ui, r.inset(0., 6.));
        if b.mode == Mode::Reminder {
            reminder(ui, bottom);
        }
    }
    if let Some((x, y)) = b.menu {
        let mut menu = rect((x - 16.).clamp(8., (w - 264.).max(8.)), if y > 115. { y - 103. } else { y + 9. }, 256., 96.);
        ui.spot(area, tr("Close"), 0., act(A::CloseFormat)).glow = None;
        ui.p.fill(menu, 16., c.raised);
        ui.p.stroke(menu, 16., 1., c.text.alpha(0.15));
        menu = menu.inset(8., 8.);
        let mut top = menu.cut_top(40.);
        for (label, bits, width) in [(tr("Bold"), 1, 94.), (tr("Italic"), 2, 94.)] {
            let button = top.cut_left(width);
            ui.center(label, button, 14., if bits == 1 { 700 } else { 500 }, c.text);
            ui.spot(button, label, 10., act(A::Format(bits)));
        }
        ui.icon_button(top, g::CLOSE, tr("Clear formatting"), act(A::Format(0))).tip = Some(tr("Clear formatting").into());
        for (i, color) in COLORS.iter().enumerate() {
            let hit = menu.cut_left(40.);
            ui.p.circle(hit.cx(), hit.cy(), 10., Color::parse(color).unwrap_or(c.text));
            ui.spot(hit, &format!("{} {}", tr("Text colour"), color), 12., act(A::Format(((i + 1) * 4) as u8)));
        }
        return;
    }
    let bottom = st.cfg.bar.edge == smooth_core::config::Edge::Bottom;
    for (k, r) in [(0, rect(a, 12., 9., h - 24.)), (1, rect(x + d, 12., 8., h - 24.)), (2, rect(3., if bottom { 3. } else { h - 23. }, 18., 20.))] {
        ui.spot(r, tr("Resize"), 4., act(A::Grip(k))).glow = None;
    }
    for d in [0., 4.] {
        let y = if bottom { 10. } else { h - 10. };
        ui.p.segment((19. + d, y), (10., if bottom { 19. + d } else { h - 19. - d }), 1.4, c.faint);
    }
}
fn body(ui: &mut Ui, r: Rect) {
    let (st, c) = (ui.st, ui.c);
    let Some(t) = st.drafts.get(&NoteBody) else { return };
    let font = st.book.font();
    let line_h = font + 7.;
    let focus = st.field == Some(NoteBody);
    let shown = t.display_text();
    let caret = t.display_caret();
    let mut rows = Vec::new();
    let mut offset = 0;
    for line in shown.split('\n') {
        let check = task(line).map(|(at, on)| (offset + at, on));
        let mut rest = crate::notebook::visible(line);
        let start = offset + line.chars().count() - rest.chars().count();
        let mut pos = start;
        loop {
            let width = r.w - if check.is_some() { 28. } else { 4. };
            let mut end = rest.char_indices().nth(220).map_or(rest.len(), |(i, _)| i);
            if ui.p.measure(&rest[..end], font, 400) > width {
                let mut lo = 1;
                let mut hi = rest[..end].chars().count();
                while lo < hi {
                    let mid = (lo + hi + 1) / 2;
                    let p = rest.char_indices().nth(mid).map_or(end, |(i, _)| i);
                    if ui.p.measure(&rest[..p], font, 400) <= width {
                        lo = mid;
                    } else {
                        hi = mid - 1;
                    }
                }
                end = rest.char_indices().nth(lo).map_or(end, |(i, _)| i);
                if let Some(i) = rest[..end].rfind(' ').filter(|i| *i > end / 3) {
                    end = i + 1;
                }
            }
            let s = &rest[..end];
            let len = s.chars().count();
            rows.push((pos, s, len, if pos == start { check } else { None }));
            pos += len;
            rest = &rest[end..];
            if rest.is_empty() {
                break;
            }
        }
        offset = pos + 1;
    }
    let cap = (r.h / line_h).floor().max(1.) as usize;
    let cur = rows.partition_point(|row| row.0 <= caret).saturating_sub(1);
    let mut start = st.book.offsets[2].min(rows.len().saturating_sub(cap));
    if focus && st.book.follow {
        start = start.min(cur).max((cur + 1).saturating_sub(cap));
    }
    let hit = ui.spot(r, tr("Notes"), 0., Act::Field(NoteBody));
    hit.role = Role::Field;
    hit.glow = None;
    let (l, h) = t.selection();
    ui.out.edits.push((NoteBody, r, font));
    ui.out.note_top = start;
    for (index, &(pos, s, len, check)) in rows.iter().enumerate().skip(start).take(cap) {
        let mut row = rect(r.x, r.y + line_h * (index - start) as f32, r.w, line_h);
        if let Some((at, on)) = check {
            let box_r = row.cut_left(26.).center(19., 19.);
            ui.p.stroke(box_r, 5., 1.4, if on { c.good } else { c.dim });
            if on {
                ui.p.icon(g::CHECK, box_r, 13., c.good);
            }
            ui.spot(box_r, tr("Checklist"), 5., act(A::Toggle(at)));
        }
        let x = |p: usize| row.x + ui.p.measure(&s.chars().take(p.saturating_sub(pos)).collect::<String>(), font, 400);
        if focus && l < h && h > pos && l < pos + len {
            ui.p.fill(rect(x(l), row.y + 2., x(h) - x(l), line_h - 4.), 3., c.accent.alpha(0.35));
        }
        let marks = st.book.marks.get(pos..pos + len).unwrap_or_default();
        if marks.iter().all(|v| *v == 0) || t.composing() {
            ui.text(s, row, font, 400, c.text);
        } else {
            let palette = COLORS.map(|v| Color::parse(v).unwrap_or(c.text));
            ui.p.styled_text(s, row, smooth_compose::TextStyle { size: font, weight: 400, align: smooth_compose::Align::Left, color: c.text, wrap: false }, marks, &palette);
        }
        if focus && index == cur {
            ui.out.caret = Some(rect(x(caret), row.y + 2., 1.6, line_h - 4.));
        }
        ui.out.note_lines.push((row, pos, len));
    }
}
#[test]
#[ignore = "desktop composition"]
fn native_notebook_controls_and_multiline_hit_testing() -> windows::core::Result<()> {
    use windows::Win32::System::WinRT::*;
    unsafe {
        RoInitialize(RO_INIT_SINGLETHREADED)?;
    }
    let _queue = unsafe {
        CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })?
    };
    let gfx = smooth_compose::Gfx::new()?;
    let mut st =
        crate::state::State::new(Default::default(), smooth_platform::util::SystemLook { dark: true, transparency: true, animations: false, h24: true, language: smooth_core::config::Lang::Ru });
    crate::notebook::fixture(&mut st);
    st.field = Some(NoteBody);
    let ctx = Ctx { apps: 1, monitor: 1, w: 1400., h: 900. };
    for (w, h) in [(990, 610), (790, 360)] {
        let t = st.drafts.entry(NoteBody).or_default();
        t.set("Первая строка\n- [x] Сохранить\n- [ ] Проверить");
        st.book.zoom(2.);
        gfx.offscreen(w, h, 1., |p| {
            let mut ui = Ui::new(p, &st, ctx);
            draw(&mut ui);
            assert_eq!(ui.out.note_lines.len(), 3);
            assert!(ui.out.caret.is_some());
            for a in [A::New, A::Reminder, A::Check, A::Copy, A::Delete, A::Grip(0), A::Grip(1), A::Grip(2)] {
                let target = ui.out.spots.iter().find(|s| matches!(&s.act,Act::Book(k) if k==&a)).unwrap();
                if matches!(a, A::Check | A::Reminder | A::Copy | A::Delete) {
                    assert!(target.r.w >= 42. && target.r.h >= 42.);
                }
                let hit = ui.out.spots.iter().rev().find(|s| s.r.contains(target.r.cx(), target.r.cy())).unwrap();
                assert!(matches!(&hit.act,Act::Book(k) if k==&a), "{a:?}");
            }
            assert_eq!(ui.out.spots.iter().filter(|s| matches!(s.act, Act::Book(A::Toggle(_)))).count(), 2);
        })?;
    }
    Ok(())
}
