//! A narrowly scoped read-only proof of a real Win32 popup opened by a tray
//! callback. GetGUIThreadInfo reports the thread's current popup owner; a
//! normal foreground app, owner-drawn custom window or different HWND is not proof.
// https://learn.microsoft.com/windows/win32/api/winuser/ns-winuser-guithreadinfo
use super::Icon;
use crate::util::{hwnd, id};
use smooth_core::tray_menu::{self, PopupSample};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HWND};
use windows::Win32::System::Threading::{OpenProcess, OpenThread, GetProcessTimes, GetThreadTimes,
    PROCESS_QUERY_LIMITED_INFORMATION, THREAD_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Native identity is checked before the callback and before/after each read.
/// Creation times guard recycled process or thread IDs; no handles retained.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PopupOwner {
    window: isize, uid: u32, callback: u32, version: u32,
    pid: u32, thread: u32, process_created: u64, thread_created: u64,
}

fn time(t: FILETIME) -> u64 { (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime) }

fn thread_of(h: HWND) -> Option<(u32, u32)> {
    if h.is_invalid() || !unsafe { IsWindow(Some(h)) }.as_bool() { return None; }
    let mut pid = 0;
    let thread = unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    (pid != 0 && thread != 0).then_some((pid, thread))
}

pub fn popup_owner(i: &Icon) -> Option<PopupOwner> {
    if i.callback == 0 { return None; }
    let h = hwnd(i.hwnd);
    let (pid, thread) = thread_of(h)?;
    let (mut created, mut exit, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let read = GetProcessTimes(p, &mut created, &mut exit, &mut kernel, &mut user);
        let _ = CloseHandle(p);
        read.ok()?;
        let process_created = time(created);
        let t = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, thread).ok()?;
        let read = GetThreadTimes(t, &mut created, &mut exit, &mut kernel, &mut user);
        let _ = CloseHandle(t);
        read.ok()?;
        let thread_created = time(created);
        (process_created != 0 && thread_created != 0 && thread_of(h) == Some((pid, thread))).then_some(PopupOwner {
            window: i.hwnd, uid: i.uid, callback: i.callback, version: i.version,
            pid, thread, process_created, thread_created,
        })
    }
}

pub fn sample(i: &Icon, owner: &PopupOwner) -> PopupSample {
    if popup_owner(i).as_ref() != Some(owner) { return PopupSample::Unavailable; }
    let before = unsafe { GetForegroundWindow() };
    let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    if unsafe { GetGUIThreadInfo(owner.thread, &mut info) }.is_err() { return PopupSample::Unavailable; }
    let after = unsafe { GetForegroundWindow() };
    if popup_owner(i).as_ref() != Some(owner) { return PopupSample::Unavailable; }
    let foreground = before == after && thread_of(after) == Some((owner.pid, owner.thread))
        && unsafe { GetForegroundWindow() } == after;
    tray_menu::popup_sample(info.flags.contains(GUI_POPUPMENUMODE), info.flags.contains(GUI_INMENUMODE),
        info.flags.contains(GUI_SYSTEMMENUMODE), id(info.hwndMenuOwner), owner.window, foreground)
}
