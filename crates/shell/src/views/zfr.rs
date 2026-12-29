use crate::{spotify::Command as C, state::Act, ui::*, zfr::Action as A};
use smooth_core::{i18n::tr, rect};
pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let ext = &st.extra;
    let s = &ext.music;
    let area = ui.p.area();
    let w = area.w;
    let h = area.h;
    let act = |cmd| s.rendered_command(cmd, false).map_or(Act::None, |cmd| Act::Extra(A::Spotify(cmd, s.provider)));
    let linked = crate::spotify_web::connection().is_some();
    ui.text("Spotify", rect(18., 8., 110., 36.), 20., 650, c.text);
    if !linked && s.volume.is_none() {
        ui.field(rect(123., 10., w - 286., 34.), crate::state::Field::SpotifyClient, "Spotify Client ID", None, 12.);
    }
    if let Some((source, level)) = s.volume.as_ref().filter(|_| linked || !s.web) {
        if crate::spotify::accepts(source) && crate::spotify::current_volume_proof(s) {
            ui.slider(rect(123., 10., w - 286., 34.), *level as f32 / 100., None, "Spotify", crate::state::Slide::Spotify(source.clone()));
        }
    }
    ui.button(rect(w - 153., 10., 136., 34.), None, if linked { tr("Disconnect") } else { tr("Connect") }, Kind::Normal, Act::Extra(A::Connect(!linked)));
    let split = w * 0.39;
    let n = (((h - 112.) / 39.) as usize).max(1);
    for (lib, rows, left, width, index) in [(true, &s.library, 12., split - 18., 0), (false, &s.tracks, split, w - split - 12., 1)] {
        let last = rows.len().saturating_sub(1) / n;
        let page = if lib { ext.library } else { ext.page }.min(last);
        let mut title = rect(left, 51., width, 32.);
        if last > 0 {
            if page < last {
                ui.icon_button(title.cut_right(32.), g::RIGHT, tr("Next"), Act::Extra(A::Page(lib, page + 1)));
            }
            if page > 0 {
                ui.icon_button(title.cut_right(32.), g::LEFT, tr("Previous"), Act::Extra(A::Page(lib, page - 1)));
            }
        }
        ui.text(if lib { tr("Library") } else { &s.heading }, title, 14., 600, c.dim);
        for (i, (name, detail)) in rows.iter().enumerate().skip(page * n).take(n) {
            let mut r = rect(left, 86. + (i % n) as f32 * 39., width, 38.);
            let cmd = if s.web {
                let Some(id) = s.ids.get(&(index, i)) else { continue };
                C::Select(index, i, id.clone())
            } else if lib {
                C::Browse(name.clone())
            } else {
                C::Pick(name.clone())
            };
            ui.spot(r, name, 10., act(cmd));
            r.cut_left(6.);
            if !detail.is_empty() {
                ui.text(name, r.cut_top(20.), 13., 600, c.text);
                ui.text(detail, r, 11., 400, c.dim);
            } else {
                ui.text(name, r, 13., 500, c.text);
            }
        }
    }
    ui.text(if ext.error.is_empty() { &s.status } else { &ext.error }, rect(16., h - 26., w - 32., 22.), 12., 400, c.dim);
}
