//! One wake draining the newest absolute intent. No backlog of per-motion
//! markers while a native or HTTP call is in progress.
pub(super) struct Latest<T>{next:Option<T>,scheduled:bool}
impl<T> Latest<T>{
    pub const fn new()->Self{Self{next:None,scheduled:false}}
    pub fn submit(&mut self,value:T)->bool{
        self.next=Some(value);
        let wake=!self.scheduled;
        self.scheduled=true;wake
    }
    pub fn take(&mut self)->Option<T>{
        if self.next.is_none(){self.scheduled=false;}
        self.next.take()
    }
    pub fn pending(&self)->Option<&T>{self.next.as_ref()}
    pub fn failed_wake(&mut self){self.next=None;self.scheduled=false;}
}

#[test]
fn latest_absolute_volume_has_one_marker_until_drain(){
    let mut slot=Latest::new();
    assert!(slot.submit(10));assert!(!slot.submit(11));
    assert_eq!(slot.take(),Some(11)); // in flight
    assert_eq!(slot.pending(),None);
    for v in 12..100{assert!(!slot.submit(v));}
    assert_eq!(slot.pending(),Some(&99));
    assert_eq!(slot.take(),Some(99));
    assert!(!slot.submit(100));
    assert_eq!(slot.take(),Some(100));
    assert_eq!(slot.take(),None); // releases wake ownership
    assert!(slot.submit(42));
    slot.failed_wake();assert!(slot.submit(43));
    assert_eq!(slot.take(),Some(43));
}
