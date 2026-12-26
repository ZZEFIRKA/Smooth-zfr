//! Observe a *native* menu after a successful explicit click on a detached
//! tray group. Pending evidence is non-blocking, and only suppresses the
//! ordinary raise on the exact clicked monitor while it is live.
use super::{App, Tick};
use crate::{acts::At, overlay::Slot, state::What};
use smooth_core::{config::Island, tray_menu::{PopupWatch, PopupDecision}};
use smooth_platform::{tray, wins};
use std::time::Instant;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ClickKey {
    monitor: isize, input: isize, slot: Slot, generation: u64,
    key: String, window: isize, uid: u32, pid: u32, callback: tray::CallbackIdentity,
}

impl ClickKey {
    fn group(&self) -> Option<u16> {
        match self.slot { Slot::Bar(Island::TrayGroup(group)) => Some(group), _ => None }
    }
}

pub(crate) struct BarPopup {
    key: ClickKey,
    pub(crate) owner: tray::PopupOwner,
    watch: PopupWatch,
    started: Instant,
}

impl App {
    /// A double click is the same icon, surface and generation, not an index
    /// that might now point to a different icon.
    pub(crate) fn tray_click_key(&self, idx: usize, at: At) -> Option<ClickKey> {
        let icon = self.st.tray.get(idx)?;
        let key = self.st.tray_keys.get(idx)?;
        let screen = self.screen(at.monitor)?;
        let pid = tray::owner_pid(icon);
        if pid == 0 || self.st.tray_keys.index(key) != Some(idx) { return None; }
        let k = ClickKey { monitor: at.monitor, input: screen.input, slot: at.slot,
            generation: self.st.tray_access_generation, key: key.clone(), window: icon.hwnd, uid: icon.uid, pid,
            callback: icon.callback_identity() };
        if let Some(group) = k.group() {
            if icon.of_windows() || icon.hidden && !self.st.cfg.bar.show_hidden_tray
                || self.st.tray_keys.group_of(&self.st.cfg.bar, key) != Some(group)
                || !screen.side.shows(Island::TrayGroup(group))
                || screen.surface(at.slot).is_none_or(|s| s.what != What::Island(Island::TrayGroup(group))) { return None; }
        }
        Some(k)
    }

    fn popup_scope(&self, key: &ClickKey) -> Option<&tray::Icon> {
        if !self.visible || self.run.hands_off || self.run.trial || self.shown.panel.is_some() || self.shown.menu.is_some()
            || self.st.tray_access_generation != key.generation { return None; }
        let group = key.group()?;
        let screen = self.screen(key.monitor)?;
        if screen.input != key.input || !screen.side.shows(Island::TrayGroup(group))
            || screen.surface(key.slot).is_none_or(|s| s.what != What::Island(Island::TrayGroup(group)))
            || self.st.tray_keys.group_of(&self.st.cfg.bar, &key.key) != Some(group) { return None; }
        let icon = self.st.tray.get(self.st.tray_keys.index(&key.key)?)?;
        (icon.hwnd == key.window && icon.uid == key.uid && tray::owner_pid(icon) == key.pid
            && icon.callback_identity() == key.callback && !icon.of_windows() && (!icon.hidden || self.st.cfg.bar.show_hidden_tray)).then_some(icon)
    }

    pub(crate) fn prepare_bar_popup(&mut self, idx: usize, at: At) -> Option<BarPopup> {
        self.clear_bar_popup();
        let key = self.tray_click_key(idx, at)?;
        if key.pid == std::process::id() || wins::is_shell(key.pid) { return None; }
        let icon = self.popup_scope(&key)?;
        let owner = tray::popup_owner(icon)?;
        let watch = PopupWatch::begin(tray::popup_sample(icon, &owner))?;
        Some(BarPopup { key, owner, watch, started: Instant::now() })
    }

    pub(crate) fn observe_bar_popup(&mut self, proof: Option<BarPopup>, sent: bool) {
        self.bar_popup = if sent { proof } else { None };
        if self.bar_popup.is_some() { self.tray_popup_input(); }
    }

    pub(crate) fn clear_bar_popup(&mut self) {
        self.bar_popup = None;
        self.cancel(Tick::TrayPopup);
    }

    /// Check fresh native state synchronously before every affected raise.
    /// No cached suppression, no lowering, no hiding or foreground requests.
    pub(crate) fn tray_popup_input(&mut self) -> Option<isize> {
        let mut popup = self.bar_popup.take()?;
        let sample = self.popup_scope(&popup.key).map(|i| tray::popup_sample(i, &popup.owner));
        let decision = popup.watch.observe(sample.is_some(), popup.started.elapsed(),
            sample.unwrap_or(smooth_core::tray_menu::PopupSample::Unavailable));
        match decision {
            PopupDecision::Stop => { self.cancel(Tick::TrayPopup); None }
            PopupDecision::Pending => {
                self.bar_popup = Some(popup);
                self.after(Tick::TrayPopup, 50);
                None
            }
            PopupDecision::SuppressRaise => {
                let input = popup.key.input;
                self.bar_popup = Some(popup);
                self.after(Tick::TrayPopup, 200);
                Some(input)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn double_click_cannot_cross_icon_group_monitor_or_generation() {
        let old = ClickKey { monitor: 1, input: 2, slot: Slot::Bar(Island::TrayGroup(3)),
            generation: 4, key: "guid:1".into(), window: 5, uid: 6, pid: 7,
            callback: tray::CallbackIdentity { message: 1234, version: 3 } };
        assert_eq!(old.group(), Some(3));
        assert!(old == old.clone());
        for changed in [
            ClickKey { monitor: 9, ..old.clone() },
            ClickKey { input: 9, ..old.clone() },
            ClickKey { slot: Slot::Bar(Island::TrayGroup(9)), ..old.clone() },
            ClickKey { generation: 9, ..old.clone() },
            ClickKey { key: "guid:2".into(), ..old.clone() },
            ClickKey { window: 9, ..old.clone() },
            ClickKey { uid: 9, ..old.clone() },
            ClickKey { pid: 9, ..old.clone() },
            ClickKey { callback: tray::CallbackIdentity { message: 1234, version: 4 }, ..old.clone() },
            ClickKey { callback: tray::CallbackIdentity { message: 5678, version: 3 }, ..old.clone() },
            ClickKey { slot: Slot::Pop, ..old.clone() },
        ] { assert!(old != changed); }
    }
}
