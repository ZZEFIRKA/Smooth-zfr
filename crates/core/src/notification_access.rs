//! Notification listener access lifecycle, separated from Windows and private data.
use std::collections::HashSet;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status { Unknown, Denied, Initial, Ready }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge { None, Denied, Granted }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Publish { None, Initial, Changed }
pub struct Access { status: Status, generation: u64 }
impl Default for Access {
    fn default() -> Self { Self { status: Status::Unknown, generation: 0 } }
}
impl Access {
    pub fn observe(&mut self, allowed: bool) -> Edge {
        if allowed {
            if matches!(self.status, Status::Unknown | Status::Denied) {
                let Some(next) = self.generation.checked_add(1) else {
                    self.status = Status::Denied;
                    return Edge::Denied;
                };
                self.generation = next;
                self.status = Status::Initial;
                Edge::Granted
            } else { Edge::None }
        } else if self.status != Status::Denied {
            self.status = Status::Denied;
            Edge::Denied
        } else { Edge::None }
    }
    pub fn can_read(&self) -> bool { matches!(self.status, Status::Initial | Status::Ready) }
    /// Do not execute a command queued under a previously revoked grant.
    pub fn can_command(&self) -> bool { self.status == Status::Ready }
    pub fn lease(&self) -> Option<u64> { self.can_command().then_some(self.generation) }
    pub fn command_matches(&self, lease: u64) -> bool { self.lease() == Some(lease) }
    pub fn initial(&self) -> bool { self.status == Status::Initial }
    pub fn snapshot(&mut self, changed: bool, force: bool) -> Publish {
        match self.status {
            Status::Initial => {
                self.status = Status::Ready;
                Publish::Initial
            }
            Status::Ready if changed || force => Publish::Changed,
            _ => Publish::None,
        }
    }
}
/// Baseline all raw IDs, including entries whose bodies have not reached the
/// database yet. A genuinely new ID is announced once its usable text arrives.
#[derive(Default)]
pub struct Seen { ids: HashSet<u32> }
impl Seen {
    pub fn observe(&mut self, initial: bool, raw: &[u32], visible: &[u32]) -> Vec<u32> {
        let raw: HashSet<_> = raw.iter().copied().collect();
        if initial {
            self.ids = raw;
            return vec![];
        }
        self.ids.retain(|id| raw.contains(id));
        visible.iter().copied().filter(|id| raw.contains(id) && self.ids.insert(*id)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_grant_must_publish_and_make_commands_available_only_after_snapshot() {
        let mut a = Access::default();
        assert_eq!(a.observe(false), Edge::Denied);
        assert!(!a.can_read() && !a.can_command());
        assert_eq!(a.observe(true), Edge::Granted);
        assert!(a.can_read() && a.initial() && !a.can_command());
        assert_eq!(a.snapshot(false, false), Publish::Initial);
        assert!(a.can_command() && !a.initial());
    }
    #[test]
    fn revocation_is_a_single_edge_and_clears_authority_before_any_command() {
        let mut a = Access::default();
        a.observe(true); a.snapshot(true, false);
        assert_eq!(a.observe(false), Edge::Denied);
        assert!(!a.can_read() && !a.can_command());
        assert_eq!(a.observe(false), Edge::None);
        assert_eq!(a.snapshot(true, true), Publish::None);
        assert_eq!(a.observe(true), Edge::Granted);
        assert!(a.initial() && !a.can_command());
        assert_eq!(a.snapshot(true, false), Publish::Initial, "old backlog is not new");
    }
    #[test]
    fn revocation_during_inflight_read_cannot_publish_private_snapshot() {
        let mut a = Access::default();
        a.observe(true);
        assert!(a.can_read());
        a.observe(false);
        assert_eq!(a.snapshot(true, false), Publish::None);
    }
    #[test]
    fn old_raw_but_unparsed_baseline_ids_never_turn_into_new_toasts() {
        let mut seen = Seen::default();
        assert!(seen.observe(true, &[10, 11], &[10]).is_empty());
        assert!(seen.observe(false, &[10, 11, 12], &[10, 11]).is_empty());
        assert_eq!(seen.observe(false, &[10, 11, 12], &[11, 12]), vec![12]);
        assert!(seen.observe(false, &[10, 11, 12], &[10, 11, 12]).is_empty());
        assert!(seen.observe(false, &[10, 12], &[10, 12]).is_empty());
        assert_eq!(seen.observe(false, &[10, 11, 12], &[10, 11, 12]), vec![11]);
    }
    #[test]
    fn queued_dismiss_and_clear_from_old_grant_are_never_authorized_by_new_grant() {
        let mut a = Access::default();
        a.observe(true);
        assert_eq!(a.snapshot(false, false), Publish::Initial);
        let old = a.lease().unwrap();
        assert!(a.command_matches(old));
        a.observe(false);
        assert!(!a.command_matches(old));
        a.observe(true);
        assert!(!a.command_matches(old));
        a.snapshot(false, false);
        let new = a.lease().unwrap();
        assert_ne!(old, new);
        assert!(!a.command_matches(old));
        assert!(a.command_matches(new));
    }
    #[test]
    fn explicit_command_refresh_publishes_even_if_windows_did_not_dismiss() {
        let mut a = Access::default();
        a.observe(true);
        a.snapshot(true, false);
        assert_eq!(a.observe(true), Edge::None);
        assert_eq!(a.snapshot(false, false), Publish::None);
        assert_eq!(a.snapshot(false, true), Publish::Changed);
    }
}
