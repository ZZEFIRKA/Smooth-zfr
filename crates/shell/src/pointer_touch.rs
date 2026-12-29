//! Native pointer messages are handled before Windows promotes them to mouse messages.
use super::{Button, ClickIntent, Ev, click_intent, hwnd, id, push};
use std::cell::{Cell, RefCell};
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::ScreenToClient,
    UI::{
        Input::{GetCurrentInputMessageSource, IMDT_TOUCHPAD, INPUT_MESSAGE_SOURCE, Pointer::GetPointerType},
        Shell::{FrameworkInputPane, IFrameworkInputPane, IFrameworkInputPaneHandler, IFrameworkInputPaneHandler_Impl},
        WindowsAndMessaging::*,
    },
};
use windows::core::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Touch {
    Down,
    Move,
    Up,
    Lost,
}

thread_local! {
    static CONTACT: Cell<Option<(HWND, u32, bool)>> = const { Cell::new(None) };
    static WHEEL_LINES: Cell<Option<u32>> = const { Cell::new(None) };
    static PANE: RefCell<Option<(IFrameworkInputPane, u32)>> = const { RefCell::new(None) };
}

fn finger(pointer: u32) -> bool {
    let mut kind = POINTER_INPUT_TYPE::default();
    unsafe { GetPointerType(pointer, &mut kind).is_ok() && kind == PT_TOUCH }
}

pub(super) fn dispatch(h: HWND, message: u32, w: WPARAM, mut point: POINT) -> Option<LRESULT> {
    let pointer = (w.0 & 0xffff) as u32;
    if message == WM_POINTERACTIVATE && finger(pointer) {
        return Some(LRESULT(PA_NOACTIVATE as isize));
    }
    let tracked = CONTACT.get().filter(|(win, current, _)| *win == h && *current == pointer);
    if message == WM_POINTERCAPTURECHANGED {
        let (_, _, native_tray) = tracked?;
        CONTACT.set(None);
        if native_tray {
            return None;
        }
        push(Ev::Touch(id(h), Touch::Lost, 0, 0));
        return Some(LRESULT(0));
    }
    if !matches!(message, WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP) || (tracked.is_none() && !finger(pointer)) {
        return None;
    }
    let flags = (w.0 >> 16) as u32;
    if flags & POINTER_MESSAGE_FLAG_PRIMARY == 0 && tracked.is_none() {
        return Some(LRESULT(0));
    }
    if !unsafe { ScreenToClient(h, &mut point) }.as_bool() {
        return Some(LRESULT(0));
    }
    if message == WM_POINTERDOWN {
        // Keep the existing OS promotion and foreground proof for native tray icons.
        let tray = click_intent(id(h), point.x, point.y, Button::Left) == Some(ClickIntent::Tray);
        if let Some((old, _, false)) = CONTACT.replace(Some((h, pointer, tray))) {
            push(Ev::Touch(id(old), Touch::Lost, 0, 0));
        }
        if tray {
            return None;
        }
    } else {
        let Some((_, _, tray)) = tracked else {
            return Some(LRESULT(0));
        };
        if message == WM_POINTERUP || flags & POINTER_MESSAGE_FLAG_CANCELED != 0 {
            CONTACT.set(None);
        }
        if tray {
            return None;
        }
    }
    let kind = match message {
        _ if flags & POINTER_MESSAGE_FLAG_CANCELED != 0 => {
            CONTACT.set(None);
            Touch::Lost
        }
        WM_POINTERDOWN => Touch::Down,
        WM_POINTERUP => Touch::Up,
        _ => Touch::Move,
    };
    push(Ev::Touch(id(h), kind, point.x, point.y));
    Some(LRESULT(0))
}

pub(super) fn touchpad() -> bool {
    let mut source = INPUT_MESSAGE_SOURCE::default();
    unsafe { GetCurrentInputMessageSource(&mut source).is_ok() && source.deviceType == IMDT_TOUCHPAD }
}

/// The wheel line preference. u32::MAX is the Windows "one page" setting.
pub(super) fn reload_wheel_lines() {
    WHEEL_LINES.set(None);
}

pub fn wheel_lines() -> u32 {
    if let Some(lines) = WHEEL_LINES.get() {
        return lines;
    }
    let mut lines = 3;
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, Some((&mut lines as *mut u32).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    WHEEL_LINES.set(Some(lines));
    lines
}

#[implement(IFrameworkInputPaneHandler)]
struct Pane(isize);

impl IFrameworkInputPaneHandler_Impl for Pane_Impl {
    fn Showing(&self, rect: *const RECT, _: BOOL) -> Result<()> {
        push(Ev::Keyboard(self.0, unsafe { rect.as_ref() }.map(|r| (r.left, r.top, r.right, r.bottom))));
        Ok(())
    }

    fn Hiding(&self, _: BOOL) -> Result<()> {
        push(Ev::Keyboard(self.0, None));
        Ok(())
    }
}

/// Subscribe only while an editor that was touched owns the keyboard.
pub fn keyboard(h: isize, show: bool) -> Result<bool> {
    use windows::UI::ViewManagement::InputPane;
    use windows::Win32::System::{
        Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
        WinRT::IInputPaneInterop,
    };
    unsafe {
        if let Some((pane, cookie)) = PANE.take() {
            let _ = pane.Unadvise(cookie);
        }
        let input: InputPane = factory::<InputPane, IInputPaneInterop>()?.GetForWindow(hwnd(h))?;
        if !show {
            return input.TryHide();
        }
        if let Ok(pane) = CoCreateInstance::<_, IFrameworkInputPane>(&FrameworkInputPane, None, CLSCTX_INPROC_SERVER) {
            if let Ok(cookie) = pane.AdviseWithHWND(hwnd(h), &IFrameworkInputPaneHandler::from(Pane(h))) {
                PANE.set(Some((pane, cookie)));
            }
        }
        input.TryShow()
    }
}
