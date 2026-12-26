//! Absolute player volume and pending UI state.

#[derive(Clone, PartialEq, Eq)]
pub enum Source {
    /// Only Spotify Connect devices that advertise and accept absolute-volume commands.
    Web(String, u64),
    /// One verified Windows app render session, not Spotify’s internal player.
    Windows { epoch:u64, ticket:u64 },
}
impl std::fmt::Debug for Source {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {
        match self {
            Self::Web(_,epoch)=>f.debug_tuple("Web").field(epoch).finish(),
            Self::Windows{epoch,ticket}=>f.debug_struct("Windows").field("epoch",epoch).field("ticket",ticket).finish(),
        }
    }
}
impl Source {
    pub fn is_windows(&self)->bool { matches!(self,Self::Windows{..}) }
    pub fn epoch(&self)->u64 { match self {Self::Web(_,epoch)|Self::Windows{epoch,..}=>*epoch} }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode { Off=0, Web=1, Windows=2 }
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
    pub fn current(&self)->u64 { self.0.load(std::sync::atomic::Ordering::SeqCst) }
    pub fn accepts(&self,source:&Source)->bool {
        let current=self.current();
        current==source.epoch() && current&3==if source.is_windows(){Mode::Windows as u64}else{Mode::Web as u64}
    }
}
/// Only an unsuccessful read-only refresh permits local fallback, never an
/// unconfirmed mutation or a successful remote/non-adjustable player result.
pub fn read_failed_fallback(read_only:bool,failed:bool,has_player_proof:bool)->bool {read_only&&failed&&!has_player_proof}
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
    pub fn sent(&mut self, id: u64, source: Source, percent: u8, actual: u8) {
        let remember = if percent > 0 { percent } else { self.shown(&source, actual) };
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
        let local=Source::Windows{epoch:scope.set(Mode::Windows,false),ticket:1};
        assert!(!scope.accepts(&web)); assert!(scope.accepts(&local));
        assert_eq!(scope.set(Mode::Windows,false),local.epoch());
        scope.set(Mode::Off,true); assert!(!scope.accepts(&local));
        assert_ne!(scope.set(Mode::Web,false),web.epoch());
        assert!(read_failed_fallback(true,true,false));
        assert!(!read_failed_fallback(false,true,false)); assert!(!read_failed_fallback(true,false,false));
        assert!(!read_failed_fallback(true,true,true));
        let key=ProviderKey{web:true,view:1,revision:1};
        assert!(!provider_moved(Some(key),key));
        assert!(provider_moved(Some(key),ProviderKey{web:false,..key}));
        assert!(provider_moved(Some(key),ProviderKey{revision:3,..key}));
        assert!(provider_moved(Some(key),ProviderKey{view:2,..key}));
        assert!(!provider_moved(None,ProviderKey{web:false,..key}));
    }
    #[test]
    fn pending_old_edit_does_not_revive_after_source_change() {
        let a=Source::Windows{epoch:6,ticket:1};let b=Source::Windows{epoch:6,ticket:2};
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
