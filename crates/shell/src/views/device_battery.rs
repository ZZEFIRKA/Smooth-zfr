//! Present receiver and Bluetooth batteries without guessing a device's identity or charge.
use crate::state::{Act, State};
use crate::battery_history::{History, Report};
use std::time::Instant;
use crate::ui::{Ui, g};
use smooth_core::color::Color;
use smooth_core::config::BatteryPin;
use smooth_core::i18n::tr;
use smooth_core::{Rect, rect};
use smooth_platform::net::{Bluetooth, Net};
use smooth_platform::radio_battery::{Device, Kind, Source};

pub fn receiver_id(id: &str) -> bool {
    id.starts_with("receiver:")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Charge {
    pub percent: u8,
    pub charging: bool,
    pub estimated: bool,
    pub last_known: bool,
}

impl Charge {
    pub fn text(self) -> String {
        format!("{}%", self.percent)
    }
}

fn reading(level: Option<u8>, charging: bool, estimated: bool) -> Option<Charge> {
    level.filter(|level| *level <= 100).map(|percent| Charge { percent, charging, estimated, last_known:false })
}

fn receiver_charge(d: &Device) -> Option<Charge> {
    reading(d.battery, d.charging == Some(true), d.estimated)
}

fn bluetooth_charge(d: &Bluetooth) -> Option<Charge> {
    reading(d.battery.filter(|_| d.connected), false, false)
}

type Value = (Charge, Option<Source>);

fn incomplete_container_disconnect(net: &Net, d: &Bluetooth) -> bool {
    // A container's connected flag is the union of Classic and LE siblings.
    // One disconnected endpoint in a partial scan cannot prove the whole
    // device disconnected. A standalone exact AEP has no such siblings.
    net.bluetooth == Some(true) && !net.devices_complete && !d.connected && d.id.starts_with("container:")
}

/// Separate transport namespaces. Only observations enter the cache. Neither
/// past sightings nor cached names/containers can create live device rows.
#[derive(Default)]
pub(crate) struct Memory {
    bluetooth: History<Value, ()>,
    radio: History<Value, (Kind, Option<String>)>,
}
impl Memory {
    pub(crate) fn bluetooth_at(&self)->Option<Instant>{self.bluetooth.last()}
    pub(crate) fn radio_at(&self)->Option<Instant>{self.radio.last()}
    pub(crate) fn observe_bt(&mut self,net:&Net,now:Instant){
        let Some(stamp)=net.battery_scan_started else{return;};
        let on=net.bluetooth==Some(true);
        self.bluetooth.accept(stamp,now,net.bluetooth==Some(false)||on&&net.devices_complete,net.devices.iter().filter(|_|on).map(|d|{
            // Legacy name-linked reports may still be displayed by Windows'
            // current inventory. They are not an observation of this exact
            // physical ID and must never survive into a subsequent poll.
            let v=if !d.connected && !incomplete_container_disconnect(net,d)
                || net.battery_uncacheable_ids.iter().any(|id|id==&d.id) {Report::Invalidate}
                else if net.battery_os_cached_ids.iter().any(|id|id==&d.id) {Report::NoLevel}
                else {bluetooth_charge(d).map_or(Report::NoLevel,|c|Report::Read((c,None)))};
            (d.id.as_str(),(),v)
        }));
    }
    pub(crate) fn observe_radio(&mut self,stamp:Instant,now:Instant,rows:&[Device]){
        // An empty USB result cannot distinguish a sleeping receiver, scan failure
        // and a real unplug. Absent IDs are presentation-only for a short grace.
        self.radio.accept(stamp,now,false,rows.iter().map(|d|{
            let v=if d.source==Source::Conflicting {Report::Invalidate}
                else { receiver_charge(d).map_or(Report::NoLevel,|c|Report::Read((c,Some(d.source)))) };
            (d.id.as_str(),(d.kind,d.container.clone()),v)
        }));
    }
    pub(crate) fn revoke_adapter(&mut self)->bool{self.radio.retain(|v|v.1!=Some(Source::HeadsetControl))}
    pub(crate) fn expire(&mut self,now:Instant){self.radio.expire(now);self.bluetooth.expire(now);}
    pub(crate) fn next(&self,now:Instant)->Option<Instant>{self.radio.next(now).into_iter().chain(self.bluetooth.next(now)).min()}
}

#[derive(Clone, Copy)]
pub enum Row<'a> {
    Receiver(&'a Device),
    Bluetooth(&'a Bluetooth),
    Missing(&'a BatteryPin),
}

impl<'a> Row<'a> {
    pub fn id(self) -> &'a str {
        match self {
            Self::Receiver(d) => &d.id,
            Self::Bluetooth(d) => &d.id,
            Self::Missing(pin) => pin.id.as_deref().unwrap_or(""),
        }
    }

    pub fn name(self) -> &'a str {
        match self {
            Self::Receiver(d) => &d.name,
            Self::Bluetooth(d) => &d.name,
            Self::Missing(pin) => &pin.name,
        }
    }

    pub fn kind(self) -> Kind {
        match self {
            Self::Receiver(d) => d.kind,
            Self::Bluetooth(_) => Kind::Headset, // preserve the existing Bluetooth bar symbol
            Self::Missing(pin) => if pin.id.as_deref().is_some_and(receiver_id){Kind::Other}else{Kind::Headset},
        }
    }

    pub fn charge(self) -> Option<Charge> {
        match self {
            Self::Receiver(d) => receiver_charge(d),
            Self::Bluetooth(d) => bluetooth_charge(d),
            Self::Missing(_) => None,
        }
    }

    pub fn radio(self) -> bool {
        match self{Self::Receiver(_)=>true,Self::Bluetooth(_)=>false,Self::Missing(pin)=>pin.id.as_deref().is_some_and(receiver_id)}
    }

    pub fn status(self) -> &'static str {
        match self {
            Self::Receiver(d) if d.charging == Some(true) => tr("Charging"),
            Self::Receiver(d) if receiver_charge(d).is_none() => tr("Battery level unavailable"),
            Self::Receiver(d) if d.source == Source::HeadsetControl => "HeadsetControl",
            Self::Receiver(_) => tr("USB"),
            Self::Missing(_) => tr("Device unavailable"),
            Self::Bluetooth(d) if !d.connected => tr("Paired"),
            Self::Bluetooth(d) if bluetooth_charge(d).is_none() => tr("Connected · battery unavailable"),
            Self::Bluetooth(_) => tr("Connected"),
        }
    }

    pub fn source(self) -> Option<Source> {
        match self { Self::Receiver(d) => Some(d.source), _ => None }
    }

    pub fn detail(self) -> String {
        let provider = if self.source() == Some(Source::HeadsetControl) && self.status() != "HeadsetControl" { " · HeadsetControl" } else { "" };
        let value = self.charge().map(Charge::text);
        if let Some(value) = value {
            let accuracy=if self.charge().is_some_and(|c|c.estimated){format!(" · {}",tr("Reported battery level; accuracy may vary"))}else{String::new()};
            return format!("{}: {value} · {}{provider}{accuracy}", self.name(),self.status());
        }
        format!("{}: {}{provider}", self.name(), self.status())
    }
}

fn radios(st: &State) -> &[Device] {
    st.radio_devices.as_deref().unwrap_or_default()
}

fn only<T>(mut found: impl Iterator<Item = T>) -> Option<T> {
    let item = found.next()?;
    found.next().is_none().then_some(item)
}

/// Only a mutually unique physical container can associate the two transports.
fn other_radio<'a>(st: &'a State, container_id: &str) -> Option<&'a Device> {
    if !container_id.starts_with("container:") {
        return None;
    }
    only(radios(st).iter().filter(|r| r.container.as_deref().is_some_and(|id| id.eq_ignore_ascii_case(container_id))))
        .filter(|r|r.source!=Source::Conflicting&&radios(st).iter().filter(|other|other.id==r.id).count()==1)
}

fn other_bluetooth<'a>(st: &'a State, radio: &Device) -> Option<&'a Bluetooth> {
    let id = radio.container.as_deref()?;
    if other_radio(st, id)?.id != radio.id {
        return None;
    }
    only(st.net.devices.iter().filter(|d| d.id.eq_ignore_ascii_case(id)))
}

/// Prefer the active Bluetooth report if the receiver has no valid reading. Otherwise use the
/// receiver report (either connection can be present without usable telemetry).
fn preferred<'a>(st: &State, radio: &'a Device, bluetooth: &'a Bluetooth) -> Row<'a> {
    let (r,b)=(Row::Receiver(radio),Row::Bluetooth(bluetooth));
    // The association itself always needs current, mutually unique evidence.
    // Once established, compare what is actually displayable. A missing USB
    // level must not hide a retained earbud level, nor may an old report
    // outrank a fresh reading from the other verified transport.
    let now=Instant::now();
    match (observed_at(st,r,now),observed_at(st,b,now)) {
        (None,Some(_))=>b,
        (Some((rc,_)),Some((bc,_))) if rc.last_known!=bc.last_known=>if bc.last_known{r}else{b},
        (Some((rc,_)),Some(_)) if rc.estimated=>b,
        _=>r,
    }
}

pub fn rows(st: &State) -> (Vec<Row<'_>>, Vec<Row<'_>>) {
    let bluetooth_on = st.net.bluetooth == Some(true);
    let mut receiver = Vec::new();
    let mut bluetooth = Vec::new();
    for d in radios(st) {
        if !other_bluetooth(st, d).is_some_and(|b| !preferred(st, d, b).radio()) {
            receiver.push(Row::Receiver(d));
        }
    }
    if bluetooth_on {
        for d in &st.net.devices {
            let counterpart = other_radio(st, &d.id).filter(|r| other_bluetooth(st, r).is_some_and(|b| std::ptr::eq(b, d)));
            if !counterpart.is_some_and(|r| preferred(st, r, d).radio()) {
                bluetooth.push(Row::Bluetooth(d));
            }
        }
    }
    // Disconnected/ambiguous pins stay independently removable even while
    // either radio is off. Never borrow a same-name device's percentage.
    for pin in &st.cfg.bar.battery_pins {
        if !receiver.iter().chain(&bluetooth).any(|row|matches_pin(st,pin,*row)){
            let missing=Row::Missing(pin);
            if missing.radio(){receiver.push(missing);}else{bluetooth.push(missing);}
        }
    }
    (receiver, bluetooth)
}

pub struct Badge<'a> {
    pub pin: &'a BatteryPin,
    pub name: &'a str,
    pub kind: Kind,
    pub radio: bool,
    pub charge: Option<Charge>,
    pub source: Option<Source>,
}

impl Badge<'_> {
    pub fn detail(&self) -> String {
        Self::detail_for(self.name,self.charge,self.source)
    }
    fn detail_for(name:&str,charge:Option<Charge>,source:Option<Source>)->String{
        let provider = if source == Some(Source::HeadsetControl) { " · HeadsetControl" } else { "" };
        match charge {
            Some(charge) => {
                let mut detail = format!("{}: {}", name, charge.text());
                if charge.last_known {detail += &format!(" · {}", tr("Last known battery level"));}
                if charge.charging {
                    detail += &format!(" · {}", tr("Charging"));
                }
                if charge.estimated {
                    detail += &format!(" · {}", tr("Reported battery level; accuracy may vary"));
                }
                detail += provider;
                detail
            }
            None => format!("{}: {}{provider}", name, tr("Battery level unavailable")),
        }
    }
}

fn linked_radio<'a>(st: &'a State, id: &str) -> Option<&'a Device> {
    // If the Bluetooth inventory contains duplicate IDs, there is no unique link.
    (st.net.devices.iter().filter(|b| b.id.eq_ignore_ascii_case(id)).count() <= 1).then(|| other_radio(st, id)).flatten()
}

pub fn track_pinned_receiver(st: &State) -> bool {
    st.cfg.bar.battery_pins.iter().any(|p|p.id.as_deref().is_some_and(|id|receiver_id(id)||linked_radio(st,id).is_some()))
}

fn unique_radio<'a>(st:&'a State,id:&str)->Option<&'a Device>{
    only(radios(st).iter().filter(|d|d.id==id))
}

fn observed_at(st:&State,row:Row<'_>,now:Instant)->Option<Value>{
    let id=row.id();
    let raw=row.charge().map(|c|(c,row.source()));
    let (value,previous)=match row{
        Row::Receiver(d) if unique_row(st,row)&&d.source!=Source::Conflicting=>
            st.battery_history.radio.get(id,true,raw,now),
        Row::Bluetooth(d) if d.connected&&unique_row(st,row)=>{
            if st.net.battery_os_cached_ids.iter().any(|cached|cached==id) {
                // A report explicitly read from Windows' cache has unknown
                // physical age. Prefer our own exact prior observation; if
                // unavailable show the OS's current cached response labelled
                // last known. It does NOT re-date or populate our history.
                st.battery_history.bluetooth.get(id,true,None,now).or_else(||
                    st.net.battery_scan_started.filter(|t|now.saturating_duration_since(*t)<crate::battery_history::FRESH)
                        .and(raw).map(|v|(v,true)))
            } else {st.battery_history.bluetooth.get(id,true,raw,now)}
        },
        Row::Bluetooth(d) if incomplete_container_disconnect(&st.net,d)&&unique_row(st,row)
            && st.net.battery_scan_started.is_some_and(|stamp| stamp<=now && Some(stamp)==st.battery_history.bluetooth_at())
            && !st.net.battery_uncacheable_ids.iter().any(|blocked|blocked==id)=>
            // Treat the absent live evidence like an enumeration gap, not
            // like a connected row eligible for the longer retention window.
            st.battery_history.bluetooth.get(id,false,None,now),
        Row::Missing(pin) if pin.id.is_some() && receiver_id(id) && !radios(st).iter().any(|d|d.id==id)=>
            st.battery_history.radio.get(id,false,None,now),
        Row::Missing(pin) if pin.id.is_some() && !receiver_id(id) && st.net.bluetooth!=Some(false)
            && !st.net.devices_complete && !st.net.devices.iter().any(|d|d.id==id)=>
            st.battery_history.bluetooth.get(id,false,None,now),
        _=>None,
    }?;
    let (mut c,source)=value;
    if previous {c.last_known=true;c.charging=false;}
    Some((c,source))
}

/// Resolve the same old single-device semantics independently for each pin.
fn badge<'a>(st:&'a State,pin:&'a BatteryPin)->Badge<'a>{
    let name=pin.name.as_str();let id=pin.id.as_deref();
    let render=|name,kind,radio,row|{
        let v=observed_at(st,row,Instant::now());
        Badge{pin,name,kind,radio,charge:v.map(|v|v.0),source:v.and_then(|v|v.1)}
    };
    if let Some(id)=id.filter(|id|receiver_id(id)){
        return unique_radio(st,id).map_or_else(||render(name,Kind::Other,true,Row::Missing(pin)),|d|{
            let choice=other_bluetooth(st,d).map_or(Row::Receiver(d),|b|preferred(st,d,b));
            render(&d.name,d.kind,true,choice)
        });
    }
    let bluetooth=st.net.selected_bluetooth(id,name);
    let container=id.or_else(||bluetooth.map(|d|d.id.as_str()));
    if let Some(radio)=container.and_then(|id|linked_radio(st,id)){
        let choice=bluetooth.map_or(Row::Receiver(radio),|d|preferred(st,radio,d));
        return render(&radio.name,radio.kind,true,choice);
    }
    render(bluetooth.map_or(name,|d|d.name.as_str()),Kind::Headset,false,bluetooth.map_or(Row::Missing(pin),Row::Bluetooth))
}

/// Same physical device may be pinned via either transport. Merge its badge
/// only with current mutually unique container evidence; never erase saved
/// selections merely because current connectivity changes.
fn physical_id<'a>(st:&'a State,pin:&'a BatteryPin)->Option<&'a str>{
    let id=pin.id.as_deref().or_else(||st.net.selected_bluetooth(None,&pin.name).map(|d|d.id.as_str()))?;
    if receiver_id(id){return Some(id);}
    Some(linked_radio(st,id).map_or(id,|d|d.id.as_str()))
}
pub fn pinned(st:&State)->Vec<Badge<'_>>{
    let mut seen=std::collections::HashSet::new();
    st.cfg.bar.battery_pins.iter().filter(|pin|physical_id(st,*pin).is_none_or(|id|seen.insert(id)))
        .map(|pin|badge(st,pin)).collect()
}

fn unique_row(st:&State,row:Row<'_>)->bool{
    match row{
        Row::Receiver(d)=>unique_radio(st,&d.id).is_some_and(|r|std::ptr::eq(r,d)),
        Row::Bluetooth(d)=>st.net.bluetooth==Some(true)&&st.net.selected_bluetooth(Some(&d.id),&d.name).is_some_and(|r|std::ptr::eq(r,d)),
        Row::Missing(_)=>false,
    }
}
fn matches_pin(st:&State,pin:&BatteryPin,row:Row<'_>)->bool{
    if let Row::Missing(saved)=row{return pin==saved;}
    if !unique_row(st,row){return false;}
    let chosen=pin.id.as_deref().or_else(||st.net.selected_bluetooth(None,&pin.name).map(|d|d.id.as_str()));
    let Some(chosen)=chosen else{return false;};
    if chosen==row.id(){return true;}
    match row{
        Row::Receiver(d)=>linked_radio(st,chosen).is_some_and(|r|r.id==d.id),
        Row::Bluetooth(d)=>other_radio(st,&d.id).filter(|r|other_bluetooth(st,r).is_some_and(|b|std::ptr::eq(b,d))).is_some_and(|r|r.id==chosen),
        Row::Missing(_)=>false,
    }
}
#[cfg(test)]
fn row_pinned(st:&State,row:Row<'_>)->bool{st.cfg.bar.battery_pins.iter().any(|p|matches_pin(st,p,row))}
pub fn observed_charge(st:&State,row:Row<'_>)->Option<Charge>{observed_at(st,row,Instant::now()).map(|v|v.0)}
pub fn observed_status(st:&State,row:Row<'_>)->&'static str{
    let displayed=observed_charge(st,row);
    if displayed.is_some_and(|c|c.last_known){return tr("Last known battery level");}
    if displayed.is_none() && row.charge().is_some() {
        return if matches!(row,Row::Bluetooth(d) if d.connected) {tr("Connected · battery unavailable")}else{tr("Battery level unavailable")};
    }
    if matches!(row,Row::Missing(_))||unique_row(st,row){row.status()}else{tr("Battery level unavailable")}
}

pub fn observed_detail(st:&State,row:Row<'_>)->String{
    match observed_at(st,row,Instant::now()){
        Some((charge,source)) if charge.last_known=>Badge::detail_for(row.name(),Some(charge),source),
        Some(_)=>row.detail(),
        None=>format!("{}: {}",row.name(),observed_status(st,row)),
    }
}

/// The exact visible row, desired change and transient scene generation. A
/// later identical sheet or pin list must not revive an old accessibility or
/// pointer command. Saved identities are kept out of debug traces.
#[derive(Clone,PartialEq,Eq)]
pub struct Edit{
    generation:u64,
    change:Change,
}
#[derive(Clone,PartialEq,Eq)]
enum Change{
    Pin(BatteryPin),
    Unpin{row:Option<BatteryPin>,pins:Vec<BatteryPin>},
}
impl std::fmt::Debug for Edit{
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{
        match &self.change{Change::Pin(_)=>f.write_str("BatteryPin"),Change::Unpin{pins,..}=>f.debug_tuple("BatteryUnpin").field(&pins.len()).finish()}
    }
}
impl Edit{
    fn new(st:&State,change:Change)->Self{Self{generation:st.battery_edit_generation,change}}
    pub fn saved_unpin(st:&State,pin:&BatteryPin)->Self{Self::new(st,Change::Unpin{row:None,pins:vec![pin.clone()]})}
    pub(crate) fn current(&self,st:&State)->bool{
        self.generation!=u64::MAX&&self.generation==st.battery_edit_generation
    }
}
fn row_identity(row:Row<'_>)->BatteryPin{
    if let Row::Missing(pin)=row{return pin.clone();}
    BatteryPin{name:row.name().to_owned(),id:Some(row.id().to_owned())}
}
fn pin_edit(st:&State,row:Row<'_>)->Option<Edit>{
    let pins:Vec<_>=st.cfg.bar.battery_pins.iter().filter(|p|matches_pin(st,p,row)).cloned().collect();
    if !pins.is_empty(){return Some(Edit::new(st,Change::Unpin{row:Some(row_identity(row)),pins}));}
    (unique_row(st,row)&&!row.id().trim().is_empty()&&!row.name().trim().is_empty()).then(||Edit::new(st,Change::Pin(row_identity(row))))
}
pub fn pin_action(st:&State,row:Row<'_>)->Option<(bool,Act)>{
    let edit=pin_edit(st,row)?;
    Some((matches!(&edit.change,Change::Unpin{..}),Act::BatteryPin(edit)))
}
/// Reprove the exact row evidence at dispatch; Settings may remove one
/// independently saved selection even when the device is unavailable.
pub fn apply_edit(st:&State,edit:&Edit,quick:bool)->Option<Vec<BatteryPin>>{
    if !edit.current(st){return None;}
    let current=&st.cfg.bar.battery_pins;
    let valid=if quick{
        let (r,b)=rows(st);r.into_iter().chain(b).any(|row|pin_edit(st,row).as_ref()==Some(edit))
    }else{
        matches!(&edit.change,Change::Unpin{row:None,pins} if pins.len()==1&&current.contains(&pins[0]))
    };
    if !valid{return None;}
    let mut next=current.clone();
    match &edit.change{
        Change::Pin(pin)=>next.push(pin.clone()),
        Change::Unpin{pins,..}=>next.retain(|p|!pins.contains(p)),
    }
    (next!=*current).then_some(next)
}

/// No storage cap: show as many full badges as the monitor's battery
/// budget permits and one count button to the scrollable full list.
pub fn visible_badges(total:usize,budget:f32,each:f32,overflow:f32)->usize{
    if total==0||!budget.is_finite()||!each.is_finite()||each<=0.0{return 0;}
    if total as f32*each<=budget{return total;}
    (((budget-overflow).max(0.0)/each).floor()as usize).min(total)
}

pub fn icon(ui: &Ui, r: Rect, kind: Kind, color: Color) {
    match kind {
        Kind::Mouse => {
            let (x, y) = (r.cx(), r.cy());
            ui.p.stroke(rect(x - 5.5, y - 8.0, 11.0, 16.0), 5.5, 1.5, color);
            ui.p.fill(rect(x - 0.8, y - 5.5, 1.6, 4.0), 0.8, color);
        }
        Kind::Keyboard => ui.p.icon(g::KEYBOARD, r, 15.0, color),
        Kind::Headset => ui.p.icon(g::HEADPHONES, r, 15.0, color),
        Kind::Other => ui.p.icon(g::BATTERY[0], r, 15.0, color),
    }
}

pub fn color(ui: &Ui, charge: Charge) -> Color {
    if charge.charging {
        ui.c.good
    } else if charge.percent <= 15 {
        ui.c.bad
    } else if charge.percent <= 30 {
        ui.c.warn
    } else {
        ui.c.good
    }
}

pub fn bar_icon(ui: &Ui, r: Rect, kind: Kind, charge: Option<Charge>) {
    // The percentage already conveys the level. Center the glyph on the
    // same row as the value and leave charging detail in the device panel.
    icon(ui, r, kind, if charge.is_some() { ui.c.text } else { ui.c.dim });
}

#[cfg(test)]
mod tests {
    use super::*;
    use smooth_core::config::Config;
    use std::time::Duration;

    fn state() -> State {
        State::new(Config::default(),smooth_platform::util::SystemLook{dark:true,transparency:true,animations:false,h24:true,language:smooth_core::config::Lang::En})
    }

    fn device(id: &str, container: Option<&str>, battery: Option<u8>) -> Device {
        Device {
            id: format!("receiver:{id}"),
            name: "Wireless mouse".into(),
            kind: Kind::Mouse,
            battery,
            charging: None,
            source: smooth_platform::radio_battery::Source::WindowsProperty,
            container: container.map(str::to_owned),
            estimated: false,
        }
    }

    fn bt(id: &str, battery: Option<u8>) -> Bluetooth {
        Bluetooth { id: id.into(), name: "Wireless mouse".into(), connected: true, battery }
    }

    #[test]
    fn receiver_pin_survives_bluetooth_off_and_unplug_without_stale_percentage() {
        let mut st = state();
        st.net.bluetooth = Some(false);
        st.cfg.bar.battery_pins=vec![BatteryPin{name:"Wireless mouse".into(),id:Some("receiver:one".into())}];
        st.radio_devices = Some(vec![device("one", None, Some(62))]);
        let (receiver, bluetooth) = rows(&st);
        assert_eq!(receiver.len(), 1);
        assert!(bluetooth.is_empty());
        assert!(row_pinned(&st, receiver[0]));
        assert_eq!(pinned(&st).into_iter().next().unwrap().charge.unwrap().percent, 62);
        st.radio_devices = Some(vec![]);
        let (receiver, _) = rows(&st);
        assert!(matches!(receiver.as_slice(), [Row::Missing(_)]));
        assert!(pinned(&st).into_iter().next().unwrap().charge.is_none());
        st.net.bluetooth = Some(true);
        st.net.devices = vec![bt("container:unrelated", Some(95))];
        assert!(pinned(&st).into_iter().next().unwrap().charge.is_none(), "a product name must not transfer a charge");
    }

    #[test]
    fn duplicate_names_never_merge_and_only_unique_containers_do() {
        let mut st = state();
        st.net.bluetooth = Some(true);
        st.net.devices = vec![bt("container:ONE", Some(81))];
        st.radio_devices = Some(vec![device("one", None, Some(35))]);
        let (r, b) = rows(&st);
        assert_eq!((r.len(), b.len()), (1, 1));
        st.radio_devices = Some(vec![device("one", Some("container:one"), Some(35))]);
        st.cfg.bar.battery_pins=vec![BatteryPin{name:"Wireless mouse".into(),id:Some("container:ONE".into())}];
        let (r, b) = rows(&st);
        assert_eq!((r.len(), b.len()), (1, 0));
        assert!(track_pinned_receiver(&st), "a verified dual-mode pin keeps receiving USB refreshes after closing the sheet");
        assert_eq!(pinned(&st).into_iter().next().unwrap().charge.unwrap().percent, 35);
        assert!(row_pinned(&st, r[0]));
        st.net.bluetooth = Some(false);
        st.net.devices.clear();
        let (r, _) = rows(&st);
        assert!(row_pinned(&st, r[0]), "a saved exact Bluetooth container can still identify a receiver");
        assert_eq!(pinned(&st).into_iter().next().unwrap().charge.unwrap().percent, 35);
        st.net.bluetooth = Some(true);
        st.net.devices = vec![bt("container:ONE", Some(81))];
        st.radio_devices.as_mut().unwrap()[0].estimated = true;
        let (r, b) = rows(&st);
        assert_eq!((r.len(), b.len()), (0, 1));
        assert_eq!(pinned(&st).into_iter().next().unwrap().charge.unwrap().percent, 81);
        st.radio_devices.as_mut().unwrap().push(device("two", Some("container:one"), Some(37)));
        let (r, b) = rows(&st);
        assert_eq!((r.len(), b.len()), (2, 1), "a shared receiver container does not identify one physical battery");
        assert!(!track_pinned_receiver(&st), "ambiguous receiver identities must not keep probing for a Bluetooth-only pin");
    }

    #[test]
    fn adapter_readings_keep_source_and_pin_becomes_unavailable_when_recalled() {
        let mut st = state();
        st.net.bluetooth = Some(false);
        let mut h = device("headset", None, Some(58));
        h.kind = Kind::Headset;
        h.source = Source::HeadsetControl;
        h.estimated = true;
        st.cfg.bar.battery_pins=vec![BatteryPin{name:h.name.clone(),id:Some(h.id.clone())}];
        st.radio_devices = Some(vec![h, device("native", None, Some(44))]);
        let (receiver, _) = rows(&st);
        assert!(receiver[0].detail().contains("HeadsetControl"));
        assert_eq!(pinned(&st).into_iter().next().unwrap().source, Some(Source::HeadsetControl));
        assert!(pinned(&st).into_iter().next().unwrap().detail().contains("HeadsetControl"));
        crate::headsetcontrol::strip_adapter_rows(st.radio_devices.as_mut().unwrap());
        assert!(pinned(&st).into_iter().next().unwrap().charge.is_none());
        assert_eq!(st.radio_devices.as_ref().unwrap().len(), 1);
        assert!(rows(&st).0.iter().any(|r| matches!(r, Row::Missing(_))));
    }

    #[test]
    fn retained_charge_reaches_bar_quick_and_accessibility_without_rebinding(){
        let mut st=state();let now=Instant::now();
        let start=now-Duration::from_secs(2);
        st.net.bluetooth=Some(true);st.net.devices_complete=true;st.net.battery_scan_started=Some(start);
        st.net.devices=vec![bt("container:buds",Some(42)),bt("container:other",Some(19))];
        st.radio_devices=Some(vec![device("one",Some("container:buds"),None)]);
        st.cfg.bar.battery_pins=vec![BatteryPin{name:"Buds".into(),id:Some("container:buds".into())}];
        st.battery_history.observe_bt(&st.net,start);
        // Same connected device and same exact container; both live polls have
        // no measurement. The receiver row used to hide the retained BT value.
        st.net.battery_scan_started=Some(now);st.net.devices[0].battery=None;
        st.battery_history.observe_bt(&st.net,now);
        let value=pinned(&st)[0].charge.unwrap();
        assert_eq!((value.percent,value.last_known,value.charging),(42,true,false));
        let (_,b)=rows(&st);let row=*b.iter().find(|r|r.id()=="container:buds").unwrap();
        assert_eq!(observed_charge(&st,row),Some(value));
        assert!(pinned(&st)[0].detail().contains(tr("Last known battery level")));
        assert!(observed_detail(&st,row).contains("42%"));
        // A genuine new USB measurement takes precedence over stale Bluetooth.
        st.radio_devices.as_mut().unwrap()[0].battery=Some(33);
        assert_eq!(pinned(&st)[0].charge.unwrap().percent,33);
        assert!(!pinned(&st)[0].charge.unwrap().last_known);
        st.radio_devices=None;st.net.devices[0].connected=false;
        st.net.battery_scan_started=Some(now+Duration::from_secs(1));
        st.battery_history.observe_bt(&st.net,st.net.battery_scan_started.unwrap());
        assert_eq!(pinned(&st)[0].charge,None);
    }

    #[test]
    fn radio_refresh_retains_percent_not_charging_and_conflict_retires_entire_id(){
        let mut st=state();let now=Instant::now();let start=now-Duration::from_secs(2);
        st.cfg.bar.battery_pins=vec![BatteryPin{name:"Mouse".into(),id:Some("receiver:one".into())}];
        let mut d=device("one",None,Some(0));d.charging=Some(true);
        st.battery_history.observe_radio(start,start,&[d.clone()]);
        d.battery=None;
        st.battery_history.observe_radio(now,now,&[d.clone()]);st.radio_devices=Some(vec![d.clone()]);
        let value=pinned(&st)[0].charge.unwrap();
        assert_eq!((value.percent,value.charging,value.last_known),(0,false,true));
        st.radio_devices=Some(vec![]);
        assert!(pinned(&st)[0].charge.unwrap().last_known);
        d.source=Source::Conflicting;let next=now+Duration::from_secs(1);
        st.battery_history.observe_radio(next,next,&[d.clone()]);st.radio_devices=Some(vec![d]);
        assert!(pinned(&st)[0].charge.is_none());
        st.radio_devices=None;
        assert!(pinned(&st)[0].charge.is_none());
    }

    #[test]
    fn temporary_adapter_lookup_error_keeps_only_last_known_but_explicit_off_removes_it(){
        let mut st=state();let t=Instant::now()-Duration::from_secs(3);
        st.cfg.bar.battery_pins=vec![BatteryPin{name:"Buds".into(),id:Some("container:buds".into())}];
        st.net.bluetooth=Some(true);st.net.devices_complete=true;st.net.devices=vec![bt("container:buds",Some(65))];
        st.net.battery_scan_started=Some(t);st.battery_history.observe_bt(&st.net,t);
        st.net.bluetooth=None;st.net.devices.clear();st.net.devices_complete=false;
        let miss=t+Duration::from_secs(1);st.net.battery_scan_started=Some(miss);st.battery_history.observe_bt(&st.net,miss);
        let c=pinned(&st)[0].charge.unwrap();assert_eq!((c.percent,c.last_known),(65,true));
        assert!(matches!(rows(&st).1.as_slice(),[Row::Missing(_)]),"no counterfeit live device during adapter lookup error");
        st.net.bluetooth=Some(false);let off=miss+Duration::from_secs(1);st.net.battery_scan_started=Some(off);
        st.battery_history.observe_bt(&st.net,off);assert!(pinned(&st)[0].charge.is_none());
        st.net.bluetooth=None;assert!(pinned(&st)[0].charge.is_none(),"an unknown lookup cannot revive a confirmed-off reading");
    }

    #[test]
    fn incomplete_disconnected_container_uses_only_exact_short_battery_history() {
        let mut st=state();let t=Instant::now()-Duration::from_secs(5);
        let (container,aep)=("container:buds","aep:single");
        st.cfg.bar.battery_pins=vec![BatteryPin{name:"Buds".into(),id:Some(container.into())}];
        st.net.bluetooth=Some(true);st.net.devices_complete=true;st.net.battery_scan_started=Some(t);
        st.net.devices=vec![bt(container,Some(65)),bt(aep,Some(19))];
        st.battery_history.observe_bt(&st.net,t);

        // A partial Classic/LE enumeration sees a disconnected sibling and
        // misses the previously connected one. No raw reading is admissible.
        st.net.devices_complete=false;
        let miss=t+Duration::from_secs(1);st.net.battery_scan_started=Some(miss);
        for d in &mut st.net.devices {d.connected=false;d.battery=None;}
        assert!(pinned(&st)[0].charge.is_none(),"a not-yet-accepted partial snapshot has no live receipt");
        st.battery_history.observe_bt(&st.net,miss);
        let c=pinned(&st)[0].charge.expect("a partial snapshot must not erase the exact prior charge");
        assert_eq!((c.percent,c.last_known,c.charging),(65,true,false));
        let row=Row::Bluetooth(&st.net.devices[0]);
        assert_eq!(observed_charge(&st,row),Some(c));
        assert_eq!(observed_status(&st,row),tr("Last known battery level"));
        assert!(observed_detail(&st,row).contains("65%"));
        assert_eq!(observed_at(&st,row,t+crate::battery_history::FRESH),None,"partial rows get only the original short grace");
        assert_eq!(observed_charge(&st,Row::Bluetooth(&st.net.devices[1])),None,"an exact standalone AEP disconnect still clears immediately");
        st.net.battery_uncacheable_ids=vec![container.into()];
        assert!(pinned(&st)[0].charge.is_none(),"a blocked receipt cannot display prior history");
        st.net.battery_uncacheable_ids.clear();
        st.net.bluetooth=Some(false);
        assert!(pinned(&st)[0].charge.is_none(),"explicit radio off suppresses early presentation");
        st.net.bluetooth=Some(true);

        let confirmed=miss+Duration::from_secs(1);st.net.battery_scan_started=Some(confirmed);
        st.net.devices_complete=true;st.battery_history.observe_bt(&st.net,confirmed);
        assert!(pinned(&st)[0].charge.is_none());
        st.net.devices_complete=false;
        assert!(pinned(&st)[0].charge.is_none(),"another partial snapshot cannot revive the confirmed disconnect");
    }

    #[test]
    fn incomplete_disconnected_container_does_not_retain_ambiguous_or_blocked_readings() {
        for duplicate in [false,true] {
            let mut st=state();let t=Instant::now()-Duration::from_secs(2);
            let id="container:buds";
            st.cfg.bar.battery_pins=vec![BatteryPin{name:"Buds".into(),id:Some(id.into())}];
            st.net.bluetooth=Some(true);st.net.devices_complete=true;st.net.battery_scan_started=Some(t);
            st.net.devices=vec![bt(id,Some(65))];
            st.battery_history.observe_bt(&st.net,t);
            st.net.devices_complete=false;st.net.battery_scan_started=Some(t+Duration::from_secs(1));
            st.net.devices[0].connected=false;st.net.devices[0].battery=None;
            if duplicate {st.net.devices.push(st.net.devices[0].clone());}
            else {st.net.battery_uncacheable_ids=vec![id.into()];}
            st.battery_history.observe_bt(&st.net,t+Duration::from_secs(1));
            assert!(pinned(&st)[0].charge.is_none());
            st.net.devices.clear();
            assert!(pinned(&st)[0].charge.is_none(),"rejected previous charge must not reappear in an inventory gap");
        }
    }

    #[test]
    fn legacy_bluetooth_levels_are_visible_now_but_never_cached_as_exact_readings(){
        let mut st=state();let t=Instant::now()-Duration::from_secs(3);
        st.cfg.bar.battery_pins=vec![BatteryPin{name:"Buds".into(),id:Some("container:buds".into())}];
        st.net.bluetooth=Some(true);st.net.devices_complete=true;st.net.devices=vec![bt("container:buds",Some(65))];
        st.net.battery_scan_started=Some(t);st.battery_history.observe_bt(&st.net,t);
        // Current weak report can be shown; never renew the old exact entry,
        // and never promote the new weak report to an exact historical level.
        let weak=t+Duration::from_secs(1);st.net.battery_scan_started=Some(weak);
        st.net.devices[0].battery=Some(8);st.net.battery_uncacheable_ids=vec!["container:buds".into()];
        st.battery_history.observe_bt(&st.net,weak);
        let c=pinned(&st)[0].charge.unwrap();assert_eq!((c.percent,c.last_known),(8,false));
        let miss=weak+Duration::from_secs(1);st.net.battery_scan_started=Some(miss);
        st.net.devices[0].battery=None;st.net.battery_uncacheable_ids.clear();
        st.battery_history.observe_bt(&st.net,miss);assert!(pinned(&st)[0].charge.is_none());
        // Later positive exact evidence starts a new independent measurement.
        st.net.devices[0].battery=Some(43);let measured=miss+Duration::from_millis(100);
        st.net.battery_scan_started=Some(measured);st.battery_history.observe_bt(&st.net,measured);
        let c=pinned(&st)[0].charge.unwrap();assert_eq!((c.percent,c.last_known),(43,false));
        let unknown=measured+Duration::from_millis(100);st.net.battery_scan_started=Some(unknown);
        st.net.devices[0].battery=None;st.net.battery_uncacheable_ids=vec!["container:buds".into()];
        st.battery_history.observe_bt(&st.net,unknown);assert!(pinned(&st)[0].charge.is_none());
    }

    #[test]
    fn os_cached_battery_is_last_known_not_newly_measured_or_retimed(){
        let mut st=state();let t=Instant::now()-Duration::from_secs(3);
        st.cfg.bar.battery_pins=vec![BatteryPin{name:"Buds".into(),id:Some("container:buds".into())}];
        st.net.bluetooth=Some(true);st.net.devices_complete=true;st.net.devices=vec![bt("container:buds",Some(65))];
        st.net.battery_scan_started=Some(t);st.net.battery_os_cached_ids=vec!["container:buds".into()];
        st.battery_history.observe_bt(&st.net,t);
        let c=pinned(&st)[0].charge.unwrap();assert_eq!((c.percent,c.last_known),(65,true));
        let miss=t+Duration::from_secs(1);st.net.battery_scan_started=Some(miss);
        st.net.devices[0].battery=None;st.net.battery_os_cached_ids.clear();
        st.battery_history.observe_bt(&st.net,miss);assert!(pinned(&st)[0].charge.is_none());
        let next=miss+Duration::from_millis(100);st.net.battery_scan_started=Some(next);st.net.devices[0].battery=Some(42);
        st.battery_history.observe_bt(&st.net,next);
        let cache=next+Duration::from_millis(100);st.net.battery_scan_started=Some(cache);
        st.net.devices[0].battery=Some(65);st.net.battery_os_cached_ids=vec!["container:buds".into()];
        st.battery_history.observe_bt(&st.net,cache);
        let c=pinned(&st)[0].charge.unwrap();assert_eq!((c.percent,c.last_known),(42,true));
        // A 5-minute-old live sample hasn't been renewed by a cached OS read.
        assert_eq!(observed_at(&st,rows(&st).1[0],next+Duration::from_secs(300)),None);
    }

    #[test]
    fn estimates_and_unknown_values_are_not_presented_as_exact() {
        let mut d = device("test", None, Some(78));
        d.estimated = true;
        d.charging = Some(true);
        let c = receiver_charge(&d).unwrap();
        assert_eq!(c.text(), "78%");
        assert!(c.estimated);
        assert_eq!(Row::Receiver(&d).status(),tr("Charging"));
        assert!(Row::Receiver(&d).detail().contains(tr("Reported battery level; accuracy may vary")));
        assert!(c.charging);
        d.battery = Some(255);
        assert!(receiver_charge(&d).is_none());
        d.battery = None;
        assert!(receiver_charge(&d).is_none());
        assert_eq!(reading(Some(0), false, false).unwrap().text(), "0%");
    }

    #[test]
    fn two_independent_pins_persist_and_unpin_only_requested_even_missing(){
        let mut st=state();st.net.bluetooth=Some(false);
        st.radio_devices=Some(vec![device("one",None,Some(19)),device("two",None,Some(77))]);
        for id in ["receiver:one","receiver:two"]{
            let (r,_)=rows(&st);let row=*r.iter().find(|r|r.id()==id).unwrap();
            let Some((false,Act::BatteryPin(edit)))=pin_action(&st,row)else{panic!("new pin");};
            st.cfg.bar.battery_pins=apply_edit(&st,&edit,true).unwrap();
        }
        // Exercise the existing core serializer on a private synthetic
        // profile, without making TOML a direct shell dependency.
        let nonce=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir=std::env::temp_dir().join(format!("smooth-battery-pin-fixture-{}-{nonce}",std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path=dir.join("config.toml");
        st.cfg.save(&path).unwrap();
        st.cfg=Config::load(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
        assert_eq!(st.cfg.bar.battery_pins.len(),2);
        assert_eq!(pinned(&st).iter().map(|b|b.charge.unwrap().percent).collect::<Vec<_>>(),vec![19,77]);
        st.radio_devices=Some(vec![device("one",None,Some(19))]);
        let (r,_)=rows(&st);let missing=*r.iter().find(|r|r.id()=="receiver:two").unwrap();
        assert!(matches!(missing,Row::Missing(_)));
        assert!(pinned(&st)[1].charge.is_none());
        let Some((true,Act::BatteryPin(edit)))=pin_action(&st,missing)else{panic!("unpin missing");};
        st.cfg.bar.battery_pins=apply_edit(&st,&edit,true).unwrap();
        assert_eq!(st.cfg.bar.battery_pins.len(),1);
        assert_eq!(pinned(&st)[0].charge.unwrap().percent,19);
        assert!(apply_edit(&st,&edit,true).is_none());
    }

    #[test]
    fn mixed_transport_aliases_and_ambiguous_raw_id_do_not_duplicate_or_guess(){
        let mut st=state();st.net.bluetooth=Some(true);st.net.devices_complete=true;
        st.net.devices=vec![bt("container:one",Some(82)),bt("container:other",Some(96))];
        st.radio_devices=Some(vec![device("one",Some("container:one"),Some(78)),device("two",None,None)]);
        st.cfg.bar.battery_pins=vec![BatteryPin{name:"Wireless mouse".into(),id:Some("container:one".into())},
            BatteryPin{name:"Wireless mouse".into(),id:Some("receiver:one".into())},
            BatteryPin{name:"Wireless mouse".into(),id:Some("container:other".into())}];
        assert_eq!(pinned(&st).len(),2);
        let (r,_)=rows(&st);let chosen=*r.iter().find(|r|r.id()=="receiver:one").unwrap();
        let Some((true,Act::BatteryPin(edit)))=pin_action(&st,chosen)else{panic!("matched alias");};
        assert_eq!(apply_edit(&st,&edit,true).unwrap().len(),1);
        // A later ambiguous receiver cannot inherit the old two-alias unpin.
        st.radio_devices.as_mut().unwrap().push(device("one",Some("container:one"),Some(5)));
        assert!(apply_edit(&st,&edit,true).is_none());
        assert!(pinned(&st).iter().any(|b|b.charge.is_none()));
        let (r,_)=rows(&st);assert!(r.iter().filter(|r|matches!(r,Row::Receiver(_))&&r.id()=="receiver:one").all(|r|pin_action(&st,*r).is_none()));
        st.net.bluetooth=Some(false);st.net.devices.clear();
        let (_,b)=rows(&st);assert!(b.iter().any(|r|matches!(r,Row::Missing(_))&&r.id()=="container:other"));
    }

    #[test]
    fn old_pin_and_saved_unpin_do_not_revive_after_same_scene_or_list_aba(){
        let mut st=state();st.net.bluetooth=Some(false);
        st.radio_devices=Some(vec![device("one",None,Some(19))]);
        let pin=|st:&State|pin_edit(st,rows(st).0[0]).unwrap();
        let old=pin(&st);
        assert!(apply_edit(&st,&old,true).is_some());
        st.retire_battery_edits(); // close/reopen an identical panel
        assert!(apply_edit(&st,&old,true).is_none());
        let fresh=pin(&st);
        st.cfg.bar.battery_pins=apply_edit(&st,&fresh,true).unwrap();
        st.retire_battery_edits();
        let saved=st.cfg.bar.battery_pins[0].clone();
        let old_remove=Edit::saved_unpin(&st,&saved);
        st.cfg.bar.battery_pins=apply_edit(&st,&old_remove,false).unwrap();
        st.retire_battery_edits();
        assert!(apply_edit(&st,&fresh,true).is_none());
        st.cfg.bar.battery_pins=apply_edit(&st,&pin(&st),true).unwrap();
        st.retire_battery_edits();
        assert_eq!(st.cfg.bar.battery_pins,vec![saved.clone()]);
        assert!(apply_edit(&st,&old_remove,false).is_none());
        assert!(apply_edit(&st,&Edit::saved_unpin(&st,&saved),false).is_some());
        // Saturation is fail-closed, not a recycled generation.
        st.battery_edit_generation=u64::MAX;
        assert!(apply_edit(&st,&Edit::saved_unpin(&st,&saved),false).is_none());
    }

    #[test]
    fn many_pins_have_an_overflow_without_limiting_saved_count(){
        assert_eq!(visible_badges(2,180.0,65.0,45.0),2);
        assert_eq!(visible_badges(100,300.0,65.0,45.0),3);
        assert_eq!(visible_badges(100,40.0,65.0,45.0),0);
        assert_eq!(visible_badges(100,8000.0,65.0,45.0),100);
    }

    #[test]
    fn legacy_bluetooth_pin_uses_existing_unique_name_resolution() {
        let mut st = state();
        st.cfg.bar.battery_pins=vec![BatteryPin{name:"Wireless mouse".into(),id:None}];
        st.net.bluetooth = Some(true);
        st.net.devices_complete = true;
        st.net.devices = vec![bt("container:actual", Some(51))];
        st.radio_devices = Some(vec![device("same-name", None, Some(97))]);
        assert_eq!(pinned(&st).into_iter().next().unwrap().charge.unwrap().percent, 51);
        st.net.bluetooth = Some(false);
        assert!(pinned(&st).into_iter().next().unwrap().charge.is_none());
    }
}
