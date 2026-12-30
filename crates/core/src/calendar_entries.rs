//! The upcoming pill shows one exact, visible timed event.
use crate::{ics::{Event,HiddenEvent},store::OwnEvent};
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Upcoming { Synced(usize), Own(usize) }
pub fn summary<'a>(event:Upcoming,events:&'a [Event],own:&'a [OwnEvent],local_now:i64,utc_now:i64)->Option<(&'a str,i64)> {
    match event {
        Upcoming::Synced(i)=>{let e=events.get(i)?;Some((&e.title,e.start_utc.map_or_else(||e.start.saturating_sub(local_now),|utc|utc.saturating_sub(utc_now))))},
        Upcoming::Own(i)=>{let e=own.get(i)?;Some((&e.title,e.start.saturating_sub(local_now)))},
    }
}
pub fn next(events:&[Event],own:&[OwnEvent],hidden:&[HiddenEvent],local_now:i64,utc_now:i64)->Option<Upcoming> {
    let synced=events.iter().enumerate().filter(|(_,e)|!e.all_day && e.key.as_ref().is_none_or(|key|!hidden.iter().any(|h|&h.key==key))).map(|(i,_)|Upcoming::Synced(i));
    let local=own.iter().enumerate().filter(|(_,e)|!e.is_all_day()).map(|(i,_)|Upcoming::Own(i));
    // Earliest elapsed time, synced preferred on an exact tie. A hidden
    // subscribed event cannot suppress an independently created local one.
    synced.chain(local).filter_map(|e|{let (_,delta)=summary(e,events,own,local_now,utc_now)?;(-300..=3600).contains(&delta).then_some((delta,e))}).min_by_key(|(d,_)|*d).map(|(_,e)|e)
}
#[cfg(test)]
mod tests {
    use super::*; use crate::{date::Date,ics::EventKey};
    #[test]
    fn local_midnight_and_visible_subscription_choose_one_earliest_candidate() {
        let day=Date::new(2026,12,24);let now=day.at(23*60+50);let midnight=day.add(1).at(0);
        let own=[OwnEvent::on_day("Release day".into(),day.add(1),None),OwnEvent::on_day("Reset".into(),day.add(1),Some(0))];
        let key=EventKey{source:1,uid:"synthetic".into(),occurrence:None};
        let events=[Event{title:"Synced reset".into(),place:String::new(),link:None,start:midnight,end:midnight+60,start_utc:None,all_day:false,key:Some(key.clone())}];
        assert_eq!(next(&[],&own,&[],now,now),Some(Upcoming::Own(1)));
        assert_eq!(next(&events,&own,&[],now,now),Some(Upcoming::Synced(0)));
        assert_eq!(next(&events,&own,&[HiddenEvent{key,label:"hidden".into()}],now,now),Some(Upcoming::Own(1)));
        assert_eq!(summary(Upcoming::Own(1),&events,&own,now,now),Some(("Reset",600)));
        assert_eq!(next(&[],&own,&[],midnight+301,midnight+301),None);
    }
    #[test]
    fn countdown_uses_parser_absolute_instant_across_receiver_clock_fold() {
        let day=Date::new(2026,11,1);let utc=day.at(350);let local=day.at(110);
        let to_local=|u|u-if u<day.at(360){4*3600}else{5*3600};
        let body="BEGIN:VEVENT\nUID:synthetic\nSUMMARY:Absolute\nDTSTART:20261101T061000Z\nDTEND:20261101T064000Z\nEND:VEVENT";
        let events=crate::ics::events(body,day,day.add(1),&to_local);
        assert_eq!(events[0].start,day.at(70));assert_eq!(events[0].start_utc,Some(day.at(370)));
        let own=[OwnEvent::on_day("Floating".into(),day,Some(140))];
        assert_eq!(next(&events,&own,&[],local,utc),Some(Upcoming::Synced(0)));
        assert_eq!(summary(Upcoming::Synced(0),&events,&own,local,utc),Some(("Absolute",1200)));
    }
}
