//! The content-side envelope of a bar-owned floating panel.
use smooth_core::{rect, Rect};

pub(super) fn bounds(width: f32, height: f32, inward: f32, bottom: bool, margin: f32) -> Rect {
    fn nonnegative(value: f32) -> f32 {
        if value.is_finite() { value.max(0.0) } else { 0.0 }
    }
    let (width, height) = (nonnegative(width), nonnegative(height));
    let inward = nonnegative(inward).min(height);
    let margin = nonnegative(margin);
    let x = margin.min(width / 2.0);
    let outer = margin.min(height - inward);
    let y = if bottom { outer } else { inward };
    rect(x, y, width - x * 2.0, (height - inward - outer).max(0.0))
}

pub(super) fn place(room: Rect, anchor: f32, size: (f32, f32), bottom: bool) -> Rect {
    fn bounded(wanted: f32, available: f32) -> f32 {
        if wanted.is_finite() { wanted.clamp(0.0, available) } else { 0.0 }
    }
    let (w, h) = (bounded(size.0, room.w), bounded(size.1, room.h));
    let at = if anchor.is_finite() { anchor } else { room.cx() };
    let x = (at - w / 2.0).clamp(room.x, (room.right() - w).max(room.x));
    let y = if bottom { (room.bottom() - h).max(room.y) } else { room.y };
    rect(x, y, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floating_panel_clears_an_oversized_pill_at_both_edges() {
        for (w, h) in [(457.14, 257.14), (683.0, 384.0), (540.0, 960.0), (1920.0, 1080.0)] {
            for bottom in [false, true] {
                // User edge offset 36 + notification pill 62 + a 13-DIP gap.
                let room = bounds(w, h, 111.0, bottom, 8.0);
                for anchor in [-20.0, w / 2.0, w + 20.0] {
                    let r = place(room, anchor, (784.0, 680.0), bottom);
                    assert!(r.x >= 8.0 - 0.01 && r.right() <= w - 8.0 + 0.01);
                    assert!(r.y >= 8.0 - 0.01 && r.bottom() <= h - 8.0 + 0.01);
                    assert!(r.w > 0.0 && r.h > 0.0);
                    if bottom {
                        assert!(r.bottom() <= h - 111.0 + 0.01);
                    } else {
                        assert!(r.y >= 111.0 - 0.01);
                    }
                }
            }
        }
    }

    #[test]
    fn fitting_cannot_escape_small_or_malformed_monitor_extents() {
        for bottom in [false, true] {
            let tiny = bounds(9.0, 12.0, 100.0, bottom, 8.0);
            let r = place(tiny, f32::NAN, (f32::INFINITY, -20.0), bottom);
            assert_eq!((r.w, r.h), (0.0, 0.0));
            assert!(r.x >= 0.0 && r.x <= 9.0 && r.y >= 0.0 && r.y <= 12.0);
            assert_eq!(bounds(f32::NAN, f32::INFINITY, 100.0, bottom, 8.0), Rect::default());
        }
    }

    #[test]
    fn smaller_panel_uses_the_clicked_x_and_inward_edge() {
        let room = bounds(1100.0, 720.0, 59.0, true, 8.0);
        let r = place(room, 500.0, (300.0, 200.0), true);
        assert_eq!((r.cx(), r.bottom()), (500.0, 661.0));
        let room = bounds(1100.0, 720.0, 59.0, false, 8.0);
        let r = place(room, 500.0, (300.0, 200.0), false);
        assert_eq!((r.cx(), r.y), (500.0, 59.0));
    }
}
