use super::*;
/// Kept on a taskbar that was made clear, so whoever puts it back knows, also another process. The value says what
/// it was like.
const CLEAR: PCWSTR = w!("Smooth.Clear");
const WAS_PLAIN: isize = 1;
const WAS_LAYERED: isize = 2;

/// Out of sight: a window that is entirely see-through also lets the mouse through. To Windows it stays a window that is shown, and it has to.
/// Programs that change the keyboard layout stop working without a taskbar, and Explorer has nothing to show again.
/// Waits for Explorer.
pub(super) fn clear(h: HWND) {
    unsafe {
        let style = GetWindowLongPtrW(h, GWL_EXSTYLE);
        let layered = style & WS_EX_LAYERED.0 as isize != 0;
        if GetPropW(h, CLEAR).is_invalid() {
            let was = if layered { WAS_LAYERED } else { WAS_PLAIN };
            // Without the note nobody would make it solid again.
            if SetPropW(h, CLEAR, Some(HANDLE(was as _))).is_err() {
                return;
            }
        } else if layered && alpha(h) == Some(0) {
            return;
        }
        if !layered {
            SetWindowLongPtrW(h, GWL_EXSTYLE, style | WS_EX_LAYERED.0 as isize);
        }
        if SetLayeredWindowAttributes(h, COLORREF(0), 0, LWA_ALPHA).is_err() {
            solid(h);
        }
    }
}
pub(super) fn is_clear(h: HWND) -> bool {
    alpha(h) == Some(0)
}
fn alpha(h: HWND) -> Option<u8> {
    let (mut a, mut how) = (255, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
    unsafe { GetLayeredWindowAttributes(h, None, Some(&mut a), Some(&mut how)) }.ok()?;
    how.contains(LWA_ALPHA).then_some(a)
}
/// Undo `clear`. What can be seen comes first and needs no answer.
pub(super) fn solid(h: HWND) {
    unsafe {
        let was = GetPropW(h, CLEAR).0 as isize;
        if was == 0 {
            return;
        }
        let _ = SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA);
        if was == WAS_PLAIN {
            SetWindowLongPtrW(h, GWL_EXSTYLE, GetWindowLongPtrW(h, GWL_EXSTYLE) & !(WS_EX_LAYERED.0 as isize));
        }
        let _ = RemovePropW(h, CLEAR);
    }
}

