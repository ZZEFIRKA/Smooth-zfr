//! Geometry and bounded work-area rechecks for one owned appbar strip.
//! No platform APIs or Explorer messages; the caller must prove live ownership.
use std::time::Duration;

pub(super) const CHECK_SETTLE_MS: u64 = 2000;
pub(super) const CHECK_AFTER_REQUEST_MS: u64 = 4000;
const MAX_RETRIES: u8 = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Target {
    pub monitor: isize,
    pub name: String,
    screen: [i32; 4],
    top: bool,
    height: i32,
}
impl Target {
    pub fn new(monitor: isize, name: String, x: i32, y: i32, w: i32, h: i32, top: bool, height: i32) -> Option<Self> {
        if monitor == 0 || name.is_empty() || w <= 0 || h <= 0 || height <= 0 || height >= h { return None; }
        let screen = [x, y, x.checked_add(w)?, y.checked_add(h)?];
        Some(Self { monitor, name, screen, top, height })
    }
    pub fn rectangle(&self) -> [i32; 4] {
        let [l,t,r,b] = self.screen;
        if self.top { [l,t,r,t+self.height] } else { [l,b-self.height,r,b] }
    }
    pub fn top(&self) -> bool { self.top }
    pub fn geometry(&self) -> (i32,i32,i32,i32,i32) {
        let [l,t,r,b]=self.screen;
        (l,t,r-l,b-t,self.height)
    }
    pub fn same_monitor(&self,name:&str,screen:[i32;4])->bool { name==self.name && screen==self.screen }
    pub fn observe(&self, name: &str, screen: [i32; 4], work: [i32; 4]) -> Observation {
        if name != self.name || screen != self.screen { return Observation::Unknown; }
        let [l,t,r,b] = screen;
        let [wl,wt,wr,wb] = work;
        if wl < l || wt < t || wr > r || wb > b || wl >= wr || wt >= wb { return Observation::Unknown; }
        let strip = self.rectangle();
        if if self.top { wt < strip[3] } else { wb > strip[1] } { Observation::Exposed }
        else { Observation::Covered }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Observation { Unknown, Covered, Exposed }
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Decision { Idle, Wait(u64), Retry }

/// At most two attempts for an observed lost reservation, separated by a
/// settle interval. Only a verified healthy work area replenishes the
/// budget; repeated unknown/stale or exposed reports do not.
#[derive(Default)]
pub(super) struct Budget { attempts: u8 }
impl Budget {
    pub fn observe(&mut self, state: Observation, pending: bool, age: Duration) -> Decision {
        match state {
            Observation::Covered => { self.attempts = 0; Decision::Idle }
            Observation::Unknown => Decision::Idle,
            Observation::Exposed if pending || self.attempts >= MAX_RETRIES => Decision::Idle,
            Observation::Exposed if age < Duration::from_millis(CHECK_SETTLE_MS) => {
                let ms = (Duration::from_millis(CHECK_SETTLE_MS)-age).as_millis() as u64;
                Decision::Wait(ms.max(1))
            }
            Observation::Exposed => { self.attempts += 1; Decision::Retry }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Ticket {
    pub epoch: u64,
    pub explorer: (isize, u32),
    pub revision: u64,
}
impl Ticket {
    pub fn current(self, active: bool, revision: u64, epoch: Option<u64>,
        explorer: Option<(isize,u32)>, marker: bool, owns_window: bool) -> bool {
        active && revision == self.revision && epoch == Some(self.epoch)
            && explorer == Some(self.explorer) && marker && owns_window
    }
}

/// Evidence the isolated AppBar child must independently observe immediately
/// before SETPOS. Neither a command-line HWND nor a PID alone is authority.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct ChildProof {
    pub owner: u32,
    pub birth: u64,
    pub ticket: Ticket,
    pub window: u64,
    pub request: u64,
}
impl ChildProof {
    pub fn accepts(self, parent: Option<u32>, owner: Option<u32>, birth: Option<u64>,
        same_image: bool, window: Option<u64>, cookie: Option<u64>, epoch: Option<u64>, request: Option<u64>,
        explorer: Option<(isize,u32)>, marker: bool, geometry: bool) -> bool {
        self.owner != 0 && self.birth != 0 && self.ticket.revision != 0 && self.ticket.epoch != 0
            && self.window != 0 && self.request != 0
            && parent == Some(self.owner) && owner == parent && birth == Some(self.birth)
            && same_image && window==Some(self.window) && cookie == Some(self.ticket.revision) && epoch == Some(self.ticket.epoch)
            && request==Some(self.request) && explorer == Some(self.ticket.explorer) && marker && geometry
    }
}

/// A confirmed ABM_NEW belongs to the stable own window and that Explorer,
/// not to its changing configuration/revision.
#[derive(Clone,Copy,Debug,PartialEq,Eq,Hash)]
pub(super) struct BlockedRegistration {
    pub hwnd:isize, pub window:u64, pub explorer:(isize,u32),
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct Registration {
    pub window:u64,
    pub explorer:(isize,u32),
    pub blocked:bool,
}
impl Registration {
    pub fn same(self,window:u64,explorer:(isize,u32))->bool {
        window!=0 && self.window==window && self.explorer==explorer
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_monitor_geometry_and_valid_work_area_are_required() {
        let screen = [-1920,120,0,1320];
        let top = Target::new(1,"DISPLAY2".into(),-1920,120,1920,1200,true,60).unwrap();
        let bottom = Target::new(1,"DISPLAY2".into(),-1920,120,1920,1200,false,60).unwrap();
        assert_eq!(top.rectangle(),[-1920,120,0,180]);
        assert_eq!(bottom.rectangle(),[-1920,1260,0,1320]);
        for target in [&top,&bottom] {
            assert_eq!(target.observe("DISPLAY2",screen,screen),Observation::Exposed);
            assert_eq!(target.observe("DISPLAY1",screen,screen),Observation::Unknown);
            assert_eq!(target.observe("DISPLAY2",[0,0,1920,1200],screen),Observation::Unknown);
            assert_eq!(target.observe("DISPLAY2",screen,[-2000,120,0,1320]),Observation::Unknown);
        }
        assert_eq!(top.observe("DISPLAY2",screen,[-1800,180,0,1320]),Observation::Covered);
        assert_eq!(bottom.observe("DISPLAY2",screen,[-1800,120,0,1200]),Observation::Covered);
        assert!(Target::new(0,"D".into(),0,0,100,100,false,10).is_none());
        assert!(Target::new(1,"D".into(),i32::MAX,0,100,100,false,10).is_none());
        assert!(Target::new(1,"D".into(),0,0,100,100,false,100).is_none());
    }
    #[test]
    fn missing_work_area_cannot_queue_unbounded_retries() {
        let mut b=Budget::default();
        let mature=Duration::from_millis(CHECK_SETTLE_MS);
        assert_eq!(b.observe(Observation::Unknown,false,mature),Decision::Idle);
        assert_eq!(b.observe(Observation::Exposed,false,Duration::ZERO),Decision::Wait(CHECK_SETTLE_MS));
        assert_eq!(b.observe(Observation::Exposed,true,mature),Decision::Idle);
        assert_eq!(b.observe(Observation::Exposed,false,mature),Decision::Retry);
        assert_eq!(b.observe(Observation::Exposed,false,Duration::ZERO),Decision::Wait(CHECK_SETTLE_MS));
        assert_eq!(b.observe(Observation::Exposed,false,mature),Decision::Retry);
        for _ in 0..100 {
            assert_eq!(b.observe(Observation::Exposed,false,mature),Decision::Idle);
            assert_eq!(b.observe(Observation::Unknown,false,mature),Decision::Idle);
        }
        assert_eq!(b.observe(Observation::Covered,false,mature),Decision::Idle);
        assert_eq!(b.observe(Observation::Exposed,false,mature),Decision::Retry);
    }
    #[test]
    fn child_reproof_rejects_recycled_or_revoked_ownership() {
        let proof=ChildProof { owner:51,birth:123,ticket:Ticket{epoch:7,explorer:(11,12),revision:3},window:4,request:5 };
        let check=|parent,owner,birth,image,window,cookie,epoch,request,explorer,marker,geometry|
            proof.accepts(parent,owner,birth,image,window,cookie,epoch,request,explorer,marker,geometry);
        assert!(check(Some(51),Some(51),Some(123),true,Some(4),Some(3),Some(7),Some(5),Some((11,12)),true,true));
        assert!(!check(Some(52),Some(51),Some(123),true,Some(4),Some(3),Some(7),Some(5),Some((11,12)),true,true));
        assert!(!check(Some(51),Some(52),Some(123),true,Some(4),Some(3),Some(7),Some(5),Some((11,12)),true,true));
        assert!(!check(Some(51),Some(51),Some(124),true,Some(4),Some(3),Some(7),Some(5),Some((11,12)),true,true));
        assert!(!check(Some(51),Some(51),Some(123),false,Some(4),Some(3),Some(7),Some(5),Some((11,12)),true,true));
        assert!(!check(Some(51),Some(51),Some(123),true,Some(8),Some(3),Some(7),Some(5),Some((11,12)),true,true));
        assert!(!check(Some(51),Some(51),Some(123),true,Some(4),Some(4),Some(7),Some(5),Some((11,12)),true,true));
        assert!(!check(Some(51),Some(51),Some(123),true,Some(4),Some(3),None,Some(5),Some((11,12)),true,true));
        assert!(!check(Some(51),Some(51),Some(123),true,Some(4),Some(3),Some(7),None,Some((11,12)),true,true));
        assert!(!check(Some(51),Some(51),Some(123),true,Some(4),Some(3),Some(7),Some(6),Some((11,12)),true,true));
        assert!(!check(Some(51),Some(51),Some(123),true,Some(4),Some(3),Some(7),Some(5),Some((11,13)),true,true));
        assert!(!check(Some(51),Some(51),Some(123),true,Some(4),Some(3),Some(7),Some(5),Some((11,12)),false,true));
        assert!(!check(Some(51),Some(51),Some(123),true,Some(4),Some(3),Some(7),Some(5),Some((11,12)),true,false));
    }
    #[test]
    fn only_a_proven_same_window_and_explorer_registration_survives_reconfigure() {
        let previous=Registration{window:4,explorer:(11,12),blocked:false};
        assert!(previous.same(4,(11,12)));
        assert!(!previous.same(8,(11,12)));
        assert!(!previous.same(4,(11,13)));
        assert!(!previous.same(4,(22,12)));
        let blocked=Registration{blocked:true,..previous};
        assert!(blocked.same(4,(11,12)) && blocked.blocked);
    }
    #[test]
    fn unconfirmed_child_block_survives_removal_and_same_window_readd() {
        use std::collections::HashSet;
        let key=BlockedRegistration{hwnd:21,window:4,explorer:(11,12)};
        let mut blocked=HashSet::new();
        blocked.insert(key);
        // An ABM_REMOVE removes the separate registration record, not this
        // unconfirmed-child denial. Same HWND + same cookie remains blocked.
        assert!(blocked.contains(&key));
        assert!(!blocked.contains(&BlockedRegistration{window:8,..key}));
        assert!(!blocked.contains(&BlockedRegistration{hwnd:22,..key}));
        assert!(!blocked.contains(&BlockedRegistration{explorer:(11,13),..key}));
    }
    #[test]
    fn queued_retry_needs_same_active_strip_and_ownership() {
        let t=Ticket{epoch:7,explorer:(11,12),revision:3};
        assert!(t.current(true,3,Some(7),Some((11,12)),true,true));
        assert!(!t.current(false,3,Some(7),Some((11,12)),true,true));
        assert!(!t.current(true,4,Some(7),Some((11,12)),true,true));
        assert!(!t.current(true,3,None,Some((11,12)),true,true));
        assert!(!t.current(true,3,Some(8),Some((11,12)),true,true));
        assert!(!t.current(true,3,Some(7),Some((11,99)),true,true));
        assert!(!t.current(true,3,Some(7),Some((11,12)),false,true));
        assert!(!t.current(true,3,Some(7),Some((11,12)),true,false));
    }
}
