//! A passive two-key observation, not a shortcut or a toggle command.
//! Windows may not publish a changed queue state; never predict the next bit.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Kind { Caps, Num }
impl Kind { fn slot(self)->usize {usize::from(self==Self::Num)} }
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Origin {pub hwnd:isize,pub pid:u32,pub thread:u32}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Sample {pub origin:Origin,pub revision:u64,pub at:u32,pub on:bool}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Event {pub kind:Kind,pub sample:Sample}

/// Default disabled, even after generation arithmetic is exhausted.
pub fn next_revision(old:u64,on:bool)->Option<u64> {
    if old==u64::MAX||old&1==u64::from(on){return None;}
    Some((old&!1).checked_add(2).map(|rev|rev|u64::from(on)).unwrap_or(u64::MAX))
}
pub fn active_revision(raw:u64)->Option<u64>{(raw!=u64::MAX&&raw&1!=0).then_some(raw)}
pub fn fresh(now:u32,at:u32,limit:u32)->bool {now.wrapping_sub(at)<=limit}

#[derive(Default)]
pub struct Observer {press:[Option<Sample>;2]}
impl Observer {
    /// No state is retained for another key, a rejected/injected observation,
    /// or a down already held when our policy became eligible.
    pub fn observe(&mut self,kind:Kind,sample:Option<Sample>,down:bool,first:bool)->Option<Event>{
        let slot=&mut self.press[kind.slot()];
        let Some(now)=sample.filter(|s|active_revision(s.revision).is_some()) else{*slot=None;return None;};
        let same=|old:Sample|old.origin==now.origin&&old.revision==now.revision&&fresh(now.at,old.at,5000);
        if down {
            if first {*slot=Some(now);}
            else if !slot.is_some_and(same){*slot=None;}
            return None;
        }
        let before=slot.take().filter(|s|same(*s))?;
        (before.on!=now.on).then_some(Event{kind,sample:now})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn s(on:bool,at:u32)->Sample{Sample{origin:Origin{hwnd:10,pid:11,thread:12},revision:3,on,at}}
    #[test]
    fn measured_changes_only_once_per_paired_release(){
        let mut o=Observer::default();
        assert_eq!(o.observe(Kind::Caps,Some(s(false,10)),true,true),None);
        assert_eq!(o.observe(Kind::Caps,Some(s(true,12)),true,false),None);
        assert_eq!(o.observe(Kind::Caps,Some(s(true,14)),false,false),Some(Event{kind:Kind::Caps,sample:s(true,14)}));
        assert_eq!(o.observe(Kind::Caps,Some(s(true,15)),false,false),None);
        o.observe(Kind::Num,Some(s(true,18)),true,true);
        assert_eq!(o.observe(Kind::Num,Some(s(false,20)),false,false),Some(Event{kind:Kind::Num,sample:s(false,20)}));
    }
    #[test]
    fn unchanged_missing_injected_or_mid_press_never_predicts(){
        let mut o=Observer::default();
        o.observe(Kind::Caps,Some(s(false,1)),true,true);
        assert_eq!(o.observe(Kind::Caps,Some(s(false,2)),false,false),None);
        o.observe(Kind::Caps,Some(s(false,3)),true,true);
        o.observe(Kind::Caps,None,true,true); // downstream blocked or injected
        assert_eq!(o.observe(Kind::Caps,Some(s(true,4)),false,false),None);
        o.observe(Kind::Caps,Some(s(false,5)),true,false); // observed repeat after enable
        assert_eq!(o.observe(Kind::Caps,Some(s(true,6)),false,false),None);
    }
    #[test]
    fn keys_and_generations_are_independent(){
        let mut o=Observer::default();
        o.observe(Kind::Caps,Some(s(false,1)),true,true);
        o.observe(Kind::Num,Some(s(true,1)),true,true);
        assert!(o.observe(Kind::Caps,Some(Sample{revision:5,..s(true,2)}),false,false).is_none());
        assert!(o.observe(Kind::Num,Some(s(false,3)),false,false).is_some());
        assert_eq!(next_revision(0,false),None);assert_eq!(next_revision(0,true),Some(3));
        assert_eq!(next_revision(3,false),Some(4));assert_eq!(active_revision(4),None);
        assert_eq!(next_revision(4,true),Some(7));assert_eq!(active_revision(7),Some(7));
        assert_eq!(active_revision(u64::MAX),None);
    }
    #[test]
    fn changed_foreground_long_hold_or_stale_release_never_lends_state(){
        for changed in [Sample{origin:Origin{hwnd:20,..s(true,2).origin},..s(true,2)},
            Sample{origin:Origin{thread:21,..s(true,2).origin},..s(true,2)},
            Sample{origin:Origin{pid:22,..s(true,2).origin},..s(true,2)},s(true,5100)] {
            let mut o=Observer::default();o.observe(Kind::Caps,Some(s(false,1)),true,true);
            assert!(o.observe(Kind::Caps,Some(changed),false,false).is_none());
        }
        assert!(fresh(4,u32::MAX-4,9));assert!(!fresh(10,11,1000));
    }
}
