//! Alt+Tab: live pictures of every window, numbered, filtered by typing.
use crate::state::*;
use crate::ui::*;
use smooth_core::i18n::tr;
use smooth_core::rect;

const PAD: f32 = 16.0;
const HEAD: f32 = 32.0;

/// Seed keyboard navigation from the actual foreground, never the mouse position.
pub(crate) fn seed_switch(mut windows: Vec<isize>, foreground: isize, owner: isize, fallback: Option<isize>, back: bool) -> (Vec<isize>, usize) {
    let active = [Some(foreground), Some(owner), fallback].into_iter().flatten()
        .filter(|h| *h != 0)
        .find_map(|h| windows.iter().position(|w| *w == h));
    if let Some(i) = active {
        // Preserve the remaining Z order: a topmost tool window can be above the
        // user's actual active app and must not shift the first Tab selection.
        let h = windows.remove(i);
        windows.insert(0, h);
    }
    let len = windows.len();
    let selected = if len == 0 { 0 } else if back { len - 1 } else if active.is_some() { 1 % len } else { 0 };
    (windows, selected)
}

/// Find an actual window tile, ignoring action buttons and the filter field.
pub(crate) fn vertical_neighbor<'a>(windows: &[isize], selected: usize, spots: impl IntoIterator<Item = (&'a Act, smooth_core::Rect)>, dy: f32) -> Option<usize> {
    let tiles: Vec<_> = spots.into_iter().filter_map(|(act, r)| {
        let Act::Window(h) = act else { return None; };
        Some((windows.iter().position(|w| w == h)?, r))
    }).collect();
    let here = tiles.iter().find(|(index, _)| *index == selected)?.1;
    tiles.iter().filter(|(_, r)| (r.y - here.y) * dy > 1.0)
        .min_by(|a,b| {
            let distance = |r: &smooth_core::Rect| (r.y - here.y).abs() * 10.0 + (r.cx() - here.cx()).abs();
            distance(&a.1).total_cmp(&distance(&b.1))
        }).map(|(index, _)| *index)
}

/// Keep the selected window when closing a different preview.
pub(crate) fn remove_switch_window(windows: &mut Vec<isize>, selected: usize, removed: isize) -> usize {
    let previous = windows.get(selected).copied();
    windows.retain(|h| *h != removed);
    previous.and_then(|h| windows.iter().position(|w| *w == h))
        .unwrap_or_else(|| selected.min(windows.len().saturating_sub(1)))
}

/// Columns and tile size for `n` windows on this screen.
fn grid(n: usize, ctx: Ctx) -> (usize, f32, f32) {
    let n = n.max(1);
    let room = (ctx.w * 0.86 - 2.0 * PAD, ctx.h * 0.74 - 2.0 * PAD);
    let tile = |cols: usize| (room.0 / cols as f32).min(330.0).min((room.1 / n.div_ceil(cols) as f32 - HEAD) * 1.6);
    // As big as possible while everything fits. Several ways to do that: rather wide than tall, and full rows.
    let most = (1..=n.min(9)).map(tile).fold(0.0, f32::max);
    let shape = |cols: usize| {
        let rows = n.div_ceil(cols);
        let wide = cols as f32 * most / (rows as f32 * (most / 1.6 + HEAD));
        (wide / 2.2).ln().abs() + 0.3 * (cols * rows - n) as f32
    };
    let cols = (1..=n.min(9)).filter(|c| tile(*c) > most - 0.5).min_by(|a, b| shape(*a).total_cmp(&shape(*b))).unwrap_or(1);
    (cols, most, most / 1.6 + HEAD)
}

/// Column and row of the `i`th of `n` windows. A last row that is not full stands in the middle.
fn cell(i: usize, n: usize, cols: usize) -> (f32, f32) {
    let row = i / cols;
    let free = cols - (n - row * cols).min(cols);
    ((i % cols) as f32 + free as f32 / 2.0, row as f32)
}

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let n = st.switch.len();
    let filter = if st.draft(Field::Filter).is_empty() { 0.0 } else { 40.0 };
    if n == 0 {
        return (380.0, 130.0 + filter);
    }
    let (cols, w, h) = grid(n, ctx);
    ((cols as f32 * w + 2.0 * PAD).max(260.0), n.div_ceil(cols) as f32 * h + 2.0 * PAD + filter)
}

/// The stock grid may compute a zero-width tile when the number of window
/// titles cannot fit into genuinely keyboard-reduced height. Check the actual
/// glass, with filter space subtracted, before reusing the normal grid.
pub(crate) fn grid_fits(st:&State,ctx:Ctx,glass:smooth_core::Rect)->bool{
    let n=st.switch.len();let filter=if st.draft(Field::Filter).is_empty(){0.}else{40.};
    let area=glass.inset(PAD,PAD);
    if n==0{return area.w>=130.&&area.h>=90.+filter;}
    let(cols,w,h)=grid(n,ctx);
    w.is_finite()&&h.is_finite()&&w>=96.&&h>=66.
        &&cols as f32*w<=area.w+0.1&&n.div_ceil(cols)as f32*h+filter<=area.h+0.1
}
/// A compact preview of the already selected HWND, not a second selection
/// model. Alt+Tab, number, Left/Right and filter still traverse the complete
/// existing switch session; Up/Down in this mode traverses it sequentially.
/// Do not create a substitute selected handle if the state has no selection.
pub(crate) fn draw_compact(ui:&mut Ui){
    let(st,c)=(ui.st,ui.c);let mut area=ui.p.area().inset(12.,12.);
    if area.w<100.||area.h<24.{return;}
    let mut head=area.cut_top(24.);
    let selected=st.switch.get(st.switch_selected).copied();
    let count=if selected.is_some(){format!("{} / {}",st.switch_selected+1,st.switch.len())}else{format!("{}",st.switch.len())};
    ui.right(&count,head.cut_right(68.),12.,600,c.dim);
    ui.text(tr("Switch windows"),head,13.,600,c.text);
    if !st.draft(Field::Filter).is_empty()&&area.h>=68.{
        let mut f=area.cut_top(34.);area.cut_top(6.);
        ui.p.icon(g::SEARCH,f.cut_left(28.),14.,c.dim);ui.edit(f,Field::Filter,"",14.);
    }
    let Some(win)=selected.and_then(|h|st.wins.iter().find(|w|w.hwnd==h))else{
        if area.h>=22.{ui.center(if st.switch.is_empty(){tr("No windows")}else{tr("Switch windows")},area.cut_top(22.),12.,400,c.dim);}
        return;
    };
    area.cut_top(4.);
    if area.h<40.{return;}
    let r=area;
    let hit=ui.spot(r,&win.title,12.,Act::Window(win.hwnd));hit.role=Role::Radio(true);hit.glow=Some(12.);
    ui.out.ring=Some((r,12.));
    let id=st.owner.get(&win.hwnd).cloned().unwrap_or_default();
    let mut line=area.cut_top(34.).inset(6.,4.);
    if st.cfg.bar.switch_close{ui.icon_button(line.cut_right(26.).center(24.,24.),g::CLOSE,tr("Close"),Act::CloseWindow(win.hwnd));}
    ui.picture(&IconRef::App(id.clone()),line.cut_left(22.).center(18.,18.));line.cut_left(6.);
    ui.text(&win.title,line,12.5,600,c.text);
    let shot=area.inset(7.,6.);
    if shot.w>=20.&&shot.h>=20.{
        ui.p.fill(shot,10.,c.card);
        if win.minimized{let side=48.0_f32.min(shot.w).min(shot.h);ui.picture(&IconRef::App(id),shot.center(side,side));}
        ui.out.thumbs.push((win.hwnd,shot));
    }
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    if !st.draft(Field::Filter).is_empty() {
        let mut f = a.cut_top(34.0);
        a.cut_top(6.0);
        ui.p.icon(g::SEARCH, f.cut_left(28.0), 14.0, c.dim);
        ui.edit(f, Field::Filter, "", 14.0);
    }
    if st.switch.is_empty() {
        return ui.empty(a, g::WINDOW, tr("No windows"), if st.draft(Field::Filter).is_empty() { "" } else { tr("Nothing matches") });
    }
    let (cols, w, h) = grid(st.switch.len(), ui.ctx);
    let left = a.cx() - cols as f32 * w / 2.0;
    for (i, hwnd) in st.switch.iter().enumerate() {
        let Some(win) = st.wins.iter().find(|x| x.hwnd == *hwnd) else { continue };
        let id = st.owner.get(hwnd).cloned().unwrap_or_default();
        let (x, y) = cell(i, st.switch.len(), cols);
        let r = rect(left + x * w, a.y + y * h, w, h).inset(4.0, 4.0);
        let on = i == st.switch_selected;
        if on {
            ui.out.ring = Some((r, 16.0));
        }
        let s = ui.spot(r, &win.title, 16.0, Act::Window(*hwnd));
        s.role = Role::Radio(on);
        // A mouse hover gets its own ordinary highlight; keyboard selection is
        // represented by the separate ring, never changed by pointer position.
        s.glow = Some(16.0);
        let mut t = rect(r.x + 10.0, r.y + 5.0, r.w - 14.0, 22.0);
        ui.picture(&IconRef::App(id.clone()), t.cut_left(18.0).center(17.0, 17.0));
        t.cut_left(7.0);
        if ui.st.cfg.bar.switch_close {
            ui.icon_button(t.cut_right(24.0), g::CLOSE, tr("Close"), Act::CloseWindow(*hwnd));
        }
        if i < 9 {
            ui.center(&(i + 1).to_string(), t.cut_right(18.0), 11.0, 600, c.faint);
        }
        ui.text(&win.title, t, 12.0, if on { 600 } else { 400 }, if on { c.text } else { c.dim });
        let shot = rect(r.x + 7.0, r.y + 30.0, r.w - 14.0, r.h - 37.0);
        ui.p.fill(shot, 11.0, c.card);
        if win.minimized {
            // The window manager keeps the last picture of it, which covers this. One that was never open has none.
            ui.picture(&IconRef::App(id), shot.center(48.0, 48.0));
        }
        ui.out.thumbs.push((*hwnd, shot));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn switcher_begins_from_the_live_foreground_not_an_arbitrary_z_order_slot() {
        let seed = |foreground, owner, fallback, back| seed_switch(vec![10,20,30,40], foreground, owner, fallback, back);
        assert_eq!(seed(30,30,None,false), (vec![30,10,20,40], 1));
        assert_eq!(seed(99,20,None,true), (vec![20,10,30,40], 3), "owned dialog");
        assert_eq!(seed(99,99,None,false), (vec![10,20,30,40], 0), "desktop: no current app to skip");
        assert_eq!(seed(99,99,None,true), (vec![10,20,30,40], 3));
        assert_eq!(seed(99,99,Some(40),false), (vec![40,10,20,30], 1), "Smooth's own input: last external app");
        assert_eq!(seed_switch(vec![], 0,0,None,false), (vec![], 0));
        assert_eq!(seed_switch(vec![1], 1,1,None,false), (vec![1], 0));
    }
    #[test]
    fn vertical_navigation_uses_window_handles_not_interleaved_button_indices() {
        let windows = [10,20,30,40];
        let spots = [
            (Act::Field(Field::Filter), rect(0.,0.,100.,8.)),
            (Act::Window(10), rect(0.,10.,40.,35.)),
            (Act::CloseWindow(10), rect(30.,10.,9.,10.)),
            (Act::Window(20), rect(50.,10.,40.,35.)),
            (Act::CloseWindow(20), rect(80.,10.,9.,10.)),
            (Act::Window(30), rect(0.,50.,40.,35.)),
            (Act::CloseWindow(30), rect(30.,50.,9.,10.)),
            (Act::Window(40), rect(50.,50.,40.,35.)),
            (Act::CloseWindow(40), rect(80.,50.,9.,10.)),
        ];
        let find = |selected, dy| vertical_neighbor(&windows, selected, spots.iter().map(|(act,r)| (act,*r)), dy);
        assert_eq!(find(0,1.), Some(2));
        assert_eq!(find(1,1.), Some(3));
        assert_eq!(find(3,-1.), Some(1));
        assert_eq!(find(2,1.), None);
    }
    #[test]
    fn close_does_not_move_selection_to_an_unrelated_window() {
        let mut windows = vec![10,20,30,40];
        let selected = remove_switch_window(&mut windows, 2, 10);
        assert_eq!(windows[selected], 30);
        let selected = remove_switch_window(&mut windows, selected, 30);
        assert_eq!(windows[selected], 40);
        let selected = remove_switch_window(&mut windows, selected, 40);
        assert_eq!(windows[selected], 20);
        assert_eq!(remove_switch_window(&mut windows, selected, 20), 0);
    }
    #[test]
    #[ignore="Windows native offscreen rendering; run alone"]
    fn minimized_windows_have_a_picture_too() {
        if crate::isolated_graphics_test(concat!(module_path!(), "::minimized_windows_have_a_picture_too")) {return;}
        use windows::Win32::System::WinRT::*;
        // The compositor wants one on its thread.
        let queue = DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA };
        let _queue = unsafe { CreateDispatcherQueueController(queue) }.unwrap();
        let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language:smooth_core::config::Lang::En };
        let mut st = State::new(Default::default(), look);
        for (hwnd, minimized) in [(1, false), (2, true)] {
            st.wins.push(smooth_platform::wins::Win { hwnd, title: "Files".into(), aumid: String::new(), exe: String::new(), pid: 1, minimized, extent:(1280,720), monitor: 0 });
            st.switch.push(hwnd);
        }
        let ctx = Ctx { apps: 0, monitor: 0, w: 1920.0, h: 1080.0 };
        let (w, h) = size(&st, ctx);
        let mut shown = vec![];
        let gfx = smooth_compose::Gfx::new().unwrap();
        gfx.offscreen(w.ceil() as u32, h.ceil() as u32, 1.0, |p| {
            p.inner(rect(0.0, 0.0, w, h), |p| {
                let mut ui = Ui::new(p, &st, ctx);
                draw(&mut ui);
                shown = ui.out.thumbs.iter().map(|t| t.0).collect();
            })
        })
        .unwrap();
        assert_eq!(shown, [1, 2]);
    }

    #[test]
    fn any_number_of_windows_fits_the_screen() {
        for (w, h) in [(1920.0, 1080.0), (1366.0, 768.0), (1080.0, 1920.0), (2560.0, 1440.0)] {
            let ctx = Ctx { apps: 0, monitor: 0, w, h };
            for n in 1..60 {
                let (cols, tw, th) = grid(n, ctx);
                assert!(cols as f32 * tw + 2.0 * PAD <= w && n.div_ceil(cols) as f32 * th + 2.0 * PAD <= h * 0.8, "{n} on {w}x{h}");
                assert!(tw > 40.0, "{n} on {w}x{h}: {tw}");
            }
        }
    }

    #[test]
    fn mandatory_titles_can_exceed_a_keyboard_reduced_grid(){
        let ctx=Ctx{apps:7,monitor:9,w:940.,h:240.};
        assert_eq!(grid(45,ctx).1,0.,"the normal thumbnail-only grid has no viable card");
        let full=Ctx{h:864.,..ctx};assert!(grid(45,full).1>0.);
    }
    #[test]
    fn a_short_last_row_stands_in_the_middle() {
        let cells = |n, cols| (0..n).map(|i| cell(i, n, cols)).collect::<Vec<_>>();
        assert_eq!(cells(5, 3), [(0.0, 0.0), (1.0, 0.0), (2.0, 0.0), (0.5, 1.0), (1.5, 1.0)]);
        assert_eq!(cells(4, 2), [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)]);
        assert_eq!(cells(1, 1), [(0.0, 0.0)]);
        assert_eq!(cells(4, 3)[3], (1.0, 1.0));
    }

    #[test]
    fn wide_rather_than_tall() {
        let ctx = Ctx { apps: 10, monitor: 1, w: 1920.0, h: 1080.0 };
        let cols = |n| grid(n, ctx).0;
        assert_eq!((cols(1), cols(2), cols(3), cols(4)), (1, 2, 3, 2));
        assert_eq!((cols(5), cols(6), cols(7), cols(8), cols(9)), (3, 3, 4, 4, 3));
    }
}
