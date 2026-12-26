//! Focus transitions while an app shows a menu for its tray icon.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MenuFocus {
    #[default]
    Waiting,
    App,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Foreground {
    Panel,
    Owner,
    Elsewhere,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    KeepWaiting,
    TrackOwner,
    WaitForExit,
    Clear,
    Close,
    Restore,
}

impl MenuFocus {
    pub fn change(self, foreground: Foreground, settled: bool, owner_alive: bool) -> Action {
        match (self, foreground, settled) {
            (_, Foreground::Owner, _) => Action::TrackOwner,
            (Self::App, Foreground::Panel, _) | (_, Foreground::Panel, true) => Action::Clear,
            (Self::Waiting, _, false) => Action::KeepWaiting,
            (Self::App, Foreground::Elsewhere, false) => Action::WaitForExit,
            (Self::App, Foreground::Elsewhere, true) if !owner_alive => Action::Restore,
            (_, Foreground::Elsewhere, true) => Action::Close,
        }
    }
}


/// Read-only native evidence, never inferred from ordinary app activation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopupSample {
    Idle,
    Exact,
    Other,
    Unavailable,
}

/// GUITHREADINFO may report an ordinary menu, another window or a stale
/// foreground thread. Only the exact callback's active native popup counts.
pub fn popup_sample(popup: bool, any_menu: bool, system_menu: bool, menu_owner: isize,
    expected: isize, foreground_matches: bool) -> PopupSample {
    if !any_menu && !popup && !system_menu && menu_owner == 0 {
        PopupSample::Idle
    } else if popup && !system_menu && expected != 0 && menu_owner == expected && foreground_matches {
        PopupSample::Exact
    } else {
        PopupSample::Other
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopupDecision { Pending, SuppressRaise, Stop }

/// A short observation must start from a known idle native thread. Pending
/// ordinary activation never prevents raising the bar. Once proven, we must
/// re-prove the same menu on every sample; loss cannot re-arm this gesture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PopupWatch { active: bool, stopped: bool }
impl PopupWatch {
    pub fn begin(before: PopupSample) -> Option<Self> {
        (before == PopupSample::Idle).then_some(Self { active: false, stopped: false })
    }
    pub fn observe(&mut self, live_scope: bool, elapsed: std::time::Duration, sample: PopupSample) -> PopupDecision {
        if self.stopped || !live_scope || (!self.active && elapsed >= std::time::Duration::from_secs(1)) {
            self.stopped = true;
            return PopupDecision::Stop;
        }
        match sample {
            PopupSample::Exact => { self.active = true; PopupDecision::SuppressRaise }
            PopupSample::Idle if !self.active => PopupDecision::Pending,
            _ => { self.stopped = true; PopupDecision::Stop },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_current_exact_native_popup_can_suppress_raise() {
        use PopupSample::*;
        assert_eq!(popup_sample(false, false, false, 0, 7, false), Idle);
        assert_eq!(popup_sample(true, true, false, 7, 7, true), Exact);
        for sample in [
            popup_sample(false, true, false, 7, 7, true),
            popup_sample(true, true, true, 7, 7, true),
            popup_sample(true, true, false, 8, 7, true),
            popup_sample(true, true, false, 7, 7, false),
            popup_sample(true, true, false, 0, 0, true),
        ] { assert_eq!(sample, Other); }
    }

    #[test]
    fn popup_watch_never_hides_bar_for_activation_stale_scope_or_preexisting_menu() {
        use PopupDecision::*;
        use PopupSample::*;
        use std::time::Duration;
        for before in [Exact, Other, Unavailable] { assert!(PopupWatch::begin(before).is_none()); }
        let mut watch = PopupWatch::begin(Idle).unwrap();
        assert_eq!(watch.observe(true, Duration::ZERO, Idle), Pending);
        assert_eq!(watch.observe(true, Duration::from_millis(500), Idle), Pending);
        assert_eq!(watch.observe(true, Duration::from_secs(1), Exact), Stop);
        let mut watch = PopupWatch::begin(Idle).unwrap();
        assert_eq!(watch.observe(false, Duration::ZERO, Exact), Stop);
        assert_eq!(watch.observe(true, Duration::ZERO, Other), Stop);
        let mut watch = PopupWatch::begin(Idle).unwrap();
        assert_eq!(watch.observe(true, Duration::from_millis(80), Exact), SuppressRaise);
        assert_eq!(watch.observe(true, Duration::from_secs(2), Exact), SuppressRaise);
        assert_eq!(watch.observe(true, Duration::from_secs(2), Idle), Stop);
        assert_eq!(watch.observe(true, Duration::from_secs(2), Unavailable), Stop);
        assert_eq!(watch.observe(true, Duration::from_secs(2), Exact), Stop);
    }

    #[test]
    fn panel_activation_during_a_second_click_does_not_cancel_the_handoff() {
        assert_eq!(MenuFocus::Waiting.change(Foreground::Panel, false, true), Action::KeepWaiting);
        assert_eq!(MenuFocus::Waiting.change(Foreground::Owner, false, true), Action::TrackOwner);
        assert_eq!(MenuFocus::App.change(Foreground::Panel, false, true), Action::Clear);
    }

    #[test]
    fn exit_returns_to_the_tray_but_switching_away_dismisses_it() {
        assert_eq!(MenuFocus::App.change(Foreground::Elsewhere, false, true), Action::WaitForExit);
        assert_eq!(MenuFocus::App.change(Foreground::Elsewhere, true, false), Action::Restore);
        assert_eq!(MenuFocus::App.change(Foreground::Elsewhere, true, true), Action::Close);
        assert_eq!(MenuFocus::Waiting.change(Foreground::Elsewhere, true, false), Action::Close);
    }
}
