//! Pure Wi-Fi scan completion and displayed-adapter lease policy.
use std::time::Duration;

pub(super) const SCAN_TIMEOUT: Duration=Duration::from_secs(4);
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum Freshness {Fresh,Cached}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum Notice {Complete,TimedOut,Failed(u32)}
pub(super) trait ScanTransport {
    type Rows;
    fn start(&mut self)->Result<(),u32>;
    fn wait(&mut self,limit:Duration)->Notice;
    fn list(&mut self)->Result<Self::Rows,u32>;
}
/// WlanScan initiates an asynchronous request. Only a matching completion,
/// or the documented bounded wait followed by an explicitly cached listing,
/// can read the available network list. Failure is not a fresh result.
pub(super) fn collect<T:ScanTransport>(transport:&mut T)->Result<(T::Rows,Freshness),u32> {
    transport.start()?;
    let freshness=match transport.wait(SCAN_TIMEOUT) {
        Notice::Complete=>Freshness::Fresh,
        Notice::TimedOut=>Freshness::Cached,
        Notice::Failed(code)=>return Err(code),
    };
    transport.list().map(|rows|(rows,freshness))
}

/// One physical scan worker at a time. Cancellation revokes eligibility but
/// does not start parallel worker sessions; one later request may be queued.
#[derive(Default)]
pub(super) struct ScanGate {next:u64,running:Option<u64>,eligible:bool,pending:bool}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct Completion {pub accept:bool,pub again:bool}
impl ScanGate {
    pub fn request(&mut self)->Option<u64> {
        if self.running.is_some() {
            if !self.eligible {self.pending=true;}
            return None;
        }
        self.next=self.next.checked_add(1)?;
        self.running=Some(self.next);self.eligible=true;self.pending=false;
        Some(self.next)
    }
    pub fn cancel(&mut self){self.eligible=false;self.pending=false;}
    pub fn finish(&mut self,generation:u64)->Option<Completion>{
        if self.running!=Some(generation){return None;}
        let done=Completion{accept:self.eligible,again:self.pending};
        self.running=None;self.eligible=false;self.pending=false;
        Some(done)
    }
    pub fn scanning(&self)->bool{self.running.is_some()&&(self.eligible||self.pending)}
}

/// Rows and password dialogs carry a private in-process ticket for the exact
/// adapter that produced the displayed list. Refreshing the same adapter
/// preserves the ticket; removal, denial or an adapter switch revokes it.
pub(super) struct AdapterLease<A>{next:u64,active:Option<(A,u64)>}
impl<A> Default for AdapterLease<A>{fn default()->Self{Self{next:0,active:None}}}
impl<A:Copy+Eq> AdapterLease<A>{
    pub fn update(&mut self,adapter:Option<A>)->Option<u64>{
        let Some(adapter)=adapter else {self.active=None;return None;};
        if let Some((_,ticket))=self.active.filter(|(old,_)|*old==adapter){return Some(ticket);}
        let Some(next)=self.next.checked_add(1) else{self.active=None;return None;};
        self.next=next;self.active=Some((adapter,next));Some(next)
    }
    pub fn adapter(&self)->Option<A>{self.active.map(|(id,_)|id)}
    pub fn verify(&self,ticket:u64)->Option<A>{self.active.filter(|(_,t)|*t==ticket).map(|(id,_)|id)}
}

/// Callback classification receives only source/code/interface; no SSID or
/// notification data is read. An unarmed/other-interface event never ends wait.
pub(super) fn scan_notice<A:Eq>(armed:bool,acm:bool,expected:&A,actual:&A,code:u32,complete:u32,fail:u32,failed_code:u32)->Option<Notice>{
    if !armed || !acm || expected!=actual {return None;}
    if code==complete {Some(Notice::Complete)} else if code==fail {Some(Notice::Failed(failed_code))} else {None}
}

#[cfg(test)]
mod tests{
    use super::*;
    struct Fake{trace:Vec<&'static str>,start:Result<(),u32>,notice:Notice,rows:Result<Vec<&'static str>,u32>}
    impl ScanTransport for Fake{
        type Rows=Vec<&'static str>;
        fn start(&mut self)->Result<(),u32>{self.trace.push("start");self.start}
        fn wait(&mut self,limit:Duration)->Notice{assert_eq!(limit,Duration::from_secs(4));self.trace.push("wait");self.notice}
        fn list(&mut self)->Result<Self::Rows,u32>{assert_eq!(self.trace.last(),Some(&"wait"));self.trace.push("list");self.rows.clone()}
    }
    #[test]
    fn completion_precedes_listing_and_timeout_is_explicit_cache(){
        for (notice,freshness) in [(Notice::Complete,Freshness::Fresh),(Notice::TimedOut,Freshness::Cached)]{
            let mut fake=Fake{trace:vec![],start:Ok(()),notice,rows:Ok(vec!["new fixture"])};
            assert_eq!(collect(&mut fake),Ok((vec!["new fixture"],freshness)));assert_eq!(fake.trace,vec!["start","wait","list"]);
        }
    }
    #[test]
    fn start_failure_or_scan_failed_never_reads_list_and_denial_is_preserved(){
        let mut fake=Fake{trace:vec![],start:Err(5),notice:Notice::Complete,rows:Ok(vec![])};
        assert_eq!(collect(&mut fake),Err(5));assert_eq!(fake.trace,vec!["start"]);
        fake.trace.clear();fake.start=Ok(());fake.notice=Notice::Failed(31);
        assert_eq!(collect(&mut fake),Err(31));assert_eq!(fake.trace,vec!["start","wait"]);
        fake.trace.clear();fake.notice=Notice::Complete;fake.rows=Err(5);
        assert_eq!(collect(&mut fake),Err(5));assert_eq!(fake.trace,vec!["start","wait","list"]);
    }
    #[test]
    fn callback_only_current_interface_acm_scan_events_end_wait(){
        let event=|armed,acm,actual,code|scan_notice(armed,acm,&11,&actual,code,7,8,31);
        assert_eq!(event(true,true,11,7),Some(Notice::Complete));assert_eq!(event(true,true,11,8),Some(Notice::Failed(31)));
        for sample in [(false,true,11,7),(true,false,11,7),(true,true,12,7),(true,true,11,9)]{assert_eq!(event(sample.0,sample.1,sample.2,sample.3),None);}
    }
    #[test]
    fn repeated_requests_coalesce_and_cancelled_worker_cannot_publish_or_spawn_parallel(){
        let mut gate=ScanGate::default();let first=gate.request().unwrap();assert!(gate.scanning());
        assert_eq!(gate.request(),None);assert_eq!(gate.finish(first+99),None);
        gate.cancel();assert!(!gate.scanning());assert_eq!(gate.request(),None);assert!(gate.scanning());assert_eq!(gate.request(),None);
        assert_eq!(gate.finish(first),Some(Completion{accept:false,again:true}));assert!(!gate.scanning());
        let second=gate.request().unwrap();assert_ne!(first,second);assert_eq!(gate.finish(first),None);
        assert_eq!(gate.finish(second),Some(Completion{accept:true,again:false}));
    }
    #[test]
    fn radio_off_revokes_queued_restart_and_old_result_after_disconnect_or_toggle(){
        let mut gate=ScanGate::default();let g=gate.request().unwrap();gate.cancel();gate.request();gate.cancel();
        assert_eq!(gate.finish(g),Some(Completion{accept:false,again:false}));assert!(!gate.scanning());
        let fresh=gate.request().unwrap();assert_ne!(g,fresh);assert_eq!(gate.finish(g),None);
        assert_eq!(gate.finish(fresh),Some(Completion{accept:true,again:false}));
    }
    #[test]
    fn exact_displayed_adapter_lease_survives_refresh_not_removal_or_replacement(){
        let mut lease=AdapterLease::default();let first=lease.update(Some(11)).unwrap();
        assert_eq!(lease.update(Some(11)),Some(first));assert_eq!(lease.verify(first),Some(11));
        let other=lease.update(Some(22)).unwrap();assert_ne!(other,first);assert_eq!(lease.verify(first),None);assert_eq!(lease.adapter(),Some(22));
        assert_eq!(lease.update(None),None);assert_eq!(lease.verify(other),None);
        let again=lease.update(Some(22)).unwrap();assert_ne!(other,again);assert_eq!(lease.verify(other),None);assert_eq!(lease.verify(again),Some(22));
    }
}
