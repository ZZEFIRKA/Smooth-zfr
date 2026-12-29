//! Explicit local quick-timer settings. Selection never starts a timer.
pub const DEFAULT:[u16;2]=[5,15];
pub const MAX:usize=16;
pub const LIMIT:u16=1440;

pub fn defaults()->Vec<u16>{DEFAULT.to_vec()}
pub fn is_default(values:&[u16])->bool{values==DEFAULT}
pub fn valid_minutes(minutes:u16)->bool{(1..=LIMIT).contains(&minutes)}
pub fn valid(values:&[u16])->bool{
    values.len()<=MAX&&values.iter().enumerate().all(|(i,&m)|valid_minutes(m)&&!values[..i].contains(&m))
}
pub fn repair(values:&mut Vec<u16>){
    let mut next=Vec::new();
    for &m in values.iter(){if next.len()<MAX&&valid_minutes(m)&&!next.contains(&m){next.push(m);}}
    *values=next;
}
pub fn parse(raw:&str)->Option<u16>{
    let raw=raw.trim();
    if raw.is_empty()||!raw.bytes().all(|ch|ch.is_ascii_digit()){return None;}
    raw.parse().ok().filter(|&m|valid_minutes(m))
}
pub fn add(values:&mut Vec<u16>,minutes:u16)->bool{
    if !valid(values)||values.len()==MAX||!valid_minutes(minutes)||values.contains(&minutes){return false;}
    values.push(minutes);true
}
/// Keep the old 5/15 buttons exactly. A larger list or long duration uses
/// one explicit compact chooser rather than expanding the Home timer row.
pub fn uses_menu(values:&[u16])->bool{values.len()>2||values.iter().any(|&m|m>99)}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Start {pub revision:u64,pub minutes:u16,pub menu:bool}
impl Start {
    pub fn bind(values:&[u16],enabled:bool,active:bool,revision:u64,minutes:u16,menu:bool)->Option<Self>{
        (enabled&&!active&&valid(values)&&values.contains(&minutes)&&uses_menu(values)==menu)
            .then_some(Self{revision,minutes,menu})
    }
    pub fn current(self,values:&[u16],enabled:bool,active:bool,revision:u64)->bool{
        Self::bind(values,enabled,active,revision,self.minutes,self.menu)==Some(self)
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Change {Remove(u16),Reset}
/// A delayed settings click must still describe the exact displayed list.
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Edit {before:Vec<u16>,change:Change}
impl Edit {
    pub fn remove(values:&[u16],minutes:u16)->Option<Self>{
        (valid(values)&&values.contains(&minutes)).then(||Self{before:values.to_vec(),change:Change::Remove(minutes)})
    }
    pub fn reset(values:&[u16])->Option<Self>{
        (valid(values)&&!is_default(values)).then(||Self{before:values.to_vec(),change:Change::Reset})
    }
    pub fn apply(&self,values:&[u16])->Option<Vec<u16>>{
        if self.before!=values||!valid(values){return None;}
        match self.change {
            Change::Remove(m)=>{let n=values.iter().position(|&x|x==m)?;let mut next=values.to_vec();next.remove(n);Some(next)}
            Change::Reset if !is_default(values)=>Some(defaults()),
            Change::Reset=>None,
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn bounds_order_and_no_implicit_defaults(){
        let mut values=vec![15,15,0,1,1440,1441,5];repair(&mut values);assert_eq!(values,vec![15,1,1440,5]);
        assert!(!add(&mut values,15)&&!add(&mut values,0)&&add(&mut values,7));
        assert_eq!(parse("1440"),Some(1440));assert_eq!(parse(" 20 "),Some(20));
        for invalid in ["0","1441","-5","+8","1.5","1h","","１００"]{assert_eq!(parse(invalid),None);}
        let mut many=(1..=32).collect::<Vec<_>>();repair(&mut many);assert_eq!(many.len(),MAX);assert!(!add(&mut many,44));
        let mut empty=vec![];repair(&mut empty);assert!(empty.is_empty());
    }
    #[test]
    fn start_needs_the_current_idle_receipt_and_source(){
        let a=Start::bind(&DEFAULT,true,false,9,5,false).unwrap();
        assert!(a.current(&DEFAULT,true,false,9));
        assert!(!a.current(&DEFAULT,true,true,9));assert!(!a.current(&DEFAULT,false,false,9));
        assert!(!a.current(&DEFAULT,true,false,10));assert!(!a.current(&[15],true,false,9));
        assert!(!a.current(&[5,15,30],true,false,9));
        assert!(Start::bind(&[5,15,30],true,false,9,30,true).is_some());
        assert!(Start::bind(&[1440],true,false,9,1440,true).is_some());
        assert!(Start::bind(&[1440],true,false,9,1440,false).is_none());
    }
    #[test]
    fn exact_setting_edit_can_remove_all_or_reset_only_its_displayed_list(){
        let remove=Edit::remove(&[15],15).unwrap();assert_eq!(remove.apply(&[15]),Some(vec![]));assert!(remove.apply(&[15,5]).is_none());
        let reset=Edit::reset(&[]).unwrap();assert_eq!(reset.apply(&[]),Some(defaults()));assert!(reset.apply(&[44]).is_none());
        assert!(Edit::reset(&DEFAULT).is_none());
    }
}
