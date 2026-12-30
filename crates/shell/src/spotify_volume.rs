//! Absolute player volume and pending UI state.

#[derive(Clone, PartialEq, Eq)]
pub enum Source {
    /// Only Spotify Connect devices that advertise and accept absolute-volume commands.
    Web(String, u64),
}
impl std::fmt::Debug for Source {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {
        match self {
            Self::Web(_,epoch)=>f.debug_tuple("Web").field(epoch).finish(),
        }
    }
}
impl Source {
    pub fn epoch(&self)->u64 { match self {Self::Web(_,epoch)=>*epoch} }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode { Off=0, Web=1 }
/// Atomically scoped to the current rendered provider. No cross-provider mutation fallback.
#[derive(Default)]
pub struct Scope(std::sync::atomic::AtomicU64);
impl Scope {
    pub const fn new()->Self{Self(std::sync::atomic::AtomicU64::new(0))}
    pub fn set(&self, mode:Mode, reset:bool)->u64 {
        use std::sync::atomic::Ordering::SeqCst;
        self.0.fetch_update(SeqCst,SeqCst,|old|{
            if !reset && old&3==mode as u64 {None}
            else {Some((old & !3).checked_add(4).unwrap_or(u64::MAX & !3)|mode as u64)}
        }).ok();
        self.current()
    }
    /// Failure only retires the exact still-current rendered source. A late
    /// rejected operation cannot turn off a newer exact device.
    pub fn revoke(&self,source:&Source)->bool{
        use std::sync::atomic::Ordering::SeqCst;
        let old=source.epoch();
        if old&3!=Mode::Web as u64{return false;}
        let next=(old&!3).checked_add(4).unwrap_or(u64::MAX&!3);
        self.0.compare_exchange(old,next,SeqCst,SeqCst).is_ok()
    }
    /// Change the rendered action identity without granting a different
    /// device. An exact continuous source can keep its measured proof, but
    /// no old slider/queued request retains its epoch across a panel change.
    pub fn remint(&self,source:&Source)->Option<Source>{
        use std::sync::atomic::Ordering::SeqCst;
        let old=source.epoch();
        if !self.accepts(source){return None;}
        let next=old.checked_add(4)?;
        self.0.compare_exchange(old,next,SeqCst,SeqCst).ok()?;
        Some(match source{Source::Web(id,_)=>Source::Web(id.clone(),next)})
    }
    pub fn current(&self)->u64 { self.0.load(std::sync::atomic::Ordering::SeqCst) }
    pub fn accepts(&self,source:&Source)->bool {
        let current=self.current();
        current==source.epoch() && current&3==Mode::Web as u64
    }
}
/// A definitive denial applies only to the exact authenticated Connect
/// device, not to another account or device.
/// Metadata GETs are never proof that the denied permission has recovered.
pub struct Denied<Auth> { auth:Option<Auth>, devices:Vec<String>, saturated:bool }
impl<Auth: Copy+Eq> Denied<Auth> {
    pub const fn new()->Self{Self{auth:None,devices:Vec::new(),saturated:false}}
    pub fn hold(&mut self,auth:Auth,device:&str){
        if self.auth!=Some(auth){self.auth=Some(auth);self.devices.clear();self.saturated=false;}
        if self.devices.iter().any(|id|id==device){return;}
        if self.devices.len()>=32||device.len()>1024{
            // A cap may retire further Web writes until reconnect, but
            // cannot invent another exact 403.
            self.saturated=true;
            return;
        }
        self.devices.push(device.to_owned());
    }
    pub fn exact(&self,auth:Auth,device:&str)->bool{
        self.auth==Some(auth)&&self.devices.iter().any(|id|id==device)
    }
    pub fn blocks(&self,auth:Auth,device:&str)->bool{
        self.auth==Some(auth)&&(self.saturated||self.exact(auth,device))
    }
}
pub fn denied_put(method:&str,code:u32)->bool { method=="PUT"&&code==403 }

/// A live explicit absolute intent is not a no-op merely because the
/// preceding GET already reports that scalar: a previous accepted PUT may
/// still be applying. Only a retired/superseded intent is omitted.
pub fn admitted_absolute(requested:u8,_measured_before:u8,current:bool,superseded:bool)->Option<u8>{
    (current&&!superseded).then_some(requested.min(100))
}
#[test]
fn new_same_level_absolute_intent_is_not_skipped_while_previous_write_can_lag(){
    assert_eq!(admitted_absolute(15,55,true,false),Some(15));
    assert_eq!(admitted_absolute(55,55,true,false),Some(55));
    assert_eq!(admitted_absolute(55,55,true,true),None);
    assert_eq!(admitted_absolute(55,55,false,false),None);
}

/// Player endpoints can acknowledge a write before the device reports it.
/// Read-only verification has a small bounded schedule; no repeated PUT.
/// A measured different value is not proof of quantization or rejection.
pub struct ReadbackPlan {requested:u8,attempts:usize,started:std::time::Instant}
impl ReadbackPlan {
    pub fn new(requested:u8,started:std::time::Instant)->Self{Self{requested:requested.min(100),attempts:0,started}}
    pub fn next(&mut self,now:std::time::Instant)->Option<std::time::Duration>{
        use std::time::Duration;
        let delay=*([0,250,750,1750].get(self.attempts)?) as u64;
        if self.attempts>0&&now.checked_duration_since(self.started)? >= Duration::from_secs(3){return None;}
        self.attempts+=1;Some((self.started+Duration::from_millis(delay)).saturating_duration_since(now))
    }
    pub fn confirmed(&self,measured:u8)->bool{self.requested==measured}
}
#[test]
fn accepted_volume_confirmation_waits_for_a_real_match_without_repeating_the_write(){
    use std::time::{Duration,Instant};
    let t=Instant::now();let mut plan=ReadbackPlan::new(15,t);
    assert_eq!(plan.next(t),Some(Duration::ZERO));assert!(!plan.confirmed(55));
    assert_eq!(plan.next(t),Some(Duration::from_millis(250)));assert!(!plan.confirmed(55));
    assert_eq!(plan.next(t+Duration::from_millis(250)),Some(Duration::from_millis(500)));assert!(plan.confirmed(15));
    let mut persistent=ReadbackPlan::new(15,t);
    for _ in 0..4{assert!(persistent.next(t).is_some());assert!(!persistent.confirmed(55));}
    assert!(persistent.next(t).is_none());
    let mut slow=ReadbackPlan::new(15,t);assert!(slow.next(t).is_some());assert!(slow.next(t+Duration::from_secs(3)).is_none());
    // New B wants 55 while accepted A15 has not landed; its preflight 55
    // is not a completion receipt. B must send its own explicit intent,
    // then verify from actual post-write data (which can still report A).
    let mut b=ReadbackPlan::new(55,t);assert!(b.next(t).is_some());assert!(!b.confirmed(15));
    assert!(b.confirmed(55));
}
pub fn retry_delay(header:Option<i64>)->i64 { header.unwrap_or(120).max(1) }
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct ProviderKey { pub web:bool, pub view:u64, pub revision:u64 }
pub fn provider_moved(expected:Option<ProviderKey>,current:ProviderKey)->bool {expected.is_some_and(|key|key!=current)}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Display<'a> {
    Adjustable(&'a Source, u8),
    ReadOnly(u8),
    Unavailable,
}
pub fn display(adjustable: Option<&(Source, u8)>, reported: Option<u8>) -> Display<'_> {
    if let Some((source, value)) = adjustable {
        Display::Adjustable(source, *value)
    } else if let Some(value) = reported {
        Display::ReadOnly(value)
    } else {
        Display::Unavailable
    }
}

/// Native accessibility ranges may use 0–1, 0–100, or another scale.
pub fn target(min: f64, max: f64, percent: u8) -> Option<f64> {
    let width = max - min;
    (min.is_finite() && max.is_finite() && width.is_finite() && width > 0.0).then(|| {
        min + width * (f64::from(percent.min(100)) / 100.0)
    })
}

pub fn percent(min: f64, max: f64, value: f64) -> Option<u8> {
    target(min, max, 100)?;
    value.is_finite().then(|| (((value - min) / (max - min)).clamp(0.0, 1.0) * 100.0).round() as u8)
}

/// One physical absolute-volume gesture. It has at most one not-yet-sent
/// target; intermediate pointer events replace it rather than queueing writes.
/// Actual provider/renderer/capture proof is required by the input owner on
/// every send. This model never changes its source.
pub struct Drag {
    source: Source,
    desired: Option<u8>,
    sent: Option<(std::time::Instant, u8)>,
}
impl Drag {
    pub fn new(source: Source) -> Self {
        Self { source, desired: None, sent: None }
    }
    pub fn source(&self) -> &Source { &self.source }
    pub fn sample(&mut self, fraction: f32) -> Option<u8> {
        let value = percent(0.0, 1.0, f64::from(fraction))?;
        self.desired = Some(value);
        Some(value)
    }
    fn interval(&self) -> std::time::Duration {
        std::time::Duration::from_millis(180)
    }
    /// First press sends immediately; unchanged values never repeat, and a
    /// deliberate release can flush a newer absolute value before its deadline.
    pub fn take_due(&mut self, now: std::time::Instant, release: bool) -> Option<u8> {
        let value = self.desired?;
        if let Some((at, previous)) = self.sent {
            if previous == value || (!release && now.saturating_duration_since(at) < self.interval()) {
                return None;
            }
        }
        self.sent = Some((now, value));
        Some(value)
    }
    pub fn next_due(&self) -> Option<std::time::Instant> {
        let (at, previous) = self.sent?;
        (self.desired? != previous).then(|| at + self.interval())
    }
    pub fn desired(&self) -> Option<u8> { self.desired }
}

#[derive(Default)]
pub struct Edit {
    draft: Option<(Source, u8)>,
    pending: Option<(u64, Source, u8)>,
    last_nonzero: Option<(Source, u8)>,
}
impl Edit {
    pub fn retain_source(&mut self,source:Option<&Source>){
        if self.draft.as_ref().is_some_and(|(s,_)|Some(s)!=source){self.draft=None;}
        if self.pending.as_ref().is_some_and(|(_,s,_)|Some(s)!=source){self.pending=None;}
        if self.last_nonzero.as_ref().is_some_and(|(s,_)|Some(s)!=source){self.last_nonzero=None;}
    }
    pub fn shown(&self, source: &Source, actual: u8) -> u8 {
        self.draft
            .as_ref()
            .filter(|(device, _)| device == source)
            .map(|(_, value)| *value)
            .or_else(|| self.pending.as_ref().filter(|(_, device, _)| device == source).map(|(_, _, value)| *value))
            .unwrap_or(actual)
    }
    pub fn preview(&mut self, source: Source, fraction: f32) {
        self.draft = percent(0.0, 1.0, f64::from(fraction)).map(|value| (source, value));
    }
    pub fn take(&mut self) -> Option<(Source, u8)> {
        self.draft.take()
    }
    pub fn previewing(&self, source: &Source) -> bool {
        self.draft.as_ref().is_some_and(|(s, _)| s == source)
    }
    pub fn sent(&mut self, id: u64, source: Source, percent: u8, actual: u8) {
        // A held slider's zero preview must not erase the last positive
        // actual/pending volume (including a first press directly at zero).
        let remember = if percent > 0 { percent } else {
            self.pending.as_ref().filter(|(_, s, _)| s == &source).map_or(actual, |(_, _, v)| *v)
        };
        if remember > 0 {
            self.last_nonzero = Some((source.clone(), remember));
        }
        self.pending = Some((id, source, percent));
    }
    pub fn finished(&mut self, id: u64) -> bool {
        if self.pending.as_ref().is_some_and(|(expected, _, _)| *expected == id) {
            self.pending = None;
            true
        } else {
            false
        }
    }
    pub fn unmute(&self, source: &Source) -> u8 {
        self.last_nonzero.as_ref().filter(|(device, _)| device == source).map_or(25, |(_, value)| *value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_revoke_old_rendered_source_and_never_fallback_mutations() {
        let scope=Scope::default();
        let web=Source::Web("device".into(),scope.set(Mode::Web,false));
        assert!(scope.accepts(&web));
        let other=Source::Web("another".into(),scope.set(Mode::Web,true));
        assert!(!scope.accepts(&web));assert!(scope.accepts(&other));
        scope.set(Mode::Off,true);assert!(!scope.accepts(&other));
        assert_ne!(scope.set(Mode::Web,false),web.epoch());
        assert!(!scope.revoke(&web));
        let current=Source::Web("exact".into(),scope.current());
        assert!(scope.revoke(&current));assert!(!scope.accepts(&current));
        let key=ProviderKey{web:true,view:1,revision:1};
        assert!(!provider_moved(Some(key),key));
        assert!(provider_moved(Some(key),ProviderKey{web:false,..key}));
        assert!(provider_moved(Some(key),ProviderKey{revision:3,..key}));
        assert!(provider_moved(Some(key),ProviderKey{view:2,..key}));
        assert!(!provider_moved(None,ProviderKey{web:false,..key}));
    }
    #[test]
    fn exact_denial_does_not_change_device_or_account_and_only_a_put_403_is_sticky() {
        let mut d=Denied::new();
        assert!(denied_put("PUT",403));
        for other in [("GET",403),("PUT",401),("PUT",429),("PUT",0x8007_0005)] {
            assert!(!denied_put(other.0,other.1));
        }
        let scope=Scope::new();
        let departed=Source::Web("desktop".into(),scope.set(Mode::Web,false));
        let reopened=Source::Web("new".into(),scope.set(Mode::Web,true));
        // A definitive 403 can record exact evidence despite retired UI.
        assert!(!scope.revoke(&departed));assert!(scope.accepts(&reopened));
        d.hold(1,"desktop");
        d.hold(1,"other-denied-device");
        assert!(d.exact(1,"desktop")); assert!(!d.blocks(2,"desktop"));
        assert!(!d.blocks(1,"remote"));
        for i in 0..31{d.hold(1,&format!("device-{i}"));}
        assert!(d.blocks(1,"unknown"));
        assert!(!d.exact(1,"unknown")); // cap is not evidence of a separate device refusal
        assert!(d.exact(1,"desktop"));
        d.hold(2,"new-account");
        assert!(!d.blocks(2,"desktop"));assert!(d.exact(2,"new-account"));
    }
    #[test]
    fn spotify_retry_after_never_shortens_and_missing_is_conservative(){
        assert_eq!(retry_delay(Some(7)),7);
        assert_eq!(retry_delay(Some(0)),1);
        assert_eq!(retry_delay(Some(3600)),3600);
        assert_eq!(retry_delay(Some(i64::MAX)),i64::MAX);
        assert_eq!(retry_delay(None),120);
    }
    #[test]
    fn pending_old_edit_does_not_revive_after_source_change() {
        let a=Source::Web("one".into(),5);let b=Source::Web("two".into(),9);
        let mut edit=Edit::default(); edit.preview(a.clone(),0.5); edit.sent(1,a.clone(),40,30);
        edit.retain_source(Some(&b)); assert_eq!(edit.take(),None); assert!(!edit.finished(1)); assert_eq!(edit.shown(&a,30),30);
    }
    #[test]
    fn target_is_absolute_across_native_ranges() {
        assert_eq!(target(0.0, 100.0, 25), Some(25.0));
        assert_eq!(target(0.0, 1.0, 25), Some(0.25));
        assert_eq!(target(10.0, 90.0, 25), Some(30.0));
        assert_eq!(target(0.0, 100.0, 255), Some(100.0));
        assert_eq!(target(100.0, 100.0, 25), None);
        assert_eq!(target(100.0, 0.0, 25), None);
        assert_eq!(target(0.0, f64::INFINITY, 25), None);
        assert_eq!(percent(10.0, 90.0, 30.0), Some(25));
        assert_eq!(percent(0.0, 1.0, f64::NAN), None);
    }

    #[test]
    fn native_report_alone_never_offers_a_writable_volume_slider() {
        assert_eq!(display(None, Some(20)), Display::ReadOnly(20));
        assert_eq!(display(None, None), Display::Unavailable);
        let web = (Source::Web("speaker".into(),5), 30);
        assert_eq!(display(Some(&web), Some(20)), Display::Adjustable(&web.0, 30));
    }

    #[test]
    fn held_drag_sends_immediately_and_coalesces_to_latest_at_provider_cadence() {
        use std::time::{Duration, Instant};
        let now = Instant::now();
        for (source, ms) in [(Source::Web("speaker".into(), 5), 180)] {
            let at = |n| now + Duration::from_millis(n);
            let mut drag = Drag::new(source.clone());
            assert_eq!(drag.source(), &source);
            assert_eq!(drag.sample(0.20), Some(20));
            assert_eq!(drag.take_due(now, false), Some(20));
            assert_eq!(drag.next_due(), None);
            drag.sample(0.30); drag.sample(0.70);
            assert_eq!(drag.take_due(at(ms - 1), false), None);
            assert_eq!(drag.next_due(), Some(at(ms)));
            assert_eq!(drag.take_due(at(ms), false), Some(70));
            assert_eq!(drag.next_due(), None);
            drag.sample(0.70);
            assert_eq!(drag.take_due(at(ms + 1), true), None);
            drag.sample(0.90);
            assert_eq!(drag.take_due(at(ms + 2), true), Some(90));
            assert_eq!(drag.take_due(at(ms + 3), true), None);
            assert_eq!(drag.sample(f32::NAN), None);
            assert_eq!(drag.desired(), Some(90));
        }
    }

    #[test]
    fn held_preview_survives_old_acks_until_exact_source_or_release() {
        let source = Source::Web("one".into(),5);
        let other = Source::Web("two".into(),9);
        let mut edit = Edit::default();
        edit.preview(source.clone(), 0.0);
        edit.sent(1, source.clone(), 0, 43);
        assert_eq!(edit.unmute(&source), 43);
        edit.preview(source.clone(), 0.72);
        assert!(edit.finished(1));
        assert!(edit.previewing(&source));
        assert_eq!(edit.shown(&source, 0), 72);
        edit.sent(2, source.clone(), 72, 0);
        edit.preview(source.clone(), 0.80);
        assert_eq!(edit.shown(&source, 72), 80);
        edit.retain_source(Some(&other));
        assert!(!edit.previewing(&source));
        assert!(!edit.finished(2));
        assert_eq!(edit.shown(&other, 15), 15);
    }

    #[test]
    fn preview_and_ack_are_independent_of_actual_volume() {
        let mut edit = Edit::default();
        let device = Source::Web("speaker".into(),5);
        let other = Source::Web("other".into(),9);
        edit.preview(device.clone(), 0.75);
        assert_eq!(edit.shown(&device, 20), 75);
        assert_eq!(edit.shown(&other, 20), 20);
        assert_eq!(edit.take(), Some((device.clone(), 75)));
        edit.sent(1, device.clone(), 75, 20);
        assert_eq!(edit.shown(&device, 20), 75);
        edit.sent(2, device.clone(), 0, 20);
        assert_eq!(edit.unmute(&device), 75);
        assert_eq!(edit.unmute(&other), 25);
        assert!(!edit.finished(1));
        assert_eq!(edit.shown(&device, 75), 0);
        assert!(edit.finished(2));
        assert_eq!(edit.shown(&device, 0), 0);
    }
}

#[test]
fn exact_warm_remint_retires_old_activation_epoch(){
    let scope=Scope::new();
    let old=Source::Web("exact-device".into(),scope.set(Mode::Web,true));
    let next=scope.remint(&old).unwrap();
    assert!(matches!(&next,Source::Web(id,_) if id=="exact-device"));
    assert!(!scope.accepts(&old)&&scope.accepts(&next));
}
