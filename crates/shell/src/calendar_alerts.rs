//! Own local alerts, separate from the optional Windows notification listener.
use smooth_core::calendar_reminders::{Candidate, Ledger, Notice, Settings};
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
    pub fn option_changed(&mut self) { self.rearm=true; }
    pub fn needs_inventory(&self, now: i64, local: i64) -> bool {
        // Re-evaluate the eight-day horizon hourly and promptly after a
        // timezone transition; ordinary countdown ticks don't scan feeds.
        self.evaluated != Some((now.div_euclid(3600),local.saturating_sub(now)))
    }
    pub fn inventory(&mut self, now:i64, local:i64, v:Vec<Candidate>) {
        self.inventory=v;
        self.evaluated=Some((now.div_euclid(3600),local.saturating_sub(now)));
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
