//! An immutable target bound to a result index at render time. The index is
//! only a hint; the target must still match when the action is activated.
#[derive(Clone, Debug, PartialEq)]
pub struct Binding<K> {
    pub index: usize,
    pub key: K,
    pub selected_only: bool,
}
pub const NO_SELECTION: usize = usize::MAX;

impl<K: PartialEq> Binding<K> {
    pub fn resolve(&self, len: usize, selected: usize, key_at: impl Fn(usize) -> Option<K>) -> Option<usize> {
        let matches = |i: usize| i < len && key_at(i).as_ref() == Some(&self.key);
        if self.selected_only {
            return matches(selected).then_some(selected);
        }
        if matches(self.index) {
            return Some(self.index);
        }
        let mut found = (0..len).filter(|&i| matches(i));
        let first = found.next()?;
        found.next().is_none().then_some(first)
    }
}
pub fn after_refresh<K: PartialEq>(previous: usize, key: Option<K>, len: usize, key_at: impl Fn(usize) -> Option<K>) -> usize {
    if previous == NO_SELECTION { return NO_SELECTION; }
    match key {
        Some(key) => Binding { index: previous, key, selected_only: false }.resolve(len, previous, key_at).unwrap_or(NO_SELECTION),
        None => 0, // fresh query with no previous results may select its first result
    }
}
pub fn next(selected: usize, len: usize, up: bool) -> usize {
    if len == 0 { return NO_SELECTION; }
    if selected >= len { return if up { len - 1 } else { 0 }; }
    if up { if selected == 0 { len - 1 } else { selected - 1 } }
    else if selected == len - 1 { 0 } else { selected + 1 }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn b(index: usize, key: &'static str, selected_only: bool) -> Binding<&'static str> {
        Binding { index, key, selected_only }
    }
    fn resolve(binding: &Binding<&str>, selected: usize, rows: &[&str]) -> Option<usize> {
        binding.resolve(rows.len(), selected, |i| rows.get(i).copied())
    }
    #[test]
    fn stale_result_index_cannot_launch_a_different_target() {
        let old = b(0, "app:calendar", false);
        assert_eq!(resolve(&old, 0, &["shutdown", "app:calendar"]), Some(1));
        assert_eq!(resolve(&old, 0, &["shutdown", "app:mail"]), None);
        assert_eq!(resolve(&old, 0, &["other", "app:calendar", "app:calendar"]), None);
    }
    #[test]
    fn wide_card_requires_the_same_selected_result() {
        let old = b(0, "app:calendar", true);
        assert_eq!(resolve(&old, 0, &["app:mail", "app:calendar"]), None);
        assert_eq!(resolve(&old, 1, &["app:mail", "app:calendar"]), Some(1));
    }
    #[test]
    fn asynchronous_reorder_preserves_selection_or_leaves_none() {
        assert_eq!(after_refresh(0, Some("file:a"), 2, |i| ["file:b", "file:a"].get(i).copied()), 1);
        assert_eq!(after_refresh(0, Some("file:a"), 1, |i| ["shutdown"].get(i).copied()), NO_SELECTION);
        assert_eq!(after_refresh(NO_SELECTION, None::<&str>, 1, |i| ["file:b"].get(i).copied()), NO_SELECTION);
        assert_eq!(after_refresh(0, None::<&str>, 3, |i| ["file:a","file:b","file:c"].get(i).copied()), 0);
        assert_eq!(next(NO_SELECTION, 3, false), 0);
        assert_eq!(next(NO_SELECTION, 3, true), 2);
        assert_eq!(next(2, 3, false), 0);
        assert_eq!(next(0, 3, true), 2);
    }
}
