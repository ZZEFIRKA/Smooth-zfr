//! Axis geometry based on Dot’s vertical review model.
use crate::{
    Rect,
    config::{Island, IslandAnchor},
    layout::{self, Item},
    rect,
};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Side {
    Top,
    Bottom,
    Left,
    Right,
}
impl Side {
    pub fn vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
    pub fn far(self) -> bool {
        matches!(self, Self::Bottom | Self::Right)
    }
    pub fn turn(self, (x, y): (f32, f32)) -> (f32, f32) {
        if self.vertical() { (y, x) } else { (x, y) }
    }
    /// Pointer coordinate parallel to the *effective* mounted edge.
    pub fn along(self, point: (f32, f32)) -> f32 { self.turn(point).0 }
    /// A revealed side dock must remain usable across its whole admitted band.
    /// Keep the historical 80-DIP horizontal rule exactly as it was.
    pub fn reveal_near(self, depth_px: i32, band_depth: f32, scale: f32) -> bool {
        let within = if self.vertical() { (band_depth + 12.0).max(80.0) } else { 80.0 };
        (depth_px as f32) < within * scale
    }
    pub fn inward(self, by: f32) -> (f32, f32) {
        self.turn((0.0, if self.far() { -by } else { by }))
    }
    pub fn pivot(self) -> (f32, f32) {
        self.turn((0.5, if self.far() { 1.0 } else { 0.0 }))
    }
}
/// Project a proved extra screen-edge hit onto the island midpoint along
/// the cross axis; keep the exact row/column along the mounted edge.
pub fn edge_local(r:Rect,x:f32,y:f32,vertical:bool)->(f32,f32){
    if vertical{(r.w/2.,y-r.y)}else{(x-r.x,r.h/2.)}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seat {
    pub at: f32,
    pub len: f32,
    pub off: f32,
    pub deep: f32,
}
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    side: Side,
    w: f32,
    h: f32,
}
fn positive(x: f32) -> bool {
    x.is_finite() && x > 0.0
}
fn nonnegative(x: f32) -> bool {
    x.is_finite() && x >= 0.0
}
impl Frame {
    pub fn new(side: Side, w: f32, h: f32) -> Option<Self> {
        (positive(w) && positive(h)).then_some(Self { side, w, h })
    }
    pub fn extents(self) -> (f32, f32) {
        self.side.turn((self.w, self.h))
    }
    pub fn place(self, s: Seat) -> Option<Rect> {
        let (along, cross) = self.extents();
        if ![s.at, s.len, s.off, s.deep].into_iter().all(nonnegative) || s.at + s.len > along || s.off + s.deep > cross {
            return None;
        }
        let y = if self.side.far() { cross - s.off - s.deep } else { s.off };
        let (x, y) = self.side.turn((s.at, y));
        let (w, h) = self.side.turn((s.len, s.deep));
        Some(rect(x, y, w, h))
    }
    pub fn seat(self, r: Rect) -> Option<Seat> {
        if ![r.x, r.y, r.w, r.h].into_iter().all(nonnegative) || r.right() > self.w || r.bottom() > self.h {
            return None;
        }
        let (at, y) = self.side.turn((r.x, r.y));
        let (len, deep) = self.side.turn((r.w, r.h));
        let off = if self.side.far() { self.extents().1 - y - deep } else { y };
        Some(Seat { at, len, off, deep })
    }
    pub fn pointer(self, x: f32, y: f32) -> Option<(f32, f32)> {
        let p = self.seat(rect(x, y, 0.0, 0.0))?;
        Some((p.at, p.off))
    }
    pub fn strip(self, depth: f32) -> Option<Rect> {
        self.place(Seat { at: 0.0, len: self.extents().0, off: 0.0, deep: depth })
    }
    // Existing 6-DIP trailing Show Desktop corner, mapped only in this model.
    pub fn desktop_corner(self, depth: f32) -> Option<Rect> {
        let along = self.extents().0;
        let len = 6.0_f32.min(along);
        self.place(Seat { at: along - len, len, off: 0.0, deep: depth })
    }
    pub fn drop_anchor(self, x: f32, y: f32, strip_depth: f32) -> Option<IslandAnchor> {
        let (p, _) = self.pointer(x, y)?;
        let length = self.extents().0;
        if !positive(strip_depth) || strip_depth >= self.extents().1 || !self.strip(strip_depth)?.contains(x, y) {
            return None;
        }
        let zone = (length * 0.19).min(176.0); // current layout::anchor_at threshold
        Some(if p < zone {
            IslandAnchor::Left
        } else if p > length - zone {
            IslandAnchor::Right
        } else {
            IslandAnchor::Center
        })
    }
    pub fn popover_bounds(self, inward: f32, margin: f32) -> Option<Seat> {
        if !nonnegative(inward) || !nonnegative(margin) {
            return None;
        }
        let (along, cross) = self.extents();
        let inward = inward.min(cross);
        let side_margin = margin.min(along / 2.0);
        let far_margin = margin.min(cross - inward);
        Some(Seat { at: side_margin, len: along - 2.0 * side_margin, off: inward, deep: (cross - inward - far_margin).max(0.0) })
    }
    /// A physical panel stays upright; only the anchoring coordinates change.
    pub fn popover(self, inward: f32, margin: f32, anchor: f32, size: (f32, f32)) -> Option<Rect> {
        if !anchor.is_finite() || ![size.0, size.1].into_iter().all(positive) {
            return None;
        }
        let bounds = self.popover_bounds(inward, margin)?;
        let (len, deep) = self.side.turn(size);
        let len = len.min(bounds.len);
        let deep = deep.min(bounds.deep);
        if !positive(len) || !positive(deep) {
            return None;
        }
        let end = (bounds.at + bounds.len - len).max(bounds.at);
        self.place(Seat { at: (anchor - len / 2.0).clamp(bounds.at, end), len, off: bounds.off, deep })
    }
}

/// The renderer must measure a vertical widget natively, NOT transpose its
/// old horizontal text. This model receives those already-measured extents.
#[derive(Clone, Copy)]
pub struct Measured {
    pub id: Island,
    pub len: f32,
    pub depth: f32,
    pub resting_depth: f32,
}
pub fn planned_row(frame: Frame, widgets: &[Measured], pill_rest: f32, edge_offset: f32, gap: f32, margin: f32, anchor: impl Fn(Island) -> IslandAnchor) -> Option<Vec<(Island, Rect)>> {
    if !positive(pill_rest) || ![edge_offset, gap, margin].into_iter().all(nonnegative) {
        return None;
    }
    let mut ids = BTreeSet::new();
    for w in widgets {
        if !ids.insert(w.id) || ![w.len, w.depth, w.resting_depth].into_iter().all(positive) {
            return None;
        }
    }
    let (along, _) = frame.extents();
    // Do not guess which custom widget to drop. The existing app overflow /
    // visibility policy must supply a feasible measured list in the real port.
    let need = widgets.iter().map(|w| w.len).sum::<f32>() + gap * widgets.len().saturating_sub(1) as f32 + 2.0 * margin;
    if need > along || !need.is_finite() {
        return None;
    }
    let items: Vec<_> = widgets.iter().map(|w| Item { kind: w.id, w: w.len }).collect();
    let placed = layout::anchored_row(&items, along, gap, margin, anchor);
    placed
        .into_iter()
        .map(|p| {
            let w = widgets.iter().find(|w| w.id == p.kind)?;
            let off = edge_offset + (pill_rest - w.resting_depth) / 2.0;
            Some((p.kind, frame.place(Seat { at: p.x, len: p.w, off, deep: w.depth })?))
        })
        .collect()
}

/// One complete side plan. The band contains every resting island and its
/// 8-DIP inward grip. No filter_map or partial placement can drop a widget.
#[derive(Clone,Debug,PartialEq)]
pub struct BandPlan { pub depth:f32, pub places:Vec<(Island,Rect)> }
pub fn admit_band(frame:Frame,widgets:&[Measured],edge_offset:f32,gap:f32,margin:f32,previous_depth:f32,
    anchor:impl Fn(Island)->IslandAnchor)->Option<BandPlan>{
    if !frame.side.vertical()||![edge_offset,gap,margin,previous_depth].into_iter().all(nonnegative){return None;}
    let (_,cross)=frame.extents();
    let width=widgets.iter().map(|w|w.depth).fold(0.0_f32,f32::max);
    // Keep an inward grip and leave enough screen room for actual panels.
    // Round up to a stable bucket; an admitted band may grow but does not
    // repeatedly shrink on a change of time, weather or running tasks.
    let depth=((96.+edge_offset).max(width+edge_offset+8.).max(previous_depth)/8.).ceil()*8.;
    if !positive(depth)||depth>cross*0.4||cross-depth<320.{return None;}
    let inner=depth-edge_offset-8.;
    if widgets.iter().any(|w|!positive(w.depth)||w.depth>inner||w.resting_depth!=w.depth){return None;}
    let places=planned_row(frame,widgets,inner,edge_offset,gap,margin,anchor)?;
    if places.len()!=widgets.len(){return None;}
    for (_,r) in &places{
        let seat=frame.seat(*r)?;
        if seat.off+seat.deep+8.>depth+0.01{return None;}
    }
    Some(BandPlan{depth,places})
}

/// Native side-reservation geometry only. It has no ownership/nonce/Explorer
/// authority and is not an ABM invocation. Convert thickness once, in pixels,
/// and reuse the exact same rectangle for future mask/reveal/reservation paths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PixelStrip {
    pub monitor: isize,
    pub name: String,
    pub screen: [i32; 4],
    pub side: Side,
    pub thickness: i32,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Observation {
    Unknown,
    Exposed,
    Covered,
}
impl PixelStrip {
    pub fn same_monitor(&self,name:&str,screen:[i32;4])->bool {name==self.name && screen==self.screen}
    pub fn geometry(&self)->(i32,i32,i32,i32,i32){
        let [l,t,r,b]=self.screen;
        (l,t,r-l,b-t,self.thickness)
    }
    pub fn new(monitor: isize, name: &str, x: i32, y: i32, w: i32, h: i32, side: Side, thickness: i32) -> Option<Self> {
        let cross = if side.vertical() { w } else { h };
        if monitor == 0 || name.trim().is_empty() || name.chars().any(char::is_control) || w <= 0 || h <= 0 || thickness <= 0 || thickness >= cross {
            return None;
        }
        Some(Self { monitor, name: name.into(), screen: [x, y, x.checked_add(w)?, y.checked_add(h)?], side, thickness })
    }
    pub fn from_dips(monitor: isize, name: &str, x: i32, y: i32, w: i32, h: i32, side: Side, depth: f32, scale: f32) -> Option<Self> {
        if !positive(depth) || !positive(scale) {
            return None;
        }
        let thick = (depth * scale).round();
        if !positive(thick) || f64::from(thick) > f64::from(i32::MAX) {
            return None;
        }
        Self::new(monitor, name, x, y, w, h, side, thick as i32)
    }
    pub fn rect(&self) -> [i32; 4] {
        let [l, t, r, b] = self.screen;
        match self.side {
            Side::Top => [l, t, r, t + self.thickness],
            Side::Bottom => [l, b - self.thickness, r, b],
            Side::Left => [l, t, l + self.thickness, b],
            Side::Right => [r - self.thickness, t, r, b],
        }
    }
    pub fn observe(&self, monitor: isize, name: &str, screen: [i32; 4], work: [i32; 4]) -> Observation {
        if monitor != self.monitor || name != self.name || screen != self.screen {
            return Observation::Unknown;
        }
        let [l, t, r, b] = screen;
        let [wl, wt, wr, wb] = work;
        if wl < l || wt < t || wr > r || wb > b || wl >= wr || wt >= wb {
            return Observation::Unknown;
        }
        let p = self.rect();
        if match self.side {
            Side::Top => wt < p[3],
            Side::Bottom => wb > p[1],
            Side::Left => wl < p[2],
            Side::Right => wr > p[0],
        } {
            Observation::Exposed
        } else {
            Observation::Covered
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::{Bar, DisplayPanels},
        display_profiles::Topology,
    };
    const SIDES: [Side; 4] = [Side::Top, Side::Bottom, Side::Left, Side::Right];
    fn close(a: f32, b: f32) {
        assert!((a - b).abs() < 0.001, "{a} differs from {b}");
    }
    fn eq_rect(a: Rect, b: Rect) {
        for (x, y) in [(a.x, b.x), (a.y, b.y), (a.w, b.w), (a.h, b.h)] {
            close(x, y);
        }
    }
    #[test]
    fn side_axis_round_trip_and_inward_vectors() {
        for side in SIDES {
            let f = Frame::new(side, 1280.0, 720.0).unwrap();
            let s = Seat { at: 37.0, len: 51.0, off: 10.0, deep: 42.0 };
            assert_eq!(f.seat(f.place(s).unwrap()), Some(s));
            assert_eq!(
                side.inward(12.0),
                match side {
                    Side::Top => (0.0, 12.0),
                    Side::Bottom => (0.0, -12.0),
                    Side::Left => (12.0, 0.0),
                    Side::Right => (-12.0, 0.0),
                }
            );
            assert_eq!(
                side.pivot(),
                match side {
                    Side::Top => (0.5, 0.0),
                    Side::Bottom => (0.5, 1.0),
                    Side::Left => (0.0, 0.5),
                    Side::Right => (1.0, 0.5),
                }
            );
        }
        assert!(Frame::new(Side::Left, f32::NAN, 720.0).is_none());
        let f = Frame::new(Side::Right, 1280.0, 720.0).unwrap();
        assert!(f.place(Seat { at: 719.0, len: 2.0, off: 0.0, deep: 1.0 }).is_none());
        assert!(f.place(Seat { at: 0.0, len: 1.0, off: 0.0, deep: 1281.0 }).is_none());
    }
    #[test]
    fn revealed_dock_uses_the_effective_edge_axis_and_whole_admitted_band() {
        let widgets = [Measured { id: Island::Pill, len: 40.0, depth: 280.0, resting_depth: 280.0 }];
        for side in SIDES {
            for scale in [1.0, 1.25, 1.5, 2.0] {
                // Screen-relative logical pointer from a negative physical origin.
                let point = ((-1720.0 + 1920.0) / scale, (-850.0 + 1080.0) / scale);
                assert_eq!(side.along(point), if side.vertical() { point.1 } else { point.0 });
                if side.vertical() {
                    let f = Frame::new(side, 1280.0, 720.0).unwrap();
                    let band = admit_band(f, &widgets, 8.0, 8.0, 8.0, 0.0, |_| IslandAnchor::Center).unwrap();
                    let strip = PixelStrip::from_dips(1, "FIXTURE", -1920, -1080, 2560, 1440, side, band.depth, scale).unwrap();
                    assert!(strip.thickness > (80.0 * scale) as i32);
                    // Even the inward-most pixel and rounding/grip allowance remain near.
                    assert!(side.reveal_near(strip.thickness - 1, band.depth, scale));
                    assert!(side.reveal_near(strip.thickness + 1, band.depth, scale));
                    assert!(!side.reveal_near(((band.depth + 12.0) * scale).ceil() as i32, band.depth, scale));
                } else {
                    assert!(side.reveal_near((80.0 * scale) as i32 - 1, 320.0, scale));
                    assert!(!side.reveal_near((80.0 * scale) as i32, 320.0, scale));
                }
            }
        }
    }
    #[test]
    fn valid_horizontal_rows_match_the_exact_183_line_formula() {
        let widgets = [
            Measured { id: Island::Clipboard, len: 48.0, depth: 40.0, resting_depth: 40.0 },
            Measured { id: Island::Pill, len: 270.0, depth: 62.0, resting_depth: 46.0 },
            Measured { id: Island::Apps, len: 210.0, depth: 40.0, resting_depth: 40.0 },
            Measured { id: Island::TrayGroup(17), len: 100.0, depth: 40.0, resting_depth: 40.0 },
            Measured { id: Island::Status, len: 120.0, depth: 40.0, resting_depth: 40.0 },
        ];
        let a = |i| match i {
            Island::Clipboard => IslandAnchor::Left,
            Island::Status | Island::TrayGroup(_) => IslandAnchor::Right,
            _ => IslandAnchor::Center,
        };
        for side in [Side::Top, Side::Bottom] {
            for w in [910.0, 1366.5, 1920.0] {
                for gap in [0.0, 8.0, 15.0] {
                    let f = Frame::new(side, w, 900.0).unwrap();
                    let pill = 46.0;
                    let offset = 10.0;
                    let margin = 8.0;
                    let items: Vec<_> = widgets.iter().map(|m| Item { kind: m.id, w: m.len }).collect();
                    let actual = planned_row(f, &widgets, pill, offset, gap, margin, a).unwrap();
                    let expected = layout::anchored_row(&items, w, gap, margin, a);
                    let line = if side == Side::Bottom { f.h - offset - pill / 2.0 } else { offset + pill / 2.0 };
                    assert_eq!(actual.len(), expected.len());
                    for ((id, r), old) in actual.into_iter().zip(expected) {
                        assert_eq!(id, old.kind);
                        let m = widgets.iter().find(|m| m.id == id).unwrap();
                        let y = if side == Side::Bottom { line + m.resting_depth / 2.0 - m.depth } else { line - m.resting_depth / 2.0 };
                        eq_rect(r, rect(old.x, y, old.w, m.depth));
                    }
                }
            }
        }
    }
    #[test]
    fn current_display_profiles_and_detached_identities_are_unchanged_by_axis_choice() {
        let mut b = Bar::default();
        let a = b.place_tray_icon("fixture:one".into(), None, None).unwrap();
        let d = b.place_tray_icon("fixture:two".into(), None, None).unwrap();
        let (a, d) = (Island::TrayGroup(a), Island::TrayGroup(d));
        b.set_anchor(a, IslandAnchor::Left);
        b.set_anchor(d, IslandAnchor::Right);
        let mut local = DisplayPanels::default();
        local.hidden.push(a);
        local.set_anchor_override(Island::Status, Some(IslandAnchor::Left));
        b.displays.insert("AUX".into(), local);
        b.displays.insert("COMPACT".into(), DisplayPanels::apps_and_time());
        let old = b.clone();
        let mut t = Topology::default();
        t.replace(vec![(1, "MAIN".into()), (2, "AUX".into()), (3, "COMPACT".into())]);
        for monitor in [1, 2, 3] {
            let widgets: Vec<_> =
                b.order.iter().copied().filter(|i| t.shows(&b, monitor, *i)).map(|id| Measured { id, len: if id == Island::Apps { 126.0 } else { 42.0 }, depth: 40.0, resting_depth: 40.0 }).collect();
            let anchor = |i| t.island_anchor(&b, monitor, i);
            let horizontal = planned_row(Frame::new(Side::Bottom, 900.0, 620.0).unwrap(), &widgets, 46.0, 8.0, 8.0, 8.0, anchor).unwrap();
            for side in [Side::Left, Side::Right] {
                let frame = Frame::new(side, 620.0, 900.0).unwrap();
                let out = planned_row(frame, &widgets, 46.0, 8.0, 8.0, 8.0, anchor).unwrap();
                assert_eq!(out.len(), horizontal.len());
                for ((i, up), (j, right)) in out.iter().zip(&horizontal) {
                    assert_eq!(i, j);
                    let s = frame.seat(*up).unwrap();
                    close(s.at, right.x);
                    close(s.len, right.w);
                }
                assert!(out.windows(2).all(|p| p[0].1.bottom() + 8.0 <= p[1].1.y + 0.001));
                let ids: Vec<_> = out.iter().map(|p| p.0).collect();
                assert_eq!(ids.contains(&a), monitor == 1);
                assert_eq!(ids.contains(&d), monitor != 3);
                if monitor == 3 {
                    assert_eq!(ids, vec![Island::Apps, Island::Status]);
                }
            }
        }
        assert_eq!(b, old, "no migration or anchor write for rendering");
    }
    #[test]
    fn insufficient_or_duplicate_widgets_fail_closed_not_reordered_or_dropped() {
        let f = Frame::new(Side::Left, 1000.0, 130.0).unwrap();
        let m = Measured { id: Island::Apps, len: 114.0, depth: 40.0, resting_depth: 40.0 };
        let n = Measured { id: Island::Status, ..m };
        assert!(planned_row(f, &[m, n], 46.0, 8.0, 8.0, 8.0, |_| IslandAnchor::Center).is_none());
        let f = Frame::new(Side::Right, 1080.0, 1920.0).unwrap();
        assert!(planned_row(f, &[m, m], 46.0, 8.0, 8.0, 8.0, |_| IslandAnchor::Center).is_none());
    }
    #[test]
    fn popovers_are_upright_and_clear_the_bar_on_all_four_sides() {
        // Same assumptions as fork layout_popover::bounds/place, including a
        // 111-DIP clearance from a tall alert pill and configured margin.
        for side in SIDES {
            for (w, h) in [(457.14, 257.14), (683.0, 384.0), (540.0, 960.0), (1920.0, 1080.0)] {
                let f = Frame::new(side, w, h).unwrap();
                let (along, cross) = f.extents();
                let inward = 111.0;
                let margin = 8.0;
                for anchor in [-20.0, along / 2.0, along + 20.0] {
                    let r = f.popover(inward, margin, anchor, (784.0, 680.0)).unwrap();
                    let seat = f.seat(r).unwrap();
                    assert!(seat.off >= inward - 0.01 && seat.off + seat.deep <= cross - margin + 0.01);
                    assert!(r.x >= margin - 0.01 && r.y >= margin - 0.01 && r.right() <= w - margin + 0.01 && r.bottom() <= h - margin + 0.01);
                    if !side.vertical() {
                        let rw = 784.0_f32.min(w - 2.0 * margin);
                        let rh = 680.0_f32.min(h - inward - margin);
                        let x = (anchor - rw / 2.0).clamp(margin, w - margin - rw);
                        let y = if side == Side::Bottom { h - inward - rh } else { inward };
                        eq_rect(r, rect(x, y, rw, rh));
                    }
                }
            }
        }
        let f = Frame::new(Side::Left, 9.0, 12.0).unwrap();
        assert!(f.popover(100.0, 8.0, 1.0, (500.0, 300.0)).is_none());
    }
    #[test]
    fn drag_anchor_and_desktop_corner_use_the_real_edge_axis() {
        for side in SIDES {
            let f = Frame::new(side, 1024.0, 768.0).unwrap();
            let strip = f.strip(60.0).unwrap();
            let corner = f.desktop_corner(60.0).unwrap();
            let s = f.seat(corner).unwrap();
            let (along, _) = f.extents();
            assert_eq!((s.at, s.len, s.off, s.deep), (along - 6.0, 6.0, 0.0, 60.0));
            assert_eq!(f.drop_anchor(f.w, f.h, 60.0), None, "out-of-monitor pixel");
            assert_eq!(f.drop_anchor(strip.x, strip.y, 60.0).is_some(), strip.contains(strip.x, strip.y));
            assert!(f.drop_anchor(strip.right(), strip.bottom(), 60.0).is_none(), "match Rect's half-open edge");
            for (p, expected) in [(10.0, IslandAnchor::Left), (along / 2.0, IslandAnchor::Center), (along - 10.0, IslandAnchor::Right)] {
                let at = f.place(Seat { at: p, len: 0.0, off: 30.0, deep: 0.0 }).unwrap();
                assert!(strip.contains(at.x, at.y));
                assert_eq!(f.drop_anchor(at.x, at.y, 60.0), Some(expected));
                let outside = f.place(Seat { at: p, len: 0.0, off: 80.0, deep: 0.0 }).unwrap();
                assert_eq!(f.drop_anchor(outside.x, outside.y, 60.0), None);
            }
        }
    }
    #[test]
    fn admitted_side_reserves_every_actual_width_and_never_partially_drops_fixed_or_detached_islands(){
        let widgets=[Measured{id:Island::Status,len:410.,depth:151.,resting_depth:151.},
            Measured{id:Island::Apps,len:94.,depth:46.,resting_depth:46.},
            Measured{id:Island::TrayGroup(9),len:92.,depth:112.,resting_depth:112.},
            Measured{id:Island::Pill,len:46.,depth:56.,resting_depth:56.}];
        for side in [Side::Left,Side::Right]{
            let f=Frame::new(side,1280.,900.).unwrap();
            let plan=admit_band(f,&widgets,5.,8.,8.,0.,|i|if i==Island::Status{IslandAnchor::Right}else{IslandAnchor::Center}).unwrap();
            assert_eq!(plan.places.len(),widgets.len());assert!(plan.depth>=151.+5.+8.);
            for (id,r) in &plan.places{
                let m=widgets.iter().find(|w|w.id==*id).unwrap();let seat=f.seat(*r).unwrap();
                assert_eq!((seat.len,seat.deep),(m.len,m.depth));assert!(seat.off+seat.deep+8.<=plan.depth+0.01);
            }
            // Same admitted width despite transient narrower measurements.
            let narrower=[Measured{depth:90.,resting_depth:90.,..widgets[0]},widgets[1],widgets[2],widgets[3]];
            assert_eq!(admit_band(f,&narrower,5.,8.,8.,plan.depth,|_|IslandAnchor::Center).unwrap().depth,plan.depth);
            assert!(admit_band(Frame::new(side,1280.,500.).unwrap(),&widgets,5.,8.,8.,0.,|_|IslandAnchor::Center).is_none());
            assert!(admit_band(Frame::new(side,360.,900.).unwrap(),&widgets,5.,8.,8.,0.,|_|IslandAnchor::Center).is_none());
        }
    }
    #[test]
    fn reservation_is_exact_in_physical_pixels_on_negative_origins_fractional_dpi() {
        let screen = [-1920, 120, 0, 1320];
        for side in SIDES {
            for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
                let p = PixelStrip::from_dips(3, "DISPLAY2", -1920, 120, 1920, 1200, side, 47.0, scale).unwrap();
                let t = (47.0_f32 * scale).round() as i32;
                let r = p.rect();
                assert_eq!(
                    r,
                    match side {
                        Side::Top => [-1920, 120, 0, 120 + t],
                        Side::Bottom => [-1920, 1320 - t, 0, 1320],
                        Side::Left => [-1920, 120, -1920 + t, 1320],
                        Side::Right => [-t, 120, 0, 1320],
                    }
                );
                assert_eq!(p.observe(3, "DISPLAY2", screen, screen), Observation::Exposed);
                let covered = match side {
                    Side::Top => [-1920, r[3], 0, 1320],
                    Side::Bottom => [-1920, 120, 0, r[1]],
                    Side::Left => [r[2], 120, 0, 1320],
                    Side::Right => [-1920, 120, r[0], 1320],
                };
                assert_eq!(p.observe(3, "DISPLAY2", screen, covered), Observation::Covered);
                assert_eq!(p.observe(4, "DISPLAY2", screen, covered), Observation::Unknown);
                assert_eq!(p.observe(3, "OTHER", screen, covered), Observation::Unknown);
                assert_eq!(p.observe(3, "DISPLAY2", [-1920, 0, 0, 1200], covered), Observation::Unknown);
                assert_eq!(p.observe(3, "DISPLAY2", screen, [-2000, 120, 0, 1320]), Observation::Unknown);
            }
        }
        assert!(PixelStrip::new(1, "D", i32::MAX, 0, 100, 100, Side::Left, 10).is_none());
        assert!(PixelStrip::new(1, "D", 0, 0, 100, 100, Side::Right, 100).is_none());
    }
}
