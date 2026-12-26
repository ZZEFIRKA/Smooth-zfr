//! Native-free checks for the existing ConsentStore metadata. No stream or microphone data.
const TICKS_PER_MS: u64 = 10_000; // FILETIME: 100ns
// GetTickCount64 normally has 10–16ms timer resolution. Be conservative near boot.
const CLOCK_GUARD_MS: u64 = 32;
const MAX_SAMPLE_SPAN_MS: u64 = 250;

pub(super) type Times = (Option<u64>, Option<u64>);

/// A pair observed twice under the same open key. Missing/changed values or a
/// nonzero stop do not prove an active record (no guessed zero).
pub(super) fn stable_open(first: Times, second: Times) -> Option<u64> {
    match first {
        (Some(start), Some(0)) if start != 0 && first == second => Some(start),
        _ => None,
    }
}

/// FILETIME boot is an estimate from wall time and uptime, not a process lease.
/// Never move the rejection boundary backwards during this watcher lifetime:
/// changing the system clock must not revive already rejected pre-boot rows.
#[derive(Default)]
pub(super) struct BootGuard {
    not_before: u64,
}
#[derive(Clone, Copy)]
pub(super) struct Window {
    not_before: u64,
    now: u64,
}
impl BootGuard {
    pub fn sample(&mut self, before_ms: u64, now: u64, after_ms: u64) -> Option<Window> {
        if now == 0 || after_ms.checked_sub(before_ms)? > MAX_SAMPLE_SPAN_MS {
            return None;
        }
        // A lower bound on elapsed uptime gives a conservative latest boot.
        // Even a malformed or overflowing clock may not turn into boot=0.
        let elapsed = before_ms.saturating_sub(CLOCK_GUARD_MS).checked_mul(TICKS_PER_MS)?;
        let boot = now.checked_sub(elapsed)?;
        if boot == 0 {
            return None;
        }
        self.not_before = self.not_before.max(boot);
        Some(Window { not_before: self.not_before, now })
    }
}
impl Window {
    pub fn contains(self, start: u64) -> bool {
        start > self.not_before && start <= self.now
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const BOOT: u64 = 500_000_000_000;
    const NOW: u64 = BOOT + 10_000 * TICKS_PER_MS;
    #[test]
    fn preboot_boundary_and_future_are_never_active_but_recent_open_is() {
        let w = BootGuard::default().sample(10_000, NOW, 10_001).unwrap();
        assert!(!w.contains(0));
        assert!(!w.contains(BOOT - 1));
        assert!(!w.contains(BOOT));
        assert!(!w.contains(BOOT + CLOCK_GUARD_MS * TICKS_PER_MS));
        assert!(w.contains(BOOT + 100 * TICKS_PER_MS));
        assert!(w.contains(NOW));
        assert!(!w.contains(NOW + 1));
    }
    #[test]
    fn clock_failure_never_invents_zero_boot() {
        let mut g = BootGuard::default();
        assert!(g.sample(10, 0, 10).is_none());
        assert!(g.sample(11, NOW, 10).is_none());
        assert!(g.sample(10, NOW, 261).is_none());
        assert!(g.sample(u64::MAX, NOW, u64::MAX).is_none());
        assert!(g.sample(10_000, 1, 10_000).is_none());
        assert!(g.sample(100, 68 * TICKS_PER_MS, 100).is_none());
        assert!(g.sample(10_000, NOW, 10_001).unwrap().contains(NOW));
    }
    #[test]
    fn clock_rollback_cannot_revive_a_known_old_open_record() {
        let mut g = BootGuard::default();
        let old = BOOT - 100 * TICKS_PER_MS;
        assert!(!g.sample(10_000, NOW, 10_001).unwrap().contains(old));
        let backwards = NOW - 5_000 * TICKS_PER_MS;
        assert!(!g.sample(10_001, backwards, 10_002).unwrap().contains(old));
        assert!(g.sample(10_001, NOW, 10_002).unwrap().contains(NOW));
    }
    #[test]
    fn missing_stopped_and_torn_pairs_are_not_open() {
        let pair = (Some(NOW), Some(0));
        assert_eq!(stable_open(pair, pair), Some(NOW));
        for invalid in [(None, Some(0)), (Some(NOW), None), (Some(0), Some(0)), (Some(NOW), Some(NOW+1))] {
            assert_eq!(stable_open(invalid, invalid), None);
            assert_eq!(stable_open(pair, invalid), None);
        }
        assert_eq!(stable_open(pair, (Some(NOW+1), Some(0))), None);
    }
}
