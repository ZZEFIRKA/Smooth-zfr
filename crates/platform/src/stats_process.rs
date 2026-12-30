//! CPU accounting identity. Process IDs, creation FILETIMEs and monotonic
//! sample epochs must all agree before a previous timing can be reused.
use std::{collections::HashMap, time::{Duration, Instant}};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Times { created: u64, used: u64 }
impl Times {
    pub fn new(created: u64, kernel: u64, user: u64) -> Option<Self> {
        if created == 0 { return None; }
        Some(Self { created, used: kernel.checked_add(user)? })
    }
}

/// A group is known only when every identified member supplied that metric.
/// Never turn an unreadable process, reset PID, or first epoch into zero usage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Totals { pub cpu: Option<f32>, pub memory: Option<u64> }
impl Default for Totals {
    fn default() -> Self { Self { cpu: Some(0.0), memory: Some(0) } }
}
impl Totals {
    pub fn add(&mut self, cpu: Option<f32>, memory: Option<u64>) {
        self.cpu = self.cpu.zip(cpu).and_then(|(a,b)| {
            let sum=a+b;
            (sum.is_finite() && b >= 0.0).then_some(sum.min(1.0))
        });
        self.memory = self.memory.zip(memory).and_then(|(a,b)| a.checked_add(b));
    }
}
/// Natural ascending order, so reverse sorting puts known quantities (even
/// measured zero) ahead of missing values.
pub(super) fn compare_cpu(a: Option<f32>, b: Option<f32>) -> std::cmp::Ordering {
    match (a,b) {
        (Some(a),Some(b)) => a.total_cmp(&b),
        (Some(_),None) => std::cmp::Ordering::Greater,
        (None,Some(_)) => std::cmp::Ordering::Less,
        (None,None) => std::cmp::Ordering::Equal,
    }
}

#[derive(Default)]
pub(super) struct History {
    sample: Option<(Instant, u64)>,
    rows: HashMap<u32, Times>,
}
impl History {
    pub fn clear(&mut self) { *self = Self::default(); }
    pub fn elapsed(&self, at: Instant, total: Option<u64>) -> Option<u64> {
        let (old_at, old_total) = self.sample?;
        let elapsed = at.checked_duration_since(old_at)?;
        if elapsed.is_zero() || elapsed > Duration::from_secs(5) { return None; }
        total?.checked_sub(old_total).filter(|dt| *dt > 0)
    }
    pub fn fraction(&self, pid: u32, times: Times, elapsed: Option<u64>) -> Option<f32> {
        let old = self.rows.get(&pid)?;
        if old.created != times.created { return None; }
        let dt = elapsed.filter(|d| *d > 0)?;
        let used = times.used.checked_sub(old.used)?;
        // A sample with a mismatched measurement interval is not a valid CPU
        // fraction. Never manufacture an above-total percentage by dividing
        // failed system timings, counter resets or a reused PID.
        if used > dt { return None; }
        Some((used as f64 / dt as f64) as f32)
    }
    pub fn finish(&mut self, at: Instant, total: Option<u64>, rows: HashMap<u32, Times>) {
        let Some(total) = total.filter(|t| *t > 0) else { self.clear(); return; };
        self.sample = Some((at, total));
        self.rows = rows;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn time(created:u64, used:u64) -> Times { Times::new(created,used,0).unwrap() }
    #[test]
    fn measured_zero_and_missing_group_contribution_are_distinct() {
        let mut totals=Totals::default();
        totals.add(Some(0.0),Some(0));
        assert_eq!(totals,Totals{cpu:Some(0.0),memory:Some(0)});
        totals.add(Some(0.25),None);
        assert_eq!(totals,Totals{cpu:Some(0.25),memory:None});
        totals.add(None,Some(123));
        assert_eq!(totals,Totals{cpu:None,memory:None});
        let mut overflow=Totals::default();
        overflow.add(Some(0.8),Some(u64::MAX));
        overflow.add(Some(0.4),Some(1));
        assert_eq!(overflow,Totals{cpu:Some(1.0),memory:None});
        assert!(compare_cpu(Some(0.0),None).is_gt());
        assert!(compare_cpu(Some(0.4),Some(0.0)).is_gt());
        assert!(Some(0u64)>None);
    }

    #[test]
    fn reused_pid_creation_and_failed_or_reset_counters_cannot_inherit_cpu() {
        let at = Instant::now();
        let later = at + Duration::from_secs(1);
        let mut h = History::default();
        h.finish(at, Some(100), HashMap::from([(42,time(10,20))]));
        let dt = h.elapsed(later,Some(200));
        assert_eq!(dt,Some(100));
        assert_eq!(h.fraction(42,time(10,45),dt),Some(0.25));
        assert_eq!(h.fraction(42,time(10,20),dt),Some(0.0));
        for (pid,t) in [(42,time(11,45)), (43,time(10,45)), (42,time(10,10)), (42,time(10,150))] {
            assert_eq!(h.fraction(pid,t,dt),None);
        }
        assert!(Times::new(0,20,0).is_none());
        assert!(Times::new(10,u64::MAX,1).is_none());
        assert_eq!(h.fraction(42,time(10,45),None),None);
    }
    #[test]
    fn hidden_or_nonmonotonic_sample_starts_a_new_baseline() {
        let at = Instant::now(); let mut h = History::default();
        h.finish(at, Some(100), HashMap::from([(42,time(10,20))]));
        for (now,total) in [(at,Some(200)),(at+Duration::from_secs(6),Some(200)),
            (at+Duration::from_secs(1),None),(at+Duration::from_secs(1),Some(100)),(at+Duration::from_secs(1),Some(50))] {
            assert_eq!(h.elapsed(now,total),None);
        }
        h.clear();
        assert_eq!(h.elapsed(at+Duration::from_secs(1),Some(200)),None);
        h.finish(at+Duration::from_secs(1),None,HashMap::from([(42,time(10,45))]));
        assert!(h.rows.is_empty());
        h.finish(at+Duration::from_secs(2),Some(200),HashMap::from([(42,time(10,45))]));
        let dt=h.elapsed(at+Duration::from_secs(3),Some(300));
        assert_eq!(h.fraction(42,time(10,55),dt),Some(0.1));
    }
}
