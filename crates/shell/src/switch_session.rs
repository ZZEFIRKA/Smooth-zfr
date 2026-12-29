//! The Alt+Tab gesture's identity snapshot, independent of filtered visibility.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Target {
    pub hwnd: isize,
    pub pid: u32,
}
pub(crate) const NO_SELECTION: usize = usize::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Gesture { New, Repeat, Stale }
/// The opted-in monitor is frozen at the start of this one physical
/// gesture, never a later pointer sample. A screen with no local targets
/// initially keeps the normal global list (still on the original screen).
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(crate) struct MonitorScope {
    pub monitor:isize,
    input:isize,
    epoch:u64,
    local_only:bool,
}
impl MonitorScope{
    pub fn new(monitor:isize,input:isize,epoch:u64)->Self{
        Self{monitor,input,epoch,local_only:false}
    }
    pub fn current(self,epoch:u64,input:Option<isize>)->bool{
        self.monitor!=0&&self.input!=0&&epoch!=u64::MAX&&self.epoch==epoch&&input==Some(self.input)
    }
    pub fn restricted(self)->Option<isize>{self.local_only.then_some(self.monitor)}
}
/// Choose the scope from the original proven HWND list. Never enlarge a
/// previously restricted gesture after a local window leaves or closes.
pub(crate) fn scope_targets(targets:Vec<(Target,isize)>,mut scope:Option<MonitorScope>)->(Vec<Target>,Option<MonitorScope>){
    if let Some(s)=&mut scope{
        s.local_only=targets.iter().any(|(_,monitor)|*monitor==s.monitor);
    }
    let restricted=scope.and_then(MonitorScope::restricted);
    (targets.into_iter().filter(|(_,monitor)|restricted.is_none_or(|m|m==*monitor)).map(|(target,_)|target).collect(),scope)
}

#[derive(Default)]
pub(crate) struct SwitchSession {
    gesture: Option<u64>,
    latest: u64,
    origin: Option<Target>,
    targets: Vec<Target>,
    monitor: Option<MonitorScope>,
}
impl SwitchSession {
    pub fn classify(&self, id: u64) -> Gesture {
        if self.gesture == Some(id) { Gesture::Repeat }
        else if id == 0 || id <= self.latest { Gesture::Stale }
        else { Gesture::New }
    }
    #[cfg(test)]
    pub fn begin(&mut self,id:u64,origin:Target,targets:Vec<Target>){
        self.begin_scoped(id,origin,targets,None);
    }
    pub fn begin_scoped(&mut self,id:u64,origin:Target,targets:Vec<Target>,scope:Option<MonitorScope>) {
        if self.classify(id) != Gesture::New { return; }
        self.gesture = Some(id);
        self.latest = id;
        self.origin = Some(origin);
        self.targets = targets;
        self.monitor=scope;
    }
    pub fn monitor(&self,id:u64)->Option<MonitorScope>{
        self.owns(id).then_some(self.monitor).flatten()
    }
    pub fn restricted_monitor(&self)->Option<isize>{
        self.monitor.and_then(MonitorScope::restricted)
    }
    pub fn current(&self) -> Option<u64> { self.gesture }
    pub fn origin(&self, id: u64) -> Option<Target> { self.owns(id).then_some(self.origin).flatten() }
    pub fn owns(&self, id: u64) -> bool { self.gesture == Some(id) }
    pub fn active(&self) -> bool { self.gesture.is_some() }
    pub fn has_targets(&self) -> bool {
        !self.targets.is_empty()
    }
    pub fn handles(&self) -> impl Iterator<Item = isize> + '_ {
        self.targets.iter().map(|t| t.hwnd)
    }
    pub fn remove(&mut self, hwnd: isize) {
        self.targets.retain(|t| t.hwnd != hwnd);
    }
    pub fn target(&self, hwnd: isize) -> Option<Target> {
        self.targets.iter().find(|t| t.hwnd == hwnd).copied()
    }
    /// Preserve snapshot order and the selected actual window. If the selected
    /// identity vanishes, leave no selection until the user explicitly chooses.
    pub fn retain_live(&mut self, live: impl IntoIterator<Item = Target>, shown: &mut Vec<isize>, selected: &mut usize) -> bool {
        if !self.active() {
            return false;
        }
        let live: std::collections::HashSet<_> = live.into_iter().collect();
        let previous = shown.get(*selected).copied();
        let before = (self.targets.len(), shown.len(), *selected);
        self.targets.retain(|t| live.contains(t));
        shown.retain(|h| self.target(*h).is_some());
        *selected = previous.and_then(|h| shown.iter().position(|v| *v == h)).unwrap_or(NO_SELECTION);
        before != (self.targets.len(), shown.len(), *selected)
    }
    pub fn end(&mut self) {
        self.gesture = None;
        self.origin = None;
        self.targets.clear();
        self.monitor=None;
    }
}
/// The recorded external owner is meaningful only while it is actually the
/// foreground root or the current Smooth input owns focus for that same owner.
pub(crate) fn origin(observed: Target, own_input: bool, previous: Option<Target>) -> Target {
    if own_input { previous.unwrap_or(observed) } else { observed }
}

/// The same exact root+PID must own a delayed activation request. A
/// numeric holder reused by another process is not the previous gesture.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) struct FocusLease {
    pub id:u64,
    pub holder:Target,
    pub previous:Option<Target>,
}
impl FocusLease{
    pub fn accepts(self,front:Target)->bool{
        front==self.holder||self.previous==Some(front)
    }
}

/// Cancelling without a target may return only the foreground this exact
/// gesture borrowed. Unlike a completion, it never gets a stale initial try.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(crate) struct CancelFocus {
    pub id:u64,
    pub holder:Target,
    pub origin:Target,
}
impl CancelFocus {
    pub fn permits(self,latest:u64,observed:Option<(Target,Target)>)->bool {
        self.id!=0&&self.id==latest&&self.holder!=self.origin
            &&observed==Some((self.holder,self.origin))
    }
}

/// A quick A completion gets one ordinary foreground attempt even if physical
/// B arrived before the UI drained A. It must not synthesize compatibility
/// input, borrow foreground or keep retrying while the newer gesture owns Alt.
pub(crate) fn focus_attempt(id: u64, latest: u64, allowed: bool, initial: bool) -> Option<bool> {
    if id == 0 || latest < id || !allowed || (!initial && latest != id) { return None; }
    Some(initial && latest == id)
}

/// Keep the usual pointer-monitor selection for external foreground (or
/// an actual own-input handoff with a proven external prior owner). An
/// own-only gesture must preserve its exact current input on its own monitor.
pub(crate) fn open_monitor(front:Target, origin:Target, own:Option<isize>, pointer:isize)->isize{
    if front==origin {own.unwrap_or(pointer)} else {pointer}
}

/// Typing is an explicit selection action. Keep the old choice if still visible,
/// otherwise select the first actual match (and never select an empty result).
pub(crate) fn select_filtered(old: &[isize], selected: usize, new: &[isize]) -> usize {
    old.get(selected).and_then(|h| new.iter().position(|v| v == h)).unwrap_or(if new.is_empty() { NO_SELECTION } else { 0 })
}
pub(crate) fn cycle(selected: usize, n: usize, by: isize) -> usize {
    if n == 0 {
        NO_SELECTION
    } else if selected >= n {
        if by < 0 {
            n - 1
        } else {
            0
        }
    } else {
        (selected as isize + by).rem_euclid(n as isize) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn target(hwnd: isize, pid: u32) -> Target {
        Target { hwnd, pid }
    }
    #[test]
    fn only_the_opted_in_monitor_filters_and_empty_monitor_falls_back_in_original_order(){
        let targets=vec![(target(5,1),20),(target(8,3),10),(target(3,5),20),(target(10,4),30)];
        let all:Vec<_>=targets.iter().map(|(t,_)|*t).collect();
        let local=MonitorScope::new(20,88,7);
        let (filtered,scope)=scope_targets(targets.clone(),Some(local));
        let scope=scope.unwrap();
        assert_eq!(filtered,[target(5,1),target(3,5)]);
        assert_eq!(scope.restricted(),Some(20));
        assert_eq!(scope_targets(targets.clone(),None),(all.clone(),None));
        let (fallback,scope)=scope_targets(targets,Some(MonitorScope::new(11,99,7)));
        assert_eq!(fallback,all);
        assert_eq!(scope.unwrap().restricted(),None);
        assert_eq!(scope.unwrap().monitor,11);
    }

    #[test]
    fn frozen_scope_never_expands_after_selected_window_moves_or_the_monitor_changes(){
        let local=MonitorScope::new(20,88,7);
        let (targets,scope)=scope_targets(vec![(target(5,1),20),(target(8,3),10)],Some(local));
        let mut s=SwitchSession::default();
        s.begin_scoped(1,target(90,9),targets,scope);
        let scope=s.monitor(1).unwrap();
        assert!(scope.current(7,Some(88)));
        assert!(!scope.current(8,Some(88)),"same handle after hotplug is not the previous monitor");
        assert!(!scope.current(7,Some(89)),"a rebuilt input window is a different scene");
        assert!(!scope.current(7,None));
        let mut shown=vec![5];let mut selected=0;
        // Adapter filters the fresh enumerator to restricted_monitor().
        let live=[(target(5,1),10),(target(8,3),10)].into_iter().filter_map(|(t,m)|
            (s.restricted_monitor()==Some(m)).then_some(t)).collect::<Vec<_>>();
        assert!(s.retain_live(live,&mut shown,&mut selected));
        assert!(shown.is_empty()&&!s.has_targets()&&selected==NO_SELECTION);
        assert_eq!(s.restricted_monitor(),Some(20),"don't widen an empty active gesture");
        s.end();
        assert!(s.monitor(1).is_none());
        s.begin(2,target(90,9),vec![target(8,3)]);
        assert!(s.monitor(2).is_none());
        s.begin_scoped(1,target(90,9),vec![],Some(scope));
        s.begin_scoped(2,target(90,9),vec![],Some(scope));
        assert!(s.monitor(2).is_none(),"old or repeated receipt cannot change the active scope");
    }

    #[test]
    fn cancelled_switch_must_still_own_the_exact_borrowed_foreground() {
        let p=CancelFocus{id:3,holder:target(1,2),origin:target(20,30)};
        assert!(p.permits(3,Some((p.holder,p.origin))));
        assert!(!p.permits(4,Some((p.holder,p.origin))));
        assert!(!p.permits(3,None));
        assert!(!p.permits(3,Some((target(1,99),p.origin))));
        assert!(!p.permits(3,Some((p.holder,target(20,99)))));
        assert!(!p.permits(3,Some((p.origin,p.origin))));
    }
    #[test]
    fn empty_filter_or_all_closed_windows_are_not_a_new_gesture() {
        let mut s = SwitchSession::default();
        assert_eq!(s.classify(1),Gesture::New);
        s.begin(1,target(90,9),vec![target(10, 1)]);
        assert_eq!(s.classify(1),Gesture::Repeat);
        assert_eq!(s.classify(1),Gesture::Repeat, "filter has no matches, do not clear it or reseed from the desktop");
        let mut shown = vec![10];
        let mut selected = 0;
        s.retain_live([], &mut shown, &mut selected);
        assert!(shown.is_empty());
        assert_eq!(s.classify(1),Gesture::Repeat, "all windows closed while Alt remains down");
        s.end();
        assert_eq!(s.classify(1),Gesture::Stale);
        assert_eq!(s.classify(2),Gesture::New);
    }
    #[test]
    fn a_stale_queued_gesture_cannot_reseed_or_own_a_later_session() {
        let mut s=SwitchSession::default();
        s.begin(4,target(90,9),vec![target(10,1)]);
        assert!(s.owns(4));
        s.end();
        assert_eq!(s.classify(4),Gesture::Stale);
        s.begin(5,target(90,9),vec![target(20,2)]);
        assert_eq!(s.classify(4),Gesture::Stale);
        assert!(!s.owns(4));
        assert!(s.owns(5));
        s.begin(4,target(90,9),vec![target(10,1)]); // stale Switch A cannot overwrite B
        assert!(s.target(10).is_none());
        assert!(s.target(20).is_some());
    }
    #[test]
    fn vanished_or_reused_identity_cannot_be_selected_from_the_old_snapshot() {
        let mut s = SwitchSession::default();
        s.begin(1,target(90,9),vec![target(10, 1), target(20, 2), target(30, 3)]);
        let mut shown = vec![10, 20, 30];
        let mut selected = 1;
        assert!(s.retain_live([target(20, 2), target(30, 3), target(40, 4)], &mut shown, &mut selected));
        assert_eq!((shown.as_slice(), selected), (&[20, 30][..], 0), "unrelated disappearance preserves selected identity");
        assert!(s.target(40).is_none(), "new app is not a surprise mid-gesture tile");
        assert!(s.retain_live([target(20, 99), target(30, 3)], &mut shown, &mut selected));
        assert_eq!(shown, vec![30]);
        assert!(s.target(20).is_none(), "same numeric HWND in another process is not the original window");
        assert_eq!(selected, NO_SELECTION, "Alt-up must not activate a different window after chosen target vanished");
    }
    #[test]
    fn exact_origin_survives_own_input_but_not_unrelated_or_recycled_owner() {
        let own=target(40,4);
        let a=target(10,1);
        let b=target(20,2);
        let mut s=SwitchSession::default();
        s.begin(1,a,vec![b]);
        assert_eq!(s.origin(1),Some(origin(own,true,Some(a))));
        assert_ne!(s.origin(1),Some(origin(own,true,Some(target(10,99)))));
        assert_ne!(s.origin(1),Some(origin(b,false,Some(a))));
        assert_eq!(s.origin(1),Some(origin(a,false,Some(b))));
        s.end();s.begin(2,b,vec![a]);
        assert_eq!(s.origin(1),None);
        assert_eq!(s.origin(2),Some(b));
    }
    #[test]
    fn a_completed_gesture_never_retries_or_borrows_after_later_physical_capture() {
        assert_eq!(focus_attempt(1,1,true,true),Some(true));
        assert_eq!(focus_attempt(1,1,true,false),Some(false));
        // Latest issued serial survives even after B has already released.
        assert_eq!(focus_attempt(1,2,true,true),Some(false));
        assert_eq!(focus_attempt(1,2,true,false),None);
        assert_eq!(focus_attempt(2,2,true,true),Some(true));
        assert_eq!(focus_attempt(2,2,false,true),None);
        assert_eq!(focus_attempt(2,1,true,true),None);
        let lease=FocusLease{id:1,holder:target(10,1),previous:Some(target(20,2))};
        assert!(lease.accepts(target(10,1)));
        assert!(lease.accepts(target(20,2)));
        assert!(!lease.accepts(target(10,99)));
        assert!(!lease.accepts(target(20,99)));
    }
    #[test]
    fn only_own_only_gesture_keeps_actual_input_monitor() {
        let own=target(40,4);
        let external=target(10,1);
        assert_eq!(open_monitor(own,own,Some(100),200),100);
        assert_eq!(open_monitor(own,external,Some(100),200),200);
        assert_eq!(open_monitor(external,external,None,200),200);
    }
    #[test]
    fn navigation_after_lost_selection_requires_a_new_explicit_choice() {
        assert_eq!(cycle(NO_SELECTION, 3, 1), 0);
        assert_eq!(cycle(NO_SELECTION, 3, -1), 2);
        assert_eq!(cycle(NO_SELECTION, 0, 1), NO_SELECTION);
    }
    #[test]
    fn filtering_keeps_selected_window_if_it_still_matches() {
        assert_eq!(select_filtered(&[10, 20, 30], 1, &[10, 20]), 1);
        assert_eq!(select_filtered(&[10, 20, 30], 1, &[30]), 0);
        assert_eq!(select_filtered(&[10, 20, 30], 1, &[]), NO_SELECTION);
    }
}
