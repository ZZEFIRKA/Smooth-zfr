//! A retry may repair a vacated installation name only with the original
//! still-running parent's exact transaction/claim. Actual moves are delegated
//! to the ownership-checking, no-replace Win32 primitive.
const ATTEMPTS:usize=4;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum Outcome{NotNeeded,Restored,Blocked}
pub(super) fn repair(
    mut vacant:impl FnMut()->bool,
    authorized:bool,
    mut move_previous:impl FnMut()->bool,
    mut verified_previous:impl FnMut()->bool,
    mut pause:impl FnMut(),
)->Outcome{
    if !vacant(){return Outcome::NotNeeded;}
    if !authorized{return Outcome::Blocked;}
    for i in 0..ATTEMPTS{
        // Never try to replace a newly appeared, unreadable or unrelated
        // destination. The native move also enforces no-replace atomically.
        if !vacant(){return Outcome::Blocked;}
        if move_previous(){return if verified_previous(){Outcome::Restored}else{Outcome::Blocked};}
        if i+1<ATTEMPTS{pause();}
    }
    Outcome::Blocked
}

/// Preflight current-image observations are advisory. Cleanup is allowed
/// only after taking the transaction claim and rechecking both exact ledger
/// and current image/own version under retained read locks.
pub(super) fn cleanup_allowed(claim:bool,exact_record:bool,exact_running:bool)->bool{
    claim&&exact_record&&exact_running
}
#[cfg(test)]
mod tests{
    use super::*;
    use std::cell::Cell;
    #[test]
    fn transient_backup_lock_then_retry_restores_only_owned_previous(){
        // Old exe moved to backup; candidate move and original one-shot
        // restore failed while a transient reader denied DELETE.
        let installed=Cell::new(None::<u8>);let old=Cell::new(Some(1));let new=Cell::new(Some(2));
        let failures=Cell::new(2);let sleeps=Cell::new(0);
        assert_eq!(repair(||installed.get().is_none(),true,||{
            if failures.get()>0{failures.set(failures.get()-1);return false;}
            if installed.get().is_some()||old.get()!=Some(1){return false;}
            installed.set(old.take());true
        },||installed.get()==Some(1),||sleeps.set(sleeps.get()+1)),Outcome::Restored);
        assert_eq!(installed.get(),Some(1));assert_eq!(old.get(),None);
        assert_eq!(new.get(),Some(2));assert_eq!(sleeps.get(),2);
    }
    #[test]
    fn wrong_parent_record_or_claim_never_moves_and_existing_name_never_overwritten(){
        let moved=Cell::new(0);
        for (vacant,authorized,expected) in [
            (true,false,Outcome::Blocked),(false,true,Outcome::NotNeeded),(false,false,Outcome::NotNeeded)
        ]{
            assert_eq!(repair(||vacant,authorized,||{moved.set(moved.get()+1);true},||true,||{}),expected);
        }
        assert_eq!(moved.get(),0);
        let vacant=Cell::new(true);
        assert_eq!(repair(||vacant.get(),true,||{moved.set(moved.get()+1);false},||panic!("no verified move"),||vacant.set(false)),Outcome::Blocked);
        assert_eq!(moved.get(),1);
    }
    #[test]
    fn unowned_or_still_locked_backup_is_bounded_and_does_not_touch_stage(){
        let moves=Cell::new(0);let pauses=Cell::new(0);
        assert_eq!(repair(||true,true,||{moves.set(moves.get()+1);false},||panic!("no owned move"),||pauses.set(pauses.get()+1)),Outcome::Blocked);
        assert_eq!(moves.get(),ATTEMPTS);assert_eq!(pauses.get(),ATTEMPTS-1);
    }
    #[test]
    fn delayed_cleanup_cannot_erase_exact_backup_during_or_after_swap(){
        let preflight_previous=true;
        assert!(preflight_previous);
        // Same-process swap has already taken the transaction claim and
        // moved the canonical previous image out of its name.
        assert!(!cleanup_allowed(false,true,preflight_previous));
        // Even a stale queued cleanup taking the claim after release must
        // not reuse that preflight: current is now the other version.
        assert!(!cleanup_allowed(true,true,false));
        // A superseded ledger cannot authorize a cleanup even with old image.
        assert!(!cleanup_allowed(true,false,true));
        assert!(cleanup_allowed(true,true,true));
    }
    #[test]
    fn failed_readback_stops_the_transaction_even_after_move(){
        let moved=Cell::new(0);
        assert_eq!(repair(||true,true,||{moved.set(moved.get()+1);true},||false,||panic!("must stop")),Outcome::Blocked);
        assert_eq!(moved.get(),1);
    }
}
