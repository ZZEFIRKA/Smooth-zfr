//! Separate STA host. Explorer owns file operations. Gallery only enumerates
//! immediate children and requests thumbnails for visible, local images.
#![allow(unsafe_op_in_unsafe_fn)]
use smooth_core::{
    config::{Config, Theme},
    i18n::tr,
};
use smooth_platform::{apps, image::Pixels, util};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, mpsc},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{Com::*, LibraryLoader::GetModuleHandleW, Ole::*},
        UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::{BOOL, HSTRING, Interface, Result, w},
};
const READY: u32 = WM_APP + 37;
const OPEN: u32 = WM_APP + 38;
#[derive(Debug)]
struct Entry {
    path: PathBuf,
    name: String,
    folder: bool,
}
fn picture(p: &Path) -> bool {
    matches!(p.extension().and_then(|v| v.to_str()).unwrap_or("").to_ascii_lowercase().as_str(), "jpg" | "jpeg" | "jfif" | "webp" | "png" | "avif" | "bmp" | "gif" | "tif" | "tiff" | "heic")
}
fn scan(dir: &Path) -> std::io::Result<Vec<Entry>> {
    use std::os::windows::fs::MetadataExt;
    let mut list = Vec::new();
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let Ok(m) = e.metadata() else { continue };
        if m.file_attributes() & (2 | 4 | 0x400 | 0x1000 | 0x400000) != 0 {
            continue;
        }
        let path = e.path();
        if m.is_dir() || picture(&path) {
            list.push(Entry { path, name: e.file_name().to_string_lossy().into_owned(), folder: m.is_dir() });
        }
    }
    list.sort_unstable_by(|a, b| b.folder.cmp(&a.folder).then(a.name.cmp(&b.name)));
    Ok(list)
}
enum Reply {
    Rows(u64, std::io::Result<Vec<Entry>>),
    Image(u64, usize, Option<Pixels>),
}
type Job = (u64, usize, PathBuf);
struct Loader {
    queue: Arc<(Mutex<VecDeque<Job>>, Condvar)>,
    tx: mpsc::SyncSender<Reply>,
    rx: mpsc::Receiver<Reply>,
}
impl Loader {
    fn new(h: isize, px: i32) -> Self {
        let (tx, rx) = mpsc::sync_channel(32);
        let queue: Arc<(Mutex<VecDeque<Job>>, Condvar)> = Default::default();
        for _ in 0..4 {
            let q = queue.clone();
            let t = tx.clone();
            util::thread("visible files", move || {
                loop {
                    let (epoch, index, path) = {
                        let mut guard = q.0.lock().unwrap();
                        while guard.is_empty() {
                            guard = q.1.wait(guard).unwrap();
                        }
                        guard.pop_front().unwrap()
                    };
                    let image = path.to_str().and_then(|p| apps::preview(p, px));
                    if t.send(Reply::Image(epoch, index, image)).is_err() {
                        break;
                    }
                    unsafe {
                        let _ = PostMessageW(Some(util::hwnd(h)), READY, WPARAM(0), LPARAM(0));
                    }
                }
            });
        }
        Self { queue, tx, rx }
    }
}
struct Gallery {
    loader: Loader,
    epoch: u64,
    items: Vec<Entry>,
    first: usize,
    cache: HashMap<usize, Option<Pixels>>,
    pending: HashSet<usize>,
    message: String,
    selected: Option<usize>,
}
impl Gallery {
    fn new(h: isize, px: i32) -> Self {
        Self { loader: Loader::new(h, px), epoch: 0, items: vec![], first: 0, cache: HashMap::new(), pending: HashSet::new(), message: String::new(), selected: None }
    }
    fn clear(&mut self) {
        self.epoch += 1;
        self.items.clear();
        self.cache.clear();
        self.pending.clear();
        self.first = 0;
        self.selected = None;
        self.loader.queue.0.lock().unwrap().clear();
    }
    fn load(&mut self, h: isize, path: PathBuf) {
        self.clear();
        self.message = tr("Working…").into();
        let tx = self.loader.tx.clone();
        let epoch = self.epoch;
        util::thread("folder list", move || {
            if tx.send(Reply::Rows(epoch, scan(&path))).is_ok() {
                unsafe {
                    let _ = PostMessageW(Some(util::hwnd(h)), READY, WPARAM(0), LPARAM(0));
                }
            }
        });
    }
    fn receive(&mut self) {
        while let Ok(r) = self.loader.rx.try_recv() {
            match r {
                Reply::Rows(e, result) if e == self.epoch => match result {
                    Ok(v) => {
                        self.items = v;
                        self.message = if self.items.is_empty() { tr("No pictures").into() } else { String::new() };
                    }
                    Err(_) => self.message = tr("Folder unavailable").into(),
                },
                Reply::Image(e, i, p) if e == self.epoch => {
                    self.pending.remove(&i);
                    self.cache.insert(i, p);
                }
                _ => {}
            }
        }
    }
    fn request(&mut self, n: usize) {
        let range = self.first..(self.first + n).min(self.items.len());
        if self.cache.len() > n.max(72) {
            self.cache.retain(|i, _| range.contains(i));
        }
        let mut jobs = self.loader.queue.0.lock().unwrap();
        jobs.retain(|(_, i, _)| {
            if range.contains(i) {
                true
            } else {
                self.pending.remove(i);
                false
            }
        });
        for i in range {
            if !self.items[i].folder && !self.cache.contains_key(&i) && self.pending.insert(i) {
                jobs.push_back((self.epoch, i, self.items[i].path.clone()));
            }
        }
        drop(jobs);
        self.loader.queue.1.notify_all();
    }
}

#[derive(Clone, Copy)]
struct Grid {
    w: i32,
    h: i32,
    top: i32,
    cols: usize,
    rows: usize,
    cell: i32,
    row: i32,
    scale: f32,
}
impl Grid {
    fn new(w: i32, h: i32, tile: u16, labels: bool, scale: f32) -> Self {
        let top = (88. * scale) as i32;
        let cols = ((w - 16) / ((tile.clamp(112, 224) as f32 * scale) as i32).max(1)).max(1) as usize;
        let cell = ((w - 16) / cols as i32).max(1);
        let row = (cell + if labels { (21. * scale) as i32 } else { 0 }).max(1);
        let rows = ((h - top).max(1) as usize).div_ceil(row as usize);
        Self { w, h, top, cols, rows, cell, row, scale }
    }
    fn max_start(&self, len: usize) -> usize {
        len.div_ceil(self.cols).saturating_sub(((self.h - self.top).max(1) / self.row).max(1) as usize) * self.cols
    }
    fn index(&self, x: i32, y: i32) -> Option<usize> {
        if x < 8 || y < self.top || y >= self.h {
            return None;
        }
        let col = ((x - 8) / self.cell) as usize;
        (col < self.cols).then_some(((y - self.top) / self.row) as usize * self.cols + col)
    }
}
struct Window {
    h: HWND,
    browser: IExplorerBrowser,
    gallery: Gallery,
    path: PathBuf,
    grid: Grid,
    tile: u16,
    labels: bool,
    fast: bool,
    dark: bool,
    accent: COLORREF,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
}
thread_local! {static STATE:RefCell<Option<Window>>=const{RefCell::new(None)};}
unsafe fn text(dc: HDC, mut r: RECT, label: &str, c: COLORREF, center: bool) {
    SetTextColor(dc, c);
    SetBkMode(dc, TRANSPARENT);
    let mut t: Vec<_> = label.encode_utf16().collect();
    DrawTextW(dc, &mut t, &mut r, DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX | if center { DT_CENTER } else { DT_LEFT });
}
unsafe fn fill(dc: HDC, r: RECT, c: COLORREF, radius: i32) {
    let brush = CreateSolidBrush(c);
    if radius > 0 {
        let prev = SelectObject(dc, brush.into());
        let pen = SelectObject(dc, GetStockObject(NULL_PEN));
        let _ = RoundRect(dc, r.left, r.top, r.right, r.bottom, radius, radius);
        SelectObject(dc, prev);
        SelectObject(dc, pen);
    } else {
        FillRect(dc, &r, brush);
    }
    let _ = DeleteObject(brush.into());
}
fn box_at(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}
unsafe fn current(browser: &IExplorerBrowser) -> Result<PathBuf> {
    let view: IFolderView = browser.GetCurrentView()?;
    let folder: IShellFolder = view.GetFolder()?;
    let id = SHGetIDListFromObject(&folder)?;
    let result = SHGetNameFromIDList(id, SIGDN_FILESYSPATH);
    CoTaskMemFree(Some(id.cast()));
    let name = result?;
    let path = PathBuf::from(std::ffi::OsString::from_wide(name.as_wide()));
    CoTaskMemFree(Some(name.0.cast()));
    Ok(path)
}

impl Window {
    unsafe fn resize(&mut self) {
        let mut r = RECT::default();
        let _ = GetClientRect(self.h, &mut r);
        self.grid = Grid::new(r.right, r.bottom, self.tile, self.labels, GetDpiForWindow(self.h).max(96) as f32 / 96.);
        if self.fast {
            self.browser.SetRect(None, box_at(-20, -20, 1, 1)).ok();
        } else {
            r.top = self.grid.top;
            r.bottom = r.bottom.max(r.top + 1);
            self.browser.SetRect(None, r).ok();
        }
        self.scroll(0);
    }
    unsafe fn scroll(&mut self, delta: i32) {
        let g = self.grid;
        let f = self.gallery.first / g.cols;
        self.gallery.first = (f.saturating_add_signed(delta as isize) * g.cols).min(g.max_start(self.gallery.items.len()));
        if self.fast {
            self.gallery.request(g.cols * g.rows);
        }
        let _ = InvalidateRect(Some(self.h), None, false);
    }
    unsafe fn navigate(&mut self, path: PathBuf, record: bool) -> Result<()> {
        if self.fast {
            if IsWindowVisible(self.h).as_bool() {
                let _ = SetFocus(Some(self.h));
            }
            if record && path != self.path && !self.path.as_os_str().is_empty() {
                self.back.push(self.path.clone());
                self.forward.clear();
            }
            self.gallery.load(util::id(self.h), path.clone());
        } else {
            let folder: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None)?;
            self.browser.BrowseToObject(&folder, SBSP_SAMEBROWSER)?;
        }
        self.path = path;
        self.resize();
        Ok(())
    }
    unsafe fn action(&mut self, id: usize) {
        if !self.fast {
            if let Ok(p) = current(&self.browser) {
                self.path = p;
            }
        }
        match id {
            0 | 1 | 2 if !self.fast => {
                let _ = self.browser.BrowseToIDList(std::ptr::null(), [SBSP_NAVIGATEBACK, SBSP_NAVIGATEFORWARD, SBSP_PARENT][id]);
            }
            0 => {
                if let Some(p) = self.back.pop() {
                    self.forward.push(self.path.clone());
                    let _ = self.navigate(p, false);
                }
            }
            1 => {
                if let Some(p) = self.forward.pop() {
                    self.back.push(self.path.clone());
                    let _ = self.navigate(p, false);
                }
            }
            2 => {
                if let Some(p) = self.path.parent() {
                    let _ = self.navigate(p.to_owned(), true);
                }
            }
            3 => {
                if let Ok(Some(p)) = crate::projects::pick(util::id(self.h), tr("Choose a folder")) {
                    let _ = self.navigate(p.into(), true);
                }
            }
            4 => {
                self.fast = !self.fast;
                self.gallery.clear();
                self.back.clear();
                self.forward.clear();
                if self.navigate(self.path.clone(), false).is_err() {
                    self.fast = true;
                    let _ = self.navigate(self.path.clone(), false);
                }
            }
            5 => {
                if !self.fast {
                    if let Ok(view) = self.browser.GetCurrentView::<IFolderView>() {
                        if let Ok(folder) = view.GetFolder::<IShellFolder>() {
                            if let Ok(id) = SHGetIDListFromObject(&folder) {
                                let ok = SHOpenFolderAndSelectItems(id, None, 0).is_ok();
                                CoTaskMemFree(Some(id.cast()));
                                if ok {
                                    return;
                                }
                            }
                        }
                    }
                }
                if self.path.is_dir() {
                    util::open(&self.path.to_string_lossy());
                }
            }
            6 => {
                let _ = crate::win::call(crate::win::Call::FilesSettings);
            }
            7 => {
                let _ = self.navigate(self.path.clone(), false);
            }
            8 if self.fast => {
                if let Some(item) = self.gallery.selected.and_then(|i| self.gallery.items.get(i)) {
                    let path = item.path.clone();
                    if item.folder {
                        let _ = self.navigate(path, true);
                    } else if picture(&path) {
                        util::open(&path.to_string_lossy());
                    }
                }
            }
            _ => {}
        }
    }
    fn buttons(&self) -> Vec<(RECT, &'static str)> {
        let g = self.grid;
        let labels = ["←", "→", "↑", tr("Choose"), if self.fast { tr("Windows view") } else { tr("Gallery") }, "Explorer", "⚙"];
        let scale = g.scale.min((g.w as f32 / 595.).max(0.25));
        let mut x = 10;
        [42, 42, 42, 96, 164, 108, 42]
            .into_iter()
            .zip(labels)
            .map(|(width, label)| {
                let w = (width as f32 * scale) as i32;
                let r = box_at(x, (9. * g.scale) as i32, w, (35. * g.scale) as i32);
                x += w + 5;
                (r, label)
            })
            .collect()
    }
    unsafe fn draw(&self, dc: HDC) {
        let g = self.grid;
        if g.w < 2 || g.h < 2 {
            return;
        }
        let (bg, card, fg) = if self.dark { (COLORREF(0x181411), COLORREF(0x2d2824), COLORREF(0xfaf8f6)) } else { (COLORREF(0xf8f5f2), COLORREF(0xffffff), COLORREF(0x251d16)) };
        let font = CreateFontW(-(14. * g.scale) as i32, 0, 0, 0, 500, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
        let old = SelectObject(dc, font.into());
        fill(dc, box_at(0, 0, g.w, g.h), bg, 0);
        for (i, (r, label)) in self.buttons().into_iter().enumerate() {
            let active = i == 4;
            fill(dc, r, if active { self.accent } else { card }, (27. * g.scale) as i32);
            let col = self.accent.0;
            let light = (col & 255) * 299 + ((col >> 8) & 255) * 587 + ((col >> 16) & 255) * 114 > 140000;
            text(dc, r, label, if active { if light { COLORREF(0x101010) } else { COLORREF(0xffffff) } } else { fg }, true);
        }
        let mut path = box_at(18, (48. * g.scale) as i32, g.w - 34, (34. * g.scale) as i32);
        if self.fast {
            let n = self.gallery.items.len();
            let count = format!("{}–{}  /  {n}", (self.gallery.first + 1).min(n), (self.gallery.first + g.rows * g.cols).min(n));
            let w = (161. * g.scale) as i32;
            path.right -= w;
            text(dc, box_at(path.right, path.top, w, path.bottom - path.top), &count, fg, true);
        }
        text(dc, path, &self.path.to_string_lossy(), fg, false);
        if self.fast {
            let gal = &self.gallery;
            if !gal.message.is_empty() {
                text(dc, box_at(0, g.top, g.w, 85), &gal.message, fg, true);
            }
            for (j, e) in gal.items.iter().skip(gal.first).take(g.cols * g.rows).enumerate() {
                let i = gal.first + j;
                let x = 8 + (j % g.cols) as i32 * g.cell;
                let y = g.top + (j / g.cols) as i32 * g.row;
                let r = box_at(x + 3, y + 3, g.cell - 6, g.row - 6);
                if gal.selected == Some(i) {
                    fill(dc, r, self.accent, 16);
                }
                fill(dc, box_at(x + 5, y + 5, g.cell - 10, g.row - 10), card, 14);
                if let Some(Some(p)) = gal.cache.get(&i) {
                    let f = (g.cell - 20).max(1) as f32 / p.w.max(p.h).max(1) as f32;
                    let (w, h) = ((p.w as f32 * f) as i32, (p.h as f32 * f) as i32);
                    let mut bi = BITMAPINFO::default();
                    bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: p.w as i32, biHeight: -(p.h as i32), biPlanes: 1, biBitCount: 32, ..Default::default() };
                    SetStretchBltMode(dc, HALFTONE);
                    StretchDIBits(dc, x + (g.cell - w) / 2, y + (g.cell - h) / 2, w, h, 0, 0, p.w as i32, p.h as i32, Some(p.bgra.as_ptr().cast()), &bi, DIB_RGB_COLORS, SRCCOPY);
                } else {
                    text(dc, box_at(x + 8, y, g.cell - 16, g.cell), if e.folder { tr("Folder") } else { "···" }, fg, true);
                }
                if self.labels || e.folder {
                    text(dc, box_at(x + 9, y + g.cell - 10, g.cell - 18, g.row - g.cell + 4), &e.name, fg, true);
                }
            }
        }
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
    }
}

unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_DESTROY {
        PostQuitMessage(0);
        return LRESULT(0);
    }
    if msg == WM_ERASEBKGND {
        return LRESULT(1);
    }
    if msg == WM_PRINTCLIENT {
        STATE.with(|slot| {
            if let Ok(state) = slot.try_borrow() {
                if let Some(s) = state.as_ref() {
                    s.draw(HDC(w.0 as _));
                }
            }
        });
        return LRESULT(0);
    }
    if msg == WM_PAINT {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(h, &mut ps);
        STATE.with(|slot| {
            if let Ok(state) = slot.try_borrow() {
                if let Some(s) = state.as_ref() {
                    let g = s.grid;
                    let height = if s.fast { g.h } else { g.top };
                    let mem = CreateCompatibleDC(Some(dc));
                    let img = CreateCompatibleBitmap(dc, g.w, height);
                    let prev = SelectObject(mem, img.into());
                    s.draw(mem);
                    let _ = BitBlt(dc, 0, 0, g.w, height, Some(mem), 0, 0, SRCCOPY);
                    SelectObject(mem, prev);
                    let _ = DeleteObject(img.into());
                    let _ = DeleteDC(mem);
                }
            }
        });
        let _ = EndPaint(h, &ps);
        return LRESULT(0);
    }
    if msg == WM_GETMINMAXINFO {
        (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: 630, y: 390 };
        return LRESULT(0);
    }
    if msg == WM_DPICHANGED {
        let r = *(l.0 as *const RECT);
        let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
    }
    if msg == WM_CLOSE {
        STATE.with(|v| {
            if let Ok(mut state) = v.try_borrow_mut() {
                if let Some(s) = state.take() {
                    let _ = s.browser.Destroy();
                }
            }
        });
        let _ = DestroyWindow(h);
        return LRESULT(0);
    }
    let handled = STATE.with(|slot| {
        let Ok(mut state) = slot.try_borrow_mut() else {
            return false;
        };
        let Some(s) = state.as_mut() else {
            return false;
        };
        match msg {
            WM_SIZE if w.0 != SIZE_MINIMIZED as usize => s.resize(),
            READY => {
                s.gallery.receive();
                s.scroll(0);
            }
            OPEN => s.action(w.0),
            WM_MOUSEWHEEL if s.fast => s.scroll(-((w.0 >> 16) as i16 as i32).signum()),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let x = l.0 as i16 as i32;
                let y = (l.0 >> 16) as i16 as i32;
                if let Some(index) = s.buttons().iter().position(|(r, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom) {
                    if msg == WM_LBUTTONDOWN {
                        let _ = PostMessageW(Some(h), OPEN, WPARAM(index), LPARAM(0));
                    }
                } else if s.fast {
                    let _ = SetFocus(Some(h));
                    s.gallery.selected = s.grid.index(x, y).map(|i| s.gallery.first + i).filter(|i| *i < s.gallery.items.len());
                    if msg == WM_LBUTTONDBLCLK {
                        s.action(8);
                    }
                    let _ = InvalidateRect(Some(h), None, false);
                }
            }
            WM_KEYDOWN if s.fast => match VIRTUAL_KEY(w.0 as u16) {
                VK_HOME => s.scroll(-i32::MAX),
                VK_END => s.scroll(i32::MAX),
                VK_PRIOR => s.scroll(-(s.grid.rows as i32 - 1).max(1)),
                VK_NEXT => s.scroll((s.grid.rows as i32 - 1).max(1)),
                VK_UP => s.scroll(-1),
                VK_DOWN => s.scroll(1),
                VK_BACK => s.action(2),
                VK_RETURN => s.action(8),
                VK_F5 => s.action(7),
                _ => return false,
            },
            _ => return false,
        }
        true
    });
    if handled { LRESULT(0) } else { DefWindowProcW(h, msg, w, l) }
}

#[windows::core::implement(IExplorerBrowserEvents)]
struct Listener;
impl IExplorerBrowserEvents_Impl for Listener_Impl {
    fn OnNavigationPending(&self, _: *const Common::ITEMIDLIST) -> Result<()> {
        Ok(())
    }
    fn OnViewCreated(&self, _: windows::core::Ref<IShellView>) -> Result<()> {
        Ok(())
    }
    fn OnNavigationFailed(&self, _: *const Common::ITEMIDLIST) -> Result<()> {
        Ok(())
    }
    fn OnNavigationComplete(&self, id: *const Common::ITEMIDLIST) -> Result<()> {
        unsafe {
            if let Ok(p) = SHGetNameFromIDList(id, SIGDN_DESKTOPABSOLUTEPARSING) {
                let path = PathBuf::from(std::ffi::OsString::from_wide(p.as_wide()));
                CoTaskMemFree(Some(p.0.cast()));
                STATE.with(|slot| {
                    if let Ok(mut state) = slot.try_borrow_mut() {
                        if let Some(s) = state.as_mut().filter(|s| !s.fast) {
                            s.path = path;
                            let _ = InvalidateRect(Some(s.h), None, false);
                        }
                    }
                });
            }
        }
        Ok(())
    }
}
pub fn run(pick: bool, arg: &str) -> Result<()> {
    let cfg = Config::load(&crate::app::file("config.toml")).unwrap_or_default();
    if !cfg.general.files_enabled {
        util::open("explorer.exe");
        return Ok(());
    }
    let look = util::system_look();
    smooth_core::i18n::set_language(cfg.general.language.resolve(look.language));
    unsafe {
        OleInitialize(None)?;
        let result = window(&cfg, look.dark, pick, arg);
        OleUninitialize();
        result
    }
}
unsafe fn window(cfg: &Config, sys_dark: bool, pick: bool, arg: &str) -> Result<()> {
    let dark = cfg.general.files_dark.unwrap_or(match cfg.look.theme {
        Theme::Dark => true,
        Theme::Light => false,
        _ => sys_dark,
    });
    let accent = smooth_core::color::Color::parse(&cfg.look.accent).map(|c| COLORREF((c.r * 255.) as u32 | (((c.g * 255.) as u32) << 8) | (((c.b * 255.) as u32) << 16))).unwrap_or(COLORREF(0xf7a27a));
    let path = if !arg.is_empty() && Path::new(arg).is_absolute() && Path::new(arg).is_dir() {
        PathBuf::from(arg)
    } else if pick {
        let Some(p) = crate::projects::pick(0, tr("Choose a folder"))? else { return Ok(()) };
        p.into()
    } else {
        apps::pictures().unwrap_or_else(|_| PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()))
    };
    let class = w!("SmoothZfrFiles");
    let instance = HINSTANCE(GetModuleHandleW(None)?.0);
    let wc = WNDCLASSW { lpfnWndProc: Some(proc), lpszClassName: class, hInstance: instance, hCursor: LoadCursorW(None, IDC_ARROW)?, style: CS_DBLCLKS, ..Default::default() };
    RegisterClassW(&wc);
    let h = CreateWindowExW(WINDOW_EX_STYLE::default(), class, w!("Smooth Files"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, CW_USEDEFAULT, CW_USEDEFAULT, 1060, 740, None, None, Some(instance), None)?;
    use windows::Win32::Graphics::Dwm::*;
    let _ = DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, (&BOOL::from(dark) as *const BOOL).cast(), 4);
    let browser: IExplorerBrowser = CoCreateInstance(&ExplorerBrowser, None, CLSCTX_INPROC_SERVER)?;
    browser.SetOptions(EBO_NOBORDER | EBO_NOPERSISTVIEWSTATE)?;
    browser.Initialize(h, &box_at(-20, -20, 1, 1), None)?;
    let listener: IExplorerBrowserEvents = Listener.into();
    let _cookie = browser.Advise(&listener)?;
    let tile = cfg.general.files_tile.clamp(112, 224);
    let mut s = Window {
        h,
        browser,
        gallery: Gallery::new(util::id(h), i32::from(tile) * 2),
        path: PathBuf::new(),
        tile,
        labels: cfg.general.files_labels,
        grid: Grid::new(1060, 740, tile, true, 1.),
        fast: pick || cfg.general.files_gallery,
        dark,
        accent,
        back: vec![],
        forward: vec![],
    };
    s.navigate(path, false)?;
    STATE.with(|v| *v.borrow_mut() = Some(s));
    let _ = ShowWindow(h, SW_SHOW);
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
        if msg.message == WM_SYSKEYDOWN && GetAsyncKeyState(VK_MENU.0 as i32) < 0 {
            let button = match VIRTUAL_KEY(msg.wParam.0 as u16) {
                VK_LEFT => Some(0),
                VK_RIGHT => Some(1),
                VK_UP => Some(2),
                _ => None,
            };
            if let Some(i) = button {
                let _ = PostMessageW(Some(h), OPEN, WPARAM(i), LPARAM(0));
                continue;
            }
        }
        if (WM_KEYFIRST..=WM_KEYLAST).contains(&msg.message) {
            let native = STATE.with(|v| v.borrow().as_ref().filter(|s| !s.fast).map(|s| s.browser.clone()));
            if let Some(browser) = native {
                if let Ok(view) = browser.GetCurrentView::<IShellView>() {
                    // S_FALSE means the host must still dispatch this message.
                    if (view.vtable().TranslateAccelerator)(view.as_raw(), &msg) == S_OK {
                        continue;
                    }
                }
            }
        }
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn large_grid_can_reach_last_item() {
        for n in [0, 1, 19, 11570, 16770] {
            let g = Grid::new(1060, 740, 164, true, 1.);
            assert!(n == 0 || g.max_start(n) < n && g.max_start(n) + g.rows * g.cols >= n);
            assert_eq!(g.index(10, g.top + 2), Some(0));
            assert_eq!(g.index(10, 0), None);
        }
        assert!(!picture(Path::new("x.png.exe")));
        assert!(picture(Path::new("x.JPG")));
    }
    #[test]
    #[ignore = "Read-only timings on an explicitly selected local gallery"]
    fn gallery_timing() {
        let path = PathBuf::from(std::env::var_os("SMOOTH_GALLERY_TEST").unwrap());
        let start = std::time::Instant::now();
        let mut gallery = Gallery::new(0, 328);
        gallery.items = scan(&path).unwrap();
        let count = gallery.items.len();
        let listing = start.elapsed();
        let needed = gallery.items.iter().take(24).filter(|v| !v.folder).count();
        gallery.request(24);
        let mut first = None;
        while gallery.cache.len() < needed && start.elapsed().as_secs() < 30 {
            gallery.receive();
            if first.is_none() && gallery.cache.values().any(Option::is_some) {
                first = Some(start.elapsed());
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        println!("rows {count} listing {listing:?} first {first:?} visible {} of {needed} in {:?}", gallery.cache.values().filter(|v| v.is_some()).count(), start.elapsed());
        assert!(first.is_some() && gallery.cache.len() == needed);
    }
}
