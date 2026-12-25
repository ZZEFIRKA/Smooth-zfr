//! Files and text dragged onto the bar from other programs.
use crate::drop_policy::{self, Origin, Payload, Policy};
use crate::win::{push, Ev};
use smooth_platform::clipboard;
use smooth_platform::util::hwnd;
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::{MK_LBUTTON, MK_SHIFT, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::*;

static NEXT_DRAG: AtomicU64 = AtomicU64::new(0);
const SOURCE_EFFECTS: u32 = DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0 | DROPEFFECT_LINK.0;

#[implement(IDropTarget)]
struct Target {
    win: isize,
    /// Whether there is anything we can keep in what is being dragged.
    good: Cell<bool>,
    serial: Cell<u64>,
    source_effects: Cell<u32>,
    /// Draws the dragged picture under the pointer, as Explorer does.
    helper: Option<IDropTargetHelper>,
}

fn format(cf: CLIPBOARD_FORMAT) -> FORMATETC {
    FORMATETC { cfFormat: cf.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 }
}
fn files(d: &IDataObject) -> Vec<String> {
    unsafe {
        let Ok(mut m) = d.GetData(&format(CF_HDROP)) else { return vec![] };
        let v = if m.tymed == TYMED_HGLOBAL.0 as u32 { clipboard::dropped(HDROP(m.u.hGlobal.0)) } else { vec![] };
        ReleaseStgMedium(&mut m);
        v
    }
}
fn text(d: &IDataObject) -> Option<String> {
    unsafe {
        let mut m = d.GetData(&format(CF_UNICODETEXT)).ok()?;
        let s = if m.tymed == TYMED_HGLOBAL.0 as u32 { clipboard::text_in(m.u.hGlobal) } else { None };
        ReleaseStgMedium(&mut m);
        s
    }
}

impl Target {
    fn over(&self, pt: &POINTL) -> Option<(i32, i32)> {
        let mut p = POINT { x: pt.x, y: pt.y };
        unsafe { ScreenToClient(hwnd(self.win), &mut p).as_bool().then_some((p.x, p.y)) }
    }
    fn origin(&self) -> Option<Origin> {
        let serial = self.serial.get();
        (serial != 0).then_some(Origin { win: self.win, serial })
    }
    fn route(&self, pt: &POINTL, allowed: DROPEFFECT, keys: MODIFIERKEYS_FLAGS) -> Policy {
        if self.origin().is_none() {
            return Policy::Reject;
        }
        let Some((x, y)) = self.over(pt) else {
            return Policy::Reject;
        };
        let allowed = allowed.0 & self.source_effects.get() & SOURCE_EFFECTS;
        drop_policy::route(
            crate::win::drop_at(self.win, x, y),
            self.good.get(),
            crate::take::OURS.load(Relaxed),
            allowed != 0,
            allowed & DROPEFFECT_COPY.0 != 0 && !keys.contains(MK_SHIFT),
            keys.contains(MK_LBUTTON),
        )
    }
    fn effect(policy: Policy) -> DROPEFFECT {
        if policy.copies() {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        }
    }
    fn moved(&self, origin: Option<Origin>, pt: &POINTL, policy: Policy, allowed: u32, keys: MODIFIERKEYS_FLAGS) {
        if origin != self.origin() {
            return;
        }
        let intent = self.good.get() && !crate::take::OURS.load(Relaxed) && self.source_effects.get() & allowed & SOURCE_EFFECTS != 0 && keys.contains(MK_LBUTTON);
        if let Some(origin) = origin {
            if let Some(at) = self.over(pt) {
                push(Ev::Drag(origin, Some(at), policy, intent));
            } else {
                self.end_origin(Some(origin));
            }
        }
    }
    fn end_origin(&self, origin: Option<Origin>) {
        if origin != self.origin() {
            return;
        }
        if let Some(origin) = origin {
            push(Ev::Drag(origin, None, Policy::Reject, false));
        }
        self.serial.set(0);
        self.good.set(false);
        self.source_effects.set(0);
    }
    fn end(&self) {
        self.end_origin(self.origin());
    }
}
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, d: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, out: *mut DROPEFFECT) -> Result<()> {
        let Some(out) = (unsafe { out.as_mut() }) else {
            self.end();
            return Ok(());
        };
        self.end();
        self.serial.set(NEXT_DRAG.fetch_add(1, Relaxed).wrapping_add(1));
        self.source_effects.set(out.0 & SOURCE_EFFECTS);
        let origin = self.origin();
        let allowed = *out;
        // Query format availability only; no text or paths are requested on entry.
        let supported =
            unsafe { !crate::take::OURS.load(Relaxed) && self.source_effects.get() != 0 && d.as_ref().is_some_and(|d| [CF_HDROP, CF_UNICODETEXT].iter().any(|f| d.QueryGetData(&format(*f)).is_ok())) };
        if origin != self.origin() {
            *out = DROPEFFECT_NONE;
            return Ok(());
        }
        self.good.set(supported);
        let policy = self.route(pt, allowed, keys);
        *out = Target::effect(policy);
        if let (Some(h), Some(d)) = (&self.helper, d.as_ref()) {
            unsafe {
                let _ = h.DragEnter(hwnd(self.win), d, &POINT { x: pt.x, y: pt.y }, *out);
            }
        }
        if origin == self.origin() {
            let p = self.route(pt, allowed, keys);
            *out = Target::effect(p);
            self.moved(origin, pt, p, allowed.0, keys);
        } else {
            *out = DROPEFFECT_NONE;
        }
        Ok(())
    }
    fn DragOver(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, out: *mut DROPEFFECT) -> Result<()> {
        let Some(out) = (unsafe { out.as_mut() }) else {
            self.end();
            return Ok(());
        };
        let origin = self.origin();
        let allowed = *out;
        let policy = self.route(pt, allowed, keys);
        *out = Target::effect(policy);
        if let Some(h) = &self.helper {
            unsafe {
                let _ = h.DragOver(&POINT { x: pt.x, y: pt.y }, *out);
            }
        }
        if origin == self.origin() {
            let p = self.route(pt, allowed, keys);
            *out = Target::effect(p);
            self.moved(origin, pt, p, allowed.0, keys);
        } else {
            *out = DROPEFFECT_NONE;
        }
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        let origin = self.origin();
        if let Some(h) = &self.helper {
            unsafe {
                let _ = h.DragLeave();
            }
        }
        self.end_origin(origin);
        Ok(())
    }
    fn Drop(&self, d: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, out: *mut DROPEFFECT) -> Result<()> {
        let Some(out) = (unsafe { out.as_mut() }) else {
            self.end();
            return Ok(());
        };
        // Re-evaluate the latest actual destination and source effect. A
        // hovered app tile never calls GetData, and a reentrant COM source may
        // not deliver an old payload into a replacement gesture.
        let origin = self.origin();
        let allowed = *out;
        let policy = self.route(pt, allowed, keys);
        let payload = drop_policy::read_copy(policy, || {
            let d = d.as_ref()?;
            let f = files(d);
            if !f.is_empty() {
                Some(Payload::Files(f))
            } else if origin == self.origin() && self.route(pt, allowed, keys).copies() {
                text(d).filter(|s| !s.trim().is_empty()).map(Payload::Text)
            } else {
                None
            }
        });
        let payload = drop_policy::confirm_copy(payload, origin, self.origin(), self.route(pt, allowed, keys));
        *out = if payload.is_some() { DROPEFFECT_COPY } else { DROPEFFECT_NONE };
        if origin == self.origin() {
            if let (Some(h), Some(d)) = (&self.helper, d.as_ref()) {
                unsafe {
                    let _ = h.Drop(d, &POINT { x: pt.x, y: pt.y }, *out);
                }
            }
        }
        let payload = drop_policy::confirm_copy(payload, origin, self.origin(), self.route(pt, allowed, keys));
        *out = if payload.is_some() { DROPEFFECT_COPY } else { DROPEFFECT_NONE };
        if let (Some(origin), Some(payload)) = (origin, payload) {
            push(Ev::Drop(origin, payload));
        }
        self.end_origin(origin);
        Ok(())
    }
}
/// Let things be dropped on a window.
pub fn accept(win: isize) {
    unsafe {
        let helper = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok();
        let t: IDropTarget = Target { win, good: Cell::new(false), serial: Cell::new(0), source_effects: Cell::new(0), helper }.into();
        let _ = RegisterDragDrop(hwnd(win), &t);
    }
}
pub fn refuse(win: isize) {
    unsafe {
        let _ = RevokeDragDrop(hwnd(win));
    }
}
