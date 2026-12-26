//! Coalesce a burst of install/uninstall hints, but do not starve a steady stream.

const QUIET_MS: u64 = 250;
const MAX_WAIT_MS: u64 = 1000;

#[derive(Default)]
pub(super) struct Batch(Option<(u64, u64)>);

impl Batch {
    pub(super) fn note(&mut self, now: u64) {
        self.0 = Some((self.0.map_or(now, |(first, _)| first), now));
    }

    pub(super) fn wait_ms(&self, now: u64) -> Option<u32> {
        self.0.map(|(first, last)| {
            first.saturating_add(MAX_WAIT_MS).min(last.saturating_add(QUIET_MS)).saturating_sub(now) as u32
        })
    }

    pub(super) fn take_ready(&mut self, now: u64) -> bool {
        if self.wait_ms(now) == Some(0) {
            self.0 = None;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_burst_publishes_once_at_quiet_boundary() {
        let mut batch = Batch::default();
        assert_eq!(batch.wait_ms(0), None);
        batch.note(0);
        batch.note(100);
        assert_eq!(batch.wait_ms(100), Some(250));
        assert!(!batch.take_ready(349));
        assert!(batch.take_ready(350));
        assert!(!batch.take_ready(351));
        assert_eq!(batch.wait_ms(351), None);
    }

    #[test]
    fn continuous_changes_publish_at_max_wait_not_forever_later() {
        let mut batch = Batch::default();
        for t in (0..1000).step_by(50) {
            batch.note(t);
            assert!(!batch.take_ready(t));
        }
        assert!(batch.take_ready(1000));
        batch.note(1010);
        assert_eq!(batch.wait_ms(1010), Some(250));
    }
}
