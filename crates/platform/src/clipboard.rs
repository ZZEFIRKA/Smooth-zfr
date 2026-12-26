//! Reading and writing the clipboard. Anything a password manager marks as secret is ignored.
use crate::image::Pixels;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Globalization::{MultiByteToWideChar, CP_ACP, MB_ERR_INVALID_CHARS};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::*;

#[derive(Clone, Debug, PartialEq)]
pub enum Clip {
    Text(String),
    Files(Vec<String>),
    Image(Pixels),
    /// A picture as a PNG file has it, with whatever is transparent in it.
    Png(Vec<u8>),
}

struct Open;
impl Open {
    fn new(owner: isize) -> Option<Open> { Self::new_if(owner, &|| true) }
    fn new_if(owner: isize, authorized: &impl Fn() -> bool) -> Option<Open> {
        // Another program may be holding it for a moment. Revocation while
        // waiting means we must not read from the acquired clipboard.
        for _ in 0..8 {
            if !authorized() { return None; }
            if unsafe { OpenClipboard(Some(crate::util::hwnd(owner))) }.is_ok() {
                let open = Open;
                return authorized().then_some(open);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        None
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

/// The window that last put something in.
pub fn owner() -> isize {
    unsafe { GetClipboardOwner() }.map_or(0, crate::util::id)
}
/// The program that window belongs to, if it can be told.
pub fn owner_program() -> Option<String> {
    let h = unsafe { GetClipboardOwner() }.ok()?;
    crate::util::process_path(crate::wins::pid(h))
}
/// Ask to be told, through `WM_CLIPBOARDUPDATE`, when the clipboard changes.
pub fn watch(h: isize) {
    unsafe {
        let _ = AddClipboardFormatListener(crate::util::hwnd(h));
    }
}

/// Bounds before copying a source's HGLOBAL or allocating decoded pixels.
const LONGEST: usize = 200_000;
const MAX_TEXT_BYTES: usize = 400_016;
pub const MAX_PNG_BYTES: usize = 128 * 1024 * 1024;
const MAX_DIB_BYTES: usize = 256 * 1024 * 1024;
pub const MAX_PIXELS: u64 = 100_000_000;
const PNG: PCWSTR = w!("PNG");

/// A source can render delayed clipboard data in response to GetClipboardData.
/// Recheck the worker's consent when it returns, before decoding memory.
fn guarded<T, U>(authorized: &impl Fn() -> bool, fetch: impl FnOnce() -> Option<T>, read: impl FnOnce(T) -> Option<U>) -> Option<U> {
    if !authorized() { return None; }
    let m = fetch()?;
    if !authorized() { return None; }
    read(m)
}
fn with_data<T>(format: u32, authorized: &impl Fn() -> bool, read: impl FnOnce(HGLOBAL) -> Option<T>) -> Option<T> {
    guarded(authorized, || unsafe { GetClipboardData(format).ok().map(|h| HGLOBAL(h.0)) }, read)
}
/// Copy a bounded block only while the capture generation still has consent.
unsafe fn copy(g: HGLOBAL, max: usize, authorized: &impl Fn() -> bool) -> Option<Vec<u8>> {
    unsafe {
        if !authorized() { return None; }
        let n = GlobalSize(g);
        if n == 0 || n > max { return None; }
        let p = GlobalLock(g).cast::<u8>();
        if p.is_null() { return None; }
        let v = authorized().then(|| std::slice::from_raw_parts(p, n).to_vec());
        let _ = GlobalUnlock(g);
        v
    }
}
fn bytes(format: u32, max: usize, authorized: &impl Fn() -> bool) -> Option<Vec<u8>> {
    with_data(format, authorized, |g| unsafe { copy(g, max, authorized) })
}
fn text_in(g: HGLOBAL, authorized: &impl Fn() -> bool) -> Option<String> {
    let b = unsafe { copy(g, MAX_TEXT_BYTES, authorized) }?;
    if !authorized() { return None; }
    let t = crate::util::text(&b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>());
    (!t.trim().is_empty() && t.len() < LONGEST).then_some(t)
}

/// An explicit field paste may read as before, without a worker consent token.
pub fn read(owner: isize) -> Option<Clip> { read_if(owner, &|| true) }
/// Background capture may be revoked while opening the clipboard or the source
/// renders delayed data. Never fetch/decode another medium after opt-out.
pub fn read_if(owner: isize, authorized: &impl Fn() -> bool) -> Option<Clip> {
    unsafe {
        let _open = Open::new_if(owner, authorized)?;
        let has = |f: u32| authorized() && IsClipboardFormatAvailable(f).is_ok();
        for name in [w!("ExcludeClipboardContentFromMonitorProcessing"), w!("Clipboard Viewer Ignore")] {
            if has(RegisterClipboardFormatW(name)) { return None; }
        }
        let history = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        if has(history) {
            let b = bytes(history, 64, authorized)?;
            // A registered DWORD marker that we cannot establish as allowing
            // history is fail-closed rather than importing a marked secret.
            if b.get(..4) != Some(&1u32.to_le_bytes()) { return None; }
        }
        if has(CF_HDROP.0 as u32) {
            return with_data(CF_HDROP.0 as u32, authorized, |g| decode_dropfiles_if(g, authorized)).map(Clip::Files);
        }
        if has(CF_UNICODETEXT.0 as u32) {
            return with_data(CF_UNICODETEXT.0 as u32, authorized, |g| text_in(g, authorized)).map(Clip::Text);
        }
        let png = RegisterClipboardFormatW(PNG);
        if let Some(b) = has(png).then(|| bytes(png, MAX_PNG_BYTES, authorized)).flatten().filter(|b| b.starts_with(b"\x89PNG\r\n\x1a\n")) {
            return authorized().then_some(Clip::Png(b));
        }
        if has(CF_DIB.0 as u32) {
            let b = bytes(CF_DIB.0 as u32, MAX_DIB_BYTES, authorized)?;
            return authorized().then(|| dib(&b)).flatten().map(Clip::Image);
        }
        None
    }
}

/// Shared strict decoder for clipboard and OLE, with bounded ANSI conversion.
pub fn decode_dropfiles_if(g: HGLOBAL, authorized: &impl Fn() -> bool) -> Option<Vec<String>> {
    use smooth_core::stash::{decode_file_batch, MAX_FILE_BYTES};
    unsafe {
        if !authorized() { return None; }
        let size = GlobalSize(g);
        if !(22..=MAX_FILE_BYTES).contains(&size) { return None; }
        let p = GlobalLock(g).cast::<u8>();
        if p.is_null() { return None; }
        let paths = if authorized() {
            decode_file_batch(std::slice::from_raw_parts(p, size), authorized, |raw,max_units| {
                if !authorized() { return None; }
                let n = MultiByteToWideChar(CP_ACP, MB_ERR_INVALID_CHARS, raw, None);
                if n <= 0 || n as usize > max_units || !authorized() { return None; }
                let mut units = vec![0u16; n as usize];
                if MultiByteToWideChar(CP_ACP, MB_ERR_INVALID_CHARS, raw, Some(&mut units)) != n || !authorized() { return None; }
                String::from_utf16(&units).ok()
            })
        } else { None };
        let _ = GlobalUnlock(g);
        authorized().then_some(paths).flatten()
    }
}

/// Accept only DIB layouts for which the entire header, palette/masks and
/// uncompressed pixel data have been checked before entering native GDI.
fn dib_layout(b: &[u8]) -> Option<usize> {
    if b.len() < size_of::<BITMAPINFOHEADER>() { return None; }
    let h = unsafe { std::ptr::read_unaligned(b.as_ptr().cast::<BITMAPINFOHEADER>()) };
    let (w, rows) = (h.biWidth, h.biHeight.unsigned_abs());
    let bitfields = h.biCompression == BI_BITFIELDS.0;
    if !matches!(h.biSize, 40 | 108 | 124) || h.biSize as usize > b.len() || h.biPlanes != 1 ||
        (h.biCompression != BI_RGB.0 && !bitfields) || (bitfields && !matches!(h.biBitCount, 16 | 32)) ||
        w <= 0 || rows == 0 || w > 20_000 || rows > 20_000 || w as u64 * u64::from(rows) > MAX_PIXELS ||
        !matches!(h.biBitCount, 8 | 16 | 24 | 32) { return None; }
    let max_colors = if h.biBitCount <= 8 { 1u32 << h.biBitCount } else { 256 };
    if h.biClrUsed > max_colors { return None; }
    let colors = if h.biClrUsed == 0 && h.biBitCount <= 8 { max_colors } else { h.biClrUsed };
    let masks = if bitfields && h.biSize == 40 { 12 } else { 0 };
    let start = (h.biSize as usize).checked_add(masks)?.checked_add(colors as usize * 4)?;
    let stride = (w as usize).checked_mul(h.biBitCount as usize)?.div_ceil(32).checked_mul(4)?;
    let pixels = stride.checked_mul(rows as usize)?;
    let end = start.checked_add(pixels)?;
    if b.len() < end { return None; }
    if h.biSizeImage != 0 && ((h.biSizeImage as usize) < pixels || start.checked_add(h.biSizeImage as usize)? > b.len()) { return None; }
    if h.biSize >= 108 {
        let u32_at = |at: usize| Some(u32::from_le_bytes(b.get(at..at+4)?.try_into().ok()?));
        let color_space = u32_at(56)?;
        // Never let untrusted clipboard data direct GDI to a linked profile
        // file. Packed embedded profiles must lie completely after the pixels.
        let linked = u32::from_be_bytes(*b"LINK");
        let embedded = u32::from_be_bytes(*b"MBED");
        if color_space == linked { return None; }
        if h.biSize == 124 {
            let offset = u32_at(112)? as usize;
            let size = u32_at(116)? as usize;
            if color_space == embedded {
                if size == 0 || offset < end || offset.checked_add(size)? > b.len() { return None; }
            } else if offset != 0 || size != 0 { return None; }
        } else if color_space == embedded { return None; }
    }
    Some(start)
}
/// A device-independent bitmap. GDI converts the validated 8/16/24/32-bit
/// uncompressed variants for us.
fn dib(b: &[u8]) -> Option<Pixels> {
    let start = dib_layout(b)?;
    unsafe {
        let dc = GetDC(None);
        // The full, validated source header is present; never pass a stack
        // BITMAPINFOHEADER that advertises a larger V4/V5 header size.
        let bmp = CreateDIBitmap(dc, Some(b.as_ptr().cast::<BITMAPINFOHEADER>()), CBM_INIT as u32, Some(b.as_ptr().add(start) as _), Some(b.as_ptr().cast::<BITMAPINFO>()), DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        let p = crate::image::from_hbitmap(bmp);
        let _ = DeleteObject(bmp.into());
        let mut p = p?;
        p.bgra.as_chunks_mut::<4>().0.iter_mut().for_each(|q| q[3] = 255);
        Some(p)
    }
}

/// The picture on white paper, from the bottom row up.
fn as_dib(p: &Pixels) -> Vec<u8> {
    let h = BITMAPINFOHEADER { biSize: 40, biWidth: p.w as i32, biHeight: p.h as i32, biPlanes: 1, biBitCount: 32, ..Default::default() };
    let mut b = Vec::with_capacity(40 + p.bgra.len());
    b.extend_from_slice(unsafe { std::slice::from_raw_parts(&h as *const _ as *const u8, 40) });
    for row in p.bgra.chunks_exact(p.w as usize * 4).rev() {
        b.extend(row.as_chunks::<4>().0.iter().flat_map(|q| {
            let rest = 255 - q[3];
            [q[0].saturating_add(rest), q[1].saturating_add(rest), q[2].saturating_add(rest), 255]
        }));
    }
    b
}
/// Own prepared memory until the clipboard takes it. File batches are fully
/// validated, allocated and filled before opening/emptying the clipboard.
struct PreparedGlobal(HGLOBAL);
impl PreparedGlobal {
    fn new(data: &[u8]) -> Option<Self> {
        unsafe {
            let g = Self(GlobalAlloc(GMEM_MOVEABLE, data.len()).ok()?);
            let p = GlobalLock(g.0).cast::<u8>();
            if p.is_null() { return None; }
            std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
            let _ = GlobalUnlock(g.0);
            Some(g)
        }
    }
    fn publish(self, format: u32) -> bool {
        if unsafe { SetClipboardData(format, Some(HANDLE(self.0.0))) }.is_ok() {
            std::mem::forget(self); // Windows owns the memory.
            true
        } else { false }
    }
}
impl Drop for PreparedGlobal {
    fn drop(&mut self) { unsafe { let _ = GlobalFree(Some(self.0)); } }
}
fn put(format: u32, data: &[u8]) -> bool {
    PreparedGlobal::new(data).is_some_and(|g| g.publish(format))
}
/// An explicit authentication-code copy, excluded from Windows Clipboard
/// History and cloud synchronization via documented per-item format markers.
/// This does not change the user's global clipboard settings.
pub fn write_private_text(owner: isize, text: &str) -> bool {
    unsafe {
        let formats = [
            RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing")),
            RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory")),
            RegisterClipboardFormatW(w!("CanUploadToCloudClipboard")),
        ];
        if formats.contains(&0) { return false; }
        let Some(_open) = Open::new(owner) else { return false };
        if EmptyClipboard().is_err() || !formats.into_iter().all(|f| put(f, &0u32.to_le_bytes())) { return false; }
        put(CF_UNICODETEXT.0 as u32, &text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<_>>())
    }
}
pub fn write(owner: isize, c: &Clip) -> bool {
    unsafe {
        if let Clip::Files(paths) = c {
            let Some(bytes) = smooth_core::stash::encode_file_batch(paths) else { return false };
            let Some(prepared) = PreparedGlobal::new(&bytes) else { return false };
            let Some(_open) = Open::new(owner) else { return false };
            if EmptyClipboard().is_err() { return false; }
            return prepared.publish(CF_HDROP.0 as u32);
        }
        let Some(_open) = Open::new(owner) else { return false };
        let _ = EmptyClipboard();
        match c {
            Clip::Text(t) => put(CF_UNICODETEXT.0 as u32, &t.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<_>>()),
            Clip::Files(_) => false, // handled before opening the clipboard
            Clip::Image(p) => put(CF_DIB.0 as u32, &as_dib(p)),
            // Both, because half of all programs know only one of them.
            Clip::Png(b) => {
                let plain = crate::image::decode(b, 0).is_ok_and(|p| put(CF_DIB.0 as u32, &as_dib(&p)));
                put(RegisterClipboardFormatW(PNG), b) || plain
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn revocation_during_delayed_render_never_calls_the_decoder() {
        let allowed = std::cell::Cell::new(true);
        let decoded = std::cell::Cell::new(false);
        let result = guarded(&|| allowed.get(), || { allowed.set(false); Some(()) }, |_| { decoded.set(true); Some(()) });
        assert_eq!(result, None);
        assert!(!decoded.get());
    }
    #[test]
    fn oversized_dib_dimensions_are_rejected_before_gdi() {
        let h = BITMAPINFOHEADER { biSize: 40, biWidth: 20_000, biHeight: 20_000, biPlanes: 1, biBitCount: 8, ..Default::default() };
        let header = unsafe { std::slice::from_raw_parts((&h as *const BITMAPINFOHEADER).cast::<u8>(), 40) };
        assert!(dib(header).is_none());
    }
    #[test]
    fn malformed_dib_headers_never_enter_gdi() {
        let raw = |h: BITMAPINFOHEADER| {
            let mut b = vec![0u8; 132];
            let header = unsafe { std::slice::from_raw_parts((&h as *const BITMAPINFOHEADER).cast::<u8>(), 40) };
            b[..40].copy_from_slice(header);
            b
        };
        let valid = BITMAPINFOHEADER { biSize: 40, biWidth: 1, biHeight: 1, biPlanes: 1, biBitCount: 32, ..Default::default() };
        assert_eq!(dib_layout(&raw(valid)), Some(40));
        assert!(dib_layout(&raw(BITMAPINFOHEADER { biPlanes: 2, ..valid })).is_none());
        assert!(dib_layout(&raw(BITMAPINFOHEADER { biCompression: BI_RLE8.0, ..valid })).is_none());
        assert!(dib_layout(&raw(BITMAPINFOHEADER { biClrUsed: 257, ..valid })).is_none());
        assert!(dib_layout(&raw(BITMAPINFOHEADER { biSize: 80, ..valid })).is_none());
        let mut linked = raw(BITMAPINFOHEADER { biSize: 124, ..valid });
        linked[56..60].copy_from_slice(&u32::from_be_bytes(*b"LINK").to_le_bytes());
        assert!(dib_layout(&linked).is_none());
        let mut embedded = raw(BITMAPINFOHEADER { biSize: 124, ..valid });
        embedded[56..60].copy_from_slice(&u32::from_be_bytes(*b"MBED").to_le_bytes());
        embedded[112..116].copy_from_slice(&128u32.to_le_bytes());
        embedded[116..120].copy_from_slice(&4u32.to_le_bytes());
        assert_eq!(dib_layout(&embedded), Some(124));
        embedded[116..120].copy_from_slice(&8u32.to_le_bytes());
        assert!(dib_layout(&embedded).is_none());
    }
    #[test]
    fn transparent_pictures_lie_on_white() {
        // Clear, half red (premultiplied), solid blue, above a row of black.
        let top = [[0, 0, 0, 0], [0, 0, 128, 128], [255, 0, 0, 255]];
        let p = Pixels { w: 3, h: 2, bgra: top.into_iter().chain([[0, 0, 0, 255]; 3]).flatten().collect() };
        let back = dib(&as_dib(&p)).unwrap();
        let want = [[255, 255, 255, 255], [127, 127, 255, 255], [255, 0, 0, 255]];
        assert_eq!((back.w, back.h), (3, 2));
        assert_eq!(back.bgra, want.into_iter().chain([[0, 0, 0, 255]; 3]).flatten().collect::<Vec<u8>>());
    }
}
