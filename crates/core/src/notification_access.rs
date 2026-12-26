//! Notification listener access lifecycle, separated from Windows and private data.
use std::collections::{HashSet, VecDeque};
use std::hash::Hash;
use std::sync::atomic::{AtomicU64, Ordering};

// A fresh worker is a fresh authority, even after an application-level OFF→ON.
// Zero is never a grant; exhaustion fails closed rather than aliasing a lease.
static NEXT_LEASE: AtomicU64 = AtomicU64::new(0);
fn next_lease() -> Option<u64> {
    NEXT_LEASE.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_add(1)).ok()?.checked_add(1)
}

/// The exact native creation time (100ns FILETIME ticks), not the displayed
/// rounded Unix seconds. An ID is recycled by Windows; a timestamp alone is
/// also not enough to distinguish senders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Arrival { pub id: u32, pub ticks: i64 }
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct NoteKey { pub arrival: Arrival, pub aumid: String }
impl std::fmt::Debug for NoteKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NoteKey").field("arrival", &self.arrival).finish_non_exhaustive()
    }
}
impl NoteKey {
    pub fn new(id: u32, ticks: i64, aumid: String) -> Self { Self { arrival: Arrival { id, ticks }, aumid } }
    /// Exact received identity can be suppressed inside Smooth even when
    /// Windows does not name its sender. Native deletion still needs a sender.
    fn received(&self) -> bool { self.arrival.id != 0 && self.arrival.ticks > 0 }
    pub fn native(&self) -> bool { self.received() && !self.aumid.is_empty() }
}
/// Exact session-only dismissal identities may survive an idle worker. No
/// body, title, URL, image, or code is cached here or saved to disk. A bounded
/// oldest-first list cannot suppress a later recycled ID/time/sender.
#[derive(Default)]
pub struct Dismissed { keys: HashSet<NoteKey>, order: VecDeque<NoteKey> }
impl Dismissed {
    const MAX: usize = 4096;
    pub fn contains(&self, key: &NoteKey) -> bool { self.keys.contains(key) }
    pub fn add_visible(&mut self, requested: &[NoteKey], visible: &[NoteKey]) -> Vec<NoteKey> {
        // Clear is an exact pre-click snapshot, never whatever arrived after it.
        let allowed: HashSet<_> = visible.iter().collect();
        let mut added = vec![];
        for k in requested.iter().filter(|k| k.received() && allowed.contains(k)).take(Self::MAX) {
            if self.keys.insert(k.clone()) {
                self.order.push_back(k.clone());
                if self.order.len() > Self::MAX {
                    if let Some(old) = self.order.pop_front() { self.keys.remove(&old); }
                }
                added.push(k.clone());
            }
        }
        added
    }
    pub fn clear(&mut self) { self.keys.clear(); self.order.clear(); }
}
/// Application-level lifecycle. A new demand cannot consume a queued event
/// from the previous worker, even if its native grant had the same state.
#[derive(Default)]
pub struct DemandEpoch { serial: u64, active: Option<u64> }
impl DemandEpoch {
    pub fn start(&mut self) -> Option<u64> {
        if self.active.is_some() { return self.active; }
        self.serial = self.serial.checked_add(1)?;
        self.active = Some(self.serial);
        self.active
    }
    pub fn stop(&mut self) { self.active = None; }
    pub fn accepts(&self, generation: u64) -> bool { self.active == Some(generation) }
}
/// A local app visibility switch and an OS grant are independent. The fixed
/// pill may reveal itself over an idle/auto-hidden bar, but never over a
/// fullscreen covered monitor. The Home list and its unread tab are consumers
/// only while their current panel is actually shown.
pub fn needs_notifications(enabled: bool, home_enabled: bool, rendered_home: bool,
    pill_enabled: bool, code_enabled: bool, eligible_pill: bool) -> bool {
    enabled && (home_enabled && rendered_home || (pill_enabled || code_enabled) && eligible_pill)
}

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
                let Some(next) = next_lease() else {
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
pub struct Seen<T: Eq + Hash + Copy> { ids: HashSet<T> }
impl<T: Eq + Hash + Copy> Default for Seen<T> { fn default() -> Self { Self { ids: HashSet::new() } } }
impl<T: Eq + Hash + Copy> Seen<T> {
    pub fn observe(&mut self, initial: bool, raw: &[T], visible: &[T]) -> Vec<T> {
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
    fn key(id: u32, ticks: i64, sender: &str) -> NoteKey { NoteKey::new(id, ticks, sender.into()) }
    #[test]
    fn exact_dismissal_does_not_hide_reused_id_or_unseen_arrival() {
        let old = key(7, 100, "Fixture");
        let later = key(7, 101, "Fixture");
        let other_sender = key(7, 100, "Other");
        let unseen = key(8, 102, "Fixture");
        let mut gone = Dismissed::default();
        assert_eq!(gone.add_visible(&[old.clone(), unseen.clone()], &[old.clone()]), vec![old.clone()]);
        assert!(gone.contains(&old));
        assert!(!gone.contains(&later) && !gone.contains(&other_sender) && !gone.contains(&unseen));
        assert!(gone.add_visible(&[later.clone()], &[old.clone()]).is_empty());
        let unknown = key(8, 102, "");
        assert!(!unknown.native());
        assert_eq!(gone.add_visible(&[unknown.clone()], &[unknown.clone()]), vec![unknown.clone()]);
        assert!(gone.contains(&unknown) && !gone.contains(&unseen), "unknown sender may be locally hidden, not authorize native deletion or a later attributed note");
        gone.clear();
        assert!(!gone.contains(&old));
    }
    #[test]
    fn same_id_new_creation_is_not_old_backlog() {
        let a = Arrival { id: 7, ticks: 111 };
        let b = Arrival { id: 7, ticks: 112 };
        let mut seen = Seen::default();
        assert!(seen.observe(true, &[a], &[a]).is_empty());
        assert_eq!(seen.observe(false, &[b], &[b]), vec![b]);
    }
    #[test]
    fn reopened_worker_cannot_reuse_old_grant() {
        let mut first = Access::default();
        first.observe(true); first.snapshot(true, false);
        let old = first.lease().unwrap();
        let mut second = Access::default();
        second.observe(true); second.snapshot(true, false);
        assert!(!second.command_matches(old));
    }
    #[test]
    fn queued_worker_publications_are_invalid_across_demand_changes() {
        let mut d = DemandEpoch::default();
        let a = d.start().unwrap();
        assert!(d.accepts(a));
        d.stop();
        assert!(!d.accepts(a));
        let b = d.start().unwrap();
        assert!(!d.accepts(a) && d.accepts(b));
        d.stop();
        assert!(!d.accepts(b));
    }
    #[test]
    fn only_a_current_home_or_available_pill_consumer_needs_a_listener() {
        assert!(!needs_notifications(false, true, true, true, true, true));
        assert!(!needs_notifications(true, true, false, false, false, true));
        assert!(!needs_notifications(true, false, true, true, true, false));
        assert!(needs_notifications(true, true, true, false, false, false));
        assert!(needs_notifications(true, false, false, true, false, true));
        assert!(needs_notifications(true, false, false, false, true, true));
    }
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
