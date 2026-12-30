use smooth_platform::image::{self, Pixels};
use windows::{
    core::BOOL,
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::Gdi::*,
        UI::WindowsAndMessaging::{GetWindowRect, IsHungAppWindow, IsIconic, IsWindowVisible},
    },
};
#[link(name = "user32")]
unsafe extern "system" {
    fn PrintWindow(hwnd: HWND, dc: HDC, flags: u32) -> BOOL;
}

// Ask Spotify itself to paint into a private buffer, never the desktop or overlapping windows.
pub(super) struct Frame {
    pub rect: RECT,
    pixels: Pixels,
}
impl Frame {
    pub fn new(hwnd:HWND,allowed:&impl Fn()->bool)->Option<Self>{
        unsafe {
            if IsHungAppWindow(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() {
                return None;
            }
            let mut rect = RECT::default();
            GetWindowRect(hwnd, &mut rect).ok()?;
            if IsIconic(hwnd).as_bool() {
                return None;
            }
            let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
            if w < 240 || h < 200 || i64::from(w) * i64::from(h) > 18_000_000 {
                return None;
            }
            let screen = GetDC(None);
            if screen.is_invalid() {
                return None;
            }
            let mem = CreateCompatibleDC(Some(screen));
            let bmp = CreateCompatibleBitmap(screen, w, h);
            ReleaseDC(None, screen);
            let mut pixels = None;
            if !mem.is_invalid() && !bmp.is_invalid() {
                let old = SelectObject(mem, bmp.into());
                let painted = allowed()&&PrintWindow(hwnd,mem,2).as_bool()&&allowed();
                SelectObject(mem, old);
                if painted {
                    pixels = image::from_hbitmap(bmp);
                }
            }
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(mem);
            Some(Self { rect, pixels: pixels? })
        }
    }
    pub fn sample(&self, x: i32, y: i32, w: i32, h: i32) -> Option<Pixels> {
        let (x, y) = (x - self.rect.left, y - self.rect.top);
        let width = self.pixels.w as i32;
        if x < 0 || y < 0 || x + w > width || y + h > self.pixels.h as i32 || w < 10 || h < 10 {
            return None;
        }
        let mut bgra = Vec::with_capacity((w * h * 4) as usize);
        for row in y..y + h {
            let offset = ((row * width + x) * 4) as usize;
            bgra.extend_from_slice(&self.pixels.bgra[offset..offset + (w * 4) as usize]);
        }
        for a in bgra.iter_mut().skip(3).step_by(4) {
            *a = 255
        }
        Some(Pixels { w: w as u32, h: h as u32, bgra })
    }
}

use std::{
    collections::HashMap,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
};
type Slot = (usize, usize);
#[derive(Default)]
pub(super) struct Covers {
    boxes: HashMap<Slot, RECT>,
}
impl Covers {
    pub fn add(&mut self, col: usize, index: usize, r: RECT) {
        let w = r.right - r.left;
        let h = r.bottom - r.top;
        if w < 10 || h < 10 {
            return;
        }
        let (x, y, size) = match col {
            // In the library the play target covers the whole artwork.
            0 if (w - h).abs() <= 2 => (r.left, r.top, w),
            // Track table: the index/play target precedes a 40px sleeve.
            1 if (w - h).abs() <= 2 && w <= 44 => {
                let size = (w * 5 + 1) / 2;
                (r.right + (w * 7 + 4) / 8, (r.top + r.bottom - size) / 2, size)
            }
            // The queue thumbnail occupies the left three quarters of a row's height.
            2 if w > h * 2 => (r.left + h / 8, r.top + h / 8, h * 3 / 4),
            _ => return,
        };
        if (20..=190).contains(&size) {
            self.boxes.insert((col, index), RECT { left: x, top: y, right: x + size, bottom: y + size });
        }
    }
    pub fn finish(&self,h:HWND,limit:i32,snap:&mut super::Snapshot,allowed:impl Fn()->bool){
        if !allowed(){return;}
        let dir = smooth_platform::util::data_dir().join("spotify-art");
        if fs::create_dir_all(&dir).is_err() {
            return;
        }
        let frame = std::cell::OnceCell::new();
        let mut written = false;
        for (col, list) in [&snap.library, &snap.tracks, &snap.items].into_iter().enumerate() {
            for (index, (title, artist)) in list.iter().enumerate() {
                let key = (col, index);
                let file = path(&dir, col == 0, title, artist);
                if !file.exists() {
                    let Some(r) = self.boxes.get(&key).filter(|r| r.bottom <= limit) else { continue };
                    let Some(pic) = frame.get_or_init(|| {
                        if !allowed(){return None;}
                        let frame=Frame::new(h,&allowed);
                        if !allowed(){return None;}
                        frame
                    }) else { continue };
                    let Some(tile) = pic.sample(r.left, r.top, r.right - r.left, r.bottom - r.top) else { continue };
                    if !has_art(&tile) {
                        continue;
                    }
                    if !allowed(){return;}
                    if image::save_png(&file, &tile.shrink(80, 80)).is_err() {
                        continue;
                    }
                    written = true;
                }
                snap.art.insert(key, file.to_string_lossy().into_owned());
            }
        }
        if written&&allowed() {
            trim(&dir);
        }
    }
}
fn path(dir: &std::path::Path, library: bool, name: &str, artist: &str) -> PathBuf {
    let mut hash = DefaultHasher::new();
    (library, name, artist).hash(&mut hash);
    dir.join(format!("{:016x}.png", hash.finish()))
}
fn has_art(tile: &Pixels) -> bool {
    let mut min = [255; 3];
    let mut max = [0; 3];
    for p in tile.bgra.as_chunks::<4>().0 {
        for i in 0..3 {
            min[i] = min[i].min(p[i]);
            max[i] = max[i].max(p[i]);
        }
    }
    (0..3).any(|i| max[i] - min[i] > 16)
}
fn trim(dir: &std::path::Path) {
    let Ok(files) = fs::read_dir(dir) else { return };
    let mut files: Vec<_> = files
        .flatten()
        .filter_map(|f| {
            let name = f.file_name().into_string().ok()?;
            let id = name.strip_suffix(".png")?;
            if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            Some((f.metadata().ok()?.modified().ok()?, f.path()))
        })
        .collect();
    if files.len() > 700 {
        files.sort_unstable();
        for (_, file) in files.iter().take(files.len() - 600) {
            let _ = fs::remove_file(file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_blank_and_clipped_tiles() {
        let frame = Frame { rect: RECT { left: -25, top: 20, right: 25, bottom: 70 }, pixels: Pixels { w: 50, h: 50, bgra: vec![0; 10000] } };
        assert!(frame.sample(-30, 22, 24, 24).is_none());
        let tile = frame.sample(-20, 22, 24, 24).unwrap();
        assert!(!has_art(&tile));
        assert!(tile.bgra.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    }
    #[test]
    fn artwork_tracks_dpi() {
        let mut covers = Covers::default();
        covers.add(2, 0, RECT { left: 10, top: 30, right: 350, bottom: 94 });
        assert_eq!(covers.boxes[&(2, 0)], RECT { left: 18, top: 38, right: 66, bottom: 86 });
        covers.add(0, 0, RECT { left: 20, top: 20, right: 380, bottom: 100 });
        assert!(!covers.boxes.contains_key(&(0, 0)));
    }
}
