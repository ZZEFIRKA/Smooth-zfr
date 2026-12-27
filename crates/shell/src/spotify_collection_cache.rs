//! Scope and order complete Spotify collection reads. A returned empty
//! collection is data, not a request to read it again every player tick.
use std::time::{Duration, Instant};

const BACKGROUND_MAX_AGE: Duration = Duration::from_secs(31 * 60);

#[derive(Clone, Default)]
pub(super) struct CollectionFreshness {
    loaded: Option<(String, Instant)>,
    liked_changed: Option<Instant>,
}

impl CollectionFreshness {
    pub(super) fn clear_selection(&mut self) {
        self.loaded = None;
    }

    pub(super) fn is_loaded(&self, uri: &str) -> bool {
        self.loaded.as_ref().is_some_and(|(loaded, _)| loaded == uri)
    }

    pub(super) fn finish(&mut self, uri: &str, started: Instant) {
        self.loaded = Some((uri.into(), started));
    }

    pub(super) fn retire_liked(&mut self, at: Instant) {
        self.liked_changed = Some(at);
        if self.is_loaded("") {
            self.clear_selection();
        }
    }

    pub(super) fn adopt(&mut self, uri: &str, candidate: &Self, now: Instant) -> bool {
        let Some((loaded, started)) = candidate.loaded.as_ref() else { return false; };
        if loaded != uri
            || !now.checked_duration_since(*started).is_some_and(|age| age <= BACKGROUND_MAX_AGE)
            || (uri.is_empty() && self.liked_changed.is_some_and(|at| *started <= at))
            || self.loaded.as_ref().is_some_and(|(current, seen)| current == uri && *started <= *seen)
        {
            return false;
        }
        self.loaded.clone_from(&candidate.loaded);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_complete_empty_collection_is_not_another_fetch() {
        let mut read = CollectionFreshness::default();
        assert!(!read.is_loaded(""));
        read.finish("", Instant::now());
        assert!(read.is_loaded(""));
        assert!(!read.is_loaded("spotify:playlist:one"));
        read.clear_selection();
        assert!(!read.is_loaded(""));
    }

    #[test]
    fn overlapping_background_liked_read_cannot_repopulate_foreground_after_write() {
        let before = Instant::now();
        let write = before + Duration::from_secs(1);
        let later = write + Duration::from_secs(1);
        let mut cached = CollectionFreshness::default();
        cached.finish("", before);
        let mut front = CollectionFreshness::default();
        front.finish("", before);
        front.retire_liked(write);
        assert!(!front.is_loaded(""));
        // Reject even if the foreground refresh failed and left no loaded proof.
        assert!(!front.adopt("", &cached, later));
        cached.finish("", later);
        assert!(front.adopt("", &cached, later));
        assert!(front.is_loaded(""));
    }

    #[test]
    fn reject_other_old_or_future_result_and_keep_newer_selected_rows() {
        let first = Instant::now();
        let next = first + Duration::from_secs(1);
        let key = "spotify:playlist:one";
        let mut cache = CollectionFreshness::default();
        let mut front = CollectionFreshness::default();
        cache.finish(key, first);
        assert!(!front.adopt("spotify:playlist:two", &cache, next));
        assert!(!front.adopt(key, &cache, first + BACKGROUND_MAX_AGE + Duration::from_secs(1)));
        front.finish(key, next);
        front.retire_liked(next);
        assert!(front.is_loaded(key));
        assert!(!front.adopt(key, &cache, next));
        cache.finish(key, next + Duration::from_secs(1));
        assert!(!front.adopt(key, &cache, next));
        assert!(front.adopt(key, &cache, next + Duration::from_secs(1)));
    }
}
