//! Portable reading-order and stable accessibility identifier policy.
use crate::config::Island;

/// The focused button or a text field that owns the caret is the actual
/// reading-order anchor, in both navigation directions.
pub fn step(len: usize, focused: Option<usize>, field: Option<usize>, backwards: bool) -> Option<usize> {
    if len == 0 { return None; }
    let anchor = focused.filter(|&i| i < len).or_else(|| field.filter(|&i| i < len));
    match anchor {
        Some(i) if backwards => Some(if i == 0 { len - 1 } else { i - 1 }),
        Some(i) => Some(if i == len - 1 { 0 } else { i + 1 }),
        None if backwards => Some(len - 1),
        None => Some(0),
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface { Menu, Sheet, Pop, Bar(Island) }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part { Group, Chrome(usize), Body(usize) }
const SURFACE_SHIFT: u32 = 20;
const PART_MASK: usize = (1 << SURFACE_SHIFT) - 1;
const BODY: usize = 1 << 19;
const GROUP: usize = 0x7ffff;
const INDEX_MASK: usize = 0x3ffff;
const TRAY_BASE: usize = 256;
fn surface_number(surface: Surface) -> Option<usize> {
    Some(match surface {
        Surface::Menu => 1, Surface::Sheet => 2, Surface::Pop => 3,
        Surface::Bar(Island::TrayGroup(id)) => TRAY_BASE + usize::from(id),
        Surface::Bar(i) => 4 + Island::ALL.iter().position(|&candidate| candidate == i)?,
    })
}
pub fn encode(surface: Surface, part: Part) -> Option<usize> {
    let part = match part {
        Part::Group => GROUP, Part::Chrome(i) if i <= INDEX_MASK => i,
        Part::Body(i) if i <= INDEX_MASK => BODY | i, _ => return None,
    };
    usize::try_from(((surface_number(surface)? as u64) << SURFACE_SHIFT) | part as u64).ok()
}
pub fn decode(id: usize) -> Option<(Surface, Part)> {
    let surface = match id >> SURFACE_SHIFT {
        1 => Surface::Menu, 2 => Surface::Sheet, 3 => Surface::Pop,
        n if n >= TRAY_BASE => Surface::Bar(Island::TrayGroup(u16::try_from(n - TRAY_BASE).ok()?)),
        n => Surface::Bar(*Island::ALL.get(n.checked_sub(4)?)?),
    };
    let p = id & PART_MASK;
    let part = if p == GROUP { Part::Group } else if p & 0x40000 != 0 { return None; }
        else if p & BODY != 0 { Part::Body(p & INDEX_MASK) } else { Part::Chrome(p & INDEX_MASK) };
    Some((surface, part))
}
pub fn runtime_parts(id: usize) -> Option<(i32, i32)> {
    decode(id)?;
    // Split the combined 37-bit ID into full 32-bit-compatible UIA components.
    Some((i32::try_from(id >> SURFACE_SHIFT).ok()?, i32::try_from(id & PART_MASK).ok()?))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_tab_directions_anchor_to_the_actual_active_field() {
        assert_eq!(step(14, None, Some(4), true), Some(3));
        assert_eq!(step(14, None, Some(4), false), Some(5));
        assert_eq!(step(14, Some(7), Some(4), true), Some(6));
        assert_eq!(step(14, None, Some(0), true), Some(13));
        assert_eq!(step(14, None, Some(13), false), Some(0));
        assert_eq!(step(14, None, None, true), Some(13));
        assert_eq!(step(14, None, None, false), Some(0));
        assert_eq!(step(0, None, None, false), None);
    }
    #[test]
    fn detached_groups_never_alias_status_or_each_other_even_at_high_ids() {
        let mut unique = std::collections::HashSet::new();
        let mut runtime = std::collections::HashSet::new();
        let slots = [Surface::Menu, Surface::Sheet, Surface::Pop].into_iter()
            .chain(Island::ALL.iter().copied().map(Surface::Bar))
            .chain([0,1,2,2048,4096,32768,u16::MAX].into_iter().map(|i|Surface::Bar(Island::TrayGroup(i))));
        for slot in slots {
            for part in [Part::Group,Part::Chrome(0),Part::Chrome(7),Part::Body(0),Part::Body(INDEX_MASK)] {
                let id=encode(slot,part).unwrap();
                assert_eq!(decode(id),Some((slot,part)));
                assert!(unique.insert(id));
                assert!(runtime.insert(runtime_parts(id).unwrap()));
            }
        }
        assert_eq!(encode(Surface::Pop,Part::Body(INDEX_MASK+1)),None);
        assert_eq!(decode(0),None);
        assert_eq!(decode((3<<SURFACE_SHIFT)|0x40000),None);
    }
}
