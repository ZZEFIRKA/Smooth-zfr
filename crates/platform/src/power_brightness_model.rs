//! Pure display-target and brightness-command policy; no native calls.
/// The exact slider revision, not an independently reusable HMONITOR.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub monitor: isize,
    pub ticket: u64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    pub monitor: isize,
    pub ticket: u64,
    pub level: f32,
}
impl Screen {
    pub fn target(&self) -> Target {
        Target { monitor: self.monitor, ticket: self.ticket }
    }
}

/// Quick Settings is scoped to the monitor on which it is rendered. Do not
/// substitute the first other monitor when no exact control is known.
pub fn screen_for_monitor(screens: &[Screen], monitor: isize) -> Option<&Screen> {
    let mut found=screens.iter().filter(|s|s.monitor==monitor);
    let exact=found.next()?;
    found.next().is_none().then_some(exact)
}
/// Only the exact held slider owns its optimistic value. Fresh snapshots may
/// remove or replace that identity even during a drag; other screens stay live.
pub fn merge_preview(previous:&[Screen], mut incoming:Vec<Screen>, held:Option<Target>)->Vec<Screen>{
    if let Some(held)=held {
        if let Some(old)=previous.iter().find(|s|s.target()==held) {
            if let Some(new)=incoming.iter_mut().find(|s|s.target()==held) {new.level=old.level;}
        }
    }
    incoming
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Connector {
    Internal,
    Wired,
    Other,
}
// These identifiers remain process-local, not shown in the slider/debug logs.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Path {
    pub source: String,
    pub device: String,
    pub adapter: (u32, i32),
    pub target: u32,
    pub connector: Connector,
    pub available: bool,
}
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Identity {
    pub monitor: isize,
    pub path: Path,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Backend {
    Ddc,
    Panel,
    Hdr,
}
/// Exactly one CCD address captured by the same validated identity as the ticket.
/// The native HDR path must not look up a new destination by HMONITOR.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct HdrAddress {
    pub adapter: (u32, i32),
    pub target: u32,
}
pub(super) fn hdr_address(identity: &Identity) -> Option<HdrAddress> {
    let path = &identity.path;
    (identity.monitor != 0 && path.available && path.connector == Connector::Wired
        && !path.source.is_empty() && !path.device.is_empty())
        .then_some(HdrAddress { adapter: path.adapter, target: path.target })
}
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Binding {
    pub identity: Identity,
    pub backend: Backend,
}

/// A GDI source may have several target paths (clone/mirror). Never assign a
/// per-monitor slider to an ambiguous source or to a virtual/unknown connector.
pub(super) fn identify(monitors: &[(isize, String)], paths: &[Path]) -> Vec<Identity> {
    monitors.iter().filter_map(|(monitor, name)| {
        if *monitor == 0 || name.is_empty() || monitors.iter().filter(|(id, n)| id == monitor || n.eq_ignore_ascii_case(name)).count() != 1 {
            return None;
        }
        let mut matching = paths.iter().filter(|p| p.source.eq_ignore_ascii_case(name));
        let p = matching.next()?;
        if matching.next().is_some() || !p.available || p.device.is_empty() || p.connector == Connector::Other
            || paths.iter().filter(|q| q.device.eq_ignore_ascii_case(&p.device)).count() != 1
            || paths.iter().filter(|q| q.adapter == p.adapter && q.target == p.target).count() != 1 {
            return None;
        }
        Some(Identity { monitor: *monitor, path: p.clone() })
    }).collect()
}

/// The legacy global LCD endpoint does not name a physical display. Permit it
/// only for the uniquely identified, connected internal target (also inspect
/// inactive-but-connected paths). Multiple possible internal devices, unknown
/// device identities, and externally wired/virtual displays fail closed.
pub(super) fn unique_internal(target: &Identity, all_paths: &[Path]) -> bool {
    if target.path.connector != Connector::Internal || target.path.device.is_empty()
        || all_paths.iter().any(|p|p.available && p.connector==Connector::Other) {
        return false;
    }
    let mut connected = all_paths.iter().filter(|p| p.available && p.connector == Connector::Internal);
    let Some(first) = connected.next() else { return false };
    !first.device.is_empty() && first.device.eq_ignore_ascii_case(&target.path.device)
        && connected.all(|p| !p.device.is_empty() && p.device.eq_ignore_ascii_case(&target.path.device))
}

pub(super) fn still_bound(binding: &Binding, active: &[Identity], all_paths: Option<&[Path]>) -> bool {
    active.iter().filter(|m|m.monitor==binding.identity.monitor).count()==1
        && active.iter().any(|m| m == &binding.identity)
        && match binding.backend {
            Backend::Ddc => true,
            Backend::Panel => all_paths.is_some_and(|paths| unique_internal(&binding.identity, paths)),
            Backend::Hdr => hdr_address(&binding.identity).is_some(),
        }
}

// Windows stores SDR reference white as a multiplier of 80 nits in
// thousandths. Keep the upstream slider's 80–480 nit domain; an outside
// reading is not a trustworthy endpoint for this control.
const HDR_MIN_WHITE: u32 = 1000;
const HDR_WHITE_STEP: u32 = 50;
const HDR_WHITE_STEPS: u32 = 100;
pub(super) fn hdr_level(raw: u32) -> Option<f32> {
    let offset = raw.checked_sub(HDR_MIN_WHITE)?;
    let span = HDR_WHITE_STEP * HDR_WHITE_STEPS;
    (offset <= span).then_some(offset as f32 / span as f32)
}
fn hdr_white(level: f32) -> Option<u32> {
    level.is_finite().then(|| HDR_MIN_WHITE + HDR_WHITE_STEP
        * (level.clamp(0.0, 1.0) * HDR_WHITE_STEPS as f32).round() as u32)
}

/// The callback can SET exactly the captured adapter/target (at most once).
/// No failure calls a different backend, uses a new address, or publishes the
/// requested value without a readback. The registry also checks the ticket.
pub(super) fn write_hdr(
    binding: &Binding,
    value: f32,
    current: impl Fn(&Binding) -> bool,
    live: impl Fn() -> bool,
    mut read: impl FnMut(HdrAddress) -> Option<u32>,
    set: impl FnOnce(HdrAddress, u32) -> bool,
) -> WriteResult {
    let (Some(at), Some(desired)) = (hdr_address(&binding.identity), hdr_white(value)) else {
        return WriteResult::unavailable();
    };
    if binding.backend != Backend::Hdr || !live() {
        return WriteResult::unavailable();
    }
    let Some(before) = read(at).filter(|&v| hdr_level(v).is_some()) else {
        return WriteResult::unavailable();
    };
    if !current(binding) || !live() {
        return WriteResult::unavailable();
    }
    if before == desired {
        return WriteResult { accepted: true, measured: hdr_level(before) };
    }
    let ok = set(at, desired);
    let observed = if live() { read(at) } else { None };
    let measured = observed.and_then(hdr_level).filter(|_| current(binding) && live());
    WriteResult { accepted: ok && observed == Some(desired) && measured.is_some(), measured }
}

/// The LCD API only accepts explicitly reported 0–100 levels. Prefer the lower
/// level on an exact tie, so a requested adjustment never overshoots a tie.
pub(super) fn nearest_level(levels: &[u8], value: f32) -> Option<u8> {
    if !value.is_finite() { return None; }
    let requested = (value.clamp(0., 1.) * 100.).round() as u8;
    levels.iter().copied().filter(|&v| v <= 100).min_by(|a,b| {
        a.abs_diff(requested).cmp(&b.abs_diff(requested)).then(a.cmp(b))
    })
}

pub(super) struct WriteResult {
    pub accepted: bool,
    /// A newly queried value, even when the setter rejected the request. Never
    /// a fabricated copy of the requested value.
    pub measured: Option<f32>,
}
impl WriteResult {
    pub fn unavailable() -> Self { Self { accepted: false, measured: None } }
}
struct Entry {
    bound: Binding,
    screen: Screen,
}
#[derive(Default)]
pub(super) struct Registry {
    entries: Vec<Entry>,
    next: u64,
}
impl Registry {
    pub fn replace(&mut self, measurements: Vec<(Binding, f32)>) {
        let mut entries = Vec::new();
        for (bound, level) in &measurements {
            let monitor = bound.identity.monitor;
            if !valid_level(*level) || measurements.iter().filter(|(m,_)| m.identity.monitor == monitor).count() != 1 { continue; }
            let ticket = if let Some(old) = self.entries.iter().find(|e| e.bound == *bound) { old.screen.ticket } else {
                let Some(next) = self.next.checked_add(1) else { continue };
                self.next = next;
                next
            };
            entries.push(Entry { bound: bound.clone(), screen: Screen { monitor, ticket, level: *level } });
        }
        self.entries = entries;
    }
    pub fn screens(&self) -> Vec<Screen> { self.entries.iter().map(|e| e.screen.clone()).collect() }
    /// Physical topology/resume events revoke every published ticket even if
    /// the next display path resolves to identical handle/name/geometry.
    pub fn invalidate(&mut self) { self.entries.clear(); }
    /// Accept only an exact, currently published ticket and revalidate the
    /// binding against current topology before making a single backend call.
    /// A rejected/missing DDC endpoint is NEVER redirected to the LCD API.
    pub fn set(&mut self, target: Target, value: f32, valid: impl FnOnce(&Binding) -> bool,
        write: impl FnOnce(&Binding, f32) -> WriteResult) -> bool {
        if !value.is_finite() { return false; }
        let Some(index) = self.entries.iter().position(|e| e.screen.target() == target) else { return false };
        let e = &mut self.entries[index];
        if !valid(&e.bound) { self.entries.remove(index); return false; }
        let result = write(&e.bound, value.clamp(0.,1.));
        let accepted = result.accepted && result.measured.is_some_and(valid_level);
        if let Some(level) = result.measured.filter(|v| valid_level(*v)) { e.screen.level = level; }
        else { self.entries.remove(index); }
        accepted
    }
}
fn valid_level(level: f32) -> bool { level.is_finite() && (0.0..=1.0).contains(&level) }

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    fn path(source: &str, device: &str, connector: Connector, target: u32) -> Path {
        Path { source: source.into(), device: device.into(), adapter:(1,2), target, connector, available:true }
    }
    fn fixture() -> (Vec<(isize,String)>,Vec<Path>) {
        (vec![(11,"DISPLAY-A".into()),(22,"DISPLAY-B".into())],vec![path("DISPLAY-A","wired-A",Connector::Wired,1),path("DISPLAY-B","integrated-B",Connector::Internal,2)])
    }
    fn binding(source: &str, device: &str, monitor: isize, target:u32, backend:Backend) -> Binding {
        Binding {identity:Identity{monitor,path:path(source,device,if backend==Backend::Panel {Connector::Internal} else {Connector::Wired},target)},backend}
    }
    #[test]
    fn internal_target_can_be_secondary_and_mirror_is_not_an_individual_target() {
        let (m, mut p)=fixture(); let ids=identify(&m,&p);
        assert_eq!(ids.len(),2); assert!(unique_internal(&ids[1],&p)); assert!(!unique_internal(&ids[0],&p));
        p.push(path("DISPLAY-B","wired-C",Connector::Wired,3)); // cloned logical source
        let ids=identify(&m,&p); assert_eq!(ids.len(),1); assert_eq!(ids[0].monitor,11);
    }
    #[test]
    fn global_panel_refuses_two_connected_internal_targets_or_missing_identity() {
        let (m,mut p)=fixture(); let ids=identify(&m,&p);
        p.push(path("unmapped","integrated-C",Connector::Internal,4)); // inactive-but-connected
        assert!(!unique_internal(&ids[1],&p));
        p[2].available=false;
        assert!(unique_internal(&ids[1],&p));
        p[2].available=true;p[2].device.clear();
        assert!(!unique_internal(&ids[1],&p));
        p[2].device="INTEGRATED-B".into(); // another possible path of same panel
        assert!(unique_internal(&ids[1],&p));
        p.push(path("unknown","uncertain",Connector::Other,5));
        assert!(!unique_internal(&ids[1],&p));
    }
    #[test]
    fn removed_external_target_must_not_write_internal_panel() {
        let (m,p)=fixture();let ids=identify(&m,&p);
        let original=Binding{identity:ids[0].clone(),backend:Backend::Ddc};
        let panel=Binding{identity:ids[1].clone(),backend:Backend::Panel};
        let mut registry=Registry::default();registry.replace(vec![(original,0.5),(panel,0.8)]);
        let old=registry.screens()[0].target();
        let active=identify(&m[1..],&p[1..]);
        let writes=Cell::new(0);
        assert!(!registry.set(old,0.25,|b|still_bound(b,&active,Some(&p[1..])),|_,_|{writes.set(writes.get()+1);WriteResult::unavailable()}));
        assert_eq!(writes.get(),0);assert_eq!(registry.screens().len(),1);assert_eq!(registry.screens()[0].monitor,22);
        assert_eq!(registry.screens()[0].level,0.8);
    }
    #[test]
    fn rejected_external_write_is_not_relabelled_as_success_or_panel_write() {
        let mut r=Registry::default();let b=binding("A","wired-A",11,1,Backend::Ddc);
        r.replace(vec![(b.clone(),0.5)]);let ticket=r.screens()[0].target();let calls=Cell::new(0);
        assert!(!r.set(ticket,0.8,|_|true,|bound,_|{assert!(bound==&b);calls.set(calls.get()+1);WriteResult{accepted:false,measured:Some(0.5)}}));
        assert_eq!(calls.get(),1);assert_eq!(r.screens()[0].level,0.5);
        assert!(!r.set(ticket,0.2,|_|true,|_,_|WriteResult::unavailable()));assert!(r.screens().is_empty());
    }
    #[test]
    fn handle_reuse_new_path_or_backend_requires_new_ticket_and_fresh_validation() {
        let mut r=Registry::default();let a=binding("A","wired-A",11,1,Backend::Ddc);
        r.replace(vec![(a.clone(),0.4)]);let old=r.screens()[0].target();
        r.replace(vec![(a.clone(),0.6)]);assert_eq!(old,r.screens()[0].target());
        let b=binding("A","wired-B",11,2,Backend::Ddc);
        r.replace(vec![(b.clone(),0.3)]);let new=r.screens()[0].target();assert_ne!(old,new);
        assert!(!r.set(old,0.8,|_|panic!("stale ticket validated"),|_,_|panic!("stale ticket writes")));
        assert!(!still_bound(&a,&[b.identity.clone()],None));
        assert!(r.set(new,0.8,|bound|still_bound(bound,&[b.identity.clone()],None),|_,_|WriteResult{accepted:true,measured:Some(0.75)}));
        assert_eq!(r.screens()[0].level,0.75);
        r.replace(vec![]);r.replace(vec![(b,0.3)]);assert_ne!(new,r.screens()[0].target());
    }
    #[test]
    fn identical_reappearance_after_topology_event_requires_a_new_ticket() {
        let mut r=Registry::default();let b=binding("A","wired-A",11,1,Backend::Ddc);
        r.replace(vec![(b.clone(),0.5)]);let old=r.screens()[0].target();
        r.invalidate();assert!(r.screens().is_empty());r.replace(vec![(b,0.5)]);
        let fresh=r.screens()[0].target();assert_ne!(old,fresh);
        assert!(!r.set(old,0.6,|_|panic!("revoked generation"),|_,_|panic!("revoked generation")));
        assert!(r.set(fresh,0.6,|_|true,|_,_|WriteResult{accepted:true,measured:Some(0.6)}));
    }
    #[test]
    fn malformed_unknown_and_duplicate_topology_rejected() {
        let (m,mut p)=fixture();p[0].connector=Connector::Other;assert_eq!(identify(&m,&p).len(),1);
        p[0].connector=Connector::Wired;p[1].device=p[0].device.clone();assert!(identify(&m,&p).is_empty());
        p[1].device="".into();assert_eq!(identify(&m,&p).len(),1);
        let mut r=Registry::default();let b=binding("A","wired-A",11,1,Backend::Ddc);
        r.replace(vec![(b.clone(),0.5),(b.clone(),0.7)]);assert!(r.screens().is_empty());
        r.replace(vec![(b.clone(),f32::NAN)]);assert!(r.screens().is_empty());
        r.replace(vec![(b,0.5)]);let ticket=r.screens()[0].target();
        assert!(!r.set(ticket,f32::NAN,|_|panic!("bad value"),|_,_|panic!("bad value")));
    }
    #[test]
    fn ui_never_borrows_other_monitor_and_held_preview_cannot_keep_stale_identity() {
        let screen=|monitor,ticket,level|Screen{monitor,ticket,level};
        let old=vec![screen(11,1,0.8),screen(22,2,0.7)];
        assert!(screen_for_monitor(&old,33).is_none());
        assert_eq!(screen_for_monitor(&old,22).map(|s|s.ticket),Some(2));
        assert!(screen_for_monitor(&[old[0].clone(),old[0].clone()],11).is_none());
        let held=Some(old[0].target());
        assert_eq!(merge_preview(&old,vec![screen(11,1,0.2),screen(22,2,0.3)],held),vec![screen(11,1,0.8),screen(22,2,0.3)]);
        assert_eq!(merge_preview(&old,vec![screen(11,9,0.4),screen(22,2,0.3)],held),vec![screen(11,9,0.4),screen(22,2,0.3)]);
        assert_eq!(merge_preview(&old,vec![screen(22,2,0.3)],held),vec![screen(22,2,0.3)]);
        assert_eq!(merge_preview(&old,vec![screen(11,1,0.25)],None),vec![screen(11,1,0.25)]);
    }
    #[test]
    fn lcd_levels_are_quantized_to_supported_values_and_invalid_inputs_are_rejected() {
        assert_eq!(nearest_level(&[10,20,30,40,50],0.33),Some(30));
        assert_eq!(nearest_level(&[40,20],0.3),Some(20));
        assert_eq!(nearest_level(&[101,255],0.5),None);
        assert_eq!(nearest_level(&[20,30],f32::NAN),None);
    }

    #[test]
    fn hdr_refuses_mirrors_duplicate_addresses_and_internal_or_stale_targets() {
        let (m, mut p) = fixture();
        let wired = identify(&m, &p)[0].clone();
        let hdr = Binding { identity: wired.clone(), backend: Backend::Hdr };
        assert_eq!(hdr_address(&wired), Some(HdrAddress { adapter: (1, 2), target: 1 }));
        assert!(hdr_address(&identify(&m, &p)[1]).is_none());
        assert!(still_bound(&hdr, &identify(&m, &p), None));
        p.push(path("DISPLAY-A", "wired-C", Connector::Wired, 3));
        assert!(!still_bound(&hdr, &identify(&m, &p), None));
        p.pop();
        p[1].target = 1; // address is not unique even though the names differ
        assert!(identify(&m, &p).is_empty());
        p[1].target = 2;
        p[0].device = "replacement".into(); // same numeric address, different instance
        assert!(!still_bound(&hdr, &identify(&m, &p), None));
    }

    #[test]
    fn hdr_invalidated_before_write_never_calls_the_setter() {
        let b = binding("A", "wired-A", 11, 1, Backend::Hdr);
        let epoch = Cell::new(true);
        let result = write_hdr(&b, 0.8, |_| {
            epoch.set(false);
            true
        }, || epoch.get(), |_| Some(2500), |_, _| panic!("revoked HDR write"));
        assert!(!result.accepted && result.measured.is_none());
        let stale = write_hdr(&b, 0.8, |_| false, || true, |_| Some(2500), |_, _| panic!("stale HDR write"));
        assert!(!stale.accepted && stale.measured.is_none());
        let unknown_mode = write_hdr(&b, 0.8, |_| true, || true, |_| None, |_, _| panic!("unsupported HDR write"));
        assert!(!unknown_mode.accepted && unknown_mode.measured.is_none());
        let wrong_backend = Binding { backend: Backend::Ddc, ..b };
        let result = write_hdr(&wrong_backend, 0.8, |_| true, || true, |_| panic!("unexpected HDR probe"), |_, _| panic!("unexpected HDR write"));
        assert!(!result.accepted && result.measured.is_none());
    }

    #[test]
    fn hdr_writes_one_exact_address_and_never_fabricates_readback() {
        let b = binding("A", "wired-A", 11, 5, Backend::Hdr);
        let at = HdrAddress { adapter: (1, 2), target: 5 };
        let value = Cell::new(2000);
        let calls = Cell::new(0);
        let r = write_hdr(&b, 0.51, |_| true, || true, |a| {
            assert_eq!(a, at);
            Some(value.get())
        }, |a, v| {
            assert_eq!((a, v), (at, 3550));
            calls.set(calls.get() + 1);
            value.set(v);
            true
        });
        assert!(r.accepted);
        assert_eq!(r.measured, Some(0.51));
        assert_eq!(calls.get(), 1);
        let denied = write_hdr(&b, 0.8, |_| true, || true, |_| Some(3550), |a, _| {
            assert_eq!(a, at);
            false
        });
        assert!(!denied.accepted);
        assert_eq!(denied.measured, Some(0.51));
        let unchanged = write_hdr(&b, 0.8, |_| true, || true, |_| Some(3550), |_, _| true);
        assert!(!unchanged.accepted);
        assert_eq!(unchanged.measured, Some(0.51));
        let live = Cell::new(true);
        let invalidated = write_hdr(&b, 0.8, |_| true, || live.get(), |_| Some(3550), |_, _| {
            live.set(false);
            true
        });
        assert!(!invalidated.accepted && invalidated.measured.is_none());
        for v in [0, 999, 6001, u32::MAX] {
            assert!(hdr_level(v).is_none());
        }
        assert_eq!(hdr_level(1000), Some(0.0));
        assert_eq!(hdr_level(6000), Some(1.0));
        assert!(hdr_white(f32::NAN).is_none());
    }

}
