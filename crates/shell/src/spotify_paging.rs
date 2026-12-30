//! Bounded, account-local Spotify collection paging. No provider, URLs or writes.
//! Raw provider positions are independent of filtered/display rows.
use std::{sync::atomic::{AtomicU64,Ordering},time::{Duration,Instant}};
pub const LIMIT:usize=50;
pub const RAW_CAP:usize=10_000;
pub const CACHE_COLLECTIONS:usize=3;
pub const CACHE_ROWS:usize=600;
/// Mint process-local, never-persisted exact display receipts. Do not wrap.
fn revision()->Option<u64>{static NEXT:AtomicU64=AtomicU64::new(0);NEXT.fetch_update(Ordering::AcqRel,Ordering::Acquire,|n|n.checked_add(1)).ok()?.checked_add(1)}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Receipt{pub uri:String,pub revision:u64,pub offset:usize}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Paging{pub selection:u64,pub revision:u64,pub raw:usize,pub total:usize,pub next:Option<usize>,pub complete:bool}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Span{pub offset:usize,pub raw:usize,pub total:usize,pub next:Option<usize>}
impl Span{
    pub fn checked(expected:usize,limit:usize,offset:usize,raw:usize,total:usize,next:Option<usize>)->Option<Self>{
        let end=offset.checked_add(raw)?;
        if offset!=expected||limit==0||limit>LIMIT||raw>limit||offset>RAW_CAP||end>total
            ||next.is_some_and(|n|raw==0||n!=end||n>=total)||next.is_none()&&end!=total{return None;}
        Some(Self{offset,raw,total,next})
    }
}
impl Paging{
    pub fn first(span:Span)->Option<Self>{if span.offset!=0{return None;}Self::from_span(span)}
    fn from_span(span:Span)->Option<Self>{let revision=revision()?;Some(Self{selection:revision,revision,raw:span.offset.checked_add(span.raw)?,total:span.total,
        next:span.next.filter(|n|*n<RAW_CAP),complete:span.next.is_none()})}
    pub fn append(&self,span:Span)->Option<Self>{
        if self.next!=Some(span.offset)||self.total!=span.total||span.offset!=self.raw{return None;}
        let mut next=Self::from_span(span)?;next.selection=self.selection;Some(next)
    }
    pub fn remint(&mut self)->Option<()>{self.revision=revision()?;self.selection=self.revision;Some(())}
    pub fn receipt(&self,uri:&str)->Option<Receipt>{Some(Receipt{uri:uri.into(),revision:self.revision,offset:self.next?})}
    pub fn matches(&self,uri:&str,r:&Receipt)->bool{self.receipt(uri).as_ref()==Some(r)}
}
/// Prepare variable-duration collection rows before acquiring the final
/// player/device proof. A revoked view/action may not cross either boundary.
pub fn prepare_then_player<T,P,E>(allowed:&impl Fn()->bool,revoked:impl Fn()->E,prepare:impl FnOnce()->Result<T,E>,player:impl FnOnce()->Result<P,E>)->Result<(T,P),E>{
    if !allowed(){return Err(revoked());}let prepared=prepare()?;
    if !allowed(){return Err(revoked());}let proof=player()?;
    if !allowed(){return Err(revoked());}Ok((prepared,proof))
}
/// Existing non-context playback plays at most 100 actual regular track
/// URIs. Build a fresh continuation on an explicit play, never from merely
/// the first displayed prefix. Raw null/local/episode positions still count.
pub struct Continuation{expected:String,next:usize,total:Option<usize>,attempts:usize,uris:Vec<String>}
pub enum ContinuationStep{More(usize),Ready(Vec<String>)}
impl Continuation{
    pub fn new(position:usize,expected:&str)->Self{Self{expected:expected.into(),next:position,total:None,attempts:0,uris:Vec::new()}}
    pub fn push<'a>(&mut self,span:Span,rows:impl IntoIterator<Item=(usize,&'a str)>)->Option<ContinuationStep>{
        if self.attempts>=6||span.offset!=self.next||self.total.is_some_and(|n|n!=span.total){return None;}
        let end=span.offset.checked_add(span.raw)?;let mut rows=rows.into_iter().peekable();
        if self.attempts==0&&rows.peek().copied()!=Some((span.offset,self.expected.as_str())){return None;}
        let mut previous=None;
        for (position,uri) in rows{
            if position<span.offset||position>=end||previous.is_some_and(|p|p>=position){return None;}previous=Some(position);
            if uri.starts_with("spotify:track:")&&self.uris.len()<100{self.uris.push(uri.into());}
        }
        self.total=Some(span.total);self.attempts+=1;
        if self.uris.len()==100||span.next.is_none(){return Some(ContinuationStep::Ready(std::mem::take(&mut self.uris)));}
        self.next=span.next?;if self.next>=RAW_CAP||self.attempts>=6{return None;}
        Some(ContinuationStep::More(self.next))
    }
}
#[derive(Clone,Debug,Eq,PartialEq)]
pub struct Navigation<Auth>{pub serial:u64,pub view:u64,pub auth:Auth,pub more:Option<Receipt>}
/// A newer explicit selection may cancel old pagination/selection work at
/// checked HTTP boundaries; duplicate wheel gestures admit only one page.
pub struct NavSlot<Auth>{serial:u64,active:Option<Navigation<Auth>>,completed:Option<Navigation<Auth>>,retry:Option<(Navigation<Auth>,Instant)>}
impl<Auth:Copy+Eq> NavSlot<Auth>{
    pub const fn new()->Self{Self{serial:0,active:None,completed:None,retry:None}}
    pub fn begin(&mut self,view:u64,auth:Auth,more:Option<Receipt>)->Option<Navigation<Auth>>{
        self.begin_at(view,auth,more,Instant::now())
    }
    fn begin_at(&mut self,view:u64,auth:Auth,more:Option<Receipt>,now:Instant)->Option<Navigation<Auth>>{
        let same=|n:&Navigation<Auth>|n.view==view&&n.auth==auth&&n.more==more;
        if more.is_some()&&(self.active.as_ref().is_some_and(|n|n.view==view&&n.auth==auth)
            ||self.completed.as_ref().is_some_and(same)||self.retry.as_ref().is_some_and(|(n,until)|same(n)&&now<*until)){return None;}
        if more.is_none(){self.completed=None;self.retry=None;}
        self.serial=self.serial.checked_add(1)?;let nav=Navigation{serial:self.serial,view,auth,more};self.active=Some(nav.clone());Some(nav)
    }
    pub fn current(&self,n:&Navigation<Auth>)->bool{self.active.as_ref()==Some(n)}
    pub fn latest(&self,n:&Navigation<Auth>)->bool{self.serial==n.serial}
    pub fn waiting(&self,view:u64,auth:Auth)->bool{self.active.as_ref().is_some_and(|n|n.view==view&&n.auth==auth)}
    pub fn complete(&mut self,n:&Navigation<Auth>){if self.current(n)&&n.more.is_some(){self.completed=Some(n.clone());self.retry=None;}}
    /// A definitive stale cursor or read authorization loss cannot hammer
    /// the provider on each wheel event. A transient failure may be retried
    /// deliberately after a small fence; the separate auth-wide server hold
    /// remains authoritative for all 429s.
    pub fn failed(&mut self,n:&Navigation<Auth>,terminal:bool,now:Instant){
        if !self.current(n)||n.more.is_none(){return;}
        if terminal{self.complete(n);}else{self.retry=Some((n.clone(),now+Duration::from_secs(2)));}
    }
    pub fn finish(&mut self,n:&Navigation<Auth>){if self.current(n){self.active=None;}}
}
#[cfg(test)]mod tests{
    use super::*;
    fn page(offset:usize,raw:usize,total:usize,next:Option<usize>)->Span{Span::checked(offset,LIMIT,offset,raw,total,next).unwrap()}
    #[test]fn four_hundred_tracks_switch_loads_one_page_then_needs_explicit_more(){let p=Paging::first(page(0,50,400,Some(50))).unwrap();let first=p.receipt("").unwrap();assert_eq!((p.raw,p.total,first.offset),(50,400,50));
        let p2=p.append(page(50,50,400,Some(100))).unwrap();assert_eq!(p2.raw,100);assert_eq!(p2.selection,p.selection);assert!(!p2.matches("",&first));assert!(p2.matches("",&p2.receipt("").unwrap()));assert!(!p2.matches("other",&p2.receipt("").unwrap()));}
    #[test]fn empty_terminal_and_raw_cap_never_fabricate_more_or_complete(){let z=Paging::first(page(0,0,0,None)).unwrap();assert!(z.complete&&z.next.is_none());
        let last=Paging::from_span(page(9950,50,11000,Some(10000))).unwrap();assert!(!last.complete&&last.next.is_none());}
    #[test]fn reject_changed_total_misaligned_offset_nonprogress_and_wrong_next(){let p=Paging::first(page(0,50,400,Some(50))).unwrap();assert!(p.append(page(50,50,401,Some(100))).is_none());assert!(p.append(page(100,50,400,Some(150))).is_none());
        assert!(Span::checked(50,50,0,50,400,Some(50)).is_none());assert!(Span::checked(50,50,50,0,400,Some(50)).is_none());assert!(Span::checked(50,50,50,50,400,Some(98)).is_none());assert!(Span::checked(50,50,50,50,400,None).is_none());}
    #[test]fn final_player_proof_happens_after_slow_collection_reads_and_rechecks_lease(){
        use std::cell::Cell;let live=Cell::new(true);let device=Cell::new("old-pc");let reads=Cell::new(0);
        let (_,actual)=prepare_then_player(&||live.get(),||"revoked",||{device.set("new-pc");Ok("prepared")},||{reads.set(reads.get()+1);Ok(device.get())}).unwrap();
        assert_eq!(actual,"new-pc");assert_ne!(actual,"old-pc");
        let stopped=prepare_then_player(&||live.get(),||"revoked",||{live.set(false);Ok("prepared")},||{reads.set(reads.get()+1);Ok(device.get())});
        assert_eq!(stopped,Err("revoked"));assert_eq!(reads.get(),1);
    }
    #[test]fn intentional_play_keeps_one_hundred_uris_across_display_boundary_and_duplicate_positions(){
        let mut plan=Continuation::new(49,"spotify:track:same");
        let first=page(49,50,400,Some(99));let second=page(99,50,400,Some(149));
        let tracks=(49..99).map(|p|(p,"spotify:track:same"));
        assert!(matches!(plan.push(first,tracks),Some(ContinuationStep::More(99))));
        let tracks=(99..149).map(|p|(p,"spotify:track:next"));
        let Some(ContinuationStep::Ready(uris))=plan.push(second,tracks)else{panic!("continuation")};
        assert_eq!(uris.len(),100);assert_eq!(uris[0],"spotify:track:same");assert_eq!(uris[99],"spotify:track:next");
        let mut stale=Continuation::new(49,"spotify:track:same");assert!(stale.push(first,[(50,"spotify:track:same")]).is_none());
    }
    #[test]fn missing_or_nontrack_rows_advance_raw_cursor_and_no_silent_short_prefix(){
        let mut plan=Continuation::new(0,"spotify:track:one");
        for n in 0..5{let offset=n*50;let rows=if n==0{vec![(0,"spotify:track:one"),(3,"spotify:local:ignored")]}else{vec![]};
            assert!(matches!(plan.push(page(offset,50,400,Some(offset+50)),rows),Some(ContinuationStep::More(_))));}
        assert!(plan.push(page(250,50,400,Some(300)),[]).is_none());
        let mut end=Continuation::new(399,"spotify:track:end");let Some(ContinuationStep::Ready(rows))=end.push(page(399,1,400,None),[(399,"spotify:track:end")])else{panic!("end")};assert_eq!(rows,["spotify:track:end"]);
    }
    #[test]fn failed_cursor_has_transient_retry_fence_and_terminal_retirement(){let t=Instant::now();let p=Paging::first(page(0,50,100,Some(50))).unwrap();let receipt=p.receipt("a").unwrap();let mut slot=NavSlot::new();
        let a=slot.begin_at(1,7,Some(receipt.clone()),t).unwrap();slot.failed(&a,false,t);slot.finish(&a);assert!(slot.begin_at(1,7,Some(receipt.clone()),t+Duration::from_secs(1)).is_none());
        let b=slot.begin_at(1,7,Some(receipt.clone()),t+Duration::from_secs(2)).unwrap();slot.failed(&b,true,t);slot.finish(&b);assert!(slot.begin_at(1,7,Some(receipt.clone()),t+Duration::from_secs(10)).is_none());
        let selection=slot.begin_at(1,7,None,t).unwrap();slot.finish(&selection);assert!(slot.begin_at(1,7,Some(receipt),t).is_some());}
    #[test]fn cache_revisit_remints_and_duplicate_scroll_coalesces_new_selection_retires_old(){let mut p=Paging::first(page(0,50,70,Some(50))).unwrap();let a=p.receipt("a").unwrap();p.remint().unwrap();let b=p.receipt("a").unwrap();assert_ne!(a,b);
        let mut n=NavSlot::new();let old=n.begin(1,7,Some(a)).unwrap();assert!(n.begin(1,7,Some(b.clone())).is_none());let selected=n.begin(1,7,None).unwrap();assert!(!n.current(&old)&&n.current(&selected));n.finish(&old);assert!(n.waiting(1,7));n.finish(&selected);let done=n.begin(1,7,Some(b.clone())).unwrap();n.complete(&done);n.finish(&done);assert!(n.begin(1,7,Some(b)).is_none());assert!(!n.waiting(2,7)&&!n.waiting(1,8));}
}
