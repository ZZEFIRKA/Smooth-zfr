//! The current policy for discrete hook events. The hook and elevated broker
//! enqueue asynchronously; the policy must be checked again at UI dispatch.
use smooth_core::config::Config;
use smooth_platform::{elevated_input::Policy, keys::Key};

#[derive(Clone, Copy)]
pub(crate) struct HookPolicy {
    pub menu: Policy,
    pub alt_tab: bool,
    pub volume: bool,
}
impl HookPolicy {
    pub fn current(cfg: &Config, on: bool, game: bool) -> Self {
        let g = &cfg.general;
        let normal = on && !game;
        Self {
            menu: Policy {
                win: on && g.win_key && (!game || g.replace_taskbar),
                alone: game,
                clips: normal && g.clips_key && cfg.feeds.clipboard,
            },
            alt_tab: normal && g.alt_tab,
            volume: normal && g.media_keys,
        }
    }
    pub fn local_menu(self, elevated_owns: bool) -> Policy {
        if elevated_owns { Policy { win: false, clips: false, alone: self.menu.alone } }
        else { self.menu }
    }
    pub fn allows_local(self, key: Key, elevated_owns: bool) -> bool {
        use Key::*;
        let local = self.local_menu(elevated_owns);
        match key {
            VolumeUp | VolumeDown | Mute => self.volume,
            Switch(..) | SwitchDone(..) | SwitchKey(..) => self.alt_tab,
            WinBlocked(_) => local.win,
            _ => local.allows(key),
        }
    }
    pub fn allows_elevated(self, key: Key, elevated_owns: bool, ready: bool) -> bool {
        elevated_owns && ready && self.menu.allows(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn enabled() -> Config {
        let mut cfg = Config::default();
        cfg.general.win_key = true;
        cfg.general.clips_key = true;
        cfg.general.alt_tab = true;
        cfg.general.media_keys = true;
        cfg.general.replace_taskbar = true;
        cfg.feeds.clipboard = true;
        cfg
    }
    const MENUS: [Key; 5] = [Key::Win, Key::Search, Key::Quick, Key::Tray, Key::App(2, true)];

    #[test]
    fn queued_individual_opt_out_is_not_the_brokers_broad_permission() {
        let mut cfg = enabled();
        let before = HookPolicy::current(&cfg, true, false);
        assert!(before.allows_elevated(Key::Clips, true, true));
        cfg.feeds.clipboard = false;
        let after = HookPolicy::current(&cfg, true, false);
        assert!(after.menu.win, "the still-permitted Win capability keeps the broker alive");
        assert!(!after.allows_elevated(Key::Clips, true, true));
        assert!(!after.allows_local(Key::Clips, false));
        cfg.feeds.clipboard = true;
        cfg.general.clips_key = false;
        let after = HookPolicy::current(&cfg, true, false);
        assert!(!after.allows_elevated(Key::Clips, true, true));
        assert!(!after.allows_local(Key::Clips, false));

        cfg.general.clips_key = true;
        cfg.general.win_key = false;
        let after = HookPolicy::current(&cfg, true, false);
        assert!(after.allows_elevated(Key::Clips, true, true));
        assert!(after.allows_local(Key::Clips, false));
        for key in MENUS {
            assert!(!after.allows_elevated(key, true, true), "{key:?}");
            assert!(!after.allows_local(key, false), "{key:?}");
        }
        assert!(!after.allows_local(Key::WinBlocked(12), false));
    }
    #[test]
    fn game_policy_rejects_queued_combinations_but_not_a_configured_bare_win() {
        let mut cfg = enabled();
        let game = HookPolicy::current(&cfg, true, true);
        assert!(game.allows_elevated(Key::Win, true, true));
        assert!(game.allows_local(Key::Win, false));
        assert!(game.allows_local(Key::WinBlocked(12), false));
        for key in MENUS.into_iter().skip(1).chain([Key::Clips, Key::VolumeUp, Key::Switch(1, false)]) {
            assert!(!game.allows_elevated(key, true, true), "{key:?}");
            assert!(!game.allows_local(key, false), "{key:?}");
        }
        cfg.general.replace_taskbar = false;
        let game = HookPolicy::current(&cfg, true, true);
        assert!(!game.allows_elevated(Key::Win, true, true));
        assert!(!game.allows_local(Key::Win, false));
    }
    #[test]
    fn only_the_current_menu_owner_can_dispatch_while_local_switch_and_media_remain_local() {
        let policy = HookPolicy::current(&enabled(), true, false);
        for key in MENUS.into_iter().chain([Key::Clips]) {
            assert!(policy.allows_local(key, false));
            assert!(!policy.allows_local(key, true));
            assert!(policy.allows_elevated(key, true, true));
            assert!(!policy.allows_elevated(key, true, false), "stopping/asking");
            assert!(!policy.allows_elevated(key, false, true), "stale Ready");
        }
        for key in [Key::Switch(4, false), Key::SwitchDone(4), Key::SwitchKey(4, 0x25), Key::VolumeUp, Key::VolumeDown, Key::Mute] {
            assert!(policy.allows_local(key, true));
            assert!(!policy.allows_elevated(key, true, true));
        }
        assert!(!policy.allows_local(Key::WinBlocked(12), true));
        assert!(!policy.allows_elevated(Key::WinBlocked(12), true, true));
        assert!(!policy.allows_elevated(Key::App(9, false), true, true));
    }
    #[test]
    fn inactive_policy_dispatches_no_hook_actions() {
        let off = HookPolicy::current(&enabled(), false, false);
        for key in MENUS.into_iter().chain([Key::Clips, Key::WinBlocked(12), Key::VolumeUp, Key::Switch(1, false)]) {
            assert!(!off.allows_local(key, false));
            assert!(!off.allows_local(key, true));
            assert!(!off.allows_elevated(key, true, true));
        }
    }
}
