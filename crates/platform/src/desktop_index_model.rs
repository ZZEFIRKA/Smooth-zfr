//! Bounded, read-only virtual desktop evidence and one-slot worker lifecycle.
//! No invented Desktop 1, guessed selection, names, switching or registry writes.
use std::collections::HashSet;
use std::sync::{Arc,atomic::{AtomicU64,Ordering::SeqCst}};
pub const MAX_DESKTOPS:usize=128;
pub const MAX_BYTES:usize=16*MAX_DESKTOPS;
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct Position {pub current:usize,pub count:usize}
#[derive(PartialEq,Eq)]
pub struct Evidence {ids:Vec<[u8;16]>,current:[u8;16],position:Position}
impl Evidence {
    pub fn parse(ids:&[u8],current:&[u8])->Option<Self>{
        if ids.is_empty()||ids.len()>MAX_BYTES||ids.len()%16!=0||current.len()!=16{return None;}
        let current=<[u8;16]>::try_from(current).ok()?;
        let mut unique=HashSet::new();let mut all=Vec::new();
        for chunk in ids.chunks_exact(16){
            let id=<[u8;16]>::try_from(chunk).ok()?;
            if id==[0;16]||!unique.insert(id){return None;}
            all.push(id);
        }
        let i=all.iter().position(|id|id==&current)?;
        let position=Position{current:i+1,count:all.len()};
        Some(Self{ids:all,current,position})
    }
    /// Registry values are an implementation-detail hint, not an authority.
    /// Only identical complete snapshots and the documented COM observations
    /// of the same top-level window on the current desktop may prove a number.
    pub fn confirm(self,again:Self,window:([u8;16],bool),later:([u8;16],bool))->Option<Position>{
        (self==again&&window==(self.current,true)&&later==window).then_some(self.position)
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Lease {epoch:u64,request:u64}
#[derive(Clone)]
pub struct Guard {epoch:u64,current:Arc<AtomicU64>}
impl Guard {pub fn current(&self)->bool{self.epoch!=0&&self.current.load(SeqCst)==self.epoch}}
#[derive(Default)]
pub struct Demand {wanted:bool,epoch:u64,next:u64,pending:Option<Lease>,current:Arc<AtomicU64>}
impl Demand {
    pub fn revise(&mut self,wanted:bool){
        if wanted!=self.wanted {
            self.epoch=self.epoch.saturating_add(1);self.wanted=wanted&&self.epoch!=u64::MAX;
            self.current.store(if self.wanted{self.epoch}else{0},SeqCst);
        }
    }
    pub fn guard(&self,lease:Lease)->Guard{Guard{epoch:lease.epoch,current:self.current.clone()}}
    pub fn request(&mut self)->Option<Lease>{
        if !self.wanted||self.pending.is_some()||self.epoch==u64::MAX{return None;}
        self.next=self.next.checked_add(1)?;
        let lease=Lease{epoch:self.epoch,request:self.next};self.pending=Some(lease);Some(lease)
    }
    pub fn finish(&mut self,lease:Lease)->bool{
        if self.pending!=Some(lease){return false;}
        self.pending=None;
        self.wanted&&lease.epoch==self.epoch
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn evidence(ids:&[[u8;16]],selected:[u8;16])->Option<Evidence>{
        Evidence::parse(&ids.iter().flatten().copied().collect::<Vec<_>>(),&selected)
    }
    #[test]
    fn one_based_current_number_is_only_the_confirmed_order(){
        let (a,b,c)=([1;16],[2;16],[3;16]);
        assert_eq!(evidence(&[a,b,c],b).unwrap().confirm(evidence(&[a,b,c],b).unwrap(),(b,true),(b,true)),Some(Position{current:2,count:3}));
        assert_eq!(evidence(&[a],a).unwrap().confirm(evidence(&[a],a).unwrap(),(a,true),(a,true)),Some(Position{current:1,count:1}));
    }
    #[test]
    fn malformed_partial_unknown_and_duplicate_are_not_desktop_one(){
        let a=[1;16];let b=[2;16];
        assert!(Evidence::parse(&[],&a).is_none());assert!(Evidence::parse(&[1;17],&a).is_none());
        assert!(Evidence::parse(&a,&[1;15]).is_none());assert!(Evidence::parse(&[1;MAX_BYTES+16],&a).is_none());
        assert!(evidence(&[a,a],a).is_none());assert!(evidence(&[[0;16],a],a).is_none());assert!(evidence(&[a],b).is_none());
    }
    #[test]
    fn changed_list_selection_or_com_identity_fails_closed(){
        let (a,b,c)=([1;16],[2;16],[3;16]);
        for again in [evidence(&[a,b],a),evidence(&[b,a],b),evidence(&[a,b,c],b)]{
            assert!(evidence(&[a,b],b).unwrap().confirm(again.unwrap(),(b,true),(b,true)).is_none());
        }
        for (one,two) in [((a,true),(b,true)),((b,false),(b,true)),((b,true),(b,false)),((b,true),(a,true))]{
            assert!(evidence(&[a,b],b).unwrap().confirm(evidence(&[a,b],b).unwrap(),one,two).is_none());
        }
    }
    #[test]
    fn retired_worker_never_overlaps_or_populates_reenabled_panel(){
        let mut d=Demand::default();assert!(d.request().is_none());d.revise(true);
        let old=d.request().unwrap();let guard=d.guard(old);assert!(guard.current());
        assert!(d.request().is_none());d.revise(false);assert!(!guard.current());d.revise(true);
        assert!(!guard.current());assert!(d.request().is_none());assert!(!d.finish(old));
        let next=d.request().unwrap();assert!(next!=old);assert!(d.guard(next).current());assert!(!d.finish(old));assert!(d.request().is_none());
        assert!(d.finish(next));
        let later=d.request().unwrap();d.revise(false);assert!(!d.finish(later));assert!(d.request().is_none());
    }
}
