//! Present receiver and Bluetooth batteries without guessing a device's identity or charge.
use crate::state::{Act, State};
use crate::ui::{Ui, g};
use smooth_core::color::Color;
use smooth_core::i18n::tr;
use smooth_core::{Rect, rect};
use smooth_platform::net::Bluetooth;
use smooth_platform::radio_battery::{Device, Kind, Source};
use std::rc::Rc;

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
        format!("{}{}%", if self.estimated { "≈" } else { "" }, self.percent)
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
    MissingReceiver { id: &'a str, name: &'a str },
}

impl<'a> Row<'a> {
    pub fn id(self) -> &'a str {
        match self {
            Self::Receiver(d) => &d.id,
            Self::Bluetooth(d) => &d.id,
            Self::MissingReceiver { id, .. } => id,
        }
    }

    pub fn name(self) -> &'a str {
        match self {
            Self::Receiver(d) => &d.name,
            Self::Bluetooth(d) => &d.name,
            Self::MissingReceiver { name, .. } => name,
        }
    }

    pub fn kind(self) -> Kind {
        match self {
            Self::Receiver(d) => d.kind,
            Self::Bluetooth(_) => Kind::Headset, // preserve the existing Bluetooth bar symbol
            Self::MissingReceiver { .. } => Kind::Other,
        }
    }

    pub fn charge(self) -> Option<Charge> {
        match self {
            Self::Receiver(d) => receiver_charge(d),
            Self::Bluetooth(d) => bluetooth_charge(d),
            Self::MissingReceiver { .. } => None,
        }
    }

    pub fn radio(self) -> bool {
        !matches!(self, Self::Bluetooth(_))
    }

    pub fn status(self) -> &'static str {
        match self {
            Self::Receiver(d) if d.charging == Some(true) => tr("Charging"),
            Self::Receiver(d) if receiver_charge(d).is_none() => tr("Battery level unavailable"),
            Self::Receiver(d) if d.estimated => tr("Estimate"),
            Self::Receiver(d) if d.source == Source::HeadsetControl => "HeadsetControl",
            Self::Receiver(_) => tr("USB"),
            Self::MissingReceiver { .. } => tr("Device unavailable"),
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
            let status = if self.charge().is_some_and(|c| c.estimated && !c.charging) { tr("Estimated battery level") } else { self.status() };
            return format!("{}: {value} · {status}{provider}", self.name());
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
    if let (Some(id), Some(name)) = (&st.cfg.bar.headset_battery_id, &st.cfg.bar.headset_battery) {
        if receiver_id(id) && !radios(st).iter().any(|d| &d.id == id) {
            receiver.push(Row::MissingReceiver { id, name });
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
                    detail += &format!(" · {}", tr("Estimated battery level"));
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
    st.cfg.bar.headset_battery.is_some() && st.cfg.bar.headset_battery_id.as_deref().is_some_and(|id| receiver_id(id) || linked_radio(st, id).is_some())
}

pub fn pinned(st: &State) -> Option<Badge<'_>> {
    let name = st.cfg.bar.headset_battery.as_deref()?;
    let id = st.cfg.bar.headset_battery_id.as_deref();
    let bluetooth_on = st.net.bluetooth == Some(true);
    if let Some(id) = id.filter(|id| receiver_id(id)) {
        let found = only(radios(st).iter().filter(|d| d.id == id));
        return Some(found.map_or(Badge { name, kind: Kind::Other, radio: true, charge: None, source: None }, |d| {
            let choice = other_bluetooth(st, d).map_or(Row::Receiver(d), |b| preferred(bluetooth_on, d, b));
            Badge { name: &d.name, kind: d.kind, radio: true, charge: choice.charge(), source: choice.source() }
        }));
    }
    let bluetooth = st.net.selected_bluetooth(id, name);
    let container = id.or_else(|| bluetooth.map(|d| d.id.as_str()));
    if let Some(radio) = container.and_then(|id| linked_radio(st, id)) {
        let choice = bluetooth.map_or(Row::Receiver(radio), |d| preferred(bluetooth_on, radio, d));
        return Some(Badge { name: &radio.name, kind: radio.kind, radio: true, charge: choice.charge(), source: choice.source() });
    }
    Some(Badge { name: bluetooth.map_or(name, |d| d.name.as_str()), kind: Kind::Headset, radio: false, charge: bluetooth.filter(|_| bluetooth_on).and_then(bluetooth_charge), source: None })
}

pub fn row_pinned(st: &State, row: Row<'_>) -> bool {
    let Some(name) = &st.cfg.bar.headset_battery else { return false };
    let id = st.cfg.bar.headset_battery_id.as_deref();
    let chosen = id.or_else(|| st.net.selected_bluetooth(None, name).map(|d| d.id.as_str()));
    let Some(chosen) = chosen else { return false };
    if chosen == row.id() {
        return true;
    }
    match row {
        Row::Receiver(d) => linked_radio(st, chosen).is_some_and(|r| r.id == d.id),
        Row::Bluetooth(d) => other_radio(st, &d.id).filter(|r| other_bluetooth(st, r).is_some_and(|b| std::ptr::eq(b, d))).is_some_and(|r| r.id == chosen),
        Row::MissingReceiver { .. } => false,
    }
}

pub fn pin_action(st: &State, row: Row<'_>) -> (bool, Act) {
    let selected = row_pinned(st, row);
    let name = row.name().to_owned();
    let id = row.id().to_owned();
    (
        selected,
        Act::Set(Rc::new(move |cfg| {
            cfg.bar.headset_battery = if selected { None } else { Some(name.clone()) };
            cfg.bar.headset_battery_id = if selected { None } else { Some(id.clone()) };
        })),
    )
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
        State::new(Config::default(), smooth_platform::util::system_look())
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
        st.cfg.bar.headset_battery = Some("Wireless mouse".into());
        st.cfg.bar.headset_battery_id = Some("receiver:one".into());
        st.radio_devices = Some(vec![device("one", None, Some(62))]);
        let (receiver, bluetooth) = rows(&st);
        assert_eq!(receiver.len(), 1);
        assert!(bluetooth.is_empty());
        assert!(row_pinned(&st, receiver[0]));
        assert_eq!(pinned(&st).unwrap().charge.unwrap().percent, 62);
        st.radio_devices = Some(vec![]);
        let (receiver, _) = rows(&st);
        assert!(matches!(receiver.as_slice(), [Row::MissingReceiver { .. }]));
        assert!(pinned(&st).unwrap().charge.is_none());
        st.net.bluetooth = Some(true);
        st.net.devices = vec![bt("container:unrelated", Some(95))];
        assert!(pinned(&st).unwrap().charge.is_none(), "a product name must not transfer a charge");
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
        st.cfg.bar.headset_battery = Some("Wireless mouse".into());
        st.cfg.bar.headset_battery_id = Some("container:ONE".into());
        let (r, b) = rows(&st);
        assert_eq!((r.len(), b.len()), (1, 0));
        assert!(track_pinned_receiver(&st), "a verified dual-mode pin keeps receiving USB refreshes after closing the sheet");
        assert_eq!(pinned(&st).unwrap().charge.unwrap().percent, 35);
        assert!(row_pinned(&st, r[0]));
        st.net.bluetooth = Some(false);
        st.net.devices.clear();
        let (r, _) = rows(&st);
        assert!(row_pinned(&st, r[0]), "a saved exact Bluetooth container can still identify a receiver");
        assert_eq!(pinned(&st).unwrap().charge.unwrap().percent, 35);
        st.net.bluetooth = Some(true);
        st.net.devices = vec![bt("container:ONE", Some(81))];
        st.radio_devices.as_mut().unwrap()[0].estimated = true;
        let (r, b) = rows(&st);
        assert_eq!((r.len(), b.len()), (0, 1));
        assert_eq!(pinned(&st).unwrap().charge.unwrap().percent, 81);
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
        st.cfg.bar.headset_battery = Some(h.name.clone());
        st.cfg.bar.headset_battery_id = Some(h.id.clone());
        st.radio_devices = Some(vec![h, device("native", None, Some(44))]);
        let (receiver, _) = rows(&st);
        assert!(receiver[0].detail().contains("HeadsetControl"));
        assert_eq!(pinned(&st).unwrap().source, Some(Source::HeadsetControl));
        assert!(pinned(&st).unwrap().detail().contains("HeadsetControl"));
        crate::headsetcontrol::strip_adapter_rows(st.radio_devices.as_mut().unwrap());
        assert!(pinned(&st).unwrap().charge.is_none());
        assert_eq!(st.radio_devices.as_ref().unwrap().len(), 1);
        assert!(rows(&st).0.iter().any(|r| matches!(r, Row::MissingReceiver { .. })));
    }

    #[test]
    fn estimates_and_unknown_values_are_not_presented_as_exact() {
        let mut d = device("test", None, Some(78));
        d.estimated = true;
        d.charging = Some(true);
        let c = receiver_charge(&d).unwrap();
        assert_eq!(c.text(), "≈78%");
        assert!(c.charging);
        d.battery = Some(255);
        assert!(receiver_charge(&d).is_none());
        d.battery = None;
        assert!(receiver_charge(&d).is_none());
        assert_eq!(reading(Some(0), false, false).unwrap().text(), "0%");
    }

    #[test]
    fn button_saves_exact_receiver_id_and_unpins_even_when_the_receiver_is_gone() {
        let mut st = state();
        st.net.bluetooth = Some(false);
        st.radio_devices = Some(vec![device("one", None, Some(19)), device("two", None, Some(77))]);
        let (rows, _) = rows(&st);
        let (selected, Act::Set(pin)) = pin_action(&st, rows[1]) else { panic!("pin button must set config") };
        assert!(!selected);
        pin(&mut st.cfg);
        let scratch = std::env::temp_dir().join(format!("smooth-battery-pin-{}", std::process::id()));
        std::fs::create_dir(&scratch).unwrap();
        let config = scratch.join("config.toml");
        st.cfg.save(&config).unwrap();
        st.cfg = Config::load(&config).unwrap();
        std::fs::remove_file(config).unwrap();
        std::fs::remove_dir(scratch).unwrap();
        assert_eq!(st.cfg.bar.headset_battery_id.as_deref(), Some("receiver:two"));
        assert_eq!(pinned(&st).unwrap().charge.unwrap().percent, 77);
        st.radio_devices = Some(vec![device("one", None, Some(19))]);
        let (rows, _) = super::rows(&st);
        assert!(pinned(&st).unwrap().charge.is_none());
        let (selected, Act::Set(unpin)) = pin_action(&st, rows[1]) else { panic!("unpin button must set config") };
        assert!(selected);
        unpin(&mut st.cfg);
        assert!(pinned(&st).is_none());
    }

    #[test]
    fn legacy_bluetooth_pin_uses_existing_unique_name_resolution() {
        let mut st = state();
        st.cfg.bar.headset_battery = Some("Wireless mouse".into());
        st.net.bluetooth = Some(true);
        st.net.devices_complete = true;
        st.net.devices = vec![bt("container:actual", Some(51))];
        st.radio_devices = Some(vec![device("same-name", None, Some(97))]);
        assert_eq!(pinned(&st).unwrap().charge.unwrap().percent, 51);
        st.net.bluetooth = Some(false);
        assert!(pinned(&st).unwrap().charge.is_none());
    }
}
