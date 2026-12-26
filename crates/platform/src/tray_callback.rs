//! Native-free identity, wire format and delivery result for one observed tray
//! callback registration. A queued notification is not proof the app opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Wire {
    pub window: isize,
    pub uid: u32,
    pub guid: u128,
    pub callback: u32,
    pub version: u32,
}
impl Wire {
    pub fn valid(self) -> bool {
        // Application-defined (WM_USER..=0xffff), not arbitrary system messages
        // or pseudo-window/broadcast handles. Keep legacy versions 0..3.
        !matches!(self.window, 0 | -1 | -2 | -3 | 1 | 0xffff)
            && (0x400..=0xffff).contains(&self.callback)
            && self.version <= 4 && (self.version < 4 || self.uid <= u16::MAX as u32)
    }
    pub fn payload(self, msg: u32, x: i32, y: i32) -> Option<(usize, isize)> {
        if !self.valid() || msg > u16::MAX as u32 { return None; }
        if self.version < 4 { return Some((self.uid as usize, msg as isize)); }
        let x = i16::try_from(x).ok()? as u16 as usize;
        let y = i16::try_from(y).ok()? as u16 as usize;
        Some(((y << 16) | x, ((self.uid << 16) | msg) as isize))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct NativeOwner {
    pub pid: u32,
    pub thread: u32,
    pub process_created: u64,
    pub thread_created: u64,
}
impl NativeOwner {
    fn valid(self) -> bool {
        self.pid != 0 && self.thread != 0 && self.process_created != 0 && self.thread_created != 0
    }
}
/// Exact received notification registration and its observed live owner.
/// Fields are not a public capability to invent a foreign message target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PopupOwner {
    pub(super) wire: Wire,
    pub(super) native: NativeOwner,
    serial: u64,
}
impl PopupOwner {
    pub fn pid(&self) -> u32 { self.native.pid }
    pub fn process_created(&self) -> u64 { self.native.process_created }
    pub fn registration_id(&self) -> u64 { self.serial }
}
/// A new ADD, new owner, wire-format change or registration recovery needs a
/// fresh serial. A tooltip/artwork update cannot take ownership of an old HWND.
pub(super) fn observe(previous: Option<PopupOwner>, wire: Wire, native: Option<NativeOwner>,
    explicit: bool, reset: bool, next: impl FnOnce() -> Option<u64>) -> Option<PopupOwner> {
    let native = native.filter(|n| n.valid())?;
    if !wire.valid() { return None; }
    let same_owner = previous.is_some_and(|p| p.native == native && p.wire.window == wire.window
        && p.wire.uid == wire.uid && p.wire.guid == wire.guid);
    if !reset && same_owner && previous.is_some_and(|p| p.wire == wire) { return previous; }
    if !explicit && (reset || !same_owner) { return None; }
    let serial = next().filter(|n| *n != 0)?;
    Some(PopupOwner { wire, native, serial })
}

/// GUID and version do not disambiguate a reused native HWND+callback+UID.
/// In particular, versions 0..3 have the identical legacy mouse payload.
pub(super) fn unique_current(live: &[PopupOwner], owner: PopupOwner) -> bool {
    let mut matching = live.iter().filter(|p| p.wire.window == owner.wire.window
        && p.wire.uid == owner.wire.uid && p.wire.callback == owner.wire.callback);
    matching.next() == Some(&owner) && matching.next().is_none()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure { Stale, AccessDenied, Failed }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    Stale,
    Invalid,
    AccessDenied,
    Failed,
    Partial { accepted: u8, reason: Failure },
    Queued,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForegroundGrant { NotAttempted, Granted, Failed }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClickOutcome {
    pub delivery: Delivery,
    pub foreground: ForegroundGrant,
}
impl ClickOutcome {
    pub fn queued(self) -> bool { self.delivery == Delivery::Queued }
    pub fn foreground_granted(self) -> bool { self.foreground == ForegroundGrant::Granted }
    pub fn denied_without_delivery(self) -> bool { self.delivery == Delivery::AccessDenied }
}
pub(super) fn deliver(msgs: &[u32], mut send: impl FnMut(u32) -> Result<(), Failure>) -> Delivery {
    if msgs.is_empty() || msgs.len() > u8::MAX as usize { return Delivery::Invalid; }
    for (accepted, &msg) in msgs.iter().enumerate() {
        if let Err(reason) = send(msg) {
            return if accepted == 0 { match reason {
                Failure::Stale => Delivery::Stale,
                Failure::AccessDenied => Delivery::AccessDenied,
                Failure::Failed => Delivery::Failed,
            }} else { Delivery::Partial { accepted: accepted as u8, reason } };
        }
    }
    Delivery::Queued
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wire() -> Wire { Wire { window: 1337, uid: 7, guid: 9, callback: 0x500, version: 3 } }
    fn owner() -> NativeOwner { NativeOwner { pid: 11, thread: 12, process_created: 13, thread_created: 14 } }
    fn first() -> PopupOwner { observe(None, wire(), Some(owner()), true, true, || Some(1)).unwrap() }
    #[test]
    fn exact_legacy_and_v4_payloads() {
        assert_eq!(wire().payload(0x202, i32::MIN, i32::MAX), Some((7, 0x202)));
        let v4 = Wire { version: 4, ..wire() };
        assert_eq!(v4.payload(0x202, -20, 400), Some((0x0190_ffec, 0x0007_0202)));
        assert_eq!(v4.payload(0x202, -32769, 0), None);
        assert_eq!(v4.payload(0x202, 0, 32768), None);
        assert_eq!(Wire { uid: 65536, ..v4 }.payload(0x202, 0, 0), None);
        assert_eq!(Wire { uid: u32::MAX, ..wire() }.payload(0x202, 0, 0), Some((u32::MAX as usize, 0x202)));
    }
    #[test]
    fn malformed_callback_and_pseudo_hwnds_are_not_messages() {
        for callback in [0, 0x399, 0x10000, u32::MAX] {
            assert!(!Wire { callback, ..wire() }.valid());
        }
        for window in [0, 1, -1, -2, -3, 0xffff] {
            assert!(!Wire { window, ..wire() }.valid());
        }
        assert!(!Wire { version: 5, ..wire() }.valid());
    }
    #[test]
    fn benign_update_retains_serial_but_version_callback_and_new_add_retire_it() {
        let old = first();
        assert_eq!(observe(Some(old), wire(), Some(owner()), false, false, || panic!()), Some(old));
        for w in [Wire { version: 4, ..wire() }, Wire { callback: 0x501, ..wire() }] {
            let new = observe(Some(old), w, Some(owner()), false, false, || Some(2)).unwrap();
            assert_ne!(new, old);
        }
        assert_ne!(observe(Some(old), wire(), Some(owner()), true, true, || Some(3)), Some(old));
        assert_eq!(observe(Some(old), wire(), Some(owner()), false, true, || Some(4)), None);
    }
    #[test]
    fn recycled_window_or_owner_cannot_be_inherited_by_tooltip_update() {
        let old = first();
        for n in [
            NativeOwner { pid: 21, ..owner() }, NativeOwner { thread: 22, ..owner() },
            NativeOwner { process_created: 23, ..owner() }, NativeOwner { thread_created: 24, ..owner() },
        ] {
            assert_eq!(observe(Some(old), wire(), Some(n), false, false, || Some(2)), None);
            assert_ne!(observe(Some(old), wire(), Some(n), true, false, || Some(2)), Some(old));
        }
        assert_eq!(observe(Some(old), Wire { window: 1338, ..wire() }, Some(owner()), false, false, || Some(2)), None);
        assert_eq!(observe(Some(old), wire(), None, true, true, || Some(2)), None);
        assert_eq!(observe(None, wire(), Some(owner()), true, false, || None), None);
    }
    #[test]
    fn different_guids_or_versions_do_not_disambiguate_the_same_callback_uid() {
        let a = first();
        assert!(unique_current(&[a], a));
        for version in [0, 3, 4] {
            let b = observe(None, Wire { guid: 27, version, ..wire() }, Some(owner()), true, true, || Some(2)).unwrap();
            assert!(!unique_current(&[a, b], a));
            assert!(!unique_current(&[a, b], b));
            assert!(!unique_current(&[b], a));
        }
        let other_uid = observe(None, Wire { uid: 8, ..wire() }, Some(owner()), true, true, || Some(3)).unwrap();
        assert!(unique_current(&[a, other_uid], a));
        assert!(unique_current(&[a, other_uid], other_uid));
    }
    #[test]
    fn stop_first_failure_never_replay_and_zero_denial_is_distinct() {
        let msgs = [1, 2, 3, 4];
        let mut sent = vec![];
        assert_eq!(deliver(&msgs, |m| {
            sent.push(m);
            if m == 2 { Err(Failure::AccessDenied) } else { Ok(()) }
        }), Delivery::Partial { accepted: 1, reason: Failure::AccessDenied });
        assert_eq!(sent, [1, 2]);
        assert_eq!(deliver(&msgs, |_| Err(Failure::AccessDenied)), Delivery::AccessDenied);
        assert_eq!(deliver(&msgs, |_| Err(Failure::Failed)), Delivery::Failed);
        assert_eq!(deliver(&msgs, |_| Err(Failure::Stale)), Delivery::Stale);
        assert_eq!(deliver(&msgs, |_| Ok(())), Delivery::Queued);
    }
    #[test]
    fn enqueue_and_foreground_permission_are_independent() {
        let queued = ClickOutcome { delivery: Delivery::Queued, foreground: ForegroundGrant::Failed };
        assert!(queued.queued());
        assert!(!queued.foreground_granted());
        assert!(!queued.denied_without_delivery());
        let denied = ClickOutcome { delivery: Delivery::AccessDenied, foreground: ForegroundGrant::Granted };
        assert!(denied.denied_without_delivery());
        assert!(!denied.queued());
        assert!(!ClickOutcome { delivery: Delivery::Partial { accepted: 1, reason: Failure::AccessDenied },
            foreground: ForegroundGrant::Granted }.denied_without_delivery());
    }
}
