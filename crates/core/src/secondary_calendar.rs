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
    #[test]
    fn native_label_parser_rejects_malformed_or_bidi_output(){
        for text in ["1|1 Farvardin 1404","14|14 Adar II 5784","27|27 Dhuʻl-Qiʻdah 1447"]{assert!(DayLabel::read(text).is_some());}
        for text in ["1","|1 Month","0|0 Month","01|01 Month","32|32 Month","١|١ Month","1|2 Month","1|1 ","1|1 Month|extra","1|1 \u{202e}Month","1|1 Month\n","1|1 Month","1|1 Month nope","1|1 Month 0","1|1 Month 0001"]{assert!(DayLabel::read(text).is_none(),"{text:?}");}
    }
}
