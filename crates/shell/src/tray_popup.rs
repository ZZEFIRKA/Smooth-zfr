//! Observe a *native* menu after a successful explicit click on a visible
//! native tray group item or legacy WirelessBattery headset badge. Pending
//! evidence is non-blocking; only a proven popup can suppress the ordinary
//! raise on the exact clicked monitor.
use super::{App, Tick};
use crate::{acts::At, overlay::{Overlay, Slot}, state::{Act, Quick, State, What}, views::bar::{self, BarTraySource}};
use smooth_core::{config::Island, tray_menu::{PopupWatch, PopupDecision}};
use smooth_platform::{tray, wins};
use std::time::Instant;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ClickKey {
    monitor: isize, input: isize, slot: Slot, generation: u64,
    key: String, window: isize, uid: u32, pid: u32, callback: tray::CallbackIdentity,
    bar_source: Option<BarTraySource>,
    headset_path: Option<String>,
}

impl ClickKey {
    pub(crate) fn headset_target(&self) -> Option<(u32, &str)> {
        self.headset_path.as_deref().map(|path| (self.pid, path))
    }
}

/// A real inline Quick tray is a panel, even if it occupies the Status
/// island's slot. Neither its left nor right click is a resting-bar gesture.
fn inline_quick_surface(slot: Slot, what: &What, matching_panel: bool, floating: bool) -> bool {
    slot == Slot::Bar(Island::Status) && *what == What::Quick(Quick::Tray) && matching_panel && !floating
}

/// At dispatch, require the exact rendered rectangle returned by the input
/// or accessibility path. After dispatch, a re-layout may move the same
/// live control, but a replaced surface/command/marker cannot keep the lease.
fn rendered_bar_source(st: &State, screen: &Overlay, slot: Slot, idx: usize, from: Option<smooth_core::Rect>) -> Option<BarTraySource> {
    let Slot::Bar(island) = slot else { return None; };
    let surface = screen.surface(slot)?;
    if !screen.side.shows(island) || surface.what != What::Island(island) { return None; }
    surface.page.order().into_iter().find_map(|place| {
        let (spot, r) = screen.spot(slot, place)?;
        if from.is_some_and(|expected| expected != r) || !matches!(spot.act, Act::Tray(n) if n == idx) {
            return None;
        }
        bar::tray_source(st, island, idx, spot.drag.as_deref())
    })
}

pub(crate) struct BarPopup {
    key: ClickKey,
    pub(crate) owner: tray::PopupOwner,
    watch: PopupWatch,
    started: Instant,
}

impl App {
    pub(crate) fn inline_quick_tray(&self, idx: usize, at: At) -> bool {
        let Some(screen) = self.screen(at.monitor) else { return false; };
        let Some(surface) = screen.surface(at.slot) else { return false; };
        let matching_panel = self.shown.panel.as_ref().is_some_and(|p|
            p.monitor == at.monitor && p.what == What::Quick(Quick::Tray));
        if !screen.side.shows(Island::Status) || !inline_quick_surface(at.slot, &surface.what, matching_panel, self.st.cfg.bar.floating_panels) {
            return false;
        }
        surface.page.order().into_iter().any(|place| {
            screen.spot(at.slot, place).is_some_and(|(spot, r)|
                r == at.from && matches!(spot.act, Act::Tray(n) if n == idx)
                    && matches!(spot.alt, Act::TrayMenu(n) if n == idx))
        })
    }

    /// The exact real inline Quick tray follows the ordinary tray route,
    /// including icons whose stable pin key cannot be established. Other bar
    /// actions are valid only with an exact resting-bar click key.
    pub(crate) fn tray_dispatch_allowed(&self, idx: usize, at: At, key: Option<&ClickKey>) -> bool {
        !matches!(at.slot, Slot::Bar(_)) || key.is_some() || self.inline_quick_tray(idx, at)
    }

    /// A double click is the same icon, surface and generation, not an index
    /// that might now point to a different icon.
    pub(crate) fn tray_click_key(&self, idx: usize, at: At) -> Option<ClickKey> {
        let icon = self.st.tray.get(idx)?;
        let key = self.st.tray_keys.get(idx)?;
        let screen = self.screen(at.monitor)?;
        let pid = tray::owner_pid(icon);
        if pid == 0 || self.st.tray_keys.index(key) != Some(idx) { return None; }
        let bar_source = if matches!(at.slot, Slot::Bar(_)) && !self.inline_quick_tray(idx, at) {
            Some(rendered_bar_source(&self.st, screen, at.slot, idx, Some(at.from))?)
        } else { None };
        let headset_path = if matches!(bar_source, Some(BarTraySource::Headset(_))) {
            let path = self.st.tray_paths.get(idx)?;
            if !tray::wireless_callback_matches(icon, pid, path) { return None; }
            Some(path.clone())
        } else { None };
        Some(ClickKey { monitor: at.monitor, input: screen.input, slot: at.slot,
            generation: self.st.tray_access_generation, key: key.clone(), window: icon.hwnd, uid: icon.uid, pid,
            callback: icon.callback_identity(), bar_source, headset_path })
    }

    fn popup_scope(&self, key: &ClickKey) -> Option<&tray::Icon> {
        if !self.visible || self.run.hands_off || self.run.trial || self.shown.panel.is_some() || self.shown.menu.is_some()
            || self.st.tray_access_generation != key.generation { return None; }
        let expected = key.bar_source?;
        let screen = self.screen(key.monitor)?;
        let idx = self.st.tray_keys.index(&key.key)?;
        if screen.input != key.input || rendered_bar_source(&self.st, screen, key.slot, idx, None) != Some(expected) { return None; }
        let icon = self.st.tray.get(idx)?;
        if let BarTraySource::Headset(_) = expected {
            let (pid, path) = key.headset_target()?;
            if self.st.tray_paths.get(idx).is_none_or(|current| !current.eq_ignore_ascii_case(path))
                || !tray::wireless_callback_matches(icon, pid, path) { return None; }
        }
        (icon.hwnd == key.window && icon.uid == key.uid && tray::owner_pid(icon) == key.pid
            && icon.callback_identity() == key.callback).then_some(icon)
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
    fn inline_quick_tray_is_not_the_resting_status_bar() {
        let slot = Slot::Bar(Island::Status);
        let tray = What::Quick(Quick::Tray);
        assert!(inline_quick_surface(slot, &tray, true, false));
        assert!(!inline_quick_surface(slot, &tray, false, false));
        assert!(!inline_quick_surface(slot, &tray, true, true));
        assert!(!inline_quick_surface(slot, &What::Island(Island::Status), true, false));
        assert!(!inline_quick_surface(slot, &What::Quick(Quick::Main), true, false));
        assert!(!inline_quick_surface(Slot::Bar(Island::TrayGroup(3)), &tray, true, false));
        assert!(!inline_quick_surface(Slot::Pop, &tray, true, false));
    }
    #[test]
    fn double_click_cannot_cross_icon_group_monitor_or_generation() {
        let old = ClickKey { monitor: 1, input: 2, slot: Slot::Bar(Island::TrayGroup(3)),
            generation: 4, key: "guid:1".into(), window: 5, uid: 6, pid: 7,
            callback: tray::CallbackIdentity { message: 1234, version: 3 },
            bar_source: Some(BarTraySource::NativeGroup(3)), headset_path: None };
        assert_eq!(old.bar_source, Some(BarTraySource::NativeGroup(3)));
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
            ClickKey { bar_source: Some(BarTraySource::Headset(Island::TrayGroup(3))), ..old.clone() },
            ClickKey { bar_source: Some(BarTraySource::Headset(Island::Status)), ..old.clone() },
            ClickKey { bar_source: None, slot: Slot::Pop, ..old.clone() },
            ClickKey { headset_path: Some(r"C:\Other\WirelessBattery.exe".into()), ..old.clone() },
        ] { assert!(old != changed); }
    }
}
