//! Geometry shared by the painted scroll mark and the pointer's drag lane.
use smooth_core::Rect;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Thumb {
    pub top: f32,
    pub height: f32,
    travel: f32,
    limit: f32,
}
/// Use only the already existing page margin; do not shrink content or steal
/// even the outermost pixel of an application tile or another setting.
pub(crate) fn rail_width(area: Rect, page_w: f32) -> f32 {
    let room = page_w - area.right();
    if room.is_finite() && room >= 8.0 {
        room.min(10.0)
    } else {
        0.0
    }
}
/// Chrome may occupy the page to the right of a body (e.g. a details card).
/// Refuse the whole lane if an actual chrome action would overlap it.
pub(crate) fn safe_rail_width(area: Rect, page_w: f32, chrome: impl IntoIterator<Item = Rect>) -> f32 {
    let edge = chrome.into_iter().filter(|r| r.y < area.bottom() && r.bottom() > area.y && r.right() > area.right()).map(|r| r.x.max(area.right())).fold(page_w, f32::min);
    rail_width(area, edge)
}
pub(crate) fn thumb(view: f32, total: f32, scroll: f32) -> Option<Thumb> {
    if !view.is_finite() || !total.is_finite() || !scroll.is_finite() || view <= 0.0 || total <= view {
        return None;
    }
    let height = (view / total * view).max(24.0_f32.min(view * 0.7)).min(view);
    let travel = view - height;
    let limit = total - view;
    if travel <= 0.0 {
        return None;
    }
    Some(Thumb { top: travel * (scroll.clamp(0.0, limit) / limit), height, travel, limit })
}
/// Click a thumb anywhere along it without a jump. A click in the independent
/// track jumps so its thumb is centered at the pointer, then allows dragging.
pub(crate) fn grab(area: Rect, rail: f32, total: f32, scroll: f32, x: f32, y: f32) -> Option<f32> {
    if !rail.is_finite() || rail < 8.0 || !x.is_finite() || !y.is_finite() || x < area.right() || x >= area.right() + rail || y < area.y || y >= area.bottom() {
        return None;
    }
    let t = thumb(area.h, total, scroll)?;
    let y = y - area.y - t.top;
    Some(if (0.0..=t.height).contains(&y) { y / t.height } else { 0.5 })
}
pub(crate) fn offset(area: Rect, total: f32, y: f32, grip: f32) -> Option<f32> {
    if !y.is_finite() || !grip.is_finite() {
        return None;
    }
    let t = thumb(area.h, total, 0.0)?;
    let top = (y - area.y - t.height * grip.clamp(0.0, 1.0)).clamp(0.0, t.travel);
    Some(top / t.travel * t.limit)
}
#[cfg(test)]
mod tests {
    use super::*;
    use smooth_core::rect;
    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 0.01, "{a} versus {b}");
    }
    #[test]
    fn reachable_lane_is_outside_content_and_not_footer_or_another_control() {
        let a = rect(10., 20., 300., 100.);
        let r = rail_width(a, 330.);
        assert_eq!(r, 10.0);
        assert_eq!(safe_rail_width(a, 330., [rect(a.right() + 4., a.y, 15., 30.)]), 0.0);
        assert_eq!(safe_rail_width(a, 330., [rect(a.right() + 14., a.y, 15., 30.), rect(a.right() + 2., a.bottom(), 8., 10.)]), 10.0);
        let t = thumb(a.h, 1000., 450.).unwrap();
        let y = a.y + t.top + t.height / 2.;
        let grip = grab(a, r, 1000., 450., a.right() + 4., y).unwrap();
        near(grip, 0.5);
        near(offset(a, 1000., y, grip).unwrap(), 450.0);
        assert_eq!(grab(a, r, 1000., 450., a.right() - 0.1, y), None, "do not consume last app tile");
        assert_eq!(grab(a, r, 1000., 450., a.right() + 4., a.bottom() + 1.), None, "don't intercept footer");
        assert_eq!(grab(a, r, 100., 0., a.right() + 4., y), None, "no overflow, no scrollbar hit");
        assert_eq!(rail_width(a, a.right() + 5.), 0.0, "no independent gutter: preserve controls");
    }
    #[test]
    fn drag_preserves_grip_and_reaches_both_exact_endpoints() {
        let a = rect(0., 20., 200., 100.);
        let t = thumb(a.h, 1000., 450.).unwrap();
        let y = a.y + t.top + t.height * 0.2;
        let grip = grab(a, 10., 1000., 450., a.right() + 5., y).unwrap();
        near(grip, 0.2);
        near(offset(a, 1000., y, grip).unwrap(), 450.);
        assert_eq!(offset(a, 1000., -100., grip), Some(0.));
        assert_eq!(offset(a, 1000., 10000., grip), Some(900.));
        let jump = grab(a, 10., 1000., 0., a.right() + 5., a.bottom() - 1.).unwrap();
        assert_eq!(jump, 0.5);
        assert_eq!(offset(a, 1000., a.bottom() - 1., jump), Some(900.));
        assert_eq!(offset(a, 1000., f32::NAN, 0.5), None);
    }
    #[test]
    fn tiny_or_non_overflow_views_never_produce_negative_or_nan_thumb() {
        assert!(thumb(100., 100., 0.).is_none());
        assert!(thumb(f32::NAN, 100., 0.).is_none());
        let t = thumb(8., 100., 0.).unwrap();
        assert!(t.height > 0. && t.height < 8. && t.travel > 0.);
        near(offset(rect(0., 0., 30., 8.), 100., 100., 0.5).unwrap(), 92.);
    }
}
