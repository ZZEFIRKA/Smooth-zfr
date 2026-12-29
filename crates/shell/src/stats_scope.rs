//! Leases for UI-visible disk capacity, disk activity, and process ranking.
//! No native reads; a queued result may populate only its current surface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Scope {
    pub gpu: Option<(u64, smooth_platform::gpu::Demand)>,
    pub capacity: Option<u64>,
    pub activity: Option<u64>,
    pub top: Option<(u64, bool)>, // true: rank by memory, false: rank by CPU
}
impl Scope {
    pub fn capacity_accepts(self, reported: Self) -> bool { self.capacity.is_some() && self.capacity == reported.capacity }
    pub fn activity_accepts(self, reported: Self) -> bool { self.capacity_accepts(reported) && self.activity.is_some() && self.activity == reported.activity }
    pub fn top_accepts(self, reported: Self) -> bool { self.top.is_some() && self.top == reported.top }
}
#[derive(Default)]
pub(crate) struct Visibility { next: u64, scope: Scope, top_target: Option<(isize, bool)>, gpu_target: Option<(Option<isize>, smooth_platform::gpu::Demand)> }
impl Visibility {
    pub fn current(&self) -> Scope { self.scope }
    pub fn revise_gpu(&mut self, target: Option<(Option<isize>, smooth_platform::gpu::Demand)>, grant: bool) {
        let target = target.filter(|target| grant || self.gpu_target == Some(*target));
        if target != self.gpu_target {
            self.gpu_target = target;
            // Zero is the disabled worker gate. Never issue it on overflow.
            self.scope.gpu=target.and_then(|(_,demand)|{
                let lease=self.next.checked_add(1)?;
                self.next=lease;Some((lease,demand))
            });
        }
    }
    fn lease(&mut self) -> u64 { self.next = self.next.wrapping_add(1); self.next }
    /// Before composition/acceptance, only revoke old leases. Granting new
    /// ones requires a freshly composed matching surface.
    pub fn revise(&mut self, capacity: bool, activity: bool, top: Option<(isize, bool)>, grant: bool) -> Option<Scope> {
        let old = self.scope;
        let capacity = capacity && (grant || old.capacity.is_some());
        let activity = capacity && activity && (grant || old.activity.is_some());
        let top = top.filter(|target| grant || self.top_target == Some(*target));
        if capacity != old.capacity.is_some() {
            self.scope.capacity = capacity.then(|| self.lease());
        }
        if activity != old.activity.is_some() {
            self.scope.activity = activity.then(|| self.lease());
        }
        if top != self.top_target {
            self.top_target = top;
            self.scope.top = top.map(|(_, memory)| (self.lease(), memory));
        }
        (old != self.scope).then_some(self.scope)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closing_and_reopening_disk_demand_rejects_stale_results() {
        let mut v = Visibility::default();
        assert_eq!(v.revise(false,true,None,true),None,"activity cannot outlive capacity");
        let old = v.revise(true,true,None,true).unwrap();
        assert!(old.capacity_accepts(old) && old.activity_accepts(old));
        assert_eq!(v.revise(true,true,None,true),None);
        assert_eq!(v.revise(false,false,None,true),Some(Scope::default()));
        let new = v.revise(true,true,None,true).unwrap();
        assert!(!new.capacity_accepts(old) && !new.activity_accepts(old));
        assert!(new.capacity_accepts(new) && new.activity_accepts(new));
    }
    #[test]
    fn capacity_only_does_not_authorize_an_old_activity_result() {
        let mut v=Visibility::default();
        let busy=v.revise(true,true,None,true).unwrap();
        let capacity=v.revise(true,false,None,true).unwrap();
        assert!(capacity.capacity_accepts(busy));
        assert!(!capacity.activity_accepts(busy));
        let reopened=v.revise(true,true,None,true).unwrap();
        assert!(reopened.capacity_accepts(busy));
        assert!(!reopened.activity_accepts(busy));
    }
    #[test]
    fn switching_widgets_and_reopening_never_reuses_top_lease() {
        let mut v=Visibility::default();
        let cpu=v.revise(false,false,Some((1,false)),true).unwrap();
        let memory=v.revise(false,false,Some((1,true)),true).unwrap();
        assert!(!memory.top_accepts(cpu));
        assert!(memory.top_accepts(memory));
        assert_eq!(v.revise(false,false,None,true),Some(Scope::default()));
        let fresh=v.revise(false,false,Some((1,true)),true).unwrap();
        assert!(!fresh.top_accepts(memory));
    }
    #[test]
    fn before_render_revokes_but_cannot_grant_or_reuse_old_monitor() {
        let mut v=Visibility::default();
        assert_eq!(v.revise(true,true,Some((1,false)),false),None);
        let old=v.revise(true,true,Some((1,false)),true).unwrap();
        let closed=v.revise(false,false,None,false).unwrap();
        assert!(!closed.capacity_accepts(old) && !closed.top_accepts(old));
        assert_eq!(v.revise(true,true,Some((1,false)),false),None);
        let reopened=v.revise(true,true,Some((1,false)),true).unwrap();
        assert!(!reopened.capacity_accepts(old) && !reopened.top_accepts(old));
        let moving=v.revise(true,true,Some((2,false)),false).unwrap();
        assert!(!moving.top_accepts(reopened) && moving.capacity_accepts(reopened));
        let moved=v.revise(true,true,Some((2,false)),true).unwrap();
        assert!(!moved.top_accepts(reopened) && moved.top_accepts(moved));
        let switch=v.revise(true,false,Some((2,true)),false).unwrap();
        assert!(!switch.top_accepts(moved) && !switch.activity_accepts(moved));
        assert_eq!(v.revise(true,false,Some((2,true)),false),None);
    }
}

#[test]
fn gpu_lease_needs_the_current_visible_surface() {
    let mut v = Visibility::default();
    let demand = smooth_platform::gpu::Demand { selected: Default::default(), explicit: None, details: true };
    let old = Some((Some(1), demand));
    v.revise_gpu(old, false);
    assert!(v.current().gpu.is_none());
    v.revise_gpu(old, true);
    let first = v.current().gpu.unwrap().0;
    v.revise_gpu(Some((Some(2), demand)), false);
    assert!(v.current().gpu.is_none());
    v.revise_gpu(old, true);
    assert_ne!(v.current().gpu.unwrap().0, first);
}

#[test]
fn gpu_lease_never_wraps_into_disabled_zero(){
    let mut v=Visibility{next:u64::MAX,..Default::default()};
    let demand=smooth_platform::gpu::Demand{selected:Default::default(),explicit:None,details:false};
    v.revise_gpu(Some((None,demand)),true);
    assert!(v.current().gpu.is_none());
}
