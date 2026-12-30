//! Portable policy for cancellable, deadline-bound native media operations.
use std::time::Duration;

pub(super) const COMMAND_BUDGET: Duration = Duration::from_secs(3);
pub(super) const ART_RESERVE: Duration = Duration::from_millis(200);
pub(super) const POLL: Duration = Duration::from_millis(8);
pub(super) const COVER_LIMIT: usize = 20_000_000;
pub(super) const COVER_CHUNK: usize = 64 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Phase { Pending, Completed, Failed }

#[derive(PartialEq, Eq, Debug)]
pub(super) enum WaitError<E> { Stopped, Failed, Provider(E) }

/// The caller supplies one shared deadline and revocable authority to all
/// operations in its command. A completed result is still unusable if that
/// authority/deadline expired during the final status/result call.
pub(super) fn wait<T,E>(
    status: impl Fn() -> Result<Phase,E>,
    result: impl FnOnce() -> Result<T,E>,
    cancel: impl Fn(),
    remaining: impl Fn() -> Option<Duration>,
    sleep: impl Fn(Duration),
) -> Result<T,WaitError<E>> {
    loop {
        if remaining().is_none() {
            cancel(); return Err(WaitError::Stopped);
        }
        let phase = match status() {
            Ok(phase) => phase,
            Err(e) => { cancel(); return Err(WaitError::Provider(e)); }
        };
        let Some(left) = remaining() else {
            cancel(); return Err(WaitError::Stopped);
        };
        match phase {
            Phase::Pending => sleep(left.min(POLL)),
            Phase::Failed => return Err(WaitError::Failed),
            Phase::Completed => {
                let value = result().map_err(WaitError::Provider)?;
                if remaining().is_none() {
                    // This is NOT a false acknowledgement of a mutation;
                    // a provider could have already performed the request.
                    cancel(); return Err(WaitError::Stopped);
                }
                return Ok(value);
            }
        }
    }
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum SampleProof { Exact, Unknown, Replaced }

/// A timed-out/missing recheck cannot revive the previous render receipt.
/// Even a concrete different object stays a replacement once observed.
pub(super) fn sample_proof(live:bool,recheck:Option<bool>)->SampleProof {
    match (live,recheck) {
        (_,Some(false))=>SampleProof::Replaced,
        (true,Some(true))=>SampleProof::Exact,
        _=>SampleProof::Unknown,
    }
}

/// Retire the earlier rendered action identity when a sampled source is no
/// longer proved. An observed different/absent session drops its watcher;
/// an unknown source can keep callbacks only, with a new action generation.
/// Exhaustion drops the watcher too, so no old serial is ever reused.
pub(super) fn retired_source(source:u64,replaced:bool) -> (u64,bool) {
    source.checked_add(1).map_or((source,true),|next|(next,replaced))
}

/// Read to actual zero-byte EOF even at the exact limit/declared length.
/// Size==0 or unavailable means unknown, not an empty image. Positive size
/// is evidence to enforce, never permission to accept a truncated stream.
pub(super) struct Chunks {
    declared: Option<usize>,
    cap: usize,
    seen: usize,
    eof: bool,
}
impl Chunks {
    pub(super) fn new(declared: Option<u64>, cap: usize) -> Option<Self> {
        let declared = match declared {
            Some(n) if n != 0 => {
                let n = usize::try_from(n).ok()?;
                if n > cap { return None; }
                Some(n)
            }
            _ => None,
        };
        Some(Self { declared, cap, seen: 0, eof: false })
    }
    pub(super) fn next(&self) -> Option<u32> {
        if self.eof { return None; }
        // Request one extra byte at the boundary, solely to prove EOF.
        let room = self.declared.unwrap_or(self.cap).checked_sub(self.seen)?;
        Some(room.saturating_add(1).min(COVER_CHUNK) as u32)
    }
    pub(super) fn accept(&mut self, loaded: u32) -> Option<()> {
        if loaded > self.next()? { return None; }
        if loaded == 0 {
            if self.seen == 0 || self.declared.is_some_and(|n| n != self.seen) { return None; }
            self.eof = true;
        } else {
            let seen = self.seen.checked_add(loaded as usize)?;
            if seen > self.cap || self.declared.is_some_and(|n| seen > n) { return None; }
            self.seen = seen;
        }
        Some(())
    }
    pub(super) fn done(&self) -> bool { self.eof }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    fn ms(n:u64) -> Duration { Duration::from_millis(n) }
    #[test]
    fn pending_budget_cancels_once_without_result() {
        let elapsed=Cell::new(Duration::ZERO); let cancels=Cell::new(0);
        let got=wait::<bool,()>(||Ok(Phase::Pending),||panic!("no result"),
            ||cancels.set(cancels.get()+1),
            ||ms(19).checked_sub(elapsed.get()).filter(|d|!d.is_zero()),
            |d|elapsed.set(elapsed.get()+d));
        assert_eq!(got,Err(WaitError::Stopped));
        assert_eq!((elapsed.get(),cancels.get()),(ms(19),1));
    }
    #[test]
    fn revoked_after_status_cannot_get_result() {
        let live=Cell::new(true); let cancels=Cell::new(0);
        let got=wait::<bool,()>(||{live.set(false);Ok(Phase::Completed)},||panic!("no result"),
            ||cancels.set(cancels.get()+1),||live.get().then(||ms(20)), |_|panic!("no sleep"));
        assert_eq!(got,Err(WaitError::Stopped)); assert_eq!(cancels.get(),1);
    }
    #[test]
    fn ambiguous_late_write_is_never_an_explicit_false() {
        let live=Cell::new(true); let cancels=Cell::new(0);
        let got=wait::<bool,()>(||Ok(Phase::Completed),||{live.set(false);Ok(false)},
            ||cancels.set(cancels.get()+1),||live.get().then(||ms(20)), |_|panic!("no sleep"));
        assert_eq!(got,Err(WaitError::Stopped)); assert_eq!(cancels.get(),1);
        assert_eq!(wait::<bool,()>(||Ok(Phase::Completed),||Ok(false),||panic!("no cancel"),
            ||Some(ms(20)), |_|panic!("no sleep")),Ok(false));
    }
    #[test]
    fn same_shared_budget_across_two_operations() {
        let elapsed=Cell::new(Duration::ZERO); let cancels=Cell::new(0);
        let remaining=||ms(20).checked_sub(elapsed.get()).filter(|d|!d.is_zero());
        let sleep=|d|elapsed.set(elapsed.get()+d);
        let got=wait::<(),()>(||Ok(if elapsed.get()<ms(10){Phase::Pending}else{Phase::Completed}),
            ||Ok(()),||panic!("no cancel"), remaining,sleep);
        assert_eq!(got,Ok(())); assert_eq!(elapsed.get(),ms(16));
        let got=wait::<(),()>(||Ok(Phase::Pending),||panic!("no result"),
            ||cancels.set(cancels.get()+1),remaining,sleep);
        assert_eq!(got,Err(WaitError::Stopped)); assert_eq!((elapsed.get(),cancels.get()),(ms(20),1));
    }
    #[test]
    fn terminal_error_and_missing_status_do_not_convert_to_false() {
        assert_eq!(wait::<bool,u8>(||Ok(Phase::Failed),||panic!("no result"),||panic!("terminal"),
            ||Some(ms(20)), |_|panic!("no sleep")),Err(WaitError::Failed));
        let cancels=Cell::new(0);
        assert_eq!(wait::<bool,u8>(||Err(7),||panic!("no result"),||cancels.set(cancels.get()+1),
            ||Some(ms(20)), |_|panic!("no sleep")),Err(WaitError::Provider(7)));
        assert_eq!(cancels.get(),1);
    }
    #[test]
    fn mismatch_and_unknown_retire_cached_action_serial_even_after_aba() {
        assert_eq!(sample_proof(true,Some(true)),SampleProof::Exact);
        assert_eq!(sample_proof(false,Some(true)),SampleProof::Unknown);
        assert_eq!(sample_proof(true,None),SampleProof::Unknown);
        assert_eq!(sample_proof(true,Some(false)),SampleProof::Replaced);
        assert_eq!(sample_proof(false,Some(false)),SampleProof::Replaced);
        let a=7;
        let (unknown,drop)=retired_source(a,false);
        assert_eq!((unknown,drop),(8,false));
        let (b,drop)=retired_source(unknown,true);
        assert_eq!((b,drop),(9,true));
        let (returned_a,drop)=retired_source(b,false);
        assert_eq!((returned_a,drop),(10,false));
        assert_ne!(returned_a,a);
        assert_eq!(retired_source(u64::MAX,false),(u64::MAX,true));
    }
    #[test]
    fn short_unknown_chunks_and_exact_cap_need_actual_eof() {
        for size in [None,Some(0),Some(9)] {
            let mut chunks=Chunks::new(size,9).unwrap();
            assert!(chunks.accept(2).is_some()); assert!(!chunks.done());
            assert!(chunks.accept(4).is_some()); assert!(chunks.accept(3).is_some());
            assert_eq!(chunks.next(),Some(1)); assert!(!chunks.done());
            assert!(chunks.accept(0).is_some()); assert!(chunks.done());
            assert_eq!(chunks.next(),None);
        }
        let mut unknown=Chunks::new(Some(0),12).unwrap();
        assert!(unknown.accept(2).is_some()); assert!(unknown.accept(0).is_some());
    }
    #[test]
    fn reject_empty_short_declared_overrun_and_invalid_reply() {
        assert!(Chunks::new(Some(21),20).is_none());
        let mut empty=Chunks::new(None,9).unwrap(); assert!(empty.accept(0).is_none());
        let mut short=Chunks::new(Some(7),9).unwrap(); assert!(short.accept(2).is_some());
        assert!(short.accept(0).is_none()); assert!(!short.done());
        let mut excess=Chunks::new(Some(4),9).unwrap(); assert!(excess.accept(5).is_none());
        let mut cap=Chunks::new(None,4).unwrap(); assert!(cap.accept(4).is_some());
        assert!(cap.accept(1).is_none()); assert!(!cap.done());
        let mut many=Chunks::new(None,120_000).unwrap();
        assert_eq!(many.next(),Some(COVER_CHUNK as u32)); assert!(many.accept(COVER_CHUNK as u32+1).is_none());
    }
}
