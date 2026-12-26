//! A request ticket authorizes one specific OAuth session, never whichever
//! account happens to be signed in later. The actual file operations are
//! serialized by the caller; remote requests never hold that mutex.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Kind {Session,Login}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Ticket {generation:u64,kind:Kind}
impl Ticket{pub fn is_login(self)->bool{self.kind==Kind::Login}}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Mode {Ready,Login{restore:bool},Revoked}
pub struct State {generation:u64,mode:Mode}
impl State{
    pub const fn new()->Self{Self{generation:1,mode:Mode::Ready}}
    fn next(&mut self)->bool{
        let Some(next)=self.generation.checked_add(1)else{self.mode=Mode::Revoked;return false;};
        self.generation=next;true
    }
    pub fn ready(&self)->Option<Ticket>{(self.mode==Mode::Ready).then_some(Ticket{generation:self.generation,kind:Kind::Session})}
    pub fn ready_saved(&self,marker_absent:bool,file_present:bool)->Option<Ticket>{
        if marker_absent&&file_present{self.ready()}else{None}
    }
    pub fn pending(&self)->bool{matches!(self.mode,Mode::Login{..})}
    pub fn begin_login(&mut self)->Option<Ticket>{
        let restore=matches!(self.mode,Mode::Ready|Mode::Login{restore:true});
        if !self.next(){return None;}
        self.mode=Mode::Login{restore};
        Some(Ticket{generation:self.generation,kind:Kind::Login})
    }
    pub fn permits(&self,ticket:Ticket)->bool{
        self.generation==ticket.generation&&matches!((self.mode,ticket.kind),(Mode::Ready,Kind::Session)|(Mode::Login{..},Kind::Login))
    }
    pub fn same_generation(&self,ticket:Ticket)->bool{self.generation==ticket.generation}
    /// Revoke before deletion, even when local filesystem removal fails.
    pub fn revoke(&mut self){self.next();self.mode=Mode::Revoked;}
    pub fn fail_login(&mut self,ticket:Ticket){
        if self.permits(ticket){
            if let (Kind::Login,Mode::Login{restore})=(ticket.kind,self.mode){
                self.mode=if restore{Mode::Ready}else{Mode::Revoked};
            }
        }
    }
    /// Invoke only a short local operation under the same mutex as revoke.
    pub fn commit<T,E>(&mut self,ticket:Ticket,write:impl FnOnce()->Result<T,E>)->Option<Result<T,E>>{
        if !self.permits(ticket){return None;}
        let result=write();
        if result.is_ok()&&ticket.kind==Kind::Login{self.mode=Mode::Ready;}
        Some(result)
    }
}

/// Unknown marker inspection fails closed, not as proof of absence.
pub fn marker_absent(observed:Option<bool>)->bool{observed==Some(false)}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Removal{Complete,RetainedBlocked,CurrentRunOnly}
pub fn removal(removed_all:bool,marker:Option<bool>)->Removal{
    if removed_all{Removal::Complete}else if marker==Some(true){Removal::RetainedBlocked}else{Removal::CurrentRunOnly}
}
/// A refresh must still refer to the exact encrypted file it read. The
/// caller performs this comparison inside the local commit lock.
pub fn same_saved(expected:&[u8],observed:Option<&[u8]>)->bool{observed==Some(expected)}
/// Reuse the shell's exclusive profile slot for a standalone login. Its
/// caller must claim that slot before opening OAuth or touching credentials.
pub fn standalone<T,E>(claim:impl FnOnce()->bool,run:impl FnOnce()->Result<T,E>,busy:impl FnOnce()->E)->Result<T,E>{
    if !claim(){return Err(busy());}
    run()
}

#[cfg(test)]
mod tests{
    use super::*;
    use std::{cell::Cell,sync::{Mutex,mpsc}};
    #[test]
    fn refresh_cannot_resurrect_revoked_session_after_fake_http(){
        let gate=Mutex::new(State::new());let file=Mutex::new(Some(1u8));
        let old=gate.lock().unwrap().ready().unwrap();
        let (entered,started)=mpsc::sync_channel::<()>(0);
        let (release,reply)=mpsc::sync_channel::<()>(0);
        std::thread::scope(|scope|{
            let gate=&gate;let file=&file;
            let worker=scope.spawn(move||{
                entered.send(()).unwrap();
                reply.recv().unwrap(); // fake HTTP response, no auth lock
                gate.lock().unwrap().commit(old,||{*file.lock().unwrap()=Some(2);Ok::<_,()>(())})
            });
            started.recv().unwrap();
            {let mut a=gate.lock().unwrap();a.revoke();*file.lock().unwrap()=None;}
            release.send(()).unwrap();
            assert_eq!(worker.join().unwrap(),None);
        });
        assert_eq!(*file.lock().unwrap(),None);
        assert!(gate.lock().unwrap().ready().is_none());
        assert!(!gate.lock().unwrap().permits(old));
    }
    #[test]
    fn only_latest_login_can_commit_and_old_refresh_cannot_overwrite(){
        let mut a=State::new();let file=Cell::new(1u8);
        let refresh=a.ready().unwrap();let old=a.begin_login().unwrap();let new=a.begin_login().unwrap();
        assert!(!a.permits(refresh));assert!(!a.permits(old));assert!(a.pending());assert!(a.ready().is_none());
        assert_eq!(a.commit(old,||{file.set(2);Ok::<_,()>(())}),None);
        a.fail_login(old);assert!(a.pending());
        assert_eq!(a.commit(new,||{file.set(3);Ok::<_,()>(())}),Some(Ok(())));
        let current=a.ready().unwrap();assert!(a.same_generation(new));assert!(a.permits(current));
        assert_eq!(a.commit(refresh,||{file.set(4);Ok::<_,()>(())}),None);
        assert_eq!(file.get(),3);
    }
    #[test]
    fn disconnect_during_login_rejects_callback_and_follow_on_api_even_if_delete_failed(){
        let mut a=State::new();let old=a.ready().unwrap();let pending=a.begin_login().unwrap();
        a.revoke(); // simulated deletion failure: saved file remains but is unusable
        assert!(a.ready().is_none());assert!(!a.permits(old));assert!(!a.permits(pending));
        assert_eq!(a.commit(pending,||panic!("stale callback wrote file")),None::<Result<(),()>>);
        a.fail_login(pending);assert!(a.ready().is_none());
        let later=a.begin_login().unwrap();a.fail_login(later);assert!(a.ready().is_none());
    }
    #[test]
    fn restart_with_revocation_marker_or_missing_storage_stays_disabled(){
        let mut a=State::new();let old=a.ready_saved(true,true).unwrap();
        // A failed removal may leave the old data. The separate durable
        // marker denies startup authority and uncertain inspection fails closed.
        a.revoke();assert!(a.ready_saved(true,true).is_none());
        let mut restarted=State::new();
        assert!(restarted.ready_saved(false,true).is_none());
        assert!(restarted.ready_saved(true,false).is_none());
        let login=restarted.begin_login().unwrap();
        assert!(login.is_login());
        assert_eq!(restarted.commit(login,||Ok::<_,()>(())),Some(Ok(())));
        assert!(restarted.ready_saved(false,true).is_none());
        // Only successful explicit login persistence clears the marker.
        let current=restarted.ready_saved(true,true).unwrap();
        assert!(!current.is_login());assert!(!restarted.permits(old));
    }
    #[test]
    fn marker_and_delete_failure_never_claim_persistent_disconnect(){
        assert_eq!(removal(true,None),Removal::Complete);
        assert_eq!(removal(false,Some(true)),Removal::RetainedBlocked);
        assert_eq!(removal(false,Some(false)),Removal::CurrentRunOnly);
        assert_eq!(removal(false,None),Removal::CurrentRunOnly);
        assert!(marker_absent(Some(false)));
        assert!(!marker_absent(Some(true)));assert!(!marker_absent(None));
    }
    #[test]
    fn refresh_same_session_commits_once_and_changed_storage_is_rejected(){
        let mut a=State::new();let ticket=a.ready().unwrap();
        let file=Cell::new([1u8,2]);let original=file.get();
        assert_eq!(a.commit(ticket,||{
            if !same_saved(&original,Some(&file.get())){return Err(());}
            file.set([3,4]);Ok(())
        }),Some(Ok(())));
        assert!(a.permits(ticket));
        // Old snapshot cannot overwrite a replaced encrypted blob even
        // within the same generation. No real token material is used.
        assert_eq!(a.commit(ticket,||{
            if !same_saved(&original,Some(&file.get())){return Err(());}
            file.set([5,6]);Ok(())
        }),Some(Err(())));
        assert_eq!(file.get(),[3,4]);assert!(!same_saved(&original,None));
    }
    #[test]
    fn standalone_login_never_runs_when_gui_owns_profile(){
        let calls=Cell::new(0);
        assert_eq!(standalone(||false,||{calls.set(calls.get()+1);Ok(())},||"busy"),Err("busy"));
        assert_eq!(calls.get(),0);
        assert_eq!(standalone(||true,||{calls.set(calls.get()+1);Ok(())},||"busy"),Ok(()));
        assert_eq!(calls.get(),1);
    }
    #[test]
    fn failed_current_login_may_restore_prior_session_only_under_new_ticket(){
        let mut a=State::new();let old=a.ready().unwrap();let login=a.begin_login().unwrap();
        assert_eq!(a.commit(login,||Err::<(),_>("mock local write failed")),Some(Err("mock local write failed")));
        a.fail_login(login);let restored=a.ready().unwrap();
        assert!(a.permits(restored));assert!(!a.permits(old));assert!(!a.permits(login));
    }
}
