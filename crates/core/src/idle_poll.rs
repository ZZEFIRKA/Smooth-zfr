//! Pure demand policy for the background shell's periodic observations.
use std::time::{Duration, Instant};
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PinDemand {
    pub native_start: bool,
    pub native_taskbar: bool,
    pub comparison: bool,
    pub initial_alias: bool,
}

impl PinDemand {
    pub fn start(self) -> bool {
        self.native_start || self.comparison
    }
    pub fn taskband(self) -> bool {
        self.native_taskbar || self.comparison
    }
    pub fn start_stamp(self, pending: bool, force: bool, queued: bool) -> bool {
        !pending && (self.start() || force || queued)
    }
    pub fn interval(self, start_open: bool) -> Option<u64> {
        (self.start() || self.taskband()).then_some(if start_open { 5_000 } else { 10_000 })
    }
    pub fn taskband_due(self, age_ms: Option<u64>) -> bool {
        (self.taskband() && age_ms.is_none_or(|ms| ms >= 15_000)) ||
            (self.initial_alias && age_ms.is_none())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerDemand {
    Cancel,
    Keep,
    Now,
}

pub fn layout_timer(visible: bool, waiting: bool) -> TimerDemand {
    if !visible {
        TimerDemand::Cancel
    } else if waiting {
        TimerDemand::Keep
    } else {
        TimerDemand::Now
    }
}

/// A click/return while this particular source is already being read requests
/// exactly one more complete read, even if background following is disabled.
pub fn pin_refresh_request(pending: bool, queued: &mut bool, force: bool, due: bool) -> Option<bool> {
    if force {
        *queued = true;
    }
    if pending || (!*queued && !due) {
        return None;
    }
    Some(std::mem::take(queued))
}

#[derive(Default)]
pub struct LayoutLabel {
    language: Option<u16>,
    retry_at: Option<Instant>,
}
impl LayoutLabel {
    /// None means no resolution was needed; Some(None) is a failed lookup.
    /// A transient Windows locale failure gets a bounded retry, while a new
    /// language or a stable successful label need not wait or allocate.
    pub fn sample<T>(&mut self, language: u16, now: Instant, resolve: impl FnOnce(u16) -> Option<T>) -> Option<Option<T>> {
        if self.language == Some(language) && self.retry_at.is_none_or(|at| now < at) {
            return None;
        }
        self.language = Some(language);
        let value = resolve(language);
        self.retry_at = value.is_none().then_some(now + Duration::from_secs(5));
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inactive_layout_has_no_timer_and_reveal_reads_immediately() {
        for waiting in [false, true] {
            assert_eq!(layout_timer(false, waiting), TimerDemand::Cancel);
        }
        assert_eq!(layout_timer(true, false), TimerDemand::Now);
        assert_eq!(layout_timer(true, true), TimerDemand::Keep);
    }

    #[test]
    fn steady_visible_layout_does_not_resolve_language_14400_times() {
        let mut label = LayoutLabel::default();
        let mut resolutions = 0;
        let at = Instant::now();
        for tick in 0..14_400 {
            let _ = label.sample(0x409, at + Duration::from_millis(tick * 250), |_| {
                resolutions += 1;
                Some(())
            });
        }
        assert_eq!(resolutions, 1);
        let at = at + Duration::from_secs(3600);
        assert_eq!(label.sample(0x419, at, Some), Some(Some(0x419)));
        assert_eq!(label.sample(0x419, at, Some), None);
    }

    #[test]
    fn transient_locale_lookup_failure_retries_without_continuous_resolving() {
        let mut label = LayoutLabel::default();
        let at = Instant::now();
        assert_eq!(label.sample(0x409, at, |_| None::<u16>), Some(None));
        assert_eq!(label.sample(0x409, at + Duration::from_millis(250), Some), None);
        assert_eq!(label.sample(0x409, at + Duration::from_secs(5), Some), Some(Some(0x409)));
        assert_eq!(label.sample(0x409, at + Duration::from_secs(10), Some), None);
        assert_eq!(label.sample(0x419, at, |_| None::<u16>), Some(None));
        assert_eq!(label.sample(0x40a, at, Some), Some(Some(0x40a)));
    }

    #[test]
    fn disabled_follow_with_no_comparison_stops_expensive_periodic_polls() {
        let d = PinDemand::default();
        assert!(!d.start());
        assert!(!d.taskband());
        assert_eq!(d.interval(false), None);
        assert_eq!(d.interval(true), None);
        assert!(!d.taskband_due(None));
        assert!(!d.taskband_due(Some(1_000_000)));
    }

    #[test]
    fn enabled_start_keeps_its_cadence_without_taskband_com_reads() {
        let d = PinDemand { native_start: true, ..Default::default() };
        assert!(d.start());
        assert_eq!(d.interval(false), Some(10_000));
        assert_eq!(d.interval(true), Some(5_000));
        let mut last = None;
        let mut expensive = 0;
        for now in (0..3_600_000u64).step_by(10_000) {
            if d.taskband_due(last.map(|at| now - at)) {
                last = Some(now);
                expensive += 1;
            }
        }
        assert_eq!(expensive, 0);
    }

    #[test]
    fn start_stamp_does_not_touch_native_files_when_disabled_or_pending() {
        let manual = PinDemand::default();
        assert!(!manual.start_stamp(false, false, false));
        assert!(manual.start_stamp(false, true, false));
        assert!(manual.start_stamp(false, false, true));
        assert!(!manual.start_stamp(true, true, true));
        let enabled = PinDemand { native_start: true, ..Default::default() };
        assert!(enabled.start_stamp(false, false, false));
        assert!(!enabled.start_stamp(true, false, false));
    }

    #[test]
    fn forced_start_and_taskband_reads_have_independent_coalescing() {
        let (mut start, mut taskband) = (false, false);
        // Open Start / return from native Start editor: only its source.
        assert_eq!(pin_refresh_request(true, &mut start, true, false), None);
        assert_eq!(pin_refresh_request(true, &mut start, true, false), None);
        assert_eq!(pin_refresh_request(false, &mut taskband, false, false), None);
        assert_eq!(pin_refresh_request(false, &mut start, false, false), Some(true));
        assert_eq!(pin_refresh_request(false, &mut start, false, false), None);
        // Manual taskbar comparison while pending: one follow-up, never a lost click.
        assert_eq!(pin_refresh_request(true, &mut taskband, true, false), None);
        assert_eq!(pin_refresh_request(true, &mut taskband, true, false), None);
        assert_eq!(pin_refresh_request(false, &mut taskband, false, false), Some(true));
        assert_eq!(pin_refresh_request(false, &mut taskband, false, false), None);
    }

    #[test]
    fn native_follow_or_open_comparison_keeps_latest_sources() {
        let native = PinDemand { native_taskbar: true, ..Default::default() };
        assert!(native.taskband_due(None));
        assert!(!native.taskband_due(Some(14_999)));
        assert!(native.taskband_due(Some(15_000)));
        assert!(!native.start());
        let compare = PinDemand { comparison: true, ..Default::default() };
        assert!(compare.start());
        assert!(compare.taskband_due(None));
        assert_eq!(compare.interval(false), Some(10_000));
    }

    #[test]
    fn standalone_alias_discovery_is_one_shot_not_a_periodic_timer() {
        let d = PinDemand { initial_alias: true, ..Default::default() };
        assert!(d.taskband_due(None));
        assert_eq!(d.interval(false), None);
        assert!(!d.taskband_due(Some(3_600_000)));
    }
}
