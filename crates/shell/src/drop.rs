//! Files and text dragged onto the bar from other programs.
use crate::drop_policy::{self, Origin, Payload, Policy};
use crate::win::{Ev, push};
use smooth_platform::util::hwnd;
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::*;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::{MK_LBUTTON, MK_SHIFT, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::*;
use windows::core::*;

static NEXT_DRAG: AtomicU64 = AtomicU64::new(0);
const SOURCE_EFFECTS: u32 = DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0 | DROPEFFECT_LINK.0;
const MAX_DROP_FILES: usize = 500;
const MAX_PATH_UNITS: usize = 32_767;
const MAX_FILE_BYTES: usize = 8 * 1024 * 1024;
// The Stash already limits decoded UTF-8 text; bound the HGLOBAL before copying it too.
const MAX_TEXT_BYTES: usize = 400_016;
const MAX_TEXT_UTF8: usize = 200_000;

#[implement(IDropTarget)]
struct Target {
    win: isize,
    /// Whether there is anything we can keep in what is being dragged.
    good: Cell<bool>,
    serial: Cell<u64>,
    source_effects: Cell<u32>,
}

fn format(cf: CLIPBOARD_FORMAT) -> FORMATETC {
    FORMATETC { cfFormat: cf.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 }
}
/// GetData may pump messages while waiting on the source. Check consent again
/// before reading the returned memory, not merely before committing the result.
/// Release the medium even if permission was revoked during the call.
fn medium<T>(d: &IDataObject, cf: CLIPBOARD_FORMAT, authorized: &impl Fn() -> bool, decode: impl FnOnce(HGLOBAL) -> Option<T>) -> Option<T> {
    if !authorized() {
        return None;
    }
    unsafe {
        let mut m = d.GetData(&format(cf)).ok()?;
        let v = if authorized() && m.tymed == TYMED_HGLOBAL.0 as u32 { decode(m.u.hGlobal) } else { None };
        ReleaseStgMedium(&mut m);
        v
    }
}

/// Validate the DROPFILES header and complete bounded multistring before letting
/// Shell interpret it. An invalid/truncated list must not produce a partial copy.
fn file_list_count(b: &[u8]) -> Option<usize> {
    let u32_at = |i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
    let offset = u32_at(0)? as usize;
    let wide = u32_at(16)? != 0;
    if offset < 20 || (wide && offset % 2 != 0) {
        return None;
    }
    let paths = b.get(offset..)?;
    let mut count = 0;
    let mut len = 0;
    let mut add = |unit| {
        if unit != 0 {
            len += 1;
            if len > MAX_PATH_UNITS {
                return Some(None);
            }
        } else if len > 0 {
            count += 1;
            if count > MAX_DROP_FILES {
                return Some(None);
            }
            len = 0;
        } else {
            return Some((count > 0).then_some(count));
        }
        None
    };
    if wide {
        for unit in paths.chunks_exact(2) {
            if let Some(result) = add(u16::from_le_bytes([unit[0], unit[1]])) {
                return result;
            }
        }
    } else {
        for &unit in paths {
            if let Some(result) = add(unit as u16) {
                return result;
            }
        }
    }
    None
}
fn files(d: &IDataObject, authorized: &impl Fn() -> bool) -> Option<Vec<String>> {
    medium(d, CF_HDROP, authorized, |g| unsafe {
        let size = GlobalSize(g);
        if !(22..=MAX_FILE_BYTES).contains(&size) {
            return None;
        }
        let p = GlobalLock(g).cast::<u8>();
        if p.is_null() {
            return None;
        }
        let count = file_list_count(std::slice::from_raw_parts(p, size));
        let _ = GlobalUnlock(g);
        let count = count?;
        // Ask Shell to perform its native ANSI/Unicode path conversion only
        // after we have validated the source allocation's bounded path list.
        let drop = HDROP(g.0);
        if DragQueryFileW(drop, u32::MAX, None) as usize != count {
            return None;
        }
        let mut out = Vec::with_capacity(count);
        for i in 0..count as u32 {
            let n = DragQueryFileW(drop, i, None) as usize;
            if !(1..=MAX_PATH_UNITS).contains(&n) {
                return None;
            }
            let mut buf = vec![0u16; n + 1];
            if DragQueryFileW(drop, i, Some(&mut buf)) as usize != n {
                return None;
            }
            let path = smooth_platform::util::text(&buf);
            if path.is_empty() {
                return None;
            }
            out.push(path);
        }
        Some(out)
    })
}
fn text(d: &IDataObject, authorized: &impl Fn() -> bool) -> Option<String> {
    medium(d, CF_UNICODETEXT, authorized, |g| unsafe {
        let size = GlobalSize(g);
        if !(2..=MAX_TEXT_BYTES).contains(&size) {
            return None;
        }
        let p = GlobalLock(g).cast::<u16>();
        if p.is_null() {
            return None;
        }
        let units = std::slice::from_raw_parts(p, size / 2);
        let result = units.iter().position(|&c| c == 0).map(|n| String::from_utf16_lossy(&units[..n]));
        let _ = GlobalUnlock(g);
        result.filter(|t| !t.trim().is_empty() && t.len() < MAX_TEXT_UTF8)
    })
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
        if policy.copies() { DROPEFFECT_COPY } else { DROPEFFECT_NONE }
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
        let supported = unsafe {
            !crate::take::OURS.load(Relaxed)
                && self.source_effects.get() != 0
                && d.as_ref().is_some_and(|d| d.QueryGetData(&format(CF_HDROP)).is_ok() || (origin == self.origin() && d.QueryGetData(&format(CF_UNICODETEXT)).is_ok()))
        };
        if origin != self.origin() {
            *out = DROPEFFECT_NONE;
            return Ok(());
        }
        self.good.set(supported);
        let policy = self.route(pt, allowed, keys);
        *out = Target::effect(policy);
        self.moved(origin, pt, policy, allowed.0, keys);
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
        self.moved(origin, pt, policy, allowed.0, keys);
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        self.end();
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
            let authorized = || origin.is_some() && origin == self.origin() && self.route(pt, allowed, keys).copies();
            // Availability checks are also external COM calls. Prefer the
            // advertised file payload, without speculative/fallback reads of
            // text from a malformed or rejected file drop.
            if unsafe { d.QueryGetData(&format(CF_HDROP)).is_ok() } {
                files(d, &authorized).map(Payload::Files)
            } else if authorized() && unsafe { d.QueryGetData(&format(CF_UNICODETEXT)).is_ok() } {
                text(d, &authorized).map(Payload::Text)
            } else {
                None
            }
        });
        // ReleaseStgMedium can also run source-side code; recheck before enqueue.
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
        // Optional Shell drag-image helpers can themselves request data from the
        // source. Keep ordinary OLE COPY/NONE feedback, not an extra reader.
        let t: IDropTarget = Target { win, good: Cell::new(false), serial: Cell::new(0), source_effects: Cell::new(0) }.into();
        let _ = RegisterDragDrop(hwnd(win), &t);
    }
}
pub fn refuse(win: isize) {
    unsafe {
        let _ = RevokeDragDrop(hwnd(win));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::{ClickLayer, ClickMap, ClickPage, ClickPolicy, ClickSpot};
    use smooth_core::rect;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize},
    };
    use windows::Win32::System::Memory::*;
    use windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow;

    #[implement(IDataObject)]
    struct Fixture {
        reads: Arc<AtomicUsize>,
        revoke: Arc<AtomicBool>,
        oversized: Arc<AtomicBool>,
        file_mode: Arc<AtomicUsize>,
    }
    impl IDataObject_Impl for Fixture_Impl {
        fn GetData(&self, f: *const FORMATETC) -> Result<STGMEDIUM> {
            self.reads.fetch_add(1, Relaxed);
            let cf = unsafe { f.as_ref() }.map(|f| f.cfFormat).unwrap_or(0);
            let file_mode = self.file_mode.load(Relaxed);
            if cf != CF_UNICODETEXT.0 && (cf != CF_HDROP.0 || file_mode == 0) {
                return Err(DV_E_FORMATETC.into());
            }
            let payload: Vec<u8> = if cf == CF_HDROP.0 {
                let mut b = vec![0; 20];
                b[0..4].copy_from_slice(&(if file_mode == 1 { 20u32 } else { u32::MAX }).to_le_bytes());
                b[16] = 1;
                b.extend("C:\\disposable-fixture.txt\0D:\\disposable-fixture-2.txt\0\0".encode_utf16().flat_map(u16::to_le_bytes));
                b
            } else {
                "disposable synthetic drop fixture".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
            };
            unsafe {
                let bytes = if self.oversized.load(Relaxed) { MAX_TEXT_BYTES + 512 } else { payload.len() };
                let g = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes)?;
                let p = GlobalLock(g).cast::<u8>();
                if p.is_null() {
                    let _ = GlobalFree(Some(g));
                    return Err(E_OUTOFMEMORY.into());
                }
                std::ptr::copy_nonoverlapping(payload.as_ptr(), p, payload.len());
                let _ = GlobalUnlock(g);
                if self.revoke.load(Relaxed) {
                    crate::win::set_drop_access(false, true);
                }
                Ok(STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: g }, ..Default::default() })
            }
        }
        fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn QueryGetData(&self, f: *const FORMATETC) -> HRESULT {
            if unsafe { f.as_ref() }.is_some_and(|f| f.cfFormat == CF_UNICODETEXT.0 || (f.cfFormat == CF_HDROP.0 && self.file_mode.load(Relaxed) != 0)) { S_OK } else { DV_E_FORMATETC }
        }
        fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, _: *mut FORMATETC) -> HRESULT {
            E_NOTIMPL
        }
        fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn EnumFormatEtc(&self, _: u32) -> Result<IEnumFORMATETC> {
            Err(E_NOTIMPL.into())
        }
        fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> Result<u32> {
            Err(E_NOTIMPL.into())
        }
        fn DUnadvise(&self, _: u32) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
            Err(E_NOTIMPL.into())
        }
    }

    #[test]
    #[ignore = "direct isolated COM mock callbacks; no OLE drag loop, cursor, registration, or real payload"]
    fn synthetic_com_effect_and_getdata_follow_destination_source_and_consent() -> Result<()> {
        unsafe {
            OleInitialize(None)?;
        }
        // Read-only screen/client coordinate conversion. The object is never
        // registered on the desktop HWND or connected to any real drag loop.
        let h = unsafe { GetDesktopWindow() };
        let win = smooth_platform::util::id(h);
        let mut p = POINT { x: 50, y: 50 };
        assert!(unsafe { ScreenToClient(h, &mut p) }.as_bool());
        crate::win::publish_click_map(
            win,
            ClickMap {
                scale: 1.,
                desktop: None,
                layers: vec![ClickLayer {
                    rect: rect(p.x as f32, p.y as f32, 60., 30.),
                    edge: None,
                    page: ClickPage {
                        chrome: vec![ClickSpot { rect: rect(20., 0., 20., 30.), policy: ClickPolicy::App, drop: Policy::Hover }],
                        body: None,
                        stash: Some((rect(0., 0., 20., 30.), Policy::Stash)),
                    },
                }],
            },
        );
        let reads = Arc::new(AtomicUsize::new(0));
        let revoke = Arc::new(AtomicBool::new(false));
        let oversized = Arc::new(AtomicBool::new(false));
        let file_mode = Arc::new(AtomicUsize::new(0));
        let data: IDataObject = Fixture { reads: reads.clone(), revoke: revoke.clone(), oversized: oversized.clone(), file_mode: file_mode.clone() }.into();
        let target: IDropTarget = Target { win, good: Cell::new(false), serial: Cell::new(0), source_effects: Cell::new(0) }.into();
        let both = DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0);
        for (x, enabled, enter, drop_effect, keys, revoked, excessive, accepted, expected_reads) in [
            (75, true, both, both, MK_LBUTTON, false, false, false, 0),  // app hover
            (105, true, both, both, MK_LBUTTON, false, false, false, 0), // blank/outside
            (55, false, both, both, MK_LBUTTON, false, false, false, 0), // disabled
            (55, true, DROPEFFECT_MOVE, DROPEFFECT_MOVE, MK_LBUTTON, false, false, false, 0),
            (55, true, both, DROPEFFECT_MOVE, MK_LBUTTON, false, false, false, 0),
            (55, true, both, both, MK_LBUTTON | MK_SHIFT, false, false, false, 0),
            (55, true, both, both, MK_LBUTTON, true, false, false, 1), // revocation during GetData
            (55, true, both, both, MK_LBUTTON, false, true, false, 1), // oversized HGLOBAL
            (55, true, both, both, MK_LBUTTON, false, false, true, 1),
        ] {
            crate::win::set_drop_access(enabled, true);
            reads.store(0, Relaxed);
            revoke.store(revoked, Relaxed);
            oversized.store(excessive, Relaxed);
            let pt = POINTL { x, y: 55 };
            let mut effect = enter;
            unsafe {
                target.DragEnter(&data, keys, pt, &mut effect)?;
            }
            assert_eq!(reads.load(Relaxed), 0, "format probes cannot read dropped text");
            let mut current = drop_effect;
            unsafe {
                target.Drop(&data, keys, pt, &mut current)?;
            }
            assert_eq!(current, if accepted { DROPEFFECT_COPY } else { DROPEFFECT_NONE });
            let mut payloads = vec![];
            while let Some(e) = crate::win::next() {
                if let Ev::Drop(_, payload) = e {
                    payloads.push(payload);
                }
            }
            if accepted {
                assert_eq!(payloads, vec![Payload::Text("disposable synthetic drop fixture".into())]);
            } else {
                assert!(payloads.is_empty());
            }
            assert_eq!(reads.load(Relaxed), expected_reads, "only the advertised authorized medium is requested");
        }
        // Independently prove that consent revocation during GetData prevents
        // the decoder itself, not just sending the final event.
        reads.store(0, Relaxed);
        revoke.store(false, Relaxed);
        let decoded = Cell::new(false);
        let value = medium(&data, CF_UNICODETEXT, &|| reads.load(Relaxed) == 0, |_| {
            decoded.set(true);
            Some(())
        });
        assert_eq!(value, None);
        assert!(!decoded.get());
        assert_eq!(reads.load(Relaxed), 1);
        // Both file and text formats are advertised; only the genuine file
        // format may be fetched. A malformed file list cannot silently fall
        // back to importing some different text from the source.
        for mode in [1, 2] {
            crate::win::set_drop_access(true, true);
            file_mode.store(mode, Relaxed);
            reads.store(0, Relaxed);
            let pt = POINTL { x: 55, y: 55 };
            let mut enter = both;
            unsafe {
                target.DragEnter(&data, MK_LBUTTON, pt, &mut enter)?;
            }
            assert_eq!(reads.load(Relaxed), 0);
            let mut effect = both;
            unsafe {
                target.Drop(&data, MODIFIERKEYS_FLAGS(0), pt, &mut effect)?;
            }
            let mut payloads = vec![];
            while let Some(e) = crate::win::next() {
                if let Ev::Drop(_, payload) = e {
                    payloads.push(payload);
                }
            }
            assert_eq!(reads.load(Relaxed), 1);
            if mode == 1 {
                assert_eq!(effect, DROPEFFECT_COPY);
                assert_eq!(payloads, vec![Payload::Files(vec!["C:\\disposable-fixture.txt".into(), "D:\\disposable-fixture-2.txt".into()])]);
            } else {
                assert_eq!(effect, DROPEFFECT_NONE);
                assert!(payloads.is_empty());
            }
        }
        crate::win::set_drop_access(false, false);
        unsafe {
            OleUninitialize();
        }
        Ok(())
    }

    #[test]
    fn dropfiles_list_requires_complete_bounded_header_paths_and_terminator() {
        fn header(wide: bool) -> Vec<u8> {
            let mut b = vec![0; 20];
            b[0..4].copy_from_slice(&20u32.to_le_bytes());
            b[16] = wide as u8;
            b
        }
        let mut ansi = header(false);
        ansi.extend(b"C:\\synthetic.txt\0D:\\another.txt\0\0");
        assert_eq!(file_list_count(&ansi), Some(2));
        ansi.pop();
        assert_eq!(file_list_count(&ansi), None); // missing list terminator
        let mut wide = header(true);
        wide.extend("C:\\fixture.txt\0\0".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(file_list_count(&wide), Some(1));
        wide[0] = 21;
        assert_eq!(file_list_count(&wide), None); // unaligned offset
        let mut long = header(false);
        long.extend(std::iter::repeat_n(b'a', MAX_PATH_UNITS + 1));
        long.extend([0, 0]);
        assert_eq!(file_list_count(&long), None);
        let mut many = header(false);
        for _ in 0..=MAX_DROP_FILES {
            many.extend(b"x\0");
        }
        many.push(0);
        assert_eq!(file_list_count(&many), None);
    }
}
