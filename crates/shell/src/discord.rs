//! Only the two accessible Discord user-panel toggles are actionable.
use crate::jobs::{Link, Msg};
use smooth_platform::{util, wins};
use std::{
    sync::{atomic::Ordering, mpsc, Mutex},
    time::{Duration, Instant},
};
use windows::{
    core::BOOL,
    Win32::{
        Foundation::*,
        System::{Com::*, Variant::VARIANT},
        UI::{Accessibility::*, WindowsAndMessaging::*},
    },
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
        if ears {
            self.deaf
        } else {
            self.muted
        }
    }
}
fn discord_path(path: &str) -> bool {
    matches!(path.rsplit('\\').next().unwrap_or_default().to_ascii_lowercase().as_str(), "discord.exe" | "discordcanary.exe" | "discordptb.exe")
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
            if n > 0 && matches!(String::from_utf16_lossy(&buf[..n as usize]).as_str(), "Chrome_WidgetWin_1" | "Zed::Window") && GetWindowTextLengthW(h) > 0 {
                (*(l.0 as *mut Vec<HWND>)).push(h);
            }
        }
        true.into()
    }
    let mut v = Vec::<HWND>::new();
    unsafe {
        EnumWindows(Some(add), LPARAM(&mut v as *mut _ as isize)).ok()?;
    }
    v.into_iter()
        .filter_map(|h| Some(Voice { hwnd: util::id(h), pid: owner(h)?, muted: None, deaf: None, call: false, instance: None }))
        .max_by_key(|v| unsafe { IsWindowVisible(util::hwnd(v.hwnd)).as_bool() })
}
struct Controls {
    voice: Voice,
    mic: Option<IUIAutomationTogglePattern>,
    ears: Option<IUIAutomationTogglePattern>,
}
fn locate(mut v: Voice) -> Option<Controls> {
    unsafe {
        let h = util::hwnd(v.hwnd);
        if owner(h)? != v.pid {
            return None;
        }
        v.instance = wins::WindowBirth::capture(v.hwnd).filter(|w| w.pid() == v.pid);
        let u: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let root = u.ElementFromHandle(h).ok()?;
        let find = |id: &str| root.FindFirst(TreeScope_Descendants, &u.CreatePropertyCondition(UIA_AutomationIdPropertyId, &VARIANT::from(id)).ok()?).ok();
        let toggle = |id: &str| find(id)?.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId).ok();
        let mic = toggle("user-panel-mute");
        let ears = toggle("user-panel-deafen");
        v.call = find("disconnect").is_some()
            || find("voice-disconnect").is_some()
            || ["Disconnect", "Отключиться"].iter().any(|name| {
                let Ok(cond) = u.CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(*name)) else { return false };
                root.FindFirst(TreeScope_Descendants, &cond).and_then(|b| b.CurrentControlType()).is_ok_and(|t| t == UIA_ButtonControlTypeId)
            });
        Some(Controls { voice: v, mic, ears })
    }
}
fn state(p: &Option<IUIAutomationTogglePattern>) -> Option<bool> {
    match unsafe { p.as_ref()?.CurrentToggleState().ok()? } {
        ToggleState_On => Some(true),
        ToggleState_Off => Some(false),
        _ => None,
    }
}
impl Controls {
    fn sample(&self) -> Option<Voice> {
        if self.voice.instance.is_some_and(|p| !p.live()) || owner(util::hwnd(self.voice.hwnd))? != self.voice.pid {
            return None;
        }
        let mut v = self.voice;
        v.muted = state(&self.mic);
        v.deaf = state(&self.ears);
        Some(v)
    }
    fn press(&self, before: Voice, ears: bool) -> Option<()> {
        let now = self.sample()?;
        if before.pid != now.pid || before.hwnd != now.hwnd || before.instance != now.instance || before.value(ears)? != now.value(ears)? {
            return None;
        }
        let toggle = if ears { self.ears.as_ref()? } else { self.mic.as_ref()? };
        unsafe { toggle.Toggle().ok() }
    }
}
/// Open a taskbar entry only for the exact observed native Discord window,
/// never a matching title, launcher name, or another instance in that app.
pub fn task_member(enabled: bool, has_controls: bool, target: (isize, u32), windows: impl Iterator<Item = (isize, u32)>) -> bool {
    enabled && has_controls && target.0 != 0 && target.1 != 0 && windows.filter(|window| *window == target).take(2).count() == 1
}

#[test]
fn task_menu_is_gated_and_never_uses_another_window_or_client() {
    let v = (123, 7);
    assert!(task_member(true, true, v, [(122, 7), v, (125, 9)].into_iter()));
    assert!(!task_member(false, true, v, [v].into_iter()));
    assert!(!task_member(true, false, v, [v].into_iter()));
    assert!(!task_member(true, true, v, [(123, 8), (124, 7)].into_iter()));
    assert!(!task_member(true, true, v, [v, v].into_iter()));
}

static LEVEL_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn monitor_level(link: &Link, voice: Option<Voice>, epoch: u64) {
    let Some(v) = voice.filter(|v| v.muted == Some(false)) else { return };
    let meters = smooth_platform::audio::capture_meters(discord_path);
    // Each probe renews this bounded lease. Mute and disconnect supersede it.
    let mut previous = None;
    let mut hold = 0;
    for _ in 0..32 {
        if LEVEL_EPOCH.load(Ordering::Acquire) != epoch {
            return;
        }
        if meters.iter().any(|m| unsafe { m.GetPeakValue() }.is_ok_and(|p| (0.025..=1.0).contains(&p))) {
            hold = 6;
        } else if hold > 0 {
            hold -= 1;
        }
        if previous != Some(hold > 0) {
            previous = Some(hold > 0);
            link.send(Msg::DiscordLevel(v.pid, epoch, hold > 0));
        }
        if meters.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}
pub fn current_level(epoch: u64) -> bool {
    LEVEL_EPOCH.load(Ordering::Acquire) == epoch
}

type Command = Option<(Voice, bool)>;
static WORKER: Mutex<Option<mpsc::SyncSender<Command>>> = Mutex::new(None);
// UIA interfaces stay on one MTA thread. A periodic lease renews the window
// and call indicator, but a button press wakes the fast state reader directly.
pub fn probe(link: &Link, command: Command) -> bool {
    let mut slot = WORKER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(tx) = slot.as_ref() {
        match tx.try_send(command) {
            Ok(()) => return true,
            Err(mpsc::TrySendError::Full(_)) => return false,
            _ => {}
        }
    }
    let (tx, rx) = mpsc::sync_channel(4);
    *slot = Some(tx);
    let link = link.clone();
    util::thread("Discord controls", move || {
        let mut command = command;
        let mut controls = None;
        let mut last = None;
        let mut until = Instant::now();
        let mut refresh = true;
        let mut meter = None;
        loop {
            let mut observed = None;
            if command.is_some() || refresh {
                until = Instant::now() + Duration::from_millis(2100);
            }
            if refresh || controls.is_none() {
                observed = window();
                controls = observed.and_then(locate);
            }
            let mut failed = false;
            if let Some((v, ears)) = command {
                failed = controls.as_ref().and_then(|c| c.press(v, ears)).is_none();
                if !failed {
                    std::thread::sleep(Duration::from_millis(25));
                }
            }
            let value = controls.as_ref().and_then(Controls::sample).or(observed);
            if value != last || refresh || command.is_some() {
                link.send(Msg::Discord(value, failed));
                last = value;
            }
            if refresh || meter != value.map(|v| (v.pid, v.muted)) {
                meter = value.map(|v| (v.pid, v.muted));
                let l = link.clone();
                let epoch = LEVEL_EPOCH.fetch_add(1, Ordering::AcqRel) + 1;
                if value.is_some_and(|v| v.muted == Some(false)) {
                    util::thread("Discord level", move || monitor_level(&l, value, epoch));
                }
            }
            let fast = value.is_some_and(|v| v.muted.is_some() || v.deaf.is_some()) && Instant::now() < until;
            match rx.recv_timeout(Duration::from_millis(if fast { 90 } else { 3500 })) {
                Ok(next) => {
                    command = next;
                    refresh = next.is_none();
                }
                Err(mpsc::RecvTimeoutError::Timeout) if fast => {
                    command = None;
                    refresh = value.is_none_or(|v| v.muted.is_none() && v.deaf.is_none());
                    if refresh {
                        std::thread::sleep(Duration::from_millis(350));
                    }
                }
                _ => break,
            }
        }
    });
    true
}
#[test]
#[ignore = "reads the two controls of a running Discord instance"]
fn live_voice() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let controls = locate(window().unwrap()).unwrap();
    let v = controls.sample().unwrap();
    assert!(v.muted.is_some() && v.deaf.is_some());
}
