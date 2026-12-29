//! A local native seek preview must not overwrite a measured timeline.
//! No Spotify Web, worker or hardware authority is granted here.
use std::time::Instant;

#[derive(Clone, Copy)]
pub(crate) struct Receipt<'a> {
    pub source: u64,
    pub app: &'a str,
    pub title: &'a str,
    pub artist: &'a str,
    pub duration: f64,
    pub observed_at: Instant,
    pub playing: bool,
    pub can_seek: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Preview {
    source: u64,
    app: String,
    title: String,
    artist: String,
    duration: f64,
    observed_at: Instant,
    playing: bool,
    position: f64,
    sampled_at: Instant,
}
impl Preview {
    pub(crate) fn new(r: Receipt<'_>, fraction: f32, now: Instant) -> Option<Self> {
        if r.source == 0 || !r.can_seek || r.title.trim().is_empty() || !r.duration.is_finite() || r.duration <= 0.0 || !fraction.is_finite() {
            return None;
        }
        Some(Self { source:r.source, app:r.app.into(), title:r.title.into(), artist:r.artist.into(), duration:r.duration,
            observed_at:r.observed_at, playing:r.playing, position:r.duration*f64::from(fraction.clamp(0.0,1.0)), sampled_at:now })
    }
    pub(crate) fn matches(&self, r: Receipt<'_>) -> bool {
        r.can_seek && self.source == r.source && self.app == r.app && self.title == r.title && self.artist == r.artist
            && self.duration == r.duration && self.observed_at == r.observed_at && self.playing == r.playing
    }
    pub(crate) fn target(&self, r: Receipt<'_>) -> Option<f64> {
        self.matches(r).then_some(self.position)
    }
    pub(crate) fn shown(&self, r: Receipt<'_>, now: Instant) -> Option<f64> {
        self.target(r).map(|p| (p + if self.playing { now.saturating_duration_since(self.sampled_at).as_secs_f64() } else {0.0}).min(self.duration))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    fn receipt(at:Instant)->Receipt<'static>{Receipt{source:7,app:"fixture",title:"Track",artist:"Artist",duration:200.,observed_at:at,playing:true,can_seek:true}}
    #[test]
    fn preview_is_separate_and_only_exact_receipt_can_supply_seek_target() {
        let at=Instant::now();let r=receipt(at);
        let actual=11.0;
        let mut pending=Preview::new(r,0.5,at);
        let p=pending.as_ref().unwrap();
        assert_eq!(p.target(r),Some(100.));
        assert_eq!(p.shown(r,at+Duration::from_secs(2)),Some(102.));
        // Clear on axis/band retirement, with no command and no alteration
        // to either the observation or a later reading.
        let _=pending.take();
        assert!(pending.is_none());assert_eq!(actual,11.0);
        assert!(Preview::new(r,f32::NAN,at).is_none());
        assert!(Preview::new(Receipt{source:0,..r},0.5,at).is_none());
        assert!(Preview::new(Receipt{duration:0.,..r},0.5,at).is_none());
    }
    #[test]
    fn late_or_changed_track_receipt_never_inherits_pending_seek() {
        let at=Instant::now();let r=receipt(at);let p=Preview::new(r,0.75,at).unwrap();
        for changed in [Receipt{source:8,..r},Receipt{title:"Another track",..r},Receipt{artist:"Other artist",..r},Receipt{app:"Other app",..r},
            Receipt{duration:201.,..r},Receipt{observed_at:at+Duration::from_millis(1),..r},Receipt{can_seek:false,..r},Receipt{playing:false,..r}] {
            assert_eq!(p.target(changed),None);assert_eq!(p.shown(changed,at),None);
        }
        assert_eq!(p.target(r),Some(150.));
    }
}
