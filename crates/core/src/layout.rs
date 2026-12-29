//! Where the islands go: side by side, the whole row in the middle of the screen.

use crate::config::IslandAnchor;
use crate::{rect, Rect};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Item<K> {
    pub kind: K,
    pub w: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed<K> {
    pub kind: K,
    pub x: f32,
    pub w: f32,
}

/// A row of islands, centred as a whole.
pub fn row<K: Copy>(items: &[Item<K>], width: f32, gap: f32) -> Vec<Placed<K>> {
    let total = items.iter().map(|i| i.w + gap).sum::<f32>() - gap;
    let mut x = ((width - total) / 2.0).round();
    let mut out = Vec::with_capacity(items.len());
    for i in items {
        out.push(Placed { kind: i.kind, x, w: i.w });
        x += i.w + gap;
    }
    out
}

/// Dock edge groups to the margins, keeping the centre group centered as far as available space allows.
pub fn anchored_row<K: Copy>(items: &[Item<K>], width: f32, gap: f32, margin: f32, anchor: impl Fn(K) -> IslandAnchor) -> Vec<Placed<K>> {
    let mut groups = [Vec::new(), Vec::new(), Vec::new()];
    for &i in items {
        let n = match anchor(i.kind) {
            IslandAnchor::Left => 0,
            IslandAnchor::Center => 1,
            IslandAnchor::Right => 2,
        };
        groups[n].push(i);
    }
    if groups[0].is_empty() && groups[2].is_empty() {
        return row(items, width, gap);
    }
    let extent = |items: &[Item<K>]| (items.iter().map(|i| i.w + gap).sum::<f32>() - gap).max(0.0);
    let [left, mid, right] = groups.each_ref().map(|v| extent(v));
    let low = margin + if groups[0].is_empty() { 0.0 } else { left + gap };
    let high = width - margin - mid - if groups[2].is_empty() { 0.0 } else { right + gap };
    if low > high {
        return row(items, width, gap);
    }
    let positions = [margin, ((width - mid) / 2.0).round().clamp(low, high), width - margin - right];
    groups.into_iter().zip(positions).flat_map(|(g, mut x)| {
        g.into_iter().map(move |i| {
            let p = Placed { kind: i.kind, x, w: i.w };
            x += i.w + gap;
            p
        })
    }).collect()
}

/// One island of a row takes a different width and the others make room for it. `hold` says which
/// point of it stays where it was: 0 is the left edge, 1 the right one. Who no longer fits is left out.
pub fn grow<K: Copy + PartialEq>(row: &[Placed<K>], who: K, w: f32, hold: f32, width: f32, gap: f32, margin: f32) -> Vec<Placed<K>> {
    let Some(at) = row.iter().position(|p| p.kind == who) else { return row.to_vec() };
    let (old, last) = (row[at], (width - margin - w).max(margin));
    let new = Placed { x: (old.x + (old.w - w) * hold).round().clamp(margin, last), w, ..old };
    let mut out = vec![new];
    let mut x = new.x;
    for p in row[..at].iter().rev() {
        x -= gap + p.w;
        if x < margin {
            break;
        }
        out.insert(0, Placed { x, ..*p });
    }
    let mut x = new.x + new.w + gap;
    for p in &row[at + 1..] {
        if x + p.w > width - margin {
            break;
        }
        out.push(Placed { x, ..*p });
        x += p.w + gap;
    }
    out
}

/// How many apps fit. With overflow one slot goes to the "more" button.
pub fn fit_apps(count: usize, slot: f32, pad: f32, room: f32) -> usize {
    let slots = ((room - pad) / slot).floor().max(1.0) as usize;
    if count <= slots {
        count
    } else {
        slots.saturating_sub(1)
    }
}

/// Where a dragged thing belongs, given the centres of all things in order (its own included).
/// A neighbour gives way only once the pointer passes its centre.
pub fn drop_index(centres: &[f32], from: usize, x: f32) -> usize {
    let mut i = from;
    while i + 1 < centres.len() && x > centres[i + 1] {
        i += 1;
    }
    while i > 0 && x < centres[i - 1] {
        i -= 1;
    }
    i
}

pub fn move_item<T>(v: &mut Vec<T>, from: usize, to: usize) {
    if from != to && from < v.len() && to < v.len() {
        let x = v.remove(from);
        v.insert(to, x);
    }
}

/// Where a window of that size goes when it is dropped at a point: around it, but never over the
/// edges of `work`, and no larger than that.
pub fn land(size: (f32, f32), at: (f32, f32), work: Rect) -> Rect {
    let (w, h) = (size.0.min(work.w), size.1.min(work.h));
    let within = |v: f32, a: f32, b: f32| v.clamp(a, b.max(a)).round();
    rect(within(at.0 - w / 2.0, work.x, work.right() - w), within(at.1 - h / 2.0, work.y, work.bottom() - h), w, h)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_dropped_window_stays_on_its_screen() {
        let work = rect(-1920.0, 360.0, 1920.0, 1040.0);
        assert_eq!(land((800.0, 600.0), (-960.0, 880.0), work), rect(-1360.0, 580.0, 800.0, 600.0));
        assert_eq!(land((800.0, 600.0), (-1919.0, 361.0), work), rect(-1920.0, 360.0, 800.0, 600.0));
        assert_eq!(land((800.0, 600.0), (-1.0, 1399.0), work), rect(-800.0, 800.0, 800.0, 600.0));
        assert_eq!(land((2560.0, 1400.0), (-5.0, 900.0), work), work);
    }
    fn it(k: char, w: f32) -> Item<char> {
        Item { kind: k, w }
    }
    fn even(p: &[Placed<char>]) -> bool {
        p.windows(2).all(|w| (w[1].x - w[0].x - w[0].w - 8.0).abs() < 1e-3)
    }
    #[test]
    fn the_row_is_centred_whatever_is_in_it() {
        for items in [vec![it('p', 230.0)], vec![it('s', 232.0), it('p', 230.0), it('a', 346.0), it('i', 96.0)], vec![it('p', 200.0), it('a', 300.0)]] {
            let p = row(&items, 1920.0, 8.0);
            let last = p.last().unwrap();
            assert!(even(&p) && p.len() == items.len(), "{p:?}");
            assert!((p[0].x - (1920.0 - last.x - last.w)).abs() <= 1.0, "{p:?}");
        }
    }
    #[test]
    fn anchored_groups_stay_apart_and_at_the_edges() {
        let items = [it('l', 220.0), it('p', 210.0), it('q', 180.0), it('r', 112.0)];
        let side = |k| match k {
            'l' => IslandAnchor::Left,
            'r' => IslandAnchor::Right,
            _ => IslandAnchor::Center,
        };
        let p = anchored_row(&items, 1000.0, 8.0, 8.0, side);
        assert_eq!(p[0].x, 8.0);
        assert_eq!(p[3].x + p[3].w, 992.0);
        assert_eq!((p[1].x + p[2].x + p[2].w) / 2.0, 500.0);
        let tight = anchored_row(&items, 770.0, 8.0, 8.0, side);
        assert!(tight.windows(2).all(|w| w[0].x + w[0].w + 8.0 <= w[1].x));
        assert_eq!(anchored_row(&items, 1000.0, 8.0, 8.0, |_| IslandAnchor::Center), row(&items, 1000.0, 8.0));
    }
    #[test]
    fn neighbours_step_back_from_the_one_that_grows() {
        let r = row(&[it('s', 200.0), it('p', 200.0), it('a', 300.0)], 1200.0, 8.0);
        let p = grow(&r, 'p', 400.0, 0.5, 1200.0, 8.0, 8.0);
        assert!(even(&p) && p.len() == 3);
        assert_eq!(p[1].x + 200.0, r[1].x + 100.0, "it stays over the same place");
        // The one at the end grows outwards and nobody has to move.
        let p = grow(&r, 's', 300.0, 1.0, 1200.0, 8.0, 8.0);
        assert_eq!((p[0].x + p[0].w, p[1], p[2]), (r[0].x + r[0].w, r[1], r[2]));
    }
    #[test]
    fn what_grows_stays_on_the_screen() {
        let r = row(&[it('w', 100.0), it('s', 200.0), it('p', 200.0), it('a', 300.0)], 1000.0, 8.0);
        let p = grow(&r, 's', 400.0, 1.0, 1000.0, 8.0, 8.0);
        assert_eq!(p[0], Placed { kind: 's', x: 8.0, w: 400.0 });
        assert!(even(&p) && p.last().unwrap().x + p.last().unwrap().w <= 992.0);
        assert_eq!(p.iter().map(|p| p.kind).collect::<String>(), "spa", "the outermost gives way");
    }
    #[test]
    fn overflow_keeps_room_for_more() {
        assert_eq!(fit_apps(5, 40.0, 10.0, 210.0), 5);
        assert_eq!(fit_apps(6, 40.0, 10.0, 210.0), 4);
        assert_eq!(fit_apps(3, 40.0, 10.0, 0.0), 0);
    }
    #[test]
    fn neighbours_wait_for_the_pointer() {
        let c = [20.0, 60.0, 100.0, 140.0];
        assert_eq!(drop_index(&c, 1, 95.0), 1);
        assert_eq!(drop_index(&c, 1, 101.0), 2);
        assert_eq!(drop_index(&c, 1, 500.0), 3);
        assert_eq!(drop_index(&c, 3, 19.0), 0);
        let mut v = vec![1, 2, 3, 4];
        move_item(&mut v, 0, 2);
        assert_eq!(v, [2, 3, 1, 4]);
    }
}

/// How much of a screen's height is left above the keyboard on it, both as `left, top, right, bottom`.
/// A small keyboard that floats somewhere, or one on another screen, takes nothing.
pub fn above_keyboard(screen: (i32, i32, i32, i32), keyboard: (i32, i32, i32, i32)) -> i32 {
    let (left, top, right, bottom) = (i64::from(screen.0),i64::from(screen.1),i64::from(screen.2),i64::from(screen.3));
    let whole=(bottom-top).clamp(0,i64::from(i32::MAX));
    let (kl,kt,kr,kb)=(i64::from(keyboard.0),i64::from(keyboard.1),i64::from(keyboard.2),i64::from(keyboard.3));
    let across=kr.min(right)-kl.max(left);
    let docked=right>left&&kr>kl&&kb>kt&&kb>top&&kt<bottom&&kb>=bottom-8&&across*2>right-left;
    if docked {
        (kt-top).clamp(0,whole) as i32
    } else {
        whole as i32
    }
}

/// A temporary docked keyboard with little or no real workspace cannot
/// host our full floating editors. Budget for the largest admitted
/// horizontal strip and one whole Start row with header/footer intact.
/// This never imposes a limit on stock mode or measures unavailable pixels.
pub const TOUCH_EDITOR_MIN_HEIGHT: f32=420.0;
pub fn touch_workspace_blocked(height:Option<f32>)->bool {
    height.is_some_and(|h|!h.is_finite()||h<TOUCH_EDITOR_MIN_HEIGHT)
}

#[cfg(test)]
mod touch_keyboard_tests {
    use super::*;
    #[test]
    fn a_docked_keyboard_takes_room_and_a_floating_one_does_not() {
        let screen = (0, 0, 2880, 1920);
        assert_eq!(above_keyboard(screen, (0, 1100, 2880, 1920)), 1100);
        assert_eq!(above_keyboard(screen, (1800, 1300, 2700, 1800)), 1920);
        assert_eq!(above_keyboard(screen, (0, 200, 2880, 1920)), 200);
        assert_eq!(above_keyboard(screen, (0, 0, 2880, 1920)), 0);
        assert_eq!(above_keyboard(screen, (0,-60, 2880, 1920)), 0);
        assert_eq!(above_keyboard((0,0,640,480),(0,160,640,480)),160);
        assert!(touch_workspace_blocked(Some(160./2.0)));
        assert!(touch_workspace_blocked(Some(0.)));
        assert!(touch_workspace_blocked(Some(240.)));
        assert!(touch_workspace_blocked(Some(419.)));
        assert!(!touch_workspace_blocked(Some(420.)));
        assert!(!touch_workspace_blocked(None));
        // Hidden below the edge, and on the screen next to it.
        assert_eq!(above_keyboard(screen, (0, 1920, 2880, 2700)), 1920);
        assert_eq!(above_keyboard(screen, (2880, 1100, 5760, 1920)), 1920);
        assert_eq!(above_keyboard((-1920, -200, 0, 880), (-1920, 500, 0, 880)), 700);
        assert_eq!(above_keyboard(screen,(2880,1100,0,1920)),1920);
        assert_eq!(above_keyboard(screen,(0,1100,2880,900)),1920);
        assert_eq!(above_keyboard((i32::MIN,i32::MIN,i32::MAX,i32::MAX),(i32::MIN,0,i32::MAX,i32::MAX)),i32::MAX);
    }
}
