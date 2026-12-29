//! Generation gate for the asynchronous playback visualizer.
use smooth_platform::audio::BANDS;
use std::time::{Duration, Instant};
const STALE: Duration = Duration::from_millis(750);

#[derive(Default)]
pub(crate) struct LevelFeed {
    generation: u64,
    active: bool,
    last_at: Option<Instant>,
    deadline: Option<Instant>,
}
impl LevelFeed {
    pub fn transition(&mut self, active: bool) -> Option<u64> {
        if self.active == active { return None; }
        self.active = active;
        self.last_at = None;
        self.deadline = None;
        self.generation = self.generation.wrapping_add(1);
        Some(self.generation)
    }
    pub fn sample_at(&mut self, generation: u64, wanted: bool, at: Instant, now: Instant, values: [f32; BANDS]) -> Option<[f32; BANDS]> {
        // A generation check alone is not enough if an active capture stalls or
        // a delayed same-generation callback is delivered after idle expiry.
        if !self.active || !wanted || generation != self.generation || at > now
            || now.duration_since(at) >= STALE || self.last_at.is_some_and(|last| at < last) {
            return None;
        }
        let values = values.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 });
        self.last_at = Some(at);
        self.deadline = values.iter().any(|v| *v > 0.0).then_some(at + STALE);
        Some(values)
    }
    /// Exactly one idle transition if a nonzero sample is no longer live.
    pub fn expire(&mut self, now: Instant) -> bool {
        if self.deadline.is_some_and(|at| now >= at) { self.deadline = None; true } else { false }
    }
    pub fn deadline(&self) -> Option<Instant> { self.deadline }
    #[cfg(test)]
    fn sample(&mut self, generation: u64, wanted: bool, values: [f32; BANDS]) -> Option<[f32; BANDS]> {
        let now = Instant::now();
        self.sample_at(generation, wanted, now, now, values)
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
    fn delayed_worker_output_cannot_revive_an_expired_wave() {
        let mut feed = LevelFeed::default();
        let generation = feed.transition(true).unwrap();
        let at = Instant::now();
        // This worker can still be active/playing when the output callback stalls.
        assert_eq!(feed.sample(generation, true, LOUD), Some(LOUD));
        assert_eq!(feed.sample_at(generation, true, at, at + STALE, LOUD), None);
    }
    #[test]
    fn silence_watchdog_clears_once_and_only_after_the_latest_accepted_sample() {
        let mut feed = LevelFeed::default();
        let generation = feed.transition(true).unwrap();
        let at = Instant::now();
        assert_eq!(feed.sample_at(generation, true, at, at, LOUD), Some(LOUD));
        let next = at + Duration::from_millis(200);
        assert_eq!(feed.sample_at(generation, true, next, next, LOUD), Some(LOUD));
        assert!(!feed.expire(at + STALE), "new sample extended deadline");
        assert!(feed.expire(next + STALE), "no callback must not freeze a nonzero wave");
        assert!(!feed.expire(next + STALE), "one idle transition, no periodic repaint");
        assert_eq!(feed.sample_at(generation,true,next,next+STALE,LOUD),None,"old queued callback");
        let later=next+STALE+Duration::from_millis(1);
        assert_eq!(feed.sample_at(generation,true,later,later,LOUD),Some(LOUD),"capture resumed");
        assert_eq!(feed.sample_at(generation,true,later,later,[0.;BANDS]),Some([0.;BANDS]));
        assert!(!feed.expire(later+STALE),"explicit quiet already cleared");
    }
    #[test]
    fn non_finite_or_out_of_range_audio_samples_cannot_enter_the_compositor() {
        let mut feed = LevelFeed::default();
        let generation = feed.transition(true).unwrap();
        assert_eq!(feed.sample(generation, true, [f32::NAN, f32::INFINITY, -1., 2., 0.5]), Some([0., 0., 0., 1., 0.5]));
    }
    #[test]
    fn exact_saver_pause_retires_decorative_generation_and_requires_new_visible_feed(){
        use smooth_core::saver_decoration::{observed,pause_wave};
        let wanted=|visible,flag|visible&&!pause_wave(true,observed(flag));
        let mut feed=LevelFeed::default();
        let first=feed.transition(wanted(true,Some(0))).unwrap();
        assert_eq!(feed.sample(first,true,LOUD),Some(LOUD));
        assert!(feed.transition(wanted(true,Some(1))).is_some());
        assert!(feed.deadline().is_none());
        assert_eq!(feed.sample(first,wanted(true,Some(1)),LOUD),None);
        // Unknown saver resumes the old policy, but not a hidden surface.
        assert!(!wanted(false,None));assert!(feed.transition(wanted(false,None)).is_none());
        let next=feed.transition(wanted(true,None)).unwrap();
        assert_ne!(first,next);assert!(feed.sample(first,true,LOUD).is_none());
        assert_eq!(feed.sample(next,true,LOUD),Some(LOUD));
    }

}
