//! The Alt+Tab gesture's identity snapshot, independent of filtered visibility.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Target {
    pub hwnd: isize,
    pub pid: u32,
}
pub(crate) const NO_SELECTION: usize = usize::MAX;

#[derive(Default)]
pub(crate) struct SwitchSession {
    active: bool,
    targets: Vec<Target>,
}
impl SwitchSession {
    pub fn begin(&mut self, targets: Vec<Target>) {
        self.active = true;
        self.targets = targets;
    }
    pub fn needs_seed(&self) -> bool {
        !self.active
    }
    pub fn active(&self) -> bool {
        self.active
    }
    pub fn has_targets(&self) -> bool {
        !self.targets.is_empty()
    }
    pub fn handles(&self) -> impl Iterator<Item = isize> + '_ {
        self.targets.iter().map(|t| t.hwnd)
    }
    pub fn remove(&mut self, hwnd: isize) {
        self.targets.retain(|t| t.hwnd != hwnd);
    }
    pub fn target(&self, hwnd: isize) -> Option<Target> {
        self.targets.iter().find(|t| t.hwnd == hwnd).copied()
    }
    /// Preserve snapshot order and the selected actual window. If the selected
    /// identity vanishes, leave no selection until the user explicitly chooses.
    pub fn retain_live(&mut self, live: impl IntoIterator<Item = Target>, shown: &mut Vec<isize>, selected: &mut usize) -> bool {
        if !self.active {
            return false;
        }
        let live: std::collections::HashSet<_> = live.into_iter().collect();
        let previous = shown.get(*selected).copied();
        let before = (self.targets.len(), shown.len(), *selected);
        self.targets.retain(|t| live.contains(t));
        shown.retain(|h| self.target(*h).is_some());
        *selected = previous.and_then(|h| shown.iter().position(|v| *v == h)).unwrap_or(NO_SELECTION);
        before != (self.targets.len(), shown.len(), *selected)
    }
    pub fn end(&mut self) {
        self.active = false;
        self.targets.clear();
    }
}
/// Typing is an explicit selection action. Keep the old choice if still visible,
/// otherwise select the first actual match (and never select an empty result).
pub(crate) fn select_filtered(old: &[isize], selected: usize, new: &[isize]) -> usize {
    old.get(selected).and_then(|h| new.iter().position(|v| v == h)).unwrap_or(if new.is_empty() { NO_SELECTION } else { 0 })
}
pub(crate) fn cycle(selected: usize, n: usize, by: isize) -> usize {
    if n == 0 {
        NO_SELECTION
    } else if selected >= n {
        if by < 0 {
            n - 1
        } else {
            0
        }
    } else {
        (selected as isize + by).rem_euclid(n as isize) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn target(hwnd: isize, pid: u32) -> Target {
        Target { hwnd, pid }
    }
    #[test]
    fn empty_filter_or_all_closed_windows_are_not_a_new_gesture() {
        let mut s = SwitchSession::default();
        assert!(s.needs_seed());
        s.begin(vec![target(10, 1)]);
        assert!(!s.needs_seed());
        assert!(!s.needs_seed(), "filter has no matches, do not clear it or reseed from the desktop");
        let mut shown = vec![10];
        let mut selected = 0;
        s.retain_live([], &mut shown, &mut selected);
        assert!(shown.is_empty());
        assert!(!s.needs_seed(), "all windows closed while Alt remains down");
        s.end();
        assert!(s.needs_seed());
    }
    #[test]
    fn vanished_or_reused_identity_cannot_be_selected_from_the_old_snapshot() {
        let mut s = SwitchSession::default();
        s.begin(vec![target(10, 1), target(20, 2), target(30, 3)]);
        let mut shown = vec![10, 20, 30];
        let mut selected = 1;
        assert!(s.retain_live([target(20, 2), target(30, 3), target(40, 4)], &mut shown, &mut selected));
        assert_eq!((shown.as_slice(), selected), (&[20, 30][..], 0), "unrelated disappearance preserves selected identity");
        assert!(s.target(40).is_none(), "new app is not a surprise mid-gesture tile");
        assert!(s.retain_live([target(20, 99), target(30, 3)], &mut shown, &mut selected));
        assert_eq!(shown, vec![30]);
        assert!(s.target(20).is_none(), "same numeric HWND in another process is not the original window");
        assert_eq!(selected, NO_SELECTION, "Alt-up must not activate a different window after chosen target vanished");
    }
    #[test]
    fn navigation_after_lost_selection_requires_a_new_explicit_choice() {
        assert_eq!(cycle(NO_SELECTION, 3, 1), 0);
        assert_eq!(cycle(NO_SELECTION, 3, -1), 2);
        assert_eq!(cycle(NO_SELECTION, 0, 1), NO_SELECTION);
    }
    #[test]
    fn filtering_keeps_selected_window_if_it_still_matches() {
        assert_eq!(select_filtered(&[10, 20, 30], 1, &[10, 20]), 1);
        assert_eq!(select_filtered(&[10, 20, 30], 1, &[30]), 0);
        assert_eq!(select_filtered(&[10, 20, 30], 1, &[]), NO_SELECTION);
    }
}
