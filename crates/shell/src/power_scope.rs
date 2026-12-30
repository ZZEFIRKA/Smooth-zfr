//! Read-only power scheme demand. The UI grants a fresh exact rendered panel
//! lease; a worker may not wake or publish for a retired lease.
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pane { Floating, Attached }
/// Match exact layout intent to exactly one actual current surface. An
/// attached panel is not visible while its status island is stowed.
pub(crate) fn pane(floating:bool, pop:bool, attached:bool, island_visible:bool)->Option<Pane>{
    match (floating,pop,attached,island_visible){
        (true,true,false,_)=>Some(Pane::Floating),
        (false,false,true,true)=>Some(Pane::Attached),
        _=>None,
    }
}
/// Match Overlay::refresh: an attached owner has to be allowed by the
/// current display profile AND present among the arranged islands, otherwise
/// the intentional explicit panel uses Pop. A stale profile cannot grant.
pub(crate) fn profile_pane(grows:bool,profile_shows:bool,owner_arranged:bool,ready:bool,pop:bool,attached:bool,island_visible:bool)->Option<Pane>{
    if !ready{return None;}
    let floating=!(grows&&profile_shows&&owner_arranged);
    pane(floating,pop,attached,island_visible)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Target { pub monitor: isize, pub input: isize, pub show: isize, pub pane: Pane }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Lease { pub generation: u64, pub target: Target }

#[derive(Default)]
pub(crate) struct Visibility { next: u64, current: Option<Lease> }
impl Visibility {
    pub fn current(&self) -> Option<Lease> { self.current }
    fn mint(&mut self, target: Target) -> Option<Lease> {
        if target.monitor==0 || target.input==0 || target.show==0 { return None; }
        self.next=self.next.checked_add(1)?;
        Some(Lease{generation:self.next,target})
    }
    /// Before composition/acceptance only revoke; grant only after success.
    pub fn revise(&mut self, target: Option<Target>, grant: bool) -> bool {
        let old=self.current;
        if old.map(|l|l.target)==target { return false; }
        self.current=if grant {target.and_then(|t|self.mint(t))}else{None};
        old!=self.current
    }
    /// An actual user action on the current pane retires its previous read
    /// lease even if the native setter fails. Synchronous actual readback
    /// belongs to the new lease, not to an old queued snapshot.
    pub fn renew(&mut self) -> Option<Lease> {
        self.current=self.current.and_then(|l|self.mint(l.target));
        self.current
    }
    pub fn accepts(&self, reported: Lease) -> bool { self.current==Some(reported) }
    pub fn needs_grant(&self,target:Option<Target>)->bool {
        self.current.is_none() && self.next!=u64::MAX && target.is_some()
    }
}

/// One latest request and one atomic authorization gate. This mailbox is
/// intentionally independent of the wake channel; a full one-slot wake
/// channel still leaves exactly the latest pending request for the worker.
#[derive(Default)]
pub(crate) struct Mailbox { generation: AtomicU64, pending: Mutex<Option<Lease>> }
impl Mailbox {
    pub fn replace(&self, lease: Option<Lease>) {
        let mut pending=self.pending.lock().unwrap_or_else(|e|e.into_inner());
        self.generation.store(lease.map_or(0,|l|l.generation),SeqCst);
        *pending=lease;
    }
    pub fn take(&self)->Option<Lease>{self.pending.lock().unwrap_or_else(|e|e.into_inner()).take()}
    pub fn current(&self,lease:Lease)->bool {
        lease.generation!=0 && self.generation.load(SeqCst)==lease.generation
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn target(monitor:isize,input:isize,show:isize)->Target{Target{monitor,input,show,pane:Pane::Floating}}
    #[test]
    fn only_a_composed_panel_grants_and_same_panel_does_not_poll(){
        let t=target(1,11,12);let mut v=Visibility::default();
        assert!(!v.revise(Some(t),false));assert!(v.current().is_none());
        assert!(v.revise(Some(t),true));let a=v.current().unwrap();
        assert!(v.accepts(a));assert!(!v.revise(Some(t),true));assert!(!v.revise(Some(t),false));
    }
    #[test]
    fn hide_close_and_reopen_require_new_generation(){
        let t=target(1,11,12);let mut v=Visibility::default();
        v.revise(Some(t),true);let a=v.current().unwrap();
        assert!(v.revise(None,false));assert!(!v.accepts(a));
        assert!(!v.revise(Some(t),false));assert!(v.needs_grant(Some(t)));
        assert!(v.revise(Some(t),true));let b=v.current().unwrap();
        assert!(b.generation>a.generation && !v.accepts(a));
    }
    #[test]
    fn monitor_or_rebuilt_window_cannot_receive_an_old_snapshot(){
        let mut v=Visibility::default();v.revise(Some(target(1,11,12)),true);let a=v.current().unwrap();
        for t in [target(2,11,12),target(2,21,22),target(2,21,23)] {
            let old=v.current().unwrap();assert!(v.revise(Some(t),false));assert!(!v.accepts(old));
            assert!(v.revise(Some(t),true));assert!(!v.accepts(a));
        }
    }
    #[test]
    fn an_explicit_action_retires_pending_same_surface_read(){
        let mut v=Visibility::default();v.revise(Some(target(1,11,12)),true);let old=v.current().unwrap();
        let fresh=v.renew().unwrap();assert!(fresh.generation>old.generation && fresh.target==old.target);
        assert!(!v.accepts(old) && v.accepts(fresh));
        assert!(!v.revise(Some(fresh.target),true),"actual readback is not a new periodic request");
    }
    #[test]
    fn mailbox_coalesces_and_cancellation_removes_pending_authority(){
        let mut v=Visibility::default();v.revise(Some(target(1,11,12)),true);let a=v.current().unwrap();
        let q=Mailbox::default();q.replace(Some(a));assert_eq!(q.take(),Some(a));assert!(q.current(a));
        let b=v.renew().unwrap();q.replace(Some(b));assert!(!q.current(a));
        let c=v.renew().unwrap();q.replace(Some(c));assert_eq!(q.take(),Some(c));assert!(!q.current(b));
        assert!(q.current(c));assert_eq!(q.take(),None);q.replace(None);assert!(!q.current(c));assert_eq!(q.take(),None);
    }
    #[test]
    fn only_exact_floating_or_visible_attached_surface_and_slot_transition(){
        assert_eq!(pane(true,true,false,false),Some(Pane::Floating));
        assert_eq!(pane(false,false,true,true),Some(Pane::Attached));
        for (intent,pop,attached,visible) in [(true,false,true,true),(false,true,false,true),
            (true,true,true,true),(false,true,true,true),(false,false,true,false),(true,false,false,true)] {
            assert_eq!(pane(intent,pop,attached,visible),None);
        }
        let t=target(1,11,12);let mut v=Visibility::default();v.revise(Some(t),true);
        let floating=v.current().unwrap();let attached=Target{pane:Pane::Attached,..t};
        assert!(v.revise(Some(attached),false));assert!(!v.accepts(floating));
        assert!(v.revise(Some(attached),true));assert!(!v.accepts(floating));
        assert_eq!(v.current().unwrap().target,attached);
    }
    #[test]
    fn hidden_or_unarranged_status_uses_current_explicit_pop_only(){
        assert_eq!(profile_pane(true,false,false,true,true,false,false),Some(Pane::Floating));
        assert_eq!(profile_pane(true,true,false,true,true,false,false),Some(Pane::Floating));
        assert_eq!(profile_pane(true,true,true,true,false,true,true),Some(Pane::Attached));
        assert_eq!(profile_pane(true,false,true,true,false,true,true),None);
        assert_eq!(profile_pane(true,false,false,false,true,false,false),None);
        assert_eq!(profile_pane(true,true,true,false,false,true,true),None);
        assert_eq!(profile_pane(true,false,true,true,true,true,true),None);
        let mut v=Visibility::default();let t=target(1,11,12);
        v.revise(Some(t),true);let old=v.current().unwrap();
        assert!(v.revise(None,false));assert!(!v.accepts(old));
        assert!(!v.revise(Some(t),false));assert!(v.revise(Some(t),true));assert!(!v.accepts(old));
    }
    #[test]
    fn generation_exhaustion_and_invalid_targets_fail_closed(){
        let mut v=Visibility{next:u64::MAX-1,current:None};
        v.revise(Some(target(1,11,12)),true);let last=v.current().unwrap();assert_eq!(last.generation,u64::MAX);
        assert!(v.renew().is_none());assert!(!v.accepts(last));assert!(!v.needs_grant(Some(last.target)));
        let mut fresh=Visibility::default();assert!(!fresh.revise(Some(target(1,0,12)),true));assert!(fresh.current().is_none());
    }
}
