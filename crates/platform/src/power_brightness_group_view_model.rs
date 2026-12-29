//! A process-local, one-shot visibility receipt. No OS calls or hardware writes.
use std::sync::atomic::{AtomicBool,Ordering};

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct Owner {input:isize,show:isize,pid:u32,thread:u32}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct Observed {pub pid:u32,pub thread:u32,pub visible:bool,pub iconic:bool,pub uncloaked:bool}
impl Owner {
    pub fn new(input:isize,show:isize,pid:u32,thread:u32)->Option<Self>{
        (input!=0&&show!=0&&input!=show&&pid!=0&&thread!=0).then_some(Self{input,show,pid,thread})
    }
    fn contains(self,window:isize)->bool{window==self.input||window==self.show}
    pub fn proves(self,mut observe:impl FnMut(isize)->Option<Observed>)->bool{
        [self.input,self.show].into_iter().all(|h|observe(h).is_some_and(|o|
            o.pid==self.pid&&o.thread==self.thread&&o.visible&&!o.iconic&&o.uncloaked))
    }
}

pub(super) struct Latch {owner:Owner,live:AtomicBool}
impl Latch {
    pub fn new(owner:Owner)->Self{Self{owner,live:AtomicBool::new(true)}}
    pub fn retire(&self){self.live.store(false,Ordering::Release);}
    pub fn retire_window(&self,window:isize){if self.owner.contains(window){self.retire();}}
    pub fn current(&self,prove:impl FnOnce(Owner)->bool)->bool{
        if !self.live.load(Ordering::Acquire){return false;}
        if !prove(self.owner){self.retire();return false;}
        // A synchronous hide can arrive while a native check is outstanding.
        self.live.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn owner()->Owner{Owner::new(11,22,3,4).unwrap()}
    fn visible()->Observed{Observed{pid:3,thread:4,visible:true,iconic:false,uncloaked:true}}
    #[test]
    fn exact_pair_rejects_missing_recycled_hidden_minimized_or_cloaked_window(){
        assert!(Owner::new(11,11,3,4).is_none());assert!(Owner::new(11,22,0,4).is_none());
        assert!(owner().proves(|_|Some(visible())));
        for changed in [None,Some(Observed{pid:9,..visible()}),Some(Observed{thread:9,..visible()}),
            Some(Observed{visible:false,..visible()}),Some(Observed{iconic:true,..visible()}),Some(Observed{uncloaked:false,..visible()})]{
            for bad in [11,22]{assert!(!owner().proves(|h|if h==bad{changed}else{Some(visible())}));}
        }
    }
    #[test]
    fn observed_failure_is_sticky_and_unrelated_hide_is_not_authority(){
        let batch=Latch::new(owner());batch.retire_window(33);
        assert!(batch.current(|o|o.proves(|_|Some(visible()))));
        assert!(!batch.current(|o|o.proves(|h|if h==22{None}else{Some(visible())})));
        assert!(!batch.current(|_|panic!("a retired group cannot be re-probed")));
        let fresh=Latch::new(owner());assert!(fresh.current(|o|o.proves(|_|Some(visible()))));
    }
    #[test]
    fn same_owner_hide_show_between_worker_samples_cannot_rearm_or_touch_later_member(){
        for h in [11,22]{
            let batch=Latch::new(owner());let mut setters=vec![];
            if batch.current(|o|o.proves(|_|Some(visible()))){setters.push(1);}
            // Notification happens before the next proof; even a same-HWND
            // visible observation after the window returned cannot rearm it.
            batch.retire_window(h);
            if batch.current(|o|o.proves(|_|Some(visible()))){setters.push(2);}
            assert_eq!(setters,[1]);
        }
        let batch=Latch::new(owner());
        assert!(!batch.current(|o|{batch.retire_window(22);o.proves(|_|Some(visible()))}));
    }
}
