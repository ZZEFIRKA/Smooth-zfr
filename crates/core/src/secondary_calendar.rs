//! Secondary civil date labels only. The Gregorian Date, all event keys,
//! recurrence, time zone conversion, selection and navigation are unchanged.
use crate::date::Date;
use serde::{Deserialize,Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all="kebab-case")]
pub enum SecondaryCalendar { #[default] Off, Persian, Islamic, Hebrew }
impl SecondaryCalendar {
    pub fn is_default(&self)->bool{*self==Self::Off}
    /// Exact ICU resource keyword, not a generic Islamic or fallback calendar.
    pub fn keyword(self)->Option<&'static str>{match self{Self::Off=>None,Self::Persian=>Some("persian"),Self::Islamic=>Some("islamic-umalqura"),Self::Hebrew=>Some("hebrew")}}
    /// ICU can fall back to another (even Gregorian) calendar despite an
    /// accepted locale identifier. Verify its actual associated calendar.
    pub fn accepts(self,actual:&str)->bool{self.keyword()==Some(actual)}
    pub fn locale(self,tag:&str)->Option<String>{
        let keyword=self.keyword()?;
        if tag.is_empty()||tag.len()>32||!tag.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'-'|b'_')){return None;}
        Some(format!("{}@calendar={keyword};numbers=latn",tag.replace('-',"_")))
    }
}
/// A deliberately bounded modern civil-date window, including Umm al-Qura.
/// Outside it the optional labels are absent rather than guessed. Calendar
/// dates here are display labels, not sunset/religious-observance schedules.
pub const FIRST_YEAR:i32=1950;
pub const LAST_YEAR:i32=2050;
pub const MAX_DAYS:usize=42;
pub const PATTERN:&str="d|d MMMM y";
pub fn valid(day:Date)->bool{
    (FIRST_YEAR..=LAST_YEAR).contains(&day.y)&&(1..=12).contains(&day.m)&&(1..=day.month_len()).contains(&day.d)
}
/// UTC noon treats the product's local civil date as a whole day without
/// incorporating Windows time-zone offsets, DST, profile or current clock.
pub fn utc_noon_ms(day:Date)->Option<f64>{valid(day).then(||day.at(12*60) as f64*1000.0)}

#[derive(Clone,Debug,PartialEq,Eq)]
pub struct DayLabel { pub number:String, pub full:String }
impl DayLabel {
    pub fn read(raw:&str)->Option<Self>{
        let (number,full)=raw.split_once('|')?;
        let n=number.parse::<u8>().ok().filter(|n|(1..=31).contains(n))?;
        if n.to_string()!=number||full.trim()!=full||full.chars().count()>64
            ||!full.chars().all(|c|!c.is_control()&&!matches!(c,'|'|'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')){
            return None;
        }
        // The fixed d MMMM y pattern must include the same day, a real
        // month label (possibly multiple words) and a positive Latin year.
        let rest=full.strip_prefix(&format!("{number} "))?;
        let (month,year)=rest.rsplit_once(' ')?;
        let y=year.parse::<u16>().ok().filter(|y|(1..=9999).contains(y))?;
        if month.trim().is_empty()||y.to_string()!=year{return None;}
        Some(Self{number:number.into(),full:full.into()})
    }
}
/// Check the entire grid before entering a provider. No partially converted
/// month, out-of-range date, or failed result can replace Gregorian content.
pub fn grid_days(mode:SecondaryCalendar,first:Date,count:usize)->Option<Vec<Date>>{
    mode.keyword()?;
    if !(1..=MAX_DAYS).contains(&count)||!valid(first)||!valid(first.add(count as i64-1)){return None;}
    Some((0..count).map(|i|first.add(i as i64)).collect())
}
pub fn convert_grid(mode:SecondaryCalendar,first:Date,count:usize,mut format:impl FnMut(Date)->Option<DayLabel>)->Option<Vec<DayLabel>>{
    grid_days(mode,first,count)?.into_iter().map(|d|format(d)).collect()
}

/// A displayed civil month, with all cells still identified by Gregorian Date.
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct MonthCell {
    pub date:Date,
    pub label:DayLabel,
    pub in_month:bool,
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct MonthGrid {
    title:String,
    cells:Vec<MonthCell>,
    prev:Month,
    current:Month,
    next:Month,
}
#[derive(Clone,Debug,PartialEq,Eq)]
struct Month {start:Date,len:i64,title:String}
impl Month {
    fn offset(&self,day:Date)->Option<i64>{
        let offset=day.days()-self.start.days();
        (0..self.len).contains(&offset).then_some(offset)
    }
}
impl MonthGrid {
    pub fn contains(&self,day:Date)->bool{self.current.offset(day).is_some()}
    pub fn title(&self)->&str{&self.title}
    pub fn cells(&self)->&[MonthCell]{&self.cells}
    pub fn first(&self)->Date{self.cells[0].date}
    pub fn rows(&self)->usize{self.cells.len()/7}
    /// Maintain the selected alternate day where possible, clamping to the
    /// adjacent month's actual observed length. The action gets a civil Date.
    pub fn adjacent(&self,day:Date,next:bool)->Option<Date>{
        let offset=self.current.offset(day)?;
        let month=if next{&self.next}else{&self.prev};
        Some(month.start.add(offset.min(month.len-1)))
    }
}
fn number_title(label:&DayLabel)->Option<(i64,&str)> {
    let n=label.number.parse::<i64>().ok().filter(|n|(1..=31).contains(n))?;
    let title=label.full.strip_prefix(&label.number)?.strip_prefix(' ')?;
    (!title.is_empty()).then_some((n,title))
}
fn month_of(day:Date,read:&mut impl FnMut(Date)->Option<DayLabel>)->Option<Month>{
    let anchor=read(day)?;
    let (selected,title)=number_title(&anchor)?;
    let start=day.add(1-selected);
    // Verify every consecutive alternate day and the next month boundary,
    // not merely that the provider once returned a day formatted as "1".
    for i in 0..=31 {
        let label=read(start.add(i))?;
        let (n,name)=number_title(&label)?;
        if i>=29&&n==1&&name!=title&&(1..=i).contains(&selected) {
            return Some(Month{start,len:i,title:title.to_owned()});
        }
        if n!=i+1||name!=title{return None;}
    }
    None
}
/// Complete the actual current/adjacent months and a full 7-column grid.
/// At most three 31-day months plus the following day are queried, with one
/// proof per Gregorian date. Invalid or unavailable data yields no projection.
pub fn project_month(mode:SecondaryCalendar,day:Date,monday:bool,mut format:impl FnMut(Date)->Option<DayLabel>)->Option<MonthGrid>{
    use std::collections::BTreeMap;
    mode.keyword()?;
    if !valid(day){return None;}
    let mut labels=BTreeMap::<Date,DayLabel>::new();
    let mut read=|d:Date|{
        if let Some(label)=labels.get(&d){return Some(label.clone());}
        if labels.len()>=94||!valid(d){return None;}
        let label=format(d)?;
        labels.insert(d,label.clone());
        Some(label)
    };
    let current=month_of(day,&mut read)?;
    let prev=month_of(current.start.add(-1),&mut read)?;
    let next=month_of(current.start.add(current.len),&mut read)?;
    if prev.start.add(prev.len)!=current.start||next.start!=current.start.add(current.len){return None;}
    let first=current.start.week_start(monday);
    let count=usize::try_from(current.start.days()-first.days()+current.len).ok()?.div_ceil(7)*7;
    if !(28..=42).contains(&count){return None;}
    let cells=(0..count).map(|i|{
        let date=first.add(i as i64);
        Some(MonthCell{date,label:read(date)?,in_month:current.offset(date).is_some()})
    }).collect::<Option<Vec<_>>>()?;
    Some(MonthGrid{title:current.title.clone(),cells,prev,current,next})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_calendar_type_and_locale_exclude_silent_fallback(){
        for (of,keyword) in [(SecondaryCalendar::Persian,"persian"),(SecondaryCalendar::Islamic,"islamic-umalqura"),(SecondaryCalendar::Hebrew,"hebrew")] {
            assert_eq!(of.locale("ru-RU"),Some(format!("ru_RU@calendar={keyword};numbers=latn")));
            assert!(of.accepts(keyword));assert!(!of.accepts("gregorian"));
            assert!(!of.locale("en;calendar=gregorian").is_some());
        }
        assert!(!SecondaryCalendar::Islamic.accepts("islamic"));
        assert!(SecondaryCalendar::Off.locale("en").is_none());
    }
    #[test]
    fn civil_days_are_bounded_and_conversion_is_all_or_none(){
        let first=Date::new(2025,3,20);let of=SecondaryCalendar::Persian;
        assert_eq!(utc_noon_ms(first.add(1)).unwrap()-utc_noon_ms(first).unwrap(),86_400_000.0);
        assert_eq!(Date::of((utc_noon_ms(first).unwrap()/1000.) as i64),first);
        let mut asked=vec![];
        assert!(convert_grid(SecondaryCalendar::Off,first,7,|d|{asked.push(d);None}).is_none());
        for (day,n) in [(Date::new(1949,12,31),1),(Date::new(2050,12,31),2),(Date::new(2025,2,29),1),(Date::new(2025,13,1),1),(first,43),(first,0)]{
            assert!(convert_grid(of,day,n,|d|{asked.push(d);None}).is_none());
        }
        assert!(asked.is_empty());
        let out=convert_grid(of,first,2,|d|{asked.push(d);DayLabel::read(if d==first{"30|30 Esfand 1403"}else{"1|1 Farvardin 1404"})}).unwrap();
        assert_eq!(asked,[first,first.add(1)]);assert_eq!(out[1].number,"1");
        assert!(convert_grid(of,first,2,|d|if d==first{DayLabel::read("30|30 Esfand 1403")}else{None}).is_none());
    }
    fn test_label(first:Date,day:Date)->Option<DayLabel> {
        let d=day.days()-first.days();
        let (n,name,year)=match d {
            0..=29=>(d+1,"Prev",1404),
            30..=60=>(d-29,"Current Month",1405),
            61..=89=>(d-60,"Next",1405),
            90..=119=>(d-89,"Following",1405),
            _=>return None,
        };
        DayLabel::read(&format!("{n}|{n} {name} {year}"))
    }
    #[test]
    fn alternate_month_requires_contiguous_proven_days_and_clamps_navigation(){
        use std::collections::BTreeSet;
        let first=Date::new(2026,1,1);
        let selected=first.add(60);
        let mut asked=BTreeSet::new();
        let grid=project_month(SecondaryCalendar::Persian,selected,true,|d|{
            assert!(asked.insert(d),"a date must be sampled only once");
            test_label(first,d)
        }).unwrap();
        assert_eq!(asked.len(),91);
        assert_eq!(grid.title(),"Current Month 1405");
        assert_eq!(grid.first().weekday(),0);
        assert!((4..=6).contains(&grid.rows()));
        assert_eq!(grid.cells().iter().filter(|c|c.in_month).count(),31);
        assert_eq!(grid.cells().iter().find(|c|c.date==selected).unwrap().label.number,"31");
        assert_eq!(grid.adjacent(selected,false),Some(first.add(29)));
        assert_eq!(grid.adjacent(selected,true),Some(first.add(89)));
        assert_eq!(grid.adjacent(first,false),None);
        assert!(grid.cells().windows(2).all(|pair|pair[0].date.add(1)==pair[1].date));
        let sunday=project_month(SecondaryCalendar::Persian,selected,false,|d|test_label(first,d)).unwrap();
        assert_eq!(sunday.first().weekday(),6);
        assert_eq!(sunday.adjacent(selected,true),grid.adjacent(selected,true));
    }
    #[test]
    fn missing_or_inconsistent_alternate_boundaries_use_no_partial_month(){
        let first=Date::new(2026,1,1);let day=first.add(58);
        assert!(project_month(SecondaryCalendar::Off,day,true,|_|panic!("off must not query")).is_none());
        assert!(project_month(SecondaryCalendar::Persian,Date::new(2051,1,1),true,|_|panic!("unsupported date")).is_none());
        for broken in [first.add(3),first.add(41),first.add(61),first.add(85),first.add(90)] {
            assert!(project_month(SecondaryCalendar::Persian,day,true,|d|(d!=broken).then(||test_label(first,d)).flatten()).is_none());
        }
        assert!(project_month(SecondaryCalendar::Persian,day,true,|d|if d==first.add(61){
            DayLabel::read("1|1 Current Month 1405")
        }else{test_label(first,d)}).is_none());
    }
    #[test]
    fn native_label_parser_rejects_malformed_or_bidi_output(){
        for text in ["1|1 Farvardin 1404","14|14 Adar II 5784","27|27 Dhuʻl-Qiʻdah 1447"]{assert!(DayLabel::read(text).is_some());}
        for text in ["1","|1 Month","0|0 Month","01|01 Month","32|32 Month","١|١ Month","1|2 Month","1|1 ","1|1 Month|extra","1|1 \u{202e}Month","1|1 Month\n","1|1 Month","1|1 Month nope","1|1 Month 0","1|1 Month 0001"]{assert!(DayLabel::read(text).is_none(),"{text:?}");}
    }
}
