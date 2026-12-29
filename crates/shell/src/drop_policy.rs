//! Pure destination and gesture policy for external OLE drag-and-drop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Policy {
    Reject,
    Hover,
    Pill,
    Stash,
}
impl Policy {
    pub fn copies(self) -> bool {
        matches!(self, Self::Pill | Self::Stash)
    }
    pub fn allowed(self, stash_enabled: bool, hover_enabled: bool) -> Self {
        match self {
            Self::Stash | Self::Pill if stash_enabled => self,
            Self::Hover if hover_enabled => self,
            _ => Self::Reject,
        }
    }
}

/// An advertised format is not permission to read its content. The destination
/// must be an explicit enabled stash zone and the source must permit COPY.
pub(crate) fn route(zone: Policy, supported: bool, ours: bool, source_any: bool, source_copy: bool, left: bool) -> Policy {
    if !supported || ours || !source_any {
        return Policy::Reject;
    }
    match zone {
        Policy::Stash | Policy::Pill if source_copy => zone,
        Policy::Hover if left => zone,
        _ => Policy::Reject,
    }
}
pub(crate) fn read_copy<T>(policy: Policy, read: impl FnOnce() -> Option<T>) -> Option<T> {
    if policy.copies() { read() } else { None }
}

/// Data-object COM calls can be reentrant. Do not commit a
/// payload if the accepted gesture or its destination changed during a read.
pub(crate) fn confirm_copy<T>(payload: Option<T>, expected: Option<Origin>, current: Option<Origin>, policy: Policy) -> Option<T> {
    payload.filter(|_| expected.is_some() && expected == current && policy.copies())
}

/// Keep the contents out of Debug event diagnostics. Only an explicitly
/// accepted stash Drop can construct this payload in the COM callback.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Payload {
    Files(Vec<String>),
    Text(String),
}
impl std::fmt::Debug for Payload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // These are diagnostic labels, not user-facing translation keys.
        f.write_str(match self {
            Self::Files(_) => "Files(<redacted>)",
            Self::Text(_) => "Text(<redacted>)",
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Origin {
    pub win: isize,
    pub serial: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub hwnd: isize,
    pub pid: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    Ignored,
    Same,
    Changed,
}
pub(crate) struct HoverGesture<T=Target> {
    active: Option<Origin>,
    target: Option<T>,
    fired: bool,
    latest: u64,
}
impl<T> Default for HoverGesture<T>{
    fn default()->Self{Self{active:None,target:None,fired:false,latest:0}}
}
impl<T:Clone+PartialEq> HoverGesture<T> {
    pub fn is_active(&self)->bool{self.active.is_some()}
    pub fn observe(&mut self, origin: Origin, target: Option<T>) -> Change {
        if origin.serial == 0 || origin.serial < self.latest || (origin.serial == self.latest && self.active != Some(origin)) {
            return Change::Ignored;
        }
        if self.active == Some(origin) && self.target == target {
            return Change::Same;
        }
        self.latest = origin.serial;
        self.active = Some(origin);
        self.target = target;
        self.fired = false;
        Change::Changed
    }
    pub fn leave(&mut self, origin: Origin) -> bool {
        if self.active != Some(origin) {
            return false;
        }
        self.active = None;
        self.target = None;
        self.fired = false;
        true
    }
    pub fn fire(&mut self) -> Option<(Origin, T)> {
        if self.fired {
            return None;
        }
        let next = self.active.zip(self.target.clone())?;
        self.fired = true;
        Some(next)
    }
    pub fn claim_drop(&mut self, origin: Origin) -> bool {
        self.leave(origin)
    }
    pub fn suspend(&mut self) {
        self.active = None;
        self.target = None;
        self.fired = false;
    }
    pub fn clear_hover(&mut self) {
        self.target = None;
        self.fired = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    #[test]
    fn only_copy_capable_supported_explicit_stash_can_read_a_disposable_payload() {
        for policy in [Policy::Reject, Policy::Hover] {
            let calls = Cell::new(0);
            assert_eq!(
                read_copy(policy, || {
                    calls.set(1);
                    Some("synthetic.txt")
                }),
                None
            );
            assert_eq!(calls.get(), 0, "rejected/hover target must not read payload");
        }
        for policy in [Policy::Stash, Policy::Pill] {
            let calls = Cell::new(0);
            assert_eq!(
                read_copy(policy, || {
                    calls.set(1);
                    Some("synthetic text")
                }),
                Some("synthetic text")
            );
            assert_eq!(calls.get(), 1);
        }
        assert_eq!(route(Policy::Reject, true, false, true, true, true), Policy::Reject);
        assert_eq!(Policy::Stash.allowed(false, true), Policy::Reject);
        assert_eq!(Policy::Hover.allowed(true, false), Policy::Reject);
        assert_eq!(Policy::Pill.allowed(true, false), Policy::Pill);
        assert_eq!(route(Policy::Stash, true, false, true, false, true), Policy::Reject, "MOVE-only source is not copied");
        assert_eq!(route(Policy::Pill, false, false, true, true, true), Policy::Reject);
        assert_eq!(route(Policy::Pill, true, true, true, true, true), Policy::Reject, "our own drag never re-imports");
        assert_eq!(route(Policy::Pill, true, false, true, true, false), Policy::Pill, "button already released at Drop");
        assert_eq!(route(Policy::Hover, true, false, true, false, true), Policy::Hover, "restore without reading MOVE-only data");
        assert_eq!(route(Policy::Hover, true, false, true, true, false), Policy::Reject, "no left-held drag, no focus");
    }
    #[test]
    fn reentrant_data_read_cannot_commit_to_a_new_or_disabled_destination() {
        let a = Some(Origin { win: 1, serial: 1 });
        let b = Some(Origin { win: 1, serial: 2 });
        assert_eq!(confirm_copy(Some("fixture"), a, b, Policy::Stash), None);
        assert_eq!(confirm_copy(Some("fixture"), a, a, Policy::Reject), None);
        assert_eq!(confirm_copy(Some("fixture"), a, a, Policy::Hover), None);
        assert_eq!(confirm_copy(Some("fixture"), a, a, Policy::Pill), Some("fixture"));
    }
    #[test]
    fn payload_debug_never_contains_any_dropped_text_or_path() {
        assert!(!format!("{:?}", Payload::Text("synthetic-private-text".into())).contains("synthetic-private"));
        assert!(!format!("{:?}", Payload::Files(vec!["synthetic-private-path".into()])).contains("synthetic-private"));
    }
    #[test]
    fn stale_leave_or_timer_never_restores_another_drag_and_one_hover_only_fires_once() {
        let (a, b) = (Origin { win: 1, serial: 1 }, Origin { win: 2, serial: 2 });
        let (x, y) = (Target { hwnd: 10, pid: 4 }, Target { hwnd: 20, pid: 5 });
        let mut g = HoverGesture::default();
        assert_eq!(g.observe(a, Some(x)), Change::Changed);
        assert_eq!(g.observe(a, Some(x)), Change::Same);
        assert_eq!(g.fire(), Some((a, x)));
        assert_eq!(g.fire(), None);
        assert_eq!(g.observe(a, Some(y)), Change::Changed);
        assert_eq!(g.observe(b, Some(x)), Change::Changed);
        assert!(!g.leave(a));
        assert_eq!(g.observe(a, Some(y)), Change::Ignored);
        assert_eq!(g.fire(), Some((b, x)));
        assert!(g.leave(b));
        let c = Origin { win: 2, serial: 3 };
        g.observe(c, Some(x));
        g.suspend();
        assert_eq!(g.observe(c, Some(x)), Change::Ignored);
        assert_eq!(g.observe(b, Some(x)), Change::Ignored, "late DragOver cannot revive cancelled gesture");
        assert_eq!(g.fire(), None);
    }
    #[test]
    fn exact_noncopy_preview_receipt_survives_the_delay_without_rebinding(){
        #[derive(Clone,Debug,PartialEq,Eq)]
        struct Proof{hwnd:isize,pid:u32,generation:u64,group:String}
        let origin=Origin{win:1,serial:1};
        let old=Proof{hwnd:10,pid:4,generation:1,group:"app".into()};
        let replacement=Proof{generation:2,..old.clone()};
        let mut g=HoverGesture::default();
        assert_eq!(g.observe(origin,Some(old.clone())),Change::Changed);
        let fired=g.fire().unwrap().1;
        assert_eq!(fired,old);assert_ne!(fired,replacement);
        assert!(g.fire().is_none());
        assert_eq!(g.observe(origin,Some(replacement.clone())),Change::Changed);
        assert_eq!(g.fire(),Some((origin,replacement)));
    }
    #[test]
    fn accepted_drop_has_one_live_origin_and_cancels_pending_hover() {
        let a = Origin { win: 1, serial: 1 };
        let b = Origin { win: 2, serial: 2 };
        let mut g = HoverGesture::default();
        g.observe(a, Some(Target { hwnd: 10, pid: 4 }));
        g.observe(b, None);
        assert!(!g.claim_drop(a));
        assert!(g.claim_drop(b));
        assert!(!g.claim_drop(b));
        assert!(g.fire().is_none());
    }
}
