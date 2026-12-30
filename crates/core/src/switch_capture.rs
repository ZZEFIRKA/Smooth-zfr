//! Physical Alt+Tab capture ownership, shared by the hook and the UI thread.
//! A completed short gesture remains eligible to be consumed from the queue;
//! ending it can never clear the capture of a later physical gesture.
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};

pub struct SwitchCapture {
    issued: AtomicU64,
    active: AtomicU64,
    dismissed: AtomicU64,
}
impl Default for SwitchCapture {
    fn default() -> Self { Self::new() }
}
impl SwitchCapture {
    pub const fn new() -> Self {
        Self { issued: AtomicU64::new(0), active: AtomicU64::new(0), dismissed: AtomicU64::new(0) }
    }
    pub fn active(&self) -> u64 { self.active.load(SeqCst) }
    /// Latest physically issued identity, even after its actual Alt release.
    pub fn issued(&self) -> u64 { self.issued.load(SeqCst) }
    pub fn eligible(&self, id: u64) -> bool {
        id != 0 && id > self.dismissed.load(SeqCst) && id <= self.issued.load(SeqCst)
    }
    /// A repeat of the exact still-held gesture, or create a new one if the
    /// input snapshot saw no active capture. A stale repeat cannot resurrect a
    /// capture that an explicit UI action has dismissed.
    pub fn start(&self, expected: u64) -> Option<u64> {
        if expected != 0 {
            return (self.active() == expected && self.eligible(expected)).then_some(expected);
        }
        if self.active() != 0 { return None; }
        let id = self.issued.fetch_update(SeqCst, SeqCst, |v| v.checked_add(1)).ok()? + 1;
        if !self.eligible(id) || self.active.compare_exchange(0, id, SeqCst, SeqCst).is_err() { return None; }
        if !self.eligible(id) {
            // Dismiss raced with issuance. Undo our capture only, not a newer one.
            self.release(id);
            return None;
        }
        Some(id)
    }
    /// Physical last-Alt release, or a finished/dismissed matching UI session.
    /// Normal physical completion does not revoke its already-queued action.
    pub fn release(&self, id: u64) -> bool {
        id != 0 && self.active.compare_exchange(id, 0, SeqCst, SeqCst).is_ok()
    }
    /// Reject just this and older issued gestures, preserving any later capture
    /// that may already have started while the UI was handling the old one.
    pub fn dismiss_through(&self, id: u64) {
        let id = id.min(self.issued.load(SeqCst));
        self.dismissed.fetch_max(id, SeqCst);
        let mut active = self.active();
        while active != 0 && active <= id {
            match self.active.compare_exchange(active, 0, SeqCst, SeqCst) {
                Ok(_) => break,
                Err(v) => active = v,
            }
        }
    }
    /// An unrelated explicit UI action or a disabled hook invalidates every
    /// gesture issued so far, including quick ones still in the message queue.
    pub fn dismiss_all(&self) { self.dismiss_through(self.issued.load(SeqCst)); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delayed_completion_of_a_cannot_clear_held_b() {
        let c = SwitchCapture::new();
        let a = c.start(0).unwrap();
        assert!(c.release(a)); // physical release posts Done A, still queued
        let b = c.start(0).unwrap();
        assert_ne!(a,b);
        assert!(c.eligible(a)); // fast A still gets its own completion
        assert!(!c.release(a)); // delayed UI end of A is not the owner
        assert_eq!(c.active(),b);
        assert_eq!(c.start(b),Some(b));
        assert!(c.release(b)); // physical B up still finishes B
        assert!(c.eligible(b));
    }
    #[test]
    fn dismiss_old_switch_key_does_not_cancel_new_gesture_but_explicit_other_action_does() {
        let c=SwitchCapture::new();
        let a=c.start(0).unwrap(); c.release(a);
        let b=c.start(0).unwrap();
        c.dismiss_through(a);
        assert!(!c.eligible(a)); assert!(c.eligible(b)); assert_eq!(c.active(),b);
        c.dismiss_all();
        assert!(!c.eligible(b)); assert_eq!(c.active(),0); assert_eq!(c.start(b),None);
        let next=c.start(0).unwrap(); assert!(c.eligible(next));
    }
    #[test]
    fn explicit_dismiss_invalidates_a_fast_gesture_even_if_its_capture_has_ended() {
        let c=SwitchCapture::new(); let a=c.start(0).unwrap(); c.release(a);
        c.dismiss_all(); assert!(!c.eligible(a));
        assert_eq!(c.start(a),None);
        let b=c.start(0).unwrap(); assert!(b>a); assert!(c.eligible(b));
    }
}
