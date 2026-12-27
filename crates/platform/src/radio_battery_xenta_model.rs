//! Passive Xenta battery input, independent of Win32 for fixture testing.
//! Windows X11 capture: https://github.com/daeoxide/attackshark-battery-windows/blob/main/docs/PROTOCOL.md
//! Model map: https://github.com/vasfvitor/attackshark-x11/blob/main/docs/PROTOCOL.md
use std::time::Duration;

pub(super) fn channel(vid: u16, pid: u16, page: u16, usage: u16, input: u16, output: u16, feature: u16) -> bool {
    vid == 0x1d57 && matches!(pid, 0xfa60 | 0xfa55) &&
        (page, usage, input, output, feature) == (0x0a, 0, 5, 0, 0)
}

/// Accept standard telemetry on identifiable peripheral TLCs even when the USB
/// product string is generic/localized. Don't opt unrelated UPS or laptop
/// power supplies into the portable-device list.
pub(super) fn peripheral(page: u16, usage: u16) -> bool {
    matches!((page, usage), (1, 2 | 4 | 5 | 6) | (0x0b, 5))
}

/// Deduplicate only the generic HID façade on this exact PnP device within the
/// current enumeration. Never transfer an identity using model or friendly name.
pub(super) fn same_usb(a:(u32,u16,&str), b:(u32,u16,&str)) -> bool {
    a.0==b.0 && a.1==b.1 && a.2.eq_ignore_ascii_case(b.2)
}

/// Claim an admitted collection once per scan, even if an enumerator repeats a path.
pub(super) fn take_feature(slots: &mut Vec<&[u16]>, path:&[u16]) -> bool {
    if let Some(i)=slots.iter().position(|p|*p==path) {slots.swap_remove(i);true} else {false}
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Reading { pub model: u8, pub state: u8, pub percent: u8 }

pub(super) fn model_name(model: u8) -> Option<&'static str> {
    match model {
        0x55 => Some("Attack Shark X11"),
        0xe5 => Some("Attack Shark V3 Pro"),
        _ => None,
    }
}

fn battery(pid: u16, packet: &[u8]) -> Option<Reading> {
    let &[3, model, 0x40, state @ 1..=3, percent @ 0..=100] = packet else { return None };
    model_name(model)?;
    // FA60 is shared. Only 55 has been documented on the FA55 wired PID.
    (pid == 0xfa60 || (pid == 0xfa55 && model == 0x55)).then_some(Reading { model, state, percent })
}

/// Never combine reports from separate collection opens or two mouse models.
/// A single 100% is emitted whenever the X11 wakes. Near-simultaneous copies
/// of a queued packet don't constitute an independently timed observation.
#[derive(Default)]
pub(super) struct Burst {
    last: Option<(Reading, Duration)>,
    marker: Option<u8>,
    pub model: Option<u8>,
    pub mixed: bool,
}
impl Burst {
    pub fn feed(&mut self, pid: u16, packet: &[u8], at: Duration) -> Option<Reading> {
        if self.mixed { return None; }
        if let [3, model, ..] = packet {
            if self.marker.replace(*model).is_some_and(|earlier| earlier != *model) {
                self.mixed = true;
                self.model = None;
                return None;
            }
        }
        let Some(next) = battery(pid, packet) else {
            // Interleaved notifications/ACKs from the same model aren't battery
            // observations. An invalid battery packet, however, breaks the pair.
            if matches!(packet, [3, _, 0x40, ..]) { self.last = None; }
            return None;
        };
        self.model = Some(next.model);
        let prior = self.last.replace((next, at))?;
        let delta = at.checked_sub(prior.1)?;
        (prior.0 == next && (Duration::from_millis(750)..=Duration::from_millis(3500)).contains(&delta)).then_some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn t(ms: u64) -> Duration { Duration::from_millis(ms) }
    const PID:u16=0xfa60;
    #[test] fn exact_input_collection_only() {
        assert!(channel(0x1d57,PID,0xa,0,5,0,0)); assert!(channel(0x1d57,0xfa55,0xa,0,5,0,0));
        for (v,p,page,u,i,o,f) in [(0x3554,PID,0xa,0,5,0,0),(0x1d57,0xfa65,0xa,0,5,0,0),
            (0x1d57,PID,1,2,8,0,0),(0x1d57,PID,1,6,9,2,0),(0x1d57,PID,0xc,1,3,0,0),
            (0x1d57,PID,0xb,0,0,0,134),(0x1d57,PID,0xa,0,8,0,0),(0x1d57,PID,0xa,0,5,0,1)] {
            assert!(!channel(v,p,page,u,i,o,f));
        }
    }
    #[test] fn reject_single_reconnect_full_then_confirm_real_heartbeat() {
        let mut b=Burst::default();
        for (ms, packet, expect) in [(0,[3,0x55,0x40,1,100],None),
            (2000,[3,0x55,0x40,1,84],None), (2350,[3,0x55,0x50,0,0],None),
            (4000,[3,0x55,0x40,1,84],Some(84))] {
            assert_eq!(b.feed(PID,&packet,t(ms)).map(|r|r.percent),expect);
        }
        assert_eq!(b.model,Some(0x55)); assert!(!b.mixed);
    }
    #[test] fn invalid_or_cross_model_never_confirms_or_lends_last_device() {
        let mut b=Burst::default(); let r=[3,0x55,0x40,1,0];
        assert_eq!(b.feed(PID,&r,t(0)),None);
        assert_eq!(b.feed(PID,&[3,0x55,0x40,1,255],t(2000)),None);
        assert_eq!(b.feed(PID,&r,t(4000)),None);
        assert_eq!(b.feed(PID,&r,t(6000)).unwrap().percent,0);
        assert_eq!(b.feed(PID,&[3,0xe5,0x40,1,0],t(8000)),None);
        assert!(b.mixed); assert_eq!(b.model,None);
        assert_eq!(b.feed(PID,&r,t(10000)),None);
        assert!(battery(0xfa55,&[3,0xe5,0x40,1,80]).is_none());
    }
    #[test] fn stale_queue_rapid_or_widely_spaced_pairs_do_not_confirm() {
        let mut b=Burst::default(); let packet=[3,0x55,0x40,2,85];
        for ms in [0,5,10,5010] { assert!(b.feed(PID,&packet,t(ms)).is_none()); }
        let r=b.feed(PID,&packet,t(7010)).unwrap();
        assert_eq!((r.state,r.percent),(2,85)); // external power does not mean full or charging
        for invalid in [&[3,0x55,0x40,1][..], &[3,0x55,0x40,1,100,0], &[3,0x55,0x40,4,50],
            &[3,0xaa,0x40,1,50], &[3,0x55,0x50,1,50], &[3,0x55,0x40,1,101]] {
            assert!(battery(PID,invalid).is_none());
        }
    }
    #[test] fn captured_windows_receiver_and_cable_percentages() {
        // daeoxide/attackshark-battery-windows docs/captures/2026-10-14_2335_assistente.csv,
        // rows 195-197: one reconnect 100%, then two 97% packets. Cable separately reports
        // 85% while on external power; external power is not necessarily charging.
        let mut b=Burst::default();
        for (ms,pct,expected) in [(0,0x64,None),(2000,0x61,None),(3990,0x61,Some(97))] {
            assert_eq!(b.feed(0xfa60,&[3,0x55,0x40,1,pct],t(ms)).map(|r|r.percent),expected);
        }
        let mut cable=Burst::default();
        let data=[3,0x55,0x40,2,0x55];
        assert_eq!(cable.feed(0xfa55,&data,t(0)),None);
        assert_eq!(cable.feed(0xfa55,&data,t(2014)),Some(Reading{model:0x55,state:2,percent:85}));
        // Different model occupies the shared FA60 receiver: don't even attach the
        // later matching 55 heartbeat to that sample's identity.
        let mut swapped=Burst::default();
        assert_eq!(swapped.feed(PID,&[3,0xaa,0x40,1,80],t(0)),None);
        assert_eq!(swapped.feed(PID,&[3,0x55,0x40,1,80],t(2030)),None);
        assert!(swapped.mixed && swapped.model.is_none());
    }
    #[test] fn generic_is_suppressed_only_for_this_usb_and_feature_slot_is_spent_once() {
        let a=(17,0xfa60,"container:A");
        assert!(same_usb(a,(17,0xfa60,"CONTAINER:a")));
        for b in [(18,0xfa60,"container:A"),(17,0xfa55,"container:A"),(17,0xfa60,"container:B")] {
            assert!(!same_usb(a,b));
        }
        let mut slots:Vec<&[u16]>=vec![&[1],&[2]];
        assert!(!take_feature(&mut slots,&[3]));
        assert!(take_feature(&mut slots,&[1]));
        assert!(!take_feature(&mut slots,&[1]));
        assert!(take_feature(&mut slots,&[2]));assert!(slots.is_empty());
    }
    #[test] fn standard_usage_peripherals_not_unrelated_power_devices() {
        for u in [2,4,5,6] {assert!(peripheral(1,u));}
        assert!(peripheral(0xb,5)); assert!(!peripheral(0x84,4)); assert!(!peripheral(0x85,0x10));
    }
}
