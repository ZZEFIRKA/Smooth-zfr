//! The current policy for discrete hook events. The hook and elevated broker
//! enqueue asynchronously; the policy must be checked again at UI dispatch.
use smooth_core::config::Config;
use smooth_platform::{elevated_input::Policy, keys::Key};

#[derive(Clone, Copy)]
pub(crate) struct HookPolicy {
    pub menu: Policy,
    pub alt_tab: bool,
    pub volume: bool,
    pub ctrl_escape: bool,
    pub system_tools:bool,
    pub custom:smooth_core::custom_shortcuts::Map,
}
impl HookPolicy {
    pub fn current(cfg: &Config, on: bool, game: bool) -> Self {
        let g = &cfg.general;
        let normal = on && !game;
        let panels = on && (!game || g.replace_taskbar && cfg.games.panel_shortcuts);
        Self {
            menu: Policy {
                win: on && g.win_key && (!game || g.replace_taskbar),
                alone: game && !panels,
                clips: panels && g.clips_key && cfg.feeds.clipboard,
                notifications: panels && g.win_key && g.notifications_key && cfg.home.notifications,
                sound: on && g.win_key && g.sound_key && (panels || g.replace_taskbar && g.sound_win_g),
                sound_g: g.sound_win_g && g.sound_key,
            },
            // Fullscreen controls the bar's visibility, not the configured
            // local Alt+Tab replacement. Do not silently hand this gesture
            // back to Windows just because the foreground is a game.
            alt_tab: on && g.alt_tab,
            volume: normal && g.media_keys,
            ctrl_escape: normal && g.win_key && g.ctrl_esc_key,
            system_tools:normal&&g.win_key&&g.system_tools_key,
            // The mapping itself is a separate explicit opt-in; its
            // original Windows shortcut may be off. Feature consent remains.
            custom:g.shortcuts.effective(|a|normal&&match a{
                smooth_core::custom_shortcuts::Action::Clips=>cfg.feeds.clipboard,
                smooth_core::custom_shortcuts::Action::Notifications=>cfg.home.notifications,
                _=>true,
            }),
        }
    }
    pub fn local_menu(self, elevated_owns: bool) -> Policy {
        if elevated_owns { Policy { alone: self.menu.alone, ..Policy::default() } }
        else { self.menu }
    }
    pub fn allows_local(self, key: Key, elevated_owns: bool) -> bool {
        use Key::*;
        let local = self.local_menu(elevated_owns);
        match key {
            Custom(e)=>self.custom.get(e.action)==Some(e.chord),
            VolumeUp | VolumeDown | VolumeCue(..) | Mute => self.volume,
            Switch(..) | SwitchDone(..) | SwitchKey(..) => self.alt_tab,
            WinBlocked(_) => local.win,
            CtrlEsc(..) => self.ctrl_escape && !elevated_owns,
            SystemTools(_)=>self.system_tools&&!elevated_owns,
            _ => local.allows(key),
        }
    }
    pub fn allows_elevated(self, key: Key, elevated_owns: bool, ready: bool) -> bool {
        elevated_owns && ready && self.menu.allows(key)
    }
}

/// Runtime manual-native-Start bypass, not another stored preference.
/// An unobserved/timed-out native editor cannot re-arm interception of the
/// very physical fallback it told the user to press.
#[derive(Default,Debug)]
pub(crate) struct CtrlEscGate { paused:bool }
impl CtrlEscGate {
    pub fn begin(&mut self){self.paused=true;}
    pub fn finished(&mut self,seen:bool,still_native:Option<bool>){if seen&&still_native==Some(false){self.paused=false;}}
    pub fn reenable(&mut self){self.paused=false;}
    pub fn permits(&self,medium:bool,editing:bool)->bool {medium&&!editing&&!self.paused}
    pub fn paused(&self)->bool {self.paused}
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
    fn extra_shortcuts_are_independent_local_opt_ins_and_keep_feature_consent(){
        use smooth_core::custom_shortcuts::Action;
        let mut cfg=enabled();
        assert!(!HookPolicy::current(&cfg,true,false).custom.any());
        cfg.general.win_key=false;cfg.general.clips_key=false;cfg.general.notifications_key=false;
        cfg.general.shortcuts.set(Action::Quick,"Ctrl+Shift+K").unwrap();
        cfg.general.shortcuts.set(Action::Clips,"Ctrl+Shift+C").unwrap();
        cfg.general.shortcuts.set(Action::Notifications,"Ctrl+Shift+N").unwrap();
        cfg.feeds.clipboard=true;cfg.home.notifications=true;
        let p=HookPolicy::current(&cfg,true,false);
        assert!(!p.menu.win&&!p.menu.clips&&!p.menu.notifications);
        assert!(p.custom.get(Action::Quick).is_some());
        assert!(p.custom.get(Action::Clips).is_some());
        assert!(p.custom.get(Action::Notifications).is_some());
        cfg.feeds.clipboard=false;cfg.home.notifications=false;
        let p=HookPolicy::current(&cfg,true,false);
        assert!(p.custom.get(Action::Quick).is_some());
        assert!(p.custom.get(Action::Clips).is_none());
        assert!(p.custom.get(Action::Notifications).is_none());
        assert!(!HookPolicy::current(&cfg,true,true).custom.any());
        assert!(!HookPolicy::current(&cfg,false,false).custom.any());
    }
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
        cfg.games.panel_shortcuts = false;
        let game = HookPolicy::current(&cfg, true, true);
        assert!(game.allows_elevated(Key::Win, true, true));
        assert!(game.allows_local(Key::Win, false));
        assert!(game.allows_local(Key::WinBlocked(12), false));
        for key in MENUS.into_iter().skip(1).chain([Key::Clips, Key::VolumeUp]) {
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
    fn win_x_never_extends_the_elevated_helper_or_native_games_policy(){
        let mut c=enabled();
        let key=Key::SystemTools(smooth_platform::keys::SystemToolsEvent{hwnd:1,pid:2,at:3,monitor:4,revision:3});
        assert!(!HookPolicy::current(&c,true,false).allows_local(key,false));
        c.general.system_tools_key=true;
        assert!(HookPolicy::current(&c,true,false).allows_local(key,false));
        assert!(!HookPolicy::current(&c,true,false).allows_local(key,true));
        assert!(!HookPolicy::current(&c,true,false).allows_elevated(key,true,true));
        assert!(!HookPolicy::current(&c,false,false).allows_local(key,false));
        assert!(!HookPolicy::current(&c,true,true).allows_local(key,false));
        c.general.win_key=false;
        assert!(!HookPolicy::current(&c,true,false).allows_local(key,false));
    }
    #[test]
    fn new_shortcuts_require_current_opt_in_feature_and_owner() {
        let mut cfg=enabled();
        cfg.games.panel_shortcuts=false;
        for k in [Key::Notifications,Key::Sound] {
            assert!(!HookPolicy::current(&cfg,true,false).allows_local(k,false));
            assert!(!HookPolicy::current(&cfg,true,false).allows_elevated(k,true,true));
        }
        cfg.general.notifications_key=true; cfg.general.sound_key=true;cfg.home.notifications=true;
        for k in [Key::Notifications,Key::Sound] {
            let p=HookPolicy::current(&cfg,true,false);
            assert!(p.allows_local(k,false));assert!(p.allows_elevated(k,true,true));
            assert!(!p.allows_local(k,true));assert!(!p.allows_elevated(k,true,false));
            assert!(!HookPolicy::current(&cfg,true,true).allows_local(k,false));
            assert!(!HookPolicy::current(&cfg,false,false).allows_elevated(k,true,true));
        }
        cfg.home.notifications=false;
        let p=HookPolicy::current(&cfg,true,false);
        assert!(!p.allows_local(Key::Notifications,false));assert!(!p.allows_elevated(Key::Notifications,true,true));
        assert!(p.allows_local(Key::Sound,false));
        cfg.general.win_key=false;
        assert!(!HookPolicy::current(&cfg,true,false).allows_local(Key::Sound,false));
    }
    #[test]
    fn fullscreen_panels_keep_one_owner_and_switcher_follows_its_own_setting(){
        let mut cfg=enabled();
        cfg.games.panel_shortcuts=true;
        cfg.general.notifications_key=true;
        cfg.home.notifications=true;
        cfg.general.sound_key=true;
        let p=HookPolicy::current(&cfg,true,true);
        for k in [Key::Quick,Key::Search,Key::Notifications,Key::Sound,Key::Tray] {
            assert!(p.allows_local(k,false));
            assert!(!p.allows_local(k,true));
            assert!(p.allows_elevated(k,true,true));
        }
        assert!(p.alt_tab && !p.volume);
        for k in [Key::Switch(1,false),Key::Switch(1,true),Key::SwitchKey(1,0x25),Key::SwitchDone(1)]{
            assert!(p.allows_local(k,false) && p.allows_local(k,true));
            assert!(!p.allows_elevated(k,true,true));
            assert!(!HookPolicy::current(&cfg,false,true).allows_local(k,false), "trial/hand-off");
            assert!(HookPolicy::current(&cfg,true,false).allows_local(k,false), "game transition");
        }
        cfg.games.panel_shortcuts=false;
        assert!(HookPolicy::current(&cfg,true,true).alt_tab, "panel shortcuts are independent");
        cfg.general.alt_tab=false;
        assert!(!HookPolicy::current(&cfg,true,true).alt_tab, "respect opt-out");
    }
    #[test]
    fn win_g_has_one_owner_even_in_a_game(){
        let mut cfg=enabled();
        cfg.general.sound_key=true;
        cfg.general.sound_win_g=true;
        for game in [false,true]{
            let p=HookPolicy::current(&cfg,true,game);
            assert!(p.allows_local(Key::Sound,false));
            assert!(!p.allows_local(Key::Sound,true));
            assert!(p.allows_elevated(Key::Sound,true,true));
            assert!(!p.allows_elevated(Key::Sound,true,false));
            assert!(!p.allows_elevated(Key::Sound,false,true));
        }
        cfg.general.sound_key=false;
        assert!(!HookPolicy::current(&cfg,true,true).allows_elevated(Key::Sound,true,true));
        cfg.swap_panel_key(1,2);
        assert_eq!(cfg.panel_keys(),[0,2,1]);
        cfg.general.panel_keys=[2,2,255];
        assert_eq!(cfg.panel_keys(),[0,1,2]);
    }
    #[test]
    fn ctrlesc_policy_is_local_opt_in_and_never_grants_broker_focus() {
        let mut cfg=enabled();let k=Key::CtrlEsc(42,10);
        assert!(!HookPolicy::current(&cfg,true,false).allows_local(k,false));
        cfg.general.ctrl_esc_key=true;
        let p=HookPolicy::current(&cfg,true,false);
        assert!(p.allows_local(k,false));assert!(!p.allows_local(k,true));
        assert!(!p.allows_elevated(k,true,true));
        assert!(!HookPolicy::current(&cfg,true,true).allows_local(k,false));
        assert!(!HookPolicy::current(&cfg,false,false).allows_local(k,false));
        cfg.general.win_key=false;
        assert!(!HookPolicy::current(&cfg,true,false).allows_local(k,false));
    }
    #[test]
    fn native_editor_timeout_cannot_revoke_promised_manual_ctrlesc() {
        let mut gate=CtrlEscGate::default();
        assert!(gate.permits(true,false));assert!(!gate.permits(false,false));
        gate.begin();
        assert!(gate.paused());assert!(!gate.permits(true,true));
        gate.finished(false,Some(false)); // watch times out, never confirmed native Start
        assert!(!gate.permits(true,false));
        gate.finished(true,Some(true)); // proven native Start still in foreground
        assert!(!gate.permits(true,false));
        gate.finished(true,None); // a temporary unreadable or changing foreground is not closure
        assert!(!gate.permits(true,false));
        gate.finished(true,Some(false)); // confirmed native completed
        assert!(gate.permits(true,false));
        gate.begin();gate.finished(false,Some(false));gate.reenable();
        assert!(!gate.permits(true,true),"active editor still wins");
        assert!(gate.permits(true,false));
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
