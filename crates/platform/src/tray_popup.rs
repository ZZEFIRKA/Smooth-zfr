//! A narrowly scoped read-only proof of a real Win32 popup opened by a tray
//! callback. GetGUIThreadInfo reports the thread's current popup owner; a
//! normal foreground app, owner-drawn custom window or different HWND is not proof.
// https://learn.microsoft.com/windows/win32/api/winuser/ns-winuser-guithreadinfo
use super::{Icon, popup_owner};
use super::callback::{NativeOwner, PopupOwner};
use crate::util::{hwnd, id};
use smooth_core::tray_menu::{self, PopupSample};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HWND};
use windows::Win32::System::Threading::{OpenProcess, OpenThread, GetProcessTimes, GetThreadTimes, GetProcessIdOfThread,
    PROCESS_QUERY_LIMITED_INFORMATION, THREAD_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::WindowsAndMessaging::*;

fn time(t: FILETIME) -> u64 { (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime) }

fn thread_of(h: HWND) -> Option<(u32, u32)> {
    if h.is_invalid() || !unsafe { IsWindow(Some(h)) }.as_bool() { return None; }
    let mut pid = 0;
    let thread = unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    (pid != 0 && thread != 0).then_some((pid, thread))
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } }
}
pub(super) fn native_owner(window: isize) -> Option<NativeOwner> {
    let h = hwnd(window);
    let (pid, thread) = thread_of(h)?;
    let (mut created, mut exit, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe {
        // Keep both handles alive until the exact PID/TID/window recheck;
        // never turn an unreadable process or thread into a guessed owner.
        let p = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let t = Handle(OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, thread).ok()?);
        if GetProcessIdOfThread(t.0) != pid { return None; }
        GetProcessTimes(p.0, &mut created, &mut exit, &mut kernel, &mut user).ok()?;
        let process_created = time(created);
        GetThreadTimes(t.0, &mut created, &mut exit, &mut kernel, &mut user).ok()?;
        let thread_created = time(created);
        (process_created != 0 && thread_created != 0 && thread_of(h) == Some((pid, thread))).then_some(NativeOwner { pid, thread, process_created, thread_created })
    }
}

pub fn sample(i: &Icon, owner: &PopupOwner) -> PopupSample {
    if popup_owner(i).as_ref() != Some(owner) { return PopupSample::Unavailable; }
    let before = unsafe { GetForegroundWindow() };
    let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    if unsafe { GetGUIThreadInfo(owner.native.thread, &mut info) }.is_err() { return PopupSample::Unavailable; }
    let after = unsafe { GetForegroundWindow() };
    if popup_owner(i).as_ref() != Some(owner) { return PopupSample::Unavailable; }
    let foreground = before == after && thread_of(after) == Some((owner.native.pid, owner.native.thread))
        && unsafe { GetForegroundWindow() } == after;
    tray_menu::popup_sample(info.flags.contains(GUI_POPUPMENUMODE), info.flags.contains(GUI_INMENUMODE),
        info.flags.contains(GUI_SYSTEMMENUMODE), id(info.hwndMenuOwner), owner.wire.window, foreground)
}
