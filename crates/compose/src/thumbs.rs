//! Live pictures of other windows, drawn by the window manager on top of everything else in ours.
use smooth_shapes::{rect, Rect};
use std::ffi::c_void;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, IsWindow, IsWindowVisible};
use windows_numerics::Matrix3x2;

type Shared = unsafe extern "system" fn(HWND, HWND, u32, *const DWM_THUMBNAIL_PROPERTIES, *mut c_void, *mut *mut c_void, *mut isize) -> HRESULT;

/// Not in the documentation, but what the system's own window switcher is made of. Without it
/// the pictures still work, only their corners are square.
fn shared() -> Option<Shared> {
    unsafe {
        let f = GetProcAddress(GetModuleHandleW(w!("dwmapi.dll")).ok()?, PCSTR(147 as _))?;
        Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, Shared>(f))
    }
}

struct Tree {
    dev: IDCompositionDesktopDevice,
    host: IDCompositionVisual2,
    _target: IDCompositionTarget,
}

impl Tree {
    fn new(win: HWND) -> Option<Self> {
        unsafe {
            (|| -> Result<Self> {
                let dev: IDCompositionDesktopDevice = DCompositionCreateDevice2(None)?;
                let _target = dev.CreateTargetForHwnd(win, true)?;
                let host = dev.CreateVisual()?;
                _target.SetRoot(&host)?;
                Ok(Self { dev, host, _target })
            })().ok()
        }
    }
    fn commit(&self) -> bool { unsafe { self.dev.Commit() }.is_ok() }
    /// A separate thumbnail tree can lose its device even while the main
    /// compositor remains usable. If the legacy check is unavailable, an
    /// actual commit (also on an unchanged list) is our best proof.
    fn valid(&self, require_proof: bool) -> bool {
        match self.dev.cast::<IDCompositionDevice>() {
            Ok(device) => unsafe { device.CheckDeviceState() }.is_ok_and(|ok| ok.as_bool()),
            Err(_) => !require_proof || self.commit(),
        }
    }
}

/// The current rendered scope supplies the actual HWND-owner PID. A stale
/// or recycled source must not acquire a new thumbnail just to recover a
/// lost compositor; leave its existing card/icon fallback instead.
fn source_live(source: isize, expected: u32) -> bool {
    if source == 0 || expected == 0 { return false; }
    unsafe {
        let w = HWND(source as _);
        let mut pid = 0;
        IsWindow(Some(w)).as_bool() && IsWindowVisible(w).as_bool()
            && GetWindowThreadProcessId(w, Some(&mut pid)) != 0 && pid == expected
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Recovery { Done, Rebuild, Plain }
fn after_commit(ok: bool, rebuilt: bool) -> Recovery {
    if ok { Recovery::Done } else if rebuilt { Recovery::Plain } else { Recovery::Rebuild }
}
fn settled(healthy: bool, exact: bool, sources_live: bool) -> bool { healthy && exact && sources_live }

pub struct Thumbs {
    allow_rounded: bool,
    win: HWND,
    tree: Option<Tree>,
    shown: Vec<Pic>,
}

struct Pic {
    source: isize,
    pid: u32,
    /// The place it was given, and the part of it that it fills.
    at: Rect,
    fills: Rect,
    k: f32,
    id: isize,
    /// Only with rounded corners.
    page: Option<IDCompositionVisual2>,
}

impl Thumbs {
    pub fn new(win: isize, allow_rounded: bool) -> Thumbs {
        Thumbs { allow_rounded, win: HWND(win as _), tree: None, shown: vec![] }
    }
    fn tree(&mut self) -> Option<&Tree> {
        if self.tree.is_none() { self.tree = Tree::new(self.win); }
        self.tree.as_ref()
    }
    fn tree_valid(&self, require_proof: bool) -> bool { self.tree.as_ref().is_none_or(|t| t.valid(require_proof)) }
    pub fn healthy(&self) -> bool {
        self.tree_valid(true) && self.shown.iter().filter(|p| p.page.is_none()).all(|p|
            unsafe { DwmQueryThumbnailSourceSize(p.id) }.is_ok_and(|size| size.cx > 0 && size.cy > 0))
    }
    /// Do not keep old visual objects attached to a new device. Unregister
    /// our exact owned DWM ids and detach their visual while the *old* tree
    /// is still alive; only then release that tree. No cached request replay.
    pub fn recover(&mut self) {
        let detached = self.shown.iter().any(|p| p.page.is_some());
        for p in std::mem::take(&mut self.shown) { self.drop_pic(p); }
        // If the old tree is still usable, publish its queued visual removals
        // once before releasing the target. Failure is cleanup-only; it must
        // not trigger another rebuild or another attempt on the old tree.
        if detached {
            if let Some(t) = self.tree.as_ref().filter(|t| t.valid(false)) { let _ = t.commit(); }
        }
        self.tree = None;
    }
    /// Show the current scoped (HWND, raw owner PID, physical pixel rect)
    /// list in our existing destination, never restore or capture a window.
    pub fn show(&mut self, list: &[(isize, u32, Rect)], radius: f32) {
        if list.is_empty() { self.clear(); return; }
        if !self.tree_valid(false) { self.recover(); }
        let exact = self.shown.len() == list.len() && self.shown.iter().zip(list).all(|(a, b)|
            a.source == b.0 && a.pid == b.1 && a.at == b.2);
        if exact {
            if settled(self.healthy(), true, list.iter().all(|(h, pid, _)| source_live(*h, *pid))) { return; }
            self.recover();
        }
        self.apply(list, radius, self.allow_rounded);
        let mut rebuilt = false;
        loop {
            let committed = self.tree.as_ref().is_none_or(Tree::commit);
            match after_commit(committed, rebuilt) {
                Recovery::Done => break,
                Recovery::Rebuild => {
                    rebuilt = true;
                    self.recover();
                    self.apply(list, radius, self.allow_rounded);
                }
                Recovery::Plain => {
                    self.recover();
                    self.apply(list, radius, false);
                    break;
                }
            }
        }
        // No requested-list cache: a failed registration/update is absent
        // from `shown`, so an identical later current frame can retry.
    }
    fn apply(&mut self, list: &[(isize, u32, Rect)], radius: f32, rounded: bool) {
        let mut old = std::mem::take(&mut self.shown);
        for (source, pid, at) in list {
            if !source_live(*source, *pid) { continue; }
            // Starting over makes it blink, so reuse only the exact live
            // source/owner. Rounding may have changed its size by one pixel.
            let same = |p: &Pic| p.source == *source && p.pid == *pid
                && (p.at.w - at.w).abs() < 1.5 && (p.at.h - at.h).abs() < 1.5;
            let pic = if let Some(i) = old.iter().position(same) {
                let mut p = old.remove(i);
                if p.move_to(*at) && source_live(*source, *pid) { Some(p) } else {
                    self.drop_pic(p);
                    self.add(*source, *pid, *at, radius, rounded)
                }
            } else { self.add(*source, *pid, *at, radius, rounded) };
            self.shown.extend(pic);
        }
        for p in old { self.drop_pic(p); }
    }
    pub fn clear(&mut self) {
        if self.shown.is_empty() { return; }
        for p in std::mem::take(&mut self.shown) { self.drop_pic(p); }
        if self.tree.as_ref().is_some_and(|t| !t.valid(false) || !t.commit()) { self.tree = None; }
    }
    fn drop_pic(&self, p: Pic) {
        unsafe {
            let _ = DwmUnregisterThumbnail(p.id);
            if let (Some(v), Some(t)) = (p.page, &self.tree) {
                let _ = t.host.RemoveVisual(&v);
            }
        }
    }
    fn add(&mut self, src: isize, pid: u32, at: Rect, radius: f32, rounded: bool) -> Option<Pic> {
        if !source_live(src, pid) || !at.w.is_finite() || !at.h.is_finite() || at.w <= 0.0 || at.h <= 0.0 { return None; }
        let win = self.win;
        let source = HWND(src as _);
        unsafe {
            let plain = DwmRegisterThumbnail(win, source).ok()?;
            let size = DwmQueryThumbnailSourceSize(plain).unwrap_or_default();
            if size.cx <= 0 || size.cy <= 0 || !source_live(src, pid) {
                let _ = DwmUnregisterThumbnail(plain);
                return None;
            }
            let (w, h) = (size.cx as f32, size.cy as f32);
            let k = (at.w / w).min(at.h / h).min(1.0);
            let q = at.center((w * k).round(), (h * k).round());
            let q = rect(q.x.round(), q.y.round(), q.w, q.h);
            let whole = RECT { left: 0, top: 0, right: size.cx, bottom: size.cy };
            if rounded {
                if let (Some(f), Some(t)) = (shared(), self.tree()) {
                    const ENABLE_3D: u32 = 0x400_0000;
                    let p = DWM_THUMBNAIL_PROPERTIES {
                        dwFlags: DWM_TNP_VISIBLE | DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_OPACITY | ENABLE_3D,
                        rcDestination: whole,
                        rcSource: whole,
                        opacity: 255,
                        fVisible: true.into(),
                        ..Default::default()
                    };
                    let (mut v, mut id) = (std::ptr::null_mut(), 0isize);
                    if f(win, source, 2, &p, t.dev.as_raw(), &mut v, &mut id).is_ok() {
                        if !v.is_null() {
                            let v = IUnknown::from_raw(v);
                            if id != 0 && source_live(src, pid) {
                                if let Ok(page) = place(t, &v, q, k, (w, h), radius) {
                                    if source_live(src, pid) {
                                        let _ = DwmUnregisterThumbnail(plain);
                                        return Some(Pic { source: src, pid, at, fills: q, k, id, page: Some(page) });
                                    }
                                    let _ = t.host.RemoveVisual(&page);
                                }
                            }
                        }
                        if id != 0 { let _ = DwmUnregisterThumbnail(id); }
                    }
                }
            }
            let p = Pic { source: src, pid, at, fills: q, k, id: plain, page: None };
            if source_live(src, pid) && p.put() && source_live(src, pid) { Some(p) } else {
                let _ = DwmUnregisterThumbnail(plain);
                None
            }
        }
    }
}

impl Pic {
    fn move_to(&mut self, at: Rect) -> bool {
        self.fills = self.fills.offset(at.x - self.at.x, at.y - self.at.y);
        self.at = at;
        self.put()
    }
    fn put(&self) -> bool {
        let q = self.fills;
        unsafe {
            match &self.page {
                Some(v) => v.SetTransform2(&Matrix3x2 { M11: self.k, M12: 0.0, M21: 0.0, M22: self.k, M31: q.x, M32: q.y }),
                None => {
                    let to = RECT { left: q.x as i32, top: q.y as i32, right: q.right() as i32, bottom: q.bottom() as i32 };
                    let p = DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_VISIBLE | DWM_TNP_RECTDESTINATION, rcDestination: to, fVisible: true.into(), ..Default::default() };
                    DwmUpdateThumbnailProperties(self.id, &p)
                }
            }.is_ok()
        }
    }
}

fn place(t: &Tree, v: &IUnknown, at: Rect, k: f32, size: (f32, f32), radius: f32) -> Result<IDCompositionVisual2> {
    unsafe {
        let v: IDCompositionVisual2 = v.cast()?;
        let clip = t.dev.CreateRectangleClip()?;
        clip.SetLeft2(0.0)?;
        clip.SetTop2(0.0)?;
        clip.SetRight2(size.0)?;
        clip.SetBottom2(size.1)?;
        let q = radius / k;
        clip.SetTopLeftRadiusX2(q)?;
        clip.SetTopLeftRadiusY2(q)?;
        clip.SetTopRightRadiusX2(q)?;
        clip.SetTopRightRadiusY2(q)?;
        clip.SetBottomLeftRadiusX2(q)?;
        clip.SetBottomLeftRadiusY2(q)?;
        clip.SetBottomRightRadiusX2(q)?;
        clip.SetBottomRightRadiusY2(q)?;
        let page = t.dev.CreateVisual()?;
        page.SetTransform2(&Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: at.x, M32: at.y })?;
        page.SetClip(&clip)?;
        page.AddVisual(&v, false, None)?;
        t.host.AddVisual(&page, false, None)?;
        Ok(page)
    }
}

impl Drop for Thumbs {
    fn drop(&mut self) { self.recover(); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn same_preview_requires_healthy_device_exact_success_and_live_sources() {
        assert!(settled(true, true, true));
        assert!(!settled(false, true, true), "lost device with identical list must recover");
        assert!(!settled(true, false, true), "failed registration is not cached success");
        assert!(!settled(true, true, false), "recycled HWND cannot be replayed");
    }
    #[test]
    fn thumbnail_commit_failure_has_only_one_rebuild_then_plain_fallback() {
        assert_eq!(after_commit(true, false), Recovery::Done);
        assert_eq!(after_commit(false, false), Recovery::Rebuild);
        assert_eq!(after_commit(true, true), Recovery::Done);
        assert_eq!(after_commit(false, true), Recovery::Plain);
    }
}
