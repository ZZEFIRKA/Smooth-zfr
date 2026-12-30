//! A standard HID Feature GET can block inside a driver. The caller may stop
//! waiting, but no other request may start until that actual worker finishes.
//! Cool down a slow collection after it returns so other devices can be read.
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration,Instant};

const COOLDOWN:Duration=Duration::from_secs(60);
const MAX_COOLDOWNS:usize=512;

struct Active {id:u64,key:String,waiting:bool,working:bool,timed_out:bool}
struct State {next:u64,active:Option<Active>,cooldowns:BTreeMap<String,Instant>}
pub(super) struct Gate(Mutex<State>);
impl Gate {
    pub const fn new()->Self{Self(Mutex::new(State{next:0,active:None,cooldowns:BTreeMap::new()}))}
    pub fn begin(&self,key:String,now:Instant)->Option<(Waiter<'_>,Work<'_>)>{
        let mut s=self.0.lock().unwrap_or_else(|e|e.into_inner());
        s.cooldowns.retain(|_,until|*until>now);
        // Reserve one cooldown slot before starting. Even a pathological set
        // of short-lived receivers cannot create an unbounded ledger.
        if key.is_empty()||s.active.is_some()||s.cooldowns.contains_key(&key)||s.cooldowns.len()>=MAX_COOLDOWNS{return None;}
        s.next=s.next.checked_add(1)?;
        let id=s.next;s.active=Some(Active{id,key,waiting:true,working:true,timed_out:false});
        Some((Waiter{gate:self,id},Work{gate:self,id,finished:false}))
    }
    fn timeout(&self,id:u64,now:Instant){
        let mut s=self.0.lock().unwrap_or_else(|e|e.into_inner());
        let Some(a)=s.active.as_mut().filter(|a|a.id==id&&a.waiting)else{return;};
        a.timed_out=true;
        let key=a.key.clone();
        Self::cooldown(&mut s,key,now);
    }
    fn cooldown(s:&mut State,key:String,now:Instant){
        s.cooldowns.retain(|_,until|*until>now);
        if let Some(until)=now.checked_add(COOLDOWN){
            // There is only one active permit and begin reserved a free slot.
            if s.cooldowns.contains_key(&key)||s.cooldowns.len()<MAX_COOLDOWNS{
                let entry=s.cooldowns.entry(key).or_insert(until);
                *entry=(*entry).max(until);
            }
        }
    }
    fn done(&self,id:u64,worker:bool,now:Instant){
        let mut s=self.0.lock().unwrap_or_else(|e|e.into_inner());
        let Some(a)=s.active.as_mut().filter(|a|a.id==id)else{return;};
        let late=worker&&a.working&&a.timed_out;
        if worker{a.working=false;}else{a.waiting=false;}
        let release=!a.working&&!a.waiting;
        let key=late.then(||a.key.clone());
        // If the driver held the thread longer than the original cooldown,
        // start a new cooldown on actual completion, not on the old timeout.
        if let Some(key)=key{Self::cooldown(&mut s,key,now);}
        if release{s.active=None;}
    }
}
pub(super) struct Waiter<'a>{gate:&'a Gate,id:u64}
impl Waiter<'_>{
    pub fn timeout(&self,now:Instant){self.gate.timeout(self.id,now);}
}
impl Drop for Waiter<'_>{
    fn drop(&mut self){self.gate.done(self.id,false,Instant::now());}
}
pub(super) struct Work<'a>{gate:&'a Gate,id:u64,finished:bool}
impl Work<'_>{
    /// Called after all device handles/operations are finished, immediately
    /// before the single nonblocking reply. Drop also releases on unwind or
    /// failure to spawn; no lock is held across the native driver call.
    pub fn finish(mut self,now:Instant){self.gate.done(self.id,true,now);self.finished=true;}
}
impl Drop for Work<'_>{
    fn drop(&mut self){if !self.finished{self.gate.done(self.id,true,Instant::now());}}
}

#[cfg(test)]
mod tests{
    use super::*;
    fn begin<'a>(g:&'a Gate,key:&str,now:Instant)->Option<(Waiter<'a>,Work<'a>)>{g.begin(key.into(),now)}
    #[test]
    fn timeout_and_late_completion_discard_reply_and_release_for_another_receiver(){
        use std::sync::mpsc;
        let g=Gate::new();let t=Instant::now();
        let (wait,work)=begin(&g,"slow",t).unwrap();
        let (unblock,blocked)=mpsc::sync_channel::<()>(0);
        let (send,reply)=mpsc::sync_channel::<u8>(1);
        std::thread::scope(|scope|{
            let child=scope.spawn(move||{
                blocked.recv().unwrap();
                work.finish(t+Duration::from_secs(2));
                send.try_send(77)
            });
            // The fake driver cannot return before explicitly unblocked.
            assert_eq!(reply.recv_timeout(Duration::from_millis(1)),Err(mpsc::RecvTimeoutError::Timeout));
            wait.timeout(t+Duration::from_millis(300));drop(wait);drop(reply);
            assert!(begin(&g,"healthy",t+Duration::from_secs(1)).is_none());
            unblock.send(()).unwrap();
            assert_eq!(child.join().unwrap(),Err(mpsc::TrySendError::Disconnected(77)));
        });
        assert!(begin(&g,"slow",t+Duration::from_secs(10)).is_none());
        assert!(begin(&g,"healthy",t+Duration::from_secs(10)).is_some());
        assert!(begin(&g,"slow",t+Duration::from_secs(62)).is_some());
    }
    #[test]
    fn truly_hung_worker_never_allows_an_extra_operation_and_late_cooldown(){
        let g=Gate::new();let t=Instant::now();let(w,p)=begin(&g,"old",t).unwrap();
        w.timeout(t);drop(w);
        // Retain the fake worker permit, not a leaked real thread.
        assert!(begin(&g,"old",t+Duration::from_secs(300)).is_none());
        assert!(begin(&g,"other",t+Duration::from_secs(300)).is_none());
        p.finish(t+Duration::from_secs(301));
        assert!(begin(&g,"old",t+Duration::from_secs(302)).is_none());
        assert!(begin(&g,"new",t+Duration::from_secs(302)).is_some());
        assert!(begin(&g,"old",t+Duration::from_secs(361)).is_some());
    }
    #[test]
    fn successful_worker_and_waiter_must_both_finish_no_unnecessary_cooldown(){
        let g=Gate::new();let t=Instant::now();let(w,p)=begin(&g,"a",t).unwrap();
        p.finish(t);assert!(begin(&g,"b",t).is_none());drop(w);
        let(w,p)=begin(&g,"a",t).unwrap();drop(w);assert!(begin(&g,"b",t).is_none());drop(p);
        assert!(begin(&g,"a",t).is_some());
    }
    #[test]
    fn bounded_cooldown_ledger_prunes_expired_entries(){
        let g=Gate::new();let t=Instant::now();
        for n in 0..MAX_COOLDOWNS{
            let(w,p)=g.begin(format!("fixture-{n}"),t).unwrap();
            w.timeout(t);drop(w);p.finish(t);
        }
        assert!(begin(&g,"new",t).is_none());
        assert!(begin(&g,"new",t+COOLDOWN).is_some());
    }
}
