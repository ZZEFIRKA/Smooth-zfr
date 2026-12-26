//! Bounded process-local diagnostics. Contains only timings and counters.
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const WINDOW: usize = 120;

#[derive(Default)]
pub struct Diagnostics {
    samples: VecDeque<u64>,
    pub graphics_errors: u64,
    pub graphics_restored: u64,
    pub apps: Option<Instant>,
    pub weather: Option<Instant>,
    pub calendar: Option<Instant>,
    pub spotify: Option<Instant>,
}

impl Diagnostics {
    pub fn record(&mut self, elapsed: Duration) {
        if self.samples.len() >= WINDOW {
            self.samples.pop_front();
        }
        self.samples.push_back(elapsed.as_micros().min(u64::MAX as u128) as u64);
    }

    pub fn timings(&self) -> Option<(usize, f64, f64)> {
        if self.samples.is_empty() {
            return None;
        }
        let mut v: Vec<_> = self.samples.iter().copied().collect();
        v.sort_unstable();
        let percentile = |p: usize| v[(v.len() * p).div_ceil(100) - 1] as f64 / 1000.;
        Some((v.len(), percentile(50), percentile(95)))
    }

    pub fn clear_counts(&mut self) {
        self.samples.clear();
        self.graphics_errors = 0;
        self.graphics_restored = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sample_window_is_bounded_and_reset_keeps_service_age() {
        let mut d = Diagnostics::default();
        assert_eq!(d.timings(), None);
        d.record(Duration::from_secs(3));
        assert_eq!(d.timings(), Some((1, 3000., 3000.)));
        for n in 1..=120 {
            d.record(Duration::from_millis(n));
        }
        assert_eq!(d.timings(), Some((120, 60., 114.)));
        d.weather = Some(Instant::now());
        d.graphics_errors = 1;
        d.clear_counts();
        assert!(d.weather.is_some() && d.timings().is_none() && d.graphics_errors == 0);
    }
}
