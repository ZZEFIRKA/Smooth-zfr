//! Pure crash-guard lifecycle decisions. The Win32 adapter supplies verified
//! parent observations and actually holds the instance slot before restoring.
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParentIdentity { Verified, Gone, Unverified }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParentEnd {
    Gone,
    Exited { code: Option<u32>, observed_for: Duration },
    Unverified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner { Absent, Present, Unknown }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot { Acquired, Busy, Unverified }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recovery { Restore, Settle, None }

/// A generation is recorded before any replacement begins. The original
/// taskbar-state marker keeps its legacy format and is independently restored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token { pub pid: u32, pub created: u64 }
impl Token {
    pub fn new(pid: u32, created: u64) -> Option<Self> {
        (pid != 0 && created != 0).then_some(Self { pid, created })
    }
    pub fn encode(self) -> String { format!("{} {}", self.pid, self.created) }
    pub fn parse(s: &str) -> Option<Self> {
        let (pid, created) = s.split_once(' ')?;
        let token = Self::new(pid.parse().ok()?, created.parse().ok()?)?;
        (token.encode() == s).then_some(token)
    }
}
pub fn generation_matches(expected: Token, current: Option<Token>) -> bool { current == Some(expected) }

pub const PANIC: u32 = 101;
pub const WORKER_WAIT: Duration = Duration::from_secs(5);
pub const READY_WAIT: Duration = Duration::from_secs(2);
pub const WORKER_KILL_GRACE: Duration = Duration::from_millis(500);
/// Longer than one bounded recovery worker, including termination grace.
/// Still below the updater's existing 20-second boot gate.
pub const START_WAIT: Duration = Duration::from_secs(9);

pub fn parent_identity(expected: u64, observed: Option<u64>, verified_image_session: bool) -> ParentIdentity {
    if expected == 0 { return ParentIdentity::Unverified; }
    match observed {
        Some(actual) if actual != expected => ParentIdentity::Gone,
        Some(_) if verified_image_session => ParentIdentity::Verified,
        _ => ParentIdentity::Unverified,
    }
}
pub fn may_recover(parent: ParentEnd, owner: Owner, saved: bool, settle_pending: bool) -> bool {
    owner == Owner::Absent && match parent {
        ParentEnd::Gone => saved,
        ParentEnd::Exited { .. } => saved || settle_pending,
        ParentEnd::Unverified => false,
    }
}
pub fn recovery(slot: Slot, saved: bool, settle_pending: bool) -> Recovery {
    if slot != Slot::Acquired { return Recovery::None; }
    if saved { Recovery::Restore } else if settle_pending { Recovery::Settle } else { Recovery::None }
}
pub fn should_restart(parent: ParentEnd, owner: Owner) -> bool {
    owner == Owner::Absent && matches!(parent, ParentEnd::Exited { code: Some(c), observed_for }
        if (c == PANIC || c >= 0xC000_0000) && observed_for > Duration::from_secs(60))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn crash() -> ParentEnd {
        ParentEnd::Exited { code: Some(101), observed_for: Duration::from_secs(120) }
    }
    #[test]
    fn normal_start_has_time_to_claim_slot_after_a_bounded_old_worker() {
        assert!(START_WAIT > WORKER_WAIT + WORKER_KILL_GRACE + Duration::from_secs(1));
        assert!(START_WAIT + Duration::from_secs(2) + READY_WAIT < Duration::from_secs(20));
    }
    #[test]
    fn durable_generation_prevents_a_stale_guard_even_after_new_owner_exited() {
        let old = Token::new(12, 123).unwrap();
        let newer = Token::new(12, 124).unwrap();
        assert_eq!(Token::parse(&old.encode()), Some(old));
        assert!(generation_matches(old, Some(old)));
        assert!(!generation_matches(old, Some(newer)));
        assert!(!generation_matches(old, None));
        for bad in ["0 123", "12 0", "12 123 extra", " 12 123", "12 0123", "12 123
"] {
            assert!(Token::parse(bad).is_none(), "{bad:?}");
        }
    }
    #[test]
    fn a_reused_pid_is_not_the_old_parent_and_denied_queries_are_unverified() {
        assert_eq!(parent_identity(42, Some(42), true), ParentIdentity::Verified);
        assert_eq!(parent_identity(42, Some(43), true), ParentIdentity::Gone);
        assert_eq!(parent_identity(42, None, true), ParentIdentity::Unverified);
        assert_eq!(parent_identity(42, Some(42), false), ParentIdentity::Unverified);
        assert_eq!(parent_identity(0, Some(0), true), ParentIdentity::Unverified);
    }
    #[test]
    fn late_or_unverified_guard_never_recover_against_new_or_unknown_owner() {
        assert!(!may_recover(ParentEnd::Gone, Owner::Present, true, false));
        assert!(!may_recover(ParentEnd::Gone, Owner::Unknown, true, false));
        assert!(!may_recover(ParentEnd::Unverified, Owner::Absent, true, true));
        assert!(may_recover(ParentEnd::Gone, Owner::Absent, true, false));
        assert!(!may_recover(ParentEnd::Gone, Owner::Absent, false, true));
        assert!(may_recover(crash(), Owner::Absent, false, true));
        assert!(!may_recover(crash(), Owner::Present, true, true));
        assert!(!may_recover(crash(), Owner::Unknown, true, true));
    }
    #[test]
    fn recovery_effects_require_actual_exclusive_slot_and_saved_state() {
        for slot in [Slot::Busy, Slot::Unverified] {
            assert_eq!(recovery(slot, true, true), Recovery::None);
            assert_eq!(recovery(slot, false, true), Recovery::None);
        }
        assert_eq!(recovery(Slot::Acquired, true, false), Recovery::Restore);
        assert_eq!(recovery(Slot::Acquired, false, true), Recovery::Settle);
        assert_eq!(recovery(Slot::Acquired, false, false), Recovery::None);
    }
    #[test]
    fn only_verified_long_lived_crash_without_a_new_owner_can_restart() {
        assert!(should_restart(crash(), Owner::Absent));
        assert!(!should_restart(crash(), Owner::Present));
        assert!(!should_restart(crash(), Owner::Unknown));
        assert!(!should_restart(ParentEnd::Gone, Owner::Absent));
        assert!(!should_restart(ParentEnd::Unverified, Owner::Absent));
        assert!(!should_restart(ParentEnd::Exited { code: Some(101), observed_for: Duration::from_secs(10) }, Owner::Absent));
        assert!(!should_restart(ParentEnd::Exited { code: Some(0), observed_for: Duration::from_secs(120) }, Owner::Absent));
        assert!(!should_restart(ParentEnd::Exited { code: None, observed_for: Duration::from_secs(120) }, Owner::Absent));
    }
}
