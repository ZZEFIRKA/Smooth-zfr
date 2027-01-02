//! Own local alerts, separate from the optional Windows notification listener.
use smooth_core::calendar_reminders::{Candidate, Ledger, Notice, NoticeKey, Settings};
use smooth_core::i18n::tr;
use std::{io::{self, Read}, path::Path};

const LEDGER_MAX: u64 = 192 * 1024;
#[derive(Default)]
pub(crate) struct Runtime {
    ledger: Option<Ledger>,
    inventory: Vec<Candidate>,
    evaluated: Option<(i64,i64)>,
    rearm: bool,
}
impl Runtime {
    pub fn invalidate(&mut self) { self.evaluated=None; }
    pub fn inventory_current(&self)->bool { self.evaluated.is_some() }
    pub fn option_changed(&mut self, was: &Settings, now: &Settings) {
        // A newly enabled offset must not retroactively deliver an alarm.
        // Removing offsets adds no new phase: preserve the grace window for
        // the start and any remaining offsets, even if a tick was delayed.
        self.rearm |= !was.enabled || !now.enabled
            || now.before_minutes.iter().any(|lead| !was.before_minutes.contains(lead));
    }
    pub fn needs_inventory(&self, now: i64, local: i64) -> bool {
        // Re-evaluate the eight-day horizon hourly and promptly after a
        // timezone transition; ordinary countdown ticks don't scan feeds.
        self.evaluated != Some((now.div_euclid(3600),local.saturating_sub(now)))
    }
    pub fn inventory(&mut self, now:i64, local:i64, v:Vec<Candidate>) {
        self.inventory=v;
        self.evaluated=Some((now.div_euclid(3600),local.saturating_sub(now)));
    }
    pub fn filter_cleared(&self, rows: &mut Vec<Notice>, cleared: &mut Vec<NoticeKey>) {
        // A refresh can temporarily omit a live occurrence without changing
        // its delivered phase. Keep the session clear until the committed
        // phase advances or the bounded ledger retires it.
        cleared.retain(|key| self.ledger.as_ref().is_some_and(|ledger| ledger.contains_notice(key)));
        rows.retain(|n| !cleared.contains(&n.key));
    }

    pub fn tick(&mut self, path:&Path, now:i64, cfg:&Settings)->(Vec<Notice>,Option<Notice>,i64) {
        let retry=now.saturating_add(60);
        let current=match &self.ledger {
            Some(ledger)=>Some(ledger.clone()),
            None=>match read_ledger(path) {Ok(v)=>v,Err(_)=>return (vec![],None,retry)},
        };
        let init=current.is_none();
        let mut base=current.clone().unwrap_or_else(||Ledger::new(now));
        if self.rearm {base.armed_at=now;}
        let (next,popup,wake)=base.plan(now,cfg,&self.inventory);
        let wrote=!(init||self.rearm||next!=base)||smooth_core::store::save(path,&next).is_ok();
        if !wrote {
            // Nothing can be shown as delivered if the disk write failed.
            // Keep the previous phase only if that exact occurrence is live.
            self.ledger=current;
            return (self.ledger.as_ref().map_or_else(Vec::new,|l|l.notices(&self.inventory)),None,retry);
        }
        let notices=next.notices(&self.inventory);
        self.ledger=Some(next);
        self.rearm=false;
        (notices,popup,wake)
    }
}
fn read_ledger(path:&Path)->io::Result<Option<Ledger>> {
    let bad=||io::Error::new(io::ErrorKind::InvalidData,"Invalid calendar reminder history");
    // Unlike the legacy best-effort loader, unreadable/invalid isn't absence.
    use std::os::windows::fs::{MetadataExt,OpenOptionsExt};
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT,FILE_FLAG_OPEN_REPARSE_POINT};
    let file=match std::fs::OpenOptions::new().read(true).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(path) {
        Err(e) if e.kind()==io::ErrorKind::NotFound=>return Ok(None),
        r=>r?,
    };
    let m=file.metadata()?;
    if !m.is_file()||m.len()>LEDGER_MAX||m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT.0!=0 {return Err(bad());}
    let mut data=Vec::new();
    file.take(LEDGER_MAX+1).read_to_end(&mut data)?;
    if data.len() as u64>LEDGER_MAX{return Err(bad());}
    let ledger:Ledger=serde_json::from_slice(&data).map_err(|_|bad())?;
    if !ledger.valid(){return Err(bad());}
    Ok(Some(ledger))
}
pub(crate) fn interval(minutes:u16)->String {
    match minutes {
        n if n%1440==0=>format!("{} {}",n/1440,tr("d")),
        n if n%60==0=>format!("{} {}",n/60,tr("h")),
        n=>format!("{} {}",n,tr("min")),
    }
}
pub(crate) fn phase(minutes:u16)->String {
    if minutes==0 {tr("Event started").into()} else {tr("Starts in {}").replace("{}",&interval(minutes))}
}

pub(crate) fn center_phase(n:&Notice, now:i64)->String{
    if n.lead()>0 && now>=n.start {tr("Reminder sent {} before start").replace("{}",&interval(n.lead()))}
    else {phase(n.lead())}
}

pub(crate) fn displayed_title(title:&str, mask:bool)->&str{
    if mask && smooth_core::codes::find(title).is_some() {"******"} else {title}
}

#[cfg(test)]
mod tests {
    use super::*;
    use smooth_core::{calendar_reminders::collect,date::Date,store::OwnEvent};

    #[test]
    fn removing_offsets_keeps_due_phases_without_replaying_additions_or_reenable() {
        let nonce=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir=std::env::temp_dir().join(format!("smooth-reminder-offsets-{}-{nonce}",std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path=dir.join("ledger.json");
        let day=Date::new(2026,12,27);let at=day.at(600);
        let event=[OwnEvent::on_day("Synthetic appointment".into(),day,Some(600))];
        let config=|before_minutes| Settings{enabled:true,before_minutes};
        let inventory=|run:&mut Runtime,now,cfg:&Settings| {
            run.inventory(now,now,collect(&event,[],&[],cfg,now,now,Some,smooth_platform::util::sha256));
        };

        let original=config(vec![5,6,15]);
        let mut run=Runtime::default();inventory(&mut run,at-900,&original);
        assert_eq!(run.tick(&path,at-900,&original).1.unwrap().lead(),15);
        let kept=config(vec![6,15]);
        run.option_changed(&original,&kept);
        inventory(&mut run,at-298,&kept);
        let (rows,popup,_)=run.tick(&path,at-298,&kept);
        assert_eq!(popup.as_ref().map(Notice::lead),Some(6),"only the still-enabled offset was due");
        assert_eq!(rows.iter().map(Notice::lead).collect::<Vec<_>>(),[6]);

        let kept_start=config(vec![15]);
        run.option_changed(&kept,&kept_start);
        inventory(&mut run,at+2,&kept_start);
        let (rows,popup,_)=run.tick(&path,at+2,&kept_start);
        assert_eq!(popup.as_ref().map(Notice::lead),Some(0),"the appointment start was already due");
        assert_eq!(rows.iter().map(Notice::lead).collect::<Vec<_>>(),[0]);
        let mut restarted=Runtime::default();inventory(&mut restarted,at+3,&kept_start);
        let (rows,popup,_)=restarted.tick(&path,at+3,&kept_start);
        assert!(popup.is_none());assert_eq!(rows.iter().map(Notice::lead).collect::<Vec<_>>(),[0]);

        let other_path=dir.join("guard.json");
        let mut guard=Runtime::default();
        let no_offsets=config(vec![]);
        inventory(&mut guard,at-910,&no_offsets);
        assert!(guard.tick(&other_path,at-910,&no_offsets).1.is_none());
        guard.option_changed(&no_offsets,&kept_start);
        // A deletion before the next tick cannot erase a pending rearm.
        let added=config(vec![5,15]);
        guard.option_changed(&kept_start,&added);
        guard.option_changed(&added,&kept_start);
        inventory(&mut guard,at-898,&kept_start);
        assert!(guard.tick(&other_path,at-898,&kept_start).1.is_none(),"don't fire the newly added 15-minute offset late");
        let disabled=Settings{enabled:false,..kept_start.clone()};
        guard.option_changed(&kept_start,&disabled);
        guard.option_changed(&disabled,&kept_start);
        inventory(&mut guard,at+2,&kept_start);
        assert!(guard.tick(&other_path,at+2,&kept_start).1.is_none(),"don't fire a start missed while disabled");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cleared_calendar_phase_stays_cleared_across_hidden_inventory_and_retires_on_start() {
        let nonce=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir=std::env::temp_dir().join(format!("smooth-reminder-clear-{}-{nonce}",std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path=dir.join("ledger.json");
        let day=Date::new(2026,12,27);let at=day.at(600);
        let source="BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:fixture\nDTSTART:20261227T100000Z\nSUMMARY:Synthetic appointment\nEND:VEVENT\nEND:VCALENDAR";
        let events=smooth_core::ics::subscription(source,1,day,day.add(1),&|t|t);
        let hidden=[smooth_core::ics::HiddenEvent{key:events[0].key.clone().unwrap(),label:"Synthetic appointment".into()}];
        let cfg=Settings{enabled:true,before_minutes:vec![15]};
        let inventory=|run:&mut Runtime,now,hide:&[smooth_core::ics::HiddenEvent]| {
            run.inventory(now,now,collect(&[],[("fixture source",&events[..])],hide,&cfg,now,now,Some,smooth_platform::util::sha256));
        };

        let mut run=Runtime::default();
        inventory(&mut run,at-900,&[]);
        let (mut rows,popup,_)=run.tick(&path,at-900,&cfg);
        assert_eq!(popup.as_ref().map(Notice::lead),Some(15));
        let mut cleared=vec![rows[0].key.clone()];
        run.filter_cleared(&mut rows,&mut cleared);
        assert!(rows.is_empty());
        let original=std::fs::read(&path).unwrap();

        // Simulate Hide, then undo it: neither operation delivered a new phase.
        inventory(&mut run,at-899,&hidden);
        let (mut rows,popup,_)=run.tick(&path,at-899,&cfg);
        assert!(rows.is_empty() && popup.is_none());
        run.filter_cleared(&mut rows,&mut cleared);
        assert_eq!(cleared.len(),1,"temporary absence did not supersede the cleared phase");
        inventory(&mut run,at-898,&[]);
        let (mut rows,popup,_)=run.tick(&path,at-898,&cfg);
        assert_eq!(rows.len(),1,"the already-delivered phase was joined to the current event");
        assert!(popup.is_none());
        run.filter_cleared(&mut rows,&mut cleared);
        assert!(rows.is_empty() && cleared.len()==1);
        assert_eq!(std::fs::read(&path).unwrap(),original,"clear did not change disk history");

        let (mut rows,popup,_)=run.tick(&path,at,&cfg);
        run.filter_cleared(&mut rows,&mut cleared);
        assert!(cleared.is_empty(),"the old phase is no longer committed");
        assert_eq!(popup.as_ref().map(Notice::lead),Some(0));
        assert_eq!(rows.iter().map(Notice::lead).collect::<Vec<_>>(),[0]);

        cleared.push(rows[0].key.clone());
        inventory(&mut run,at+8*86400,&[]);
        let (mut rows,popup,_)=run.tick(&path,at+8*86400,&cfg);
        run.filter_cleared(&mut rows,&mut cleared);
        assert!(rows.is_empty() && popup.is_none() && cleared.is_empty(),"expired ledger entries bound the session clears");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn committed_history_survives_restart_and_corrupt_file_is_preserved() {
        let nonce=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir=std::env::temp_dir().join(format!("smooth-reminders-{}-{nonce}",std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path=dir.join("ledger.json");
        let day=Date::new(2026,12,27);let at=day.at(600);
        let event=[OwnEvent::on_day("private fixture".into(),day,Some(600))];
        let cfg=Settings{enabled:true,before_minutes:vec![15]};
        let prepared=|| collect(&event,[],&[],&cfg,at,at,Some,smooth_platform::util::sha256);
        let mut run=Runtime::default();run.inventory(at,at,prepared());
        assert!(run.tick(&path,at-900,&cfg).1.is_some());
        assert!(!std::fs::read_to_string(&path).unwrap().contains("private fixture"));
        let blocker=dir.join("blocker");
        std::fs::write(&blocker,b"not a directory").unwrap();
        let (old,failed,_)=run.tick(&blocker.join("ledger.json"),at,&cfg);
        assert!(failed.is_none());assert_eq!(old[0].lead(),15);
        assert!(center_phase(&old[0],at).contains("15"));
        assert_eq!(displayed_title("Verification code 654321",true),"******");

        let mut restarted=Runtime::default();restarted.inventory(at,at,prepared());
        assert!(restarted.tick(&path,at-899,&cfg).1.is_none());
        let (latest,popup,_)=restarted.tick(&path,at,&cfg);
        assert_eq!(popup.unwrap().lead(),0);assert_eq!(latest.len(),1);
        std::fs::write(&path,b"broken").unwrap();
        let mut broken=Runtime::default();broken.inventory(at,at,prepared());
        assert!(broken.tick(&path,at,&cfg).1.is_none());
        assert_eq!(std::fs::read(&path).unwrap(),b"broken");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
