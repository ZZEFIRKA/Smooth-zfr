//! A foreground-triggered UAC request has one bounded, revocable receipt.
//! This is an in-process launch decision only, not part of the helper wire.
use std::{
    sync::{OnceLock, atomic::{AtomicU8, Ordering::SeqCst}},
    time::{Duration, Instant},
};

const PROBE_INTERVAL: Duration = Duration::from_secs(1);
const AUTO_AGE: Duration = Duration::from_secs(2);

pub(super) fn authoritative(cache: &OnceLock<bool>, read: impl FnOnce() -> Option<bool>) -> Option<bool> {
    if let Some(value) = cache.get() { return Some(*value); }
    let value = read()?;
    Some(*cache.get_or_init(|| value))
}

pub(super) struct Probe<T> { last: Option<Instant>, medium: Option<T> }
impl<T> Default for Probe<T> {
    fn default() -> Self { Self { last: None, medium: None } }
}
impl<T: Eq> Probe<T> {
    pub(super) fn due(&mut self, now: Instant) -> bool {
        if self.last.is_some_and(|last| now.saturating_duration_since(last) < PROBE_INTERVAL) { return false; }
        self.last = Some(now);
        true
    }
    /// The caller supplies a fresh native birth, never a cached or PID-only observation.
    pub(super) fn known_non_elevated(&self, current: &T) -> bool { self.medium.as_ref() == Some(current) }
    pub(super) fn observe(&mut self, current: T, elevated: Option<bool>) {
        self.medium = (elevated == Some(false)).then_some(current);
    }
}

pub(super) fn fresh(observed: Instant, now: Instant) -> bool {
    now.checked_duration_since(observed).is_some_and(|age| age <= AUTO_AGE)
}

const PENDING: u8 = 0;
const REVOKED: u8 = 1;
const SUBMITTED: u8 = 2;

#[derive(Default)]
pub(super) struct Launch(AtomicU8);
impl Launch {
    pub(super) fn revoke(&self) {
        let _ = self.0.compare_exchange(PENDING, REVOKED, SeqCst, SeqCst);
    }
    pub(super) fn pending(&self) -> bool { self.0.load(SeqCst) == PENDING }
    /// This transition is immediately followed by the sole native call.
    /// No later failure or uncertain return can rearm it.
    pub(super) fn submit(&self) -> bool {
        self.0.compare_exchange(PENDING, SUBMITTED, SeqCst, SeqCst).is_ok()
    }
}

#[test]
fn unknown_own_token_is_never_cached_as_negative() {
    let own = OnceLock::new();
    assert_eq!(authoritative(&own, || None), None);
    assert_eq!(authoritative(&own, || Some(false)), Some(false));
    assert_eq!(authoritative(&own, || panic!("authoritative result is cached")), Some(false));
}

#[test]
fn unknown_foreground_retries_boundedly_and_identity_invalidates_a_negative() {
    let mut p = Probe::default();
    let now = Instant::now();
    let old = (7, 42, 3, 10, 11); // HWND/PID/thread/process birth/thread birth
    assert!(p.due(now));
    p.observe(old, None);
    assert!(!p.known_non_elevated(&old));
    assert!(!p.due(now + Duration::from_millis(999)));
    assert!(p.due(now + Duration::from_secs(1)));
    p.observe(old, Some(true));
    assert!(!p.known_non_elevated(&old));
    p.observe(old, Some(false));
    assert!(p.known_non_elevated(&old));
    assert!(!p.known_non_elevated(&(7, 42, 3, 12, 13)));
    assert!(!p.known_non_elevated(&(8, 42, 3, 10, 11)));
}

#[test]
fn permit_cannot_be_submitted_after_revoke_or_rearmed_after_possible_uac() {
    let cancelled = Launch::default();
    assert!(cancelled.pending()); // worker has already started its final native proof
    cancelled.revoke(); // quit arrives while the proof is in flight
    assert!(!cancelled.pending() && !cancelled.submit());
    let committed = Launch::default();
    assert!(committed.pending() && committed.submit());
    committed.revoke();
    assert!(!committed.pending() && !committed.submit());
}

#[test]
fn future_and_expired_receipts_cannot_authorize_launch() {
    let now = Instant::now();
    assert!(fresh(now, now + Duration::from_secs(2)));
    assert!(!fresh(now, now + Duration::from_millis(2001)));
    assert!(!fresh(now + Duration::from_millis(1), now));
}
