//! The application chooses exactly one native notification identity: either
//! its registered GUID or its window and UID. Artwork, title and process
//! similarity are not identity and a MODIFY cannot manufacture a new ADD.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum Key { Legacy(isize,u32), Guid(u128) }
impl Key {
    pub fn from_request(window:isize,uid:u32,has_guid:bool,guid:u128)->Option<Self>{
        if has_guid{(guid!=0).then_some(Self::Guid(guid))}
        else{(window!=0).then_some(Self::Legacy(window,uid))}
    }
    pub fn stored(window:isize,uid:u32,guid:u128)->Self{
        if guid!=0{Self::Guid(guid)}else{Self::Legacy(window,uid)}
    }
}
/// None = invalid/ambiguous, Some(None) = no observed registration. Never
/// arbitrarily pick one of two indistinguishable registrations.
pub(super) fn find(keys:impl Iterator<Item=Key>,key:Key)->Option<Option<usize>>{
    let mut matching=keys.enumerate().filter(|(_,candidate)|*candidate==key);
    let at=matching.next().map(|(i,_)|i);
    matching.next().is_none().then_some(at)
}
pub(super) fn may_create(add:bool,existing:Option<usize>)->bool{add||existing.is_some()}
/// A locally unknown/unsupported request is forwarded exactly once and only
/// the native receiver's return value is used, not a local success or failure.
pub(super) fn reply(handled_locally:bool,native:isize)->isize{if handled_locally{1}else{native}}
/// SendMessageTimeout's out parameter is only the message result when the
/// transport itself reports success. Timeout/error must not invent a reply.
pub(super) fn forwarded(accepted:bool,result:isize)->isize{if accepted{result}else{0}}
/// A dead HWND or positively observed changed owner is stale. An unreadable
/// owner is not evidence that the icon is gone; actual callback dispatch still
/// needs a positive, exact current owner proof independently.
pub(super) fn retains<T:Eq>(exists:bool,observed:Option<T>,current:Option<T>)->bool{
    exists&&!matches!((observed,current),(Some(a),Some(b)) if a!=b)
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn guid_and_legacy_are_distinct_namespaces(){
        let l=Key::Legacy(10,7);let a=Key::Guid(11);let b=Key::Guid(12);
        assert_eq!(Key::from_request(10,7,true,0),None);
        assert_eq!(Key::from_request(0,7,false,0),None);
        assert_eq!(Key::from_request(0,0,true,11),Some(a));
        assert_eq!(find([a,b].into_iter(),l),Some(None));
        assert_eq!(find([a,l,b].into_iter(),l),Some(Some(1)));
        assert_eq!(find([a,l,b].into_iter(),b),Some(Some(2)));
        assert_eq!(find([a,l,a].into_iter(),a),None);
    }
    #[test]
    fn unseen_modify_cannot_manufacture_registration_or_local_success(){
        assert!(!may_create(false,None));assert!(may_create(false,Some(0)));assert!(may_create(true,None));
        assert_eq!(reply(false,0),0);assert_eq!(reply(false,1),1);assert_eq!(reply(false,7),7);
        assert_eq!(reply(true,0),1);
        assert_eq!(forwarded(false,1),0);assert_eq!(forwarded(true,0),0);assert_eq!(forwarded(true,7),7);
    }
    #[test]
    fn exact_owner_change_or_dead_window_prunes_only_that_row(){
        let old=(1,2,3,4);let other=(1,2,5,4);
        assert!(retains(true,Some(old),Some(old)));
        assert!(!retains(true,Some(old),Some(other)));
        assert!(!retains(false,Some(old),Some(old)));
        assert!(retains(true,Some(old),None));
        assert!(retains(true,None,Some(other)));
        assert!(!retains(false,None::<(u32,u32,u64,u64)>,None));
    }
}
