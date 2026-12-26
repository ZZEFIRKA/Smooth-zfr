//! Pending configuration writes. The caller owns the actual atomic write and
//! retains the latest config while a write is pending; the retry state never
//! snapshots or replaces settings by itself.
use std::time::{Duration,Instant};

const RETRIES: [u64;5] = [1000, 2000, 5000, 10_000, 30_000];
const EXIT_RETRIES: [u64;2] = [100,250];

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Attempt {
    Clean,
    Deferred(u64),
    Saved { recovered:bool },
    Failed { announce:bool, delay_ms:u64 },
}

#[derive(Default)]
pub struct Retry {
    failures:usize,
    next:Option<Instant>,
}
impl Retry {
    pub fn pending(&self)->bool{self.failures>0}
    /// A different timer (todos, screen time, etc.) must not create a busy
    /// settings retry loop. An explicit pin gesture may always try now.
    pub fn attempt(&mut self,dirty:&mut bool,now:Instant,force:bool,write:impl FnOnce()->bool)->Attempt{
        if !*dirty{return Attempt::Clean;}
        if !force {
            if let Some(next)=self.next.filter(|next|*next>now) {
                let ms=next.duration_since(now).as_millis().min(u128::from(u64::MAX-1)) as u64+1;
                return Attempt::Deferred(ms);
            }
        }
        if write(){
            *dirty=false;
            let recovered=self.pending();
            *self=Self::default();
            Attempt::Saved{recovered}
        }else{
            let announce=!self.pending();
            let delay_ms=RETRIES[self.failures.min(RETRIES.len()-1)];
            self.failures=(self.failures+1).min(RETRIES.len());
            self.next=Some(now+Duration::from_millis(delay_ms));
            Attempt::Failed{announce,delay_ms}
        }
    }
}

/// After the final immediate attempt, at most two short retries on ordinary
/// exit. A committed updater handover (or hands-off fixture) never waits.
pub fn exit_delays(allow_retry:bool)->&'static [u64]{if allow_retry{&EXIT_RETRIES}else{&[]}}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Config,pins::{self,NativePin,NativeStart},tasks};

    #[test]
    fn bounded_retry_reports_one_failure_episode_and_recovery(){
        let mut retry=Retry::default();let mut dirty=true;let now=Instant::now();
        assert_eq!(retry.attempt(&mut dirty,now,true,||false),Attempt::Failed{announce:true,delay_ms:1000});
        assert!(dirty&&retry.pending());
        assert_eq!(retry.attempt(&mut dirty,now+Duration::from_millis(100),false,||panic!("unrelated save timer must defer")),Attempt::Deferred(901));
        let mut at=now+Duration::from_secs(1);
        for delay_ms in [2000,5000,10_000,30_000,30_000]{
            assert_eq!(retry.attempt(&mut dirty,at,false,||false),Attempt::Failed{announce:false,delay_ms});
            at+=Duration::from_millis(delay_ms);
        }
        // User's deliberate second pin edit can attempt immediately with the
        // latest config; only success acknowledges persistence.
        assert_eq!(retry.attempt(&mut dirty,at-Duration::from_secs(10),true,||true),Attempt::Saved{recovered:true});
        assert!(!dirty&&!retry.pending());
        assert_eq!(retry.attempt(&mut dirty,at,false,||panic!("successful config must not be rewritten by an unrelated failed store")),Attempt::Clean);
        dirty=true;
        assert_eq!(retry.attempt(&mut dirty,at,true,||false),Attempt::Failed{announce:true,delay_ms:1000});
        assert_eq!(exit_delays(true),[100,250]);assert!(exit_delays(false).is_empty());
    }

    #[test]
    fn failed_pin_save_remains_pending_and_latest_intent_survives_successful_retry(){
        let dir=std::env::temp_dir().join(format!("smooth-pin-save-retry-{}",std::process::id()));
        std::fs::create_dir(&dir).unwrap();let file=dir.join("config.toml");
        let mut cfg=Config::default();cfg.bar.start_pins=Some(vec!["native".into()]);cfg.bar.native_taskbar_pins=true;
        cfg.save(&file).unwrap();let initial=std::fs::read(&file).unwrap();
        let native=NativeStart{pins:vec![NativePin{id:"native".into(),..Default::default()}],folders:None};
        let visible=|c:&Config|native.layout_with_local_overrides(&[],&c.bar.folders,&c.bar.start_local_added,&c.bar.start_local_hidden).pins;
        let mut saved=cfg.bar.start_pins.take().unwrap();
        pins::change_local_start(&mut saved,&mut cfg.bar.start_local_added,&mut cfg.bar.start_local_hidden,"native",&["native".into()],false,Some("native"));
        cfg.bar.start_pins=Some(saved);cfg.bar.exclude_dock_pin("dock".into());
        assert!(visible(&cfg).is_empty());
        let now=Instant::now();let mut retry=Retry::default();let mut dirty=true;
        // Inject a refused atomic replacement. The previous on-disk profile
        // is still exactly what a restart would load, so the old silent
        // failure path would make this unwanted native app reappear.
        assert_eq!(retry.attempt(&mut dirty,now,true,||false),Attempt::Failed{announce:true,delay_ms:1000});
        assert_eq!(std::fs::read(&file).unwrap(),initial);
        assert_eq!(visible(&Config::load(&file).unwrap()),["native"]);
        assert!(dirty&&retry.pending());
        // Additional deliberate changes are coalesced into the latest config,
        // not an older failed payload. Retry uses the complete current config.
        cfg.bar.exclude_dock_pin("another".into());
        assert_eq!(retry.attempt(&mut dirty,now+Duration::from_secs(1),false,||cfg.save(&file).is_ok()),Attempt::Saved{recovered:true});
        let restored=Config::load(&file).unwrap();assert!(visible(&restored).is_empty());assert_eq!(restored.bar.dock_unpinned,["dock","another"]);
        let tasks=tasks::arrange(&mut vec![],&["dock".into(),"another".into()],&[(7,"dock".into())],&restored.bar.dock_unpinned);
        assert_eq!(tasks.len(),1);assert_eq!(tasks[0].windows,[7]);assert!(!tasks[0].pinned);
        assert!(!dirty&&!retry.pending());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
