//! Present receiver and Bluetooth batteries without guessing a device's identity or charge.
use crate::state::{Act, State};
use crate::ui::{Ui, g};
use smooth_core::color::Color;
use smooth_core::config::BatteryPin;
use smooth_core::i18n::tr;
use smooth_core::{Rect, rect};
use smooth_platform::net::Bluetooth;
use smooth_platform::radio_battery::{Device, Kind, Source};

pub fn receiver_id(id: &str) -> bool {
    id.starts_with("receiver:")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Charge {
    pub percent: u8,
    pub charging: bool,
    pub estimated: bool,
}

impl Charge {
    pub fn text(self) -> String {
        format!("{}%", self.percent)
    }
}

fn reading(level: Option<u8>, charging: bool, estimated: bool) -> Option<Charge> {
    level.filter(|level| *level <= 100).map(|percent| Charge { percent, charging, estimated })
}

fn receiver_charge(d: &Device) -> Option<Charge> {
    reading(d.battery, d.charging == Some(true), d.estimated)
}

fn bluetooth_charge(d: &Bluetooth) -> Option<Charge> {
    reading(d.battery.filter(|_| d.connected), false, false)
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
        .filter(|r|radios(st).iter().filter(|other|other.id==r.id).count()==1)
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
fn preferred<'a>(bluetooth_on: bool, radio: &'a Device, bluetooth: &'a Bluetooth) -> Row<'a> {
    if bluetooth_on && bluetooth_charge(bluetooth).is_some() && receiver_charge(radio).is_none_or(|r| r.estimated) { Row::Bluetooth(bluetooth) } else { Row::Receiver(radio) }
}

pub fn rows(st: &State) -> (Vec<Row<'_>>, Vec<Row<'_>>) {
    let bluetooth_on = st.net.bluetooth == Some(true);
    let mut receiver = Vec::new();
    let mut bluetooth = Vec::new();
    for d in radios(st) {
        if !other_bluetooth(st, d).is_some_and(|b| !preferred(bluetooth_on, d, b).radio()) {
            receiver.push(Row::Receiver(d));
        }
    }
    if bluetooth_on {
        for d in &st.net.devices {
            let counterpart = other_radio(st, &d.id).filter(|r| other_bluetooth(st, r).is_some_and(|b| std::ptr::eq(b, d)));
            if !counterpart.is_some_and(|r| preferred(true, r, d).radio()) {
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
    pub name: &'a str,
    pub kind: Kind,
    pub radio: bool,
    pub charge: Option<Charge>,
    pub source: Option<Source>,
}

impl Badge<'_> {
    pub fn detail(&self) -> String {
        let provider = if self.source == Some(Source::HeadsetControl) { " · HeadsetControl" } else { "" };
        match self.charge {
            Some(charge) => {
                let mut detail = format!("{}: {}", self.name, charge.text());
                if charge.charging {
                    detail += &format!(" · {}", tr("Charging"));
                }
                if charge.estimated {
                    detail += &format!(" · {}", tr("Reported battery level; accuracy may vary"));
                }
                detail += provider;
                detail
            }
            None => format!("{}: {}{provider}", self.name, tr("Battery level unavailable")),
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

/// Resolve the same old single-device semantics independently for each pin.
fn badge<'a>(st:&'a State,pin:&'a BatteryPin)->Badge<'a>{
    let name=pin.name.as_str();let id=pin.id.as_deref();
    let bluetooth_on=st.net.bluetooth==Some(true);
    if let Some(id)=id.filter(|id|receiver_id(id)){
        return unique_radio(st,id).map_or(Badge{name,kind:Kind::Other,radio:true,charge:None,source:None},|d|{
            let choice=other_bluetooth(st,d).map_or(Row::Receiver(d),|b|preferred(bluetooth_on,d,b));
            Badge{name:&d.name,kind:d.kind,radio:true,charge:choice.charge(),source:choice.source()}
        });
    }
    let bluetooth=st.net.selected_bluetooth(id,name);
    let container=id.or_else(||bluetooth.map(|d|d.id.as_str()));
    if let Some(radio)=container.and_then(|id|linked_radio(st,id)){
        let choice=bluetooth.map_or(Row::Receiver(radio),|d|preferred(bluetooth_on,radio,d));
        return Badge{name:&radio.name,kind:radio.kind,radio:true,charge:choice.charge(),source:choice.source()};
    }
    Badge{name:bluetooth.map_or(name,|d|d.name.as_str()),kind:Kind::Headset,radio:false,
        charge:bluetooth.filter(|_|bluetooth_on).and_then(bluetooth_charge),source:None}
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
pub fn observed_charge(st:&State,row:Row<'_>)->Option<Charge>{unique_row(st,row).then(||row.charge()).flatten()}
pub fn observed_status(st:&State,row:Row<'_>)->&'static str{
    if matches!(row,Row::Missing(_))||unique_row(st,row){row.status()}else{tr("Battery level unavailable")}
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
    let (x, y) = (r.cx(), r.cy());
    icon(ui, rect(x - 10.0, y - 12.0, 20.0, 18.0), kind, if charge.is_some() { ui.c.text } else { ui.c.dim });
    if let Some(charge) = charge {
        ui.p.fill(rect(x - 8.0, y + 8.0, 16.0, 2.0), 1.0, ui.c.track);
        if charge.percent > 0 {
            ui.p.fill(rect(x - 8.0, y + 8.0, 16.0 * charge.percent as f32 / 100.0, 2.0), 1.0, color(ui, charge));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smooth_core::config::Config;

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
