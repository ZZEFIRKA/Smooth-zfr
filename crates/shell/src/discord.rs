//! Only the two accessible Discord user-panel toggles are actionable.
use crate::jobs::{Link, Msg};
use smooth_platform::{util, wins};
use std::sync::atomic::{AtomicBool, Ordering};
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::*, Variant::VARIANT},
        UI::{Accessibility::*, WindowsAndMessaging::*},
    },
    core::BOOL,
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Voice {
    pub hwnd: isize,
    pub pid: u32,
    pub muted: Option<bool>,
    pub deaf: Option<bool>,
    pub call: bool,
    /// A successful native read from this particular window lifetime.
    pub instance: Option<wins::WindowBirth>,
}
impl Voice {
    pub fn value(self, ears: bool) -> Option<bool> {
        if ears { self.deaf } else { self.muted }
    }
}
fn discord_path(path: &str) -> bool {
    matches!(path.rsplit('\\').next().unwrap_or_default().to_ascii_lowercase().as_str(),
        "discord.exe" | "discordcanary.exe" | "discordptb.exe")
}
fn owner(h: HWND) -> Option<u32> {
    let pid = wins::pid(h);
    let path = util::process_path(pid)?;
    discord_path(&path).then_some(pid)
}
fn window() -> Option<Voice> {
    unsafe extern "system" fn add(h: HWND, l: LPARAM) -> BOOL {
        let mut buf = [0u16; 64];
        unsafe {
            let n = GetClassNameW(h, &mut buf);
            if n > 0 && matches!(String::from_utf16_lossy(&buf[..n as usize]).as_str(),"Chrome_WidgetWin_1"|"Zed::Window") && GetWindowTextLengthW(h) > 0 {
                (*(l.0 as *mut Vec<HWND>)).push(h);
            }
        }
        true.into()
    }
    let mut v = Vec::<HWND>::new();
    unsafe {
        EnumWindows(Some(add), LPARAM(&mut v as *mut _ as isize)).ok()?;
    }
    v.into_iter().filter_map(|h| Some(Voice { hwnd: util::id(h), pid: owner(h)?, muted: None, deaf: None, call: false, instance: None })).max_by_key(|v| unsafe { IsWindowVisible(util::hwnd(v.hwnd)).as_bool() })
}
fn read(v: &mut Voice, command: Option<(Voice, bool)>) -> Option<()> {
    unsafe {
        let h = util::hwnd(v.hwnd);
        v.instance = None;
        let instance = wins::WindowBirth::capture(v.hwnd).filter(|window|window.pid()==v.pid);
        if owner(h)? != v.pid || command.is_some_and(|(before,_)|
            before.pid!=v.pid || before.hwnd!=v.hwnd
                || before.instance.is_some_and(|proof|Some(proof)!=instance || !proof.live())) {return None;}
        let u: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let root = u.ElementFromHandle(h).ok()?;
        let find = |id: &str| root.FindFirst(TreeScope_Descendants, &u.CreatePropertyCondition(UIA_AutomationIdPropertyId, &VARIANT::from(id)).ok()?).ok();
        let toggle = |id: &str| find(id)?.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId).ok();
        let mic = toggle("user-panel-mute");
        let ears = toggle("user-panel-deafen");
        let state = |p: &Option<IUIAutomationTogglePattern>| match p.as_ref()?.CurrentToggleState().ok()? {
            x if x==ToggleState_On => Some(true),
            x if x==ToggleState_Off => Some(false),
            _ => None,
        };
        v.muted = state(&mic);
        v.deaf = state(&ears);
        v.call = find("disconnect").is_some()
            || find("voice-disconnect").is_some()
            || ["Disconnect", "Отключиться"].iter().any(|name| {
                let Ok(cond) = u.CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(*name)) else { return false };
                root.FindFirst(TreeScope_Descendants, &cond).and_then(|b| b.CurrentControlType()).is_ok_and(|t| t == UIA_ButtonControlTypeId)
            });
        if let Some((before, headphones)) = command {
            if before.value(headphones)? != v.value(headphones)?
                || before.instance.is_some_and(|proof| !proof.live()) || owner(h)? != v.pid {
                return None;
            }
            let p = if headphones { ears } else { mic }?;
            p.Toggle().ok()?;
        }
        v.instance = instance.filter(wins::WindowBirth::live);
        Some(())
    }
}
/// Open a taskbar entry only for the exact observed native Discord window,
/// never a matching title, launcher name, or another instance in that app.
pub fn task_member(enabled:bool, has_controls:bool, target:(isize,u32), windows:impl Iterator<Item=(isize,u32)>)->bool {
    enabled && has_controls && target.0 != 0 && target.1 != 0
        && windows.filter(|window| *window == target).take(2).count() == 1
}

#[test]
fn task_menu_is_gated_and_never_uses_another_window_or_client() {
    let v=(123,7);
    assert!(task_member(true,true,v,[(122,7),v,(125,9)].into_iter()));
    assert!(!task_member(false,true,v,[v].into_iter()));
    assert!(!task_member(true,false,v,[v].into_iter()));
    assert!(!task_member(true,true,v,[(123,8),(124,7)].into_iter()));
    assert!(!task_member(true,true,v,[v,v].into_iter()));
}

static LEVEL_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn monitor_level(link: &Link, voice: Option<Voice>) {
    let epoch = LEVEL_EPOCH.fetch_add(1, Ordering::AcqRel) + 1;
    let Some(v) = voice.filter(|v| v.muted == Some(false)) else { return };
    let meters = smooth_platform::audio::capture_meters(discord_path);
    // Each probe renews this bounded lease. Mute and disconnect supersede it.
    let mut previous = None;
    let mut hold = 0;
    for _ in 0..32 {
        if LEVEL_EPOCH.load(Ordering::Acquire) != epoch { return; }
        if meters.iter().any(|m| unsafe { m.GetPeakValue() }.is_ok_and(|p| (0.025..=1.0).contains(&p))) {
            hold = 6;
        } else if hold > 0 { hold -= 1; }
        if previous != Some(hold > 0) {
            previous = Some(hold > 0);
            link.send(Msg::DiscordLevel(v.pid, epoch, hold > 0));
        }
        if meters.is_empty() { break; }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}
pub fn current_level(epoch: u64) -> bool { LEVEL_EPOCH.load(Ordering::Acquire) == epoch }

static BUSY: AtomicBool = AtomicBool::new(false);
pub fn probe(link: &Link, command: Option<(Voice, bool)>) -> bool {
    if BUSY.swap(true, Ordering::AcqRel) {
        return false;
    }
    let link = link.clone();
    util::thread("Discord voice", move || {
        let mut v = window();
        let ok = v.as_mut().is_some_and(|s| read(s, command).is_some());
        BUSY.store(false, Ordering::Release);
        link.send(Msg::Discord(v, command.is_some() && !ok));
        monitor_level(&link, v);
    });
    true
}
#[test]
#[ignore = "reads the two controls of a running Discord instance"]
fn live_voice() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let mut v = window().unwrap();
    read(&mut v, None).unwrap();
    assert!(v.muted.is_some() && v.deaf.is_some());
}
