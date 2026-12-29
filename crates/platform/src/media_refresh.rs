//! Single-flight, revocable demand for supplemental native media metadata.
//! The existing event worker owns all native session objects.
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Consumer { Pill, HomeAttached, HomePop, MusicPop }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RefreshTarget {
    pub display_epoch: u64,
    pub monitor: isize,
    pub input: isize,
    pub show: isize,
    pub consumer: Consumer,
    pub spotify_only: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RefreshLease {
    generation: u64,
    target: RefreshTarget,
}
impl RefreshLease {
    pub fn spotify_only(self) -> bool { self.target.spotify_only }
}

#[derive(Default)]
struct State {
    generation: u64,
    target: Option<RefreshTarget>,
    pending: Option<RefreshLease>,
}

// A worker already inside an OS read may finish after demand disappears.
// Keep that slot occupied until it returns, but never accept its old result.
#[derive(Clone, Default)]
pub struct RefreshGate(Arc<Mutex<State>>);
impl RefreshGate {
    /// Grant only after successful composition; other observations can revoke.
    pub fn revise(&self, wanted: Option<RefreshTarget>, composed: bool) -> bool {
        let Ok(mut s) = self.0.lock() else { return false };
        if s.target == wanted { return false; }
        let next = if composed { wanted } else { None };
        if s.target == next { return false; }
        if let Some(generation) = s.generation.checked_add(1) {
            s.generation = generation;
            s.target = next;
        } else {
            // Do not wrap a lease into an earlier identity.
            s.target = None;
        }
        true
    }
    pub fn active(&self) -> bool {
        self.0.lock().is_ok_and(|s| s.target.is_some())
    }
    pub fn request(&self) -> Option<RefreshLease> {
        let mut s = self.0.lock().ok()?;
        if s.pending.is_some() { return None; }
        let lease = RefreshLease { generation: s.generation, target: s.target? };
        s.pending = Some(lease);
        Some(lease)
    }
    pub fn current(&self, lease: RefreshLease) -> bool {
        self.0.lock().is_ok_and(|s| s.generation == lease.generation && s.target == Some(lease.target))
    }
    pub fn finish(&self, lease: RefreshLease) {
        if let Ok(mut s) = self.0.lock() {
            if s.pending == Some(lease) { s.pending = None; }
        }
    }
}

/// A grace period applies only to a transient error on the exact same
/// selected WinRT session, not a disappeared/replaced or unproved session.
pub fn transient_previous(old: u64, new: u64, transient: bool) -> bool {
    transient && old != 0 && old == new
}

/// A queued native action is a promise about the exact selected session
/// observed by its rendered control. Never retarget it on a later refresh.
pub fn transport_source(expected:u64,current:u64,live:bool)->bool {
    expected!=0 && expected==current && live
}

/// Missing artwork is temporary for some providers. Try again on the
/// already-demanded metadata reads, without adding timers or piling up work
/// on repeated Song notifications. A successful image is not re-decoded by
/// supplemental polls.
#[derive(Clone, Default)]
pub struct ArtworkRetry { next: Option<std::time::Instant>, failures: usize }
impl ArtworkRetry {
    pub fn due(&self, now: std::time::Instant, already_has_art: bool, event: bool) -> bool {
        (!already_has_art || event) && self.next.is_none_or(|next| now >= next)
    }
    pub fn complete(&mut self, now: std::time::Instant, success: bool) {
        use std::time::Duration;
        const BACKOFF: [u64; 4] = [4, 12, 30, 60];
        let seconds = if success {
            self.failures = 0;
            2
        } else {
            let at = self.failures.min(BACKOFF.len() - 1);
            self.failures = at + 1;
            BACKOFF[at]
        };
        self.next = now.checked_add(Duration::from_secs(seconds));
    }
}

/// Keep media text and its optional artwork tied separately to their latest
/// actual evidence. A failed/revoked artwork poll must not erase a title
/// that was independently published by the exact session's native event.
#[derive(Clone, Default)]
pub struct SongEvidence { metadata: Option<RefreshLease>, art: Option<RefreshLease> }
impl SongEvidence {
    pub fn metadata(&mut self, lease: Option<RefreshLease>, changed: bool) {
        if changed || lease.is_none() || self.metadata.is_some() {
            self.metadata = lease;
        }
    }
    pub fn artwork(&mut self, lease: Option<RefreshLease>, changed: bool) {
        if changed || lease.is_none() || self.art.is_some() { self.art = lease; }
    }
    pub fn publish(&self) -> Option<RefreshLease> { self.metadata.or(self.art) }
    pub fn retired(&self, current: impl Fn(RefreshLease) -> bool) -> (bool, bool) {
        (self.metadata.is_some_and(|l| !current(l)), self.art.is_some_and(|l| !current(l)))
    }
    pub fn clear_artwork(&mut self) { self.art = None; }
}

/// An explicit native retry is permitted only after an unambiguous false
/// acknowledgement, the same exact session and unchanged playback phase.
/// A COM error, accepted write, or advanced state can never replay a click.
pub fn retry_explicit(rejected: bool, same_session: bool, was_playing: bool, now_playing: bool,
    play: bool, pause: bool) -> Option<ToggleMode>
{
    (rejected && same_session && was_playing == now_playing)
        .then(|| toggle_mode(was_playing, false, play, pause)).flatten()
}

/// Exact reported capability, never an assumed media-key fallback.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum ToggleMode{Toggle,Play,Pause}
pub fn toggle_mode(playing:bool,toggle:bool,play:bool,pause:bool)->Option<ToggleMode>{
    if toggle{Some(ToggleMode::Toggle)}else if playing&&pause{Some(ToggleMode::Pause)}else if !playing&&play{Some(ToggleMode::Play)}else{None}
}
#[test]
fn advertized_explicit_play_pause_is_a_real_control(){
    assert_eq!(toggle_mode(true,false,false,true),Some(ToggleMode::Pause));
    assert_eq!(toggle_mode(false,false,true,false),Some(ToggleMode::Play));
    assert_eq!(toggle_mode(false,true,false,false),Some(ToggleMode::Toggle));
    assert_eq!(toggle_mode(true,false,true,false),None);
    assert_eq!(toggle_mode(false,false,false,true),None);
}

/// Require a real visible/current composition, not a saved configuration or
/// a title which happened to arrive earlier. An empty pill is a consumer too.
pub fn visible_consumer(ready: bool, visible: bool, pill: bool, home_attached: bool, home_pop: bool, music_pop: bool) -> Option<Consumer> {
    if !ready || !visible { return None; }
    if music_pop { Some(Consumer::MusicPop) }
    else if home_pop { Some(Consumer::HomePop) }
    else if home_attached { Some(Consumer::HomeAttached) }
    else if pill { Some(Consumer::Pill) }
    else { None }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn target() -> RefreshTarget {
        RefreshTarget { display_epoch: 1, monitor: 10, input: 11, show: 12, consumer: Consumer::Pill, spotify_only: true }
    }
    #[test]
    fn empty_visible_pill_without_player_is_demand() {
        assert_eq!(visible_consumer(true,true,true,false,false,false),Some(Consumer::Pill));
        assert_eq!(visible_consumer(true,true,false,false,false,false),None);
        assert_eq!(visible_consumer(true,false,true,true,true,true),None);
        assert_eq!(visible_consumer(false,true,true,true,true,true),None);
        assert_eq!(visible_consumer(true,true,false,true,false,false),Some(Consumer::HomeAttached));
        assert_eq!(visible_consumer(true,true,false,false,true,false),Some(Consumer::HomePop));
        assert_eq!(visible_consumer(true,true,false,false,false,true),Some(Consumer::MusicPop));
    }
    #[test]
    fn compose_grants_one_request_revoke_without_replacing_slot() {
        let gate=RefreshGate::default(); let t=target();
        assert!(!gate.revise(Some(t),false)); assert!(gate.request().is_none());
        assert!(gate.revise(Some(t),true)); let old=gate.request().unwrap();
        assert!(gate.current(old)); assert!(gate.request().is_none());
        assert!(gate.revise(None,false)); assert!(!gate.current(old));
        assert!(gate.revise(Some(t),true)); assert!(gate.request().is_none());
        gate.finish(old); let new=gate.request().unwrap(); assert_ne!(old,new);
        assert!(gate.current(new)); gate.finish(old); assert!(gate.request().is_none());
        gate.finish(new); assert_eq!(gate.request(),Some(new));
    }
    #[test]
    fn filter_display_owner_and_surface_change_require_fresh_composition() {
        let gate=RefreshGate::default(); let t=target();
        for changed in [RefreshTarget{spotify_only:false,..t},RefreshTarget{display_epoch:2,..t},
            RefreshTarget{monitor:20,..t},RefreshTarget{input:21,..t},RefreshTarget{show:22,..t},
            RefreshTarget{consumer:Consumer::MusicPop,..t}] {
            gate.revise(Some(t),true); let old=gate.request().unwrap();
            assert!(gate.revise(Some(changed),false)); assert!(!gate.current(old)); assert!(!gate.active());
            gate.finish(old); assert!(gate.request().is_none());
            assert!(gate.revise(Some(changed),true)); let new=gate.request().unwrap();
            assert!(gate.current(new)); assert!(!gate.current(old)); gate.finish(new);
        }
    }
    #[test]
    fn queued_press_and_seek_cannot_retarget_after_refresh() {
        assert!(transport_source(7,7,true));
        assert!(!transport_source(7,8,true));
        assert!(!transport_source(7,7,false));
        assert!(!transport_source(0,0,true));
        // A -> B -> another A receives a newer serial, not A's old receipt.
        assert!(!transport_source(7,9,true));
    }
    #[test]
    fn exact_metadata_outlives_revoked_optional_art_but_sampled_text_does_not() {
        let gate = RefreshGate::default();
        gate.revise(Some(target()), true);
        let old = gate.request().unwrap();
        let mut song = SongEvidence::default();
        song.metadata(None, true);
        song.metadata(Some(old), false);
        song.artwork(Some(old), true);
        assert_eq!(song.publish(), Some(old));
        gate.revise(None, false);
        assert_eq!(song.retired(|l| gate.current(l)), (false, true));
        song.clear_artwork();
        assert_eq!(song.publish(), None);

        song.metadata(Some(old), true);
        assert_eq!(song.retired(|l| gate.current(l)), (true, false));
        // A genuine event can freshly prove the text on that same session.
        song.metadata(None, false);
        assert_eq!(song.publish(), None);
    }
    #[test]
    fn unchanged_track_can_recover_art_with_bounded_failure_backoff() {
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let mut art = ArtworkRetry::default();
        assert!(art.due(now, false, false));
        art.complete(now, false);
        assert!(!art.due(now + Duration::from_secs(3), false, true));
        let next = now + Duration::from_secs(4);
        assert!(art.due(next, false, false));
        art.complete(next, true);
        assert!(!art.due(next + Duration::from_secs(60), true, false));
        assert!(art.due(next + Duration::from_secs(2), true, true));
        art.complete(next + Duration::from_secs(2), false);
        assert!(!art.due(next + Duration::from_secs(3), true, true));
        for n in 1..30 {
            art.complete(next + Duration::from_secs(n), false);
        }
        let max = next + Duration::from_secs(29);
        assert!(!art.due(max + Duration::from_secs(59), false, true));
        assert!(art.due(max + Duration::from_secs(60), false, true));
    }
    #[test]
    fn only_a_rejected_toggle_can_try_explicit_transport_on_unchanged_source_and_phase() {
        assert_eq!(retry_explicit(true, true, false, false, true, true), Some(ToggleMode::Play));
        assert_eq!(retry_explicit(true, true, true, true, true, true), Some(ToggleMode::Pause));
        assert_eq!(retry_explicit(false, true, false, false, true, true), None);
        assert_eq!(retry_explicit(true, false, true, true, true, true), None);
        assert_eq!(retry_explicit(true, true, false, true, true, true), None);
        assert_eq!(retry_explicit(true, true, false, false, false, true), None);
    }
    #[test]
    fn only_a_proved_same_session_can_use_transient_grace() {
        assert!(transient_previous(1,1,true));
        assert!(!transient_previous(1,2,true));
        assert!(!transient_previous(1,1,false));
        assert!(!transient_previous(0,0,true));
    }
}
