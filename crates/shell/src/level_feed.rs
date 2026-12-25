//! Generation gate for the asynchronous playback visualizer.
use smooth_platform::audio::BANDS;

#[derive(Default)]
pub(crate) struct LevelFeed {
    generation: u64,
    active: bool,
}
impl LevelFeed {
    pub fn transition(&mut self, active: bool) -> Option<u64> {
        if self.active == active { return None; }
        self.active = active;
        self.generation = self.generation.wrapping_add(1);
        Some(self.generation)
    }
    pub fn sample(&self, generation: u64, wanted: bool, values: [f32; BANDS]) -> Option<[f32; BANDS]> {
        // The policy can change before the next repaint. A queued callback from a
        // prior listener or a just-paused track must never reanimate the idle wave.
        (self.active && wanted && generation == self.generation).then(|| {
            values.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const LOUD: [f32; BANDS] = [0.8; BANDS];
    #[test]
    fn queued_samples_from_a_stopped_or_replaced_listener_cannot_freeze_the_wave() {
        let mut feed = LevelFeed::default();
        assert!(feed.sample(0, false, LOUD).is_none());
        let first = feed.transition(true).unwrap();
        assert_eq!(feed.sample(first, true, LOUD), Some(LOUD));
        assert!(feed.sample(first, false, LOUD).is_none(), "pause can arrive before the next repaint");
        assert!(feed.transition(true).is_none());
        let stopped = feed.transition(false).unwrap();
        assert_ne!(first, stopped);
        assert!(feed.sample(first, true, LOUD).is_none(), "in-flight callback after stop");
        let next = feed.transition(true).unwrap();
        assert_ne!(first, next);
        assert!(feed.sample(first, true, LOUD).is_none(), "callback from the old audio device or track");
        assert_eq!(feed.sample(next, true, LOUD), Some(LOUD));
    }
    #[test]
    fn non_finite_or_out_of_range_audio_samples_cannot_enter_the_compositor() {
        let mut feed = LevelFeed::default();
        let generation = feed.transition(true).unwrap();
        assert_eq!(feed.sample(generation, true, [f32::NAN, f32::INFINITY, -1., 2., 0.5]), Some([0., 0., 0., 1., 0.5]));
    }
}
