//! What was copied, newest first: texts, files, pictures, codes from messages.
use crate::color::Color;
use crate::i18n::tr;
use crate::search::fold;
use serde::{Deserialize, Serialize};
use serde::ser::SerializeSeq;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use std::sync::atomic::{AtomicU64, Ordering};

/// The clipboard can report the same capture more than once. Use the stash's
/// content identity, never a global cooldown that would swallow different shots.
#[derive(Default)]
pub struct ShotOffers(Option<(u64, Instant)>);

impl ShotOffers {
    pub fn accept(&mut self, id: u64, now: Instant) -> bool {
        if self.0.is_some_and(|(last, at)| last == id && now.saturating_duration_since(at) < Duration::from_millis(1250)) {
            return false;
        }
        self.0 = Some((id, now));
        true
    }

    pub fn recent(&self, now: Instant) -> bool {
        self.0.is_some_and(|(_, at)| now.saturating_duration_since(at) < Duration::from_secs(5))
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum StashKind {
    Text(String),
    Files(Vec<String>),
    /// A PNG in the stash folder.
    Image(String),
    Code {
        code: String,
        from: String,
    },
}

impl StashKind {
    pub fn is_code(&self) -> bool { matches!(self, Self::Code { .. }) }
}
impl std::fmt::Debug for StashKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text(_) => f.debug_struct("Text").finish_non_exhaustive(),
            Self::Files(_) => f.debug_struct("Files").finish_non_exhaustive(),
            Self::Image(_) => f.debug_struct("Image").finish_non_exhaustive(),
            // The source title can contain the digits as well.
            Self::Code { .. } => f.debug_struct("Code").finish_non_exhaustive(),
        }
    }
}

/// What is known about a picture besides its name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Picture {
    pub w: u32,
    pub h: u32,
    pub bytes: u64,
    /// Taken of the screen, and not copied from somewhere.
    pub shot: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StashItem {
    pub id: u64,
    pub at: i64,
    pub pinned: bool,
    pub kind: StashKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<Picture>,
}

/// A part of the list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    All,
    Pictures,
    Texts,
    Files,
}
impl Sort {
    pub const ALL: [Sort; 4] = [Sort::All, Sort::Pictures, Sort::Texts, Sort::Files];
}

impl StashItem {
    pub fn can_keep(&self) -> bool { !self.kind.is_code() }
    /// The picture that stands for it: itself, or the first one among copied files.
    pub fn face(&self) -> Option<&str> {
        match &self.kind {
            StashKind::Image(p) => Some(p),
            StashKind::Files(f) => f.iter().find(|f| is_picture(f)).map(String::as_str),
            _ => None,
        }
    }
    pub fn shot(&self) -> bool {
        self.picture.is_some_and(|p| p.shot)
    }
    /// The address, when the text is nothing else.
    pub fn link(&self) -> Option<&str> {
        let StashKind::Text(t) = &self.kind else { return None };
        let t = t.trim();
        ((t.starts_with("https://") || t.starts_with("http://")) && t.len() > 10 && !t.contains(char::is_whitespace)).then_some(t)
    }
    /// The colour, when the text is `#rrggbb` and nothing else.
    pub fn color(&self) -> Option<Color> {
        let StashKind::Text(t) = &self.kind else { return None };
        let t = t.trim();
        (t.len() == 7 && t.starts_with('#')).then(|| Color::parse(t)).flatten()
    }
    /// The beginning of a text in one line.
    pub fn line(&self) -> String {
        let t = match &self.kind {
            StashKind::Text(t) => t,
            StashKind::Code { code, .. } => code,
            _ => return String::new(),
        };
        // Someone may have copied a book.
        let head: String = t.trim_start().chars().take(400).collect();
        head.split_whitespace().collect::<Vec<_>>().join(" ")
    }
    pub fn is(&self, s: Sort) -> bool {
        match s {
            Sort::All => true,
            Sort::Pictures => self.face().is_some(),
            Sort::Texts => matches!(self.kind, StashKind::Text(_) | StashKind::Code { .. }),
            Sort::Files => matches!(self.kind, StashKind::Files(_)),
        }
    }
    /// What a search looks through.
    fn words(&self) -> String {
        const FAR: usize = 20_000;
        let mut t = match &self.kind {
            StashKind::Text(t) => t.chars().take(FAR).collect(),
            StashKind::Files(f) => f.iter().flat_map(|f| [f.as_str(), "\n"]).collect(),
            StashKind::Code { code, from } => format!("{code}\n{from}\ncode\n{}", tr("Code")),
            StashKind::Image(_) => String::new(),
        };
        if self.face().is_some() {
            t += &format!("\npicture\n{}", tr("Picture"));
        }
        if self.shot() {
            t += &format!("\nscreenshot\n{}", tr("Screenshot"));
        }
        if self.link().is_some() {
            t += "\nlink";
        }
        t.chars().map(fold).collect()
    }
    fn weight(&self) -> u64 {
        match &self.kind {
            StashKind::Image(_) => self.picture.map_or(0, |p| p.bytes),
            StashKind::Text(t) => t.len() as u64,
            _ => 0,
        }
    }
    fn is_image(&self) -> bool {
        matches!(self.kind, StashKind::Image(_))
    }
}

/// Is this file a picture, by its name?
pub fn is_picture(path: &str) -> bool {
    let end = path.rsplit(['\\', '/']).next().and_then(|n| n.rsplit_once('.')).map(|(_, e)| e.to_ascii_lowercase());
    matches!(end.as_deref(), Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "heic" | "avif" | "ico"))
}

/// Copy a picture out of the content-addressed stash before opening it in an editor. Never
/// modify the source or replace another edit, even when two requests arrive in the same second.
pub fn edit_copy(source: &std::path::Path, folder: &std::path::Path, now: i64) -> std::io::Result<std::path::PathBuf> {
    use std::fs::{self, File, OpenOptions};
    use std::io::{self, ErrorKind};
    let ext = source.extension().and_then(|s| s.to_str()).filter(|_| source.to_str().is_some_and(is_picture))
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "not a picture"))?;
    let mut input = File::open(source)?;
    fs::create_dir_all(folder)?;
    let stamp = crate::date::stamp(now);
    for i in 0..1000 {
        let path = folder.join(format!("Smooth edit {stamp}-{i:03}.{ext}"));
        let mut file = match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        let copy = io::copy(&mut input, &mut file).and_then(|_| file.sync_all());
        drop(file);
        if let Err(error) = copy {
            let _ = fs::remove_file(&path);
            return Err(error);
        }
        return Ok(path);
    }
    Err(io::Error::new(ErrorKind::AlreadyExists, "too many edits with the same timestamp"))
}

pub const MAX_DROP_FILES: usize = 2_000;
pub const MAX_PATH_UNITS: usize = 32_767;
pub const MAX_FILE_BYTES: usize = 8 * 1024 * 1024;
/// Validate the DROPFILES header and complete bounded multistring before letting
/// Shell interpret it. An invalid/truncated list must not produce a partial copy.
pub fn file_list_count(b: &[u8]) -> Option<usize> {
    if !(22..=MAX_FILE_BYTES).contains(&b.len()) { return None; }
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

/// Complete UTF-16 wire cost and conservative pretty-JSON file history cost.
/// ANSI input may expand after conversion, so its raw allocation alone is
/// insufficient. Structural overhead includes item metadata and path escapes.
pub const MAX_FILE_HISTORY_BYTES: usize = 32 * 1024 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileBatchCost {
    pub encoded_bytes: usize,
    pub history_bytes: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileBatchError { Invalid, HistoryFull }

pub fn file_batch_cost(paths: &[String]) -> Option<FileBatchCost> {
    if !(1..=MAX_DROP_FILES).contains(&paths.len()) { return None; }
    let mut encoded = 22usize; // DROPFILES header + final list terminator.
    let mut history = 512usize; // item metadata and formatting.
    for path in paths {
        if path.is_empty() || path.len() > MAX_PATH_UNITS * 4 { return None; }
        let mut units = 0usize;
        let mut json = 32usize; // quotes, comma, newline and indentation.
        for c in path.chars() {
            if c == '\0' { return None; }
            units = units.checked_add(c.len_utf16())?;
            if units > MAX_PATH_UNITS { return None; }
            let escaped = match c {
                '\\' | '"' => 2,
                '\u{0001}'..='\u{001f}' => 6,
                _ => c.len_utf8(),
            };
            json = json.checked_add(escaped)?;
        }
        encoded = encoded.checked_add((units + 1).checked_mul(2)?)?;
        if encoded > MAX_FILE_BYTES { return None; }
        history = history.checked_add(json)?;
    }
    Some(FileBatchCost { encoded_bytes: encoded, history_bytes: history })
}

/// No lossy UTF-16 replacement, short copy, or embedded terminator.
pub fn exact_file_path(units: &[u16], count: usize) -> Option<String> {
    if !(1..=MAX_PATH_UNITS).contains(&count) || units.len() != count + 1
        || units[count] != 0 || units[..count].contains(&0) { return None; }
    String::from_utf16(&units[..count]).ok()
}

/// Decode a complete bounded DROPFILES allocation. Wide paths come directly
/// from the validated UTF-16 bytes. The caller supplies strict ANSI conversion
/// with its remaining UTF-16 budget *before* allocating the converted path.
pub fn decode_file_batch(
    b: &[u8],
    authorized: &impl Fn() -> bool,
    mut ansi: impl FnMut(&[u8], usize) -> Option<String>,
) -> Option<Vec<String>> {
    if !authorized() { return None; }
    let count = file_list_count(b)?;
    let offset = u32::from_le_bytes(b[0..4].try_into().ok()?) as usize;
    let wide = u32::from_le_bytes(b[16..20].try_into().ok()?) != 0;
    let mut at = offset;
    let mut encoded = 22usize;
    let mut paths = Vec::with_capacity(count);
    for _ in 0..count {
        if !authorized() { return None; }
        let max_units = ((MAX_FILE_BYTES.checked_sub(encoded)? / 2).checked_sub(1)?).min(MAX_PATH_UNITS);
        let path = if wide {
            let n = b.get(at..)?.chunks_exact(2).position(|c| c == [0,0])?;
            if !(1..=max_units).contains(&n) { return None; }
            let end = at.checked_add((n+1)*2)?;
            let units: Vec<_> = b.get(at..end)?.chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0],c[1]])).collect();
            at = end;
            exact_file_path(&units,n)?
        } else {
            let n = b.get(at..)?.iter().position(|&c| c == 0)?;
            let end = at.checked_add(n)?;
            let path = ansi(b.get(at..end)?, max_units)?;
            at = end.checked_add(1)?;
            path
        };
        if !authorized() || path.contains('\0') { return None; }
        let units = path.encode_utf16().count();
        if !(1..=max_units).contains(&units) { return None; }
        encoded = encoded.checked_add((units+1)*2)?;
        paths.push(path);
    }
    let cost = file_batch_cost(&paths)?;
    (authorized() && cost.encoded_bytes == encoded).then_some(paths)
}

/// All-or-none encoding, prevalidated before opening/emptying the clipboard.
pub fn encode_file_batch(paths: &[String]) -> Option<Vec<u8>> {
    let cost = file_batch_cost(paths)?;
    let mut bytes = vec![0; 20];
    bytes.reserve_exact(cost.encoded_bytes - 20);
    bytes[0] = 20;
    bytes[16] = 1;
    for path in paths {
        bytes.extend(path.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    }
    bytes.extend([0,0]);
    (bytes.len() == cost.encoded_bytes).then_some(bytes)
}

/// Existing even-sized image hashes remain unchanged; the final pixel of an
/// odd-size image must participate too, otherwise distinct screenshots can
/// accidentally reuse one content-addressed file.
pub fn picture_hash(w: u32, h: u32, bgra: &[u8]) -> Option<u64> {
    if w == 0 || h == 0 || (w as usize).checked_mul(h as usize)?.checked_mul(4)? != bgra.len() { return None; }
    let (words, tail) = bgra.as_chunks::<8>();
    let step = |hash: u64, bytes: [u8; 8]| (hash.rotate_left(5) ^ u64::from_le_bytes(bytes)).wrapping_mul(0x517c_c1b7_2722_0a95);
    let mut hash = words.iter().fold(w as u64 * 31 + h as u64, |h, c| step(h, *c));
    if !tail.is_empty() {
        let mut last = [0; 8]; last[..tail.len()].copy_from_slice(tail);
        hash = step(hash, last);
    }
    Some(hash)
}

/// Persist an already encoded, consent-checked picture. This is called only
/// by the UI on an accepted capture, never by the clipboard worker. Reuse
/// existing content-addressed files, and remove only a file this call created
/// itself on a write failure (a previously kept picture is never deleted).
pub fn store_prepared_picture(root: &std::path::Path, hash: u64, name: &str, png: &[u8]) -> std::io::Result<std::path::PathBuf> {
    use std::fs::{self, OpenOptions};
    use std::io::{self, ErrorKind, Write};
    use std::path::Path;
    if Path::new(name).file_name().and_then(|p| p.to_str()) != Some(name) || !name.ends_with(".png") || !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(io::Error::new(ErrorKind::InvalidInput, "invalid prepared picture"));
    }
    fn reparse(m: &fs::Metadata) -> bool {
        #[cfg(windows)]
        { use std::os::windows::fs::MetadataExt; m.file_attributes() & 0x400 != 0 || m.file_type().is_symlink() }
        #[cfg(not(windows))]
        { m.file_type().is_symlink() }
    }
    let checked_dir = |p: &Path| -> io::Result<()> {
        let m = fs::symlink_metadata(p)?;
        if !m.is_dir() || reparse(&m) { return Err(io::Error::new(ErrorKind::PermissionDenied, "unsafe picture folder")); }
        Ok(())
    };
    match fs::symlink_metadata(root) {
        Ok(_) => checked_dir(root)?,
        Err(e) if e.kind() == ErrorKind::NotFound => { fs::create_dir_all(root)?; checked_dir(root)?; }
        Err(e) => return Err(e),
    }
    let canonical_root = fs::canonicalize(root)?;
    let own = root.join(format!("{hash:016x}"));
    let old = own.with_extension("png");
    match fs::symlink_metadata(&old) {
        Ok(m) if m.is_file() && !reparse(&m) => return Ok(old),
        Ok(_) => return Err(io::Error::new(ErrorKind::PermissionDenied, "unsafe legacy picture")),
        Err(e) if e.kind() == ErrorKind::NotFound => {},
        Err(e) => return Err(e),
    }
    match fs::symlink_metadata(&own) {
        Ok(_) => checked_dir(&own)?,
        Err(e) if e.kind() == ErrorKind::NotFound => { fs::create_dir(&own)?; checked_dir(&own)?; }
        Err(e) => return Err(e),
    }
    if fs::canonicalize(&own)?.parent() != Some(canonical_root.as_path()) { return Err(io::Error::new(ErrorKind::PermissionDenied, "picture folder left stash")); }
    if let Some(path) = fs::read_dir(&own)?.filter_map(|e| e.ok()).map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "png") && fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && !reparse(&m))) {
        return Ok(path);
    }
    let path = own.join(name);
    let mut f = OpenOptions::new().write(true).create_new(true).open(&path)?;
    let done = f.write_all(png).and_then(|_| f.sync_all());
    drop(f);
    if let Err(error) = done {
        let _ = fs::remove_file(&path);
        return Err(error);
    }
    Ok(path)
}

/// Did a picture on the clipboard come from a program that takes screenshots? Windows does some of it
/// through helpers; for those `keys` counts, the seconds since the keys for a screenshot were pressed.
pub fn is_shot(program: &str, keys: Option<u64>) -> bool {
    let p = program.rsplit(['\\', '/']).next().unwrap_or("").to_ascii_lowercase();
    let p = p.strip_suffix(".exe").unwrap_or(&p);
    const TAKERS: [&str; 16] = [
        "snippingtool",
        "screenclippinghost",
        "screensketch",
        "sharex",
        "greenshot",
        "lightshot",
        "flameshot",
        "picpick",
        "snagit",
        "snipaste",
        "pixpin",
        "ksnip",
        "gyazo",
        "monosnap",
        "fscapture",
        "winsnap",
    ];
    const HELPERS: [&str; 7] = ["", "explorer", "csrss", "svchost", "dllhost", "shellexperiencehost", "applicationframehost"];
    TAKERS.iter().any(|t| p.starts_with(t)) || HELPERS.contains(&p) && keys.is_some_and(|s| s <= 60)
}

/// The clipboard listener is asynchronous. Each opt-out invalidates all queued
/// and in-flight work, even if the user switches the setting on again before
/// a worker finishes. Only the UI thread may commit accepted prepared data.
pub struct ClipboardConsent(AtomicU64);
impl ClipboardConsent {
    pub fn new(enabled: bool) -> Self { Self(AtomicU64::new(u64::from(enabled))) }
    pub fn set_enabled(&self, enabled: bool) {
        let mut old = self.0.load(Ordering::SeqCst);
        loop {
            if (old & 1 != 0) == enabled { return; }
            match self.0.compare_exchange(old, old.wrapping_add(1), Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => return,
                Err(current) => old = current,
            }
        }
    }
    pub fn generation(&self) -> Option<u64> {
        let n = self.0.load(Ordering::SeqCst);
        (n & 1 != 0).then_some(n)
    }
    pub fn accepts(&self, generation: u64) -> bool { self.generation() == Some(generation) }
    /// Call on the UI thread, which also owns setting changes, after worker
    /// processing (the worker itself is forbidden to persist clipboard data).
    pub fn commit<T>(&self, generation: u64, save: impl FnOnce() -> T) -> Option<T> {
        self.accepts(generation).then(save)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Stash {
    // Keep legacy Code deserialization for migration, but never emit one from
    // any Stash serialization, including a previously pinned item.
    #[serde(serialize_with = "persistent_items")]
    pub items: Vec<StashItem>,
    next: u64,
    #[serde(skip)]
    code_deadlines: HashMap<u64, CodeOffer>,
}
#[derive(Clone, Copy, Debug)]
struct CodeOffer {
    until: Instant,
    native_note: bool,
    messenger: Option<&'static str>,
}
fn persistent_items<S: serde::Serializer>(items: &[StashItem], serializer: S) -> Result<S::Ok, S::Error> {
    let mut seq = serializer.serialize_seq(Some(items.iter().filter(|i| i.can_keep()).count()))?;
    for item in items.iter().filter(|i| i.can_keep()) {
        seq.serialize_element(item)?;
    }
    seq.end()
}

/// Hypothetical entry-count limits only. The existing byte limits and
/// retention decisions do not participate in this read-only display.
pub const RETENTION_PREVIEW_LIMITS: [(usize,usize); 3] = [(50,20),(150,60),(500,200)];
pub const RETENTION_PREVIEW_AGE_DAYS: [i64;2] = [7,30];

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub struct RetentionPreview {
    pub other_items:usize,
    pub image_items:usize,
    /// Number of ordinary, unpinned entries beyond each hypothetical pair.
    pub excess_count:[usize;3],
    /// Independent age estimates, not combined with the count estimates.
    pub older_than:[usize;2],
    pub unknown_age:usize,
}

impl Stash {
    /// How many are kept, not counting pinned ones: pictures, and everything else.
    pub const PICTURES: usize = 60;
    pub const OTHERS: usize = 150;
    /// How much all of them may take.
    const PICTURE_BYTES: u64 = 400_000_000;
    const TEXT_BYTES: u64 = 1_500_000;
    pub const CODE_TTL: Duration = Duration::from_secs(600);
    pub const CODES: usize = 8;

    /// Aggregate already-loaded metadata only, without touching or returning
    /// contents, paths, identifiers, files or ephemeral codes. Do not model
    /// cleanup, scan the directory, or call the mutating trim/remove helpers.
    pub fn retention_preview(&self,now:i64)->Option<RetentionPreview>{
        const MAX_PREVIEW_ROWS:usize=4096;
        if now<=0 || self.items.len()>MAX_PREVIEW_ROWS{return None;}
        let mut ids=std::collections::HashSet::with_capacity(self.items.len());
        let mut out=RetentionPreview::default();
        for item in &self.items{
            if item.id==0||!ids.insert(item.id){return None;}
            if item.pinned||!item.can_keep(){continue;}
            // A copied file-list is one ordinary history entry, even if its
            // paths happen to be pictures. Count only actual Image variants
            // as copied-picture entries; no inspecting path or payload.
            if item.is_image(){out.image_items+=1;}else{out.other_items+=1;}
            // Missing/legacy or future clocks are not evidence of old age.
            if item.at<=0||item.at>now{out.unknown_age+=1;continue;}
            for (n,days) in out.older_than.iter_mut().zip(RETENTION_PREVIEW_AGE_DAYS){
                *n+=usize::from(item.at<now-days*86_400);
            }
        }
        out.excess_count=RETENTION_PREVIEW_LIMITS.map(|(other,image)|
            out.other_items.saturating_sub(other)+out.image_items.saturating_sub(image));
        Some(out)
    }

    /// A code exists only during the running session, on a monotonic clock.
    /// A legacy item never receives a deadline merely by being deserialized.
    fn alive(&self, item: &StashItem, now: Instant) -> bool {
        item.can_keep() || self.code_deadlines.get(&item.id).is_some_and(|c| c.until > now)
    }
    pub fn fresh(&self, id: u64, now: Instant) -> Option<&StashItem> {
        self.get(id).filter(|i| self.alive(i, now))
    }
    /// A delayed Windows notification cannot reset the lifetime of an already
    /// old code. Reject missing/implausibly future timestamps, and retain at
    /// most the remaining part of the ten-minute monotonic session offer.
    pub fn offer_notification_code(&mut self, code: String, from: String, arrived: i64, utc_now: i64, now: Instant, native_note: bool) -> Option<(u64, Instant)> {
        self.offer_notification_code_from(code, from, arrived, utc_now, now, native_note, None)
    }
    /// Messenger provenance is an in-memory policy label, never a sender
    /// identity or persisted private message. Identical digits/from strings
    /// from independent sources remain independent offers.
    pub fn offer_notification_code_from(&mut self, code: String, from: String, arrived: i64,
        utc_now: i64, now: Instant, native_note: bool, messenger: Option<&'static str>) -> Option<(u64, Instant)> {
        if arrived <= 0 || arrived > utc_now.saturating_add(5) { return None; }
        let age = Duration::from_secs(utc_now.saturating_sub(arrived).max(0) as u64);
        let left = Self::CODE_TTL.checked_sub(age).filter(|t| !t.is_zero())?;
        let until = now + left;
        let id = self.push_code(StashKind::Code { code, from }, arrived, now,
            CodeOffer { until, native_note, messenger })?;
        Some((id, until))
    }
    fn push_code(&mut self, kind: StashKind, at: i64, now: Instant, offer: CodeOffer) -> Option<u64> {
        self.expire_codes(now);
        let existing = self.items.iter().position(|i| i.kind == kind && self.code_deadlines.get(&i.id)
            .is_some_and(|c| c.native_note == offer.native_note && c.messenger == offer.messenger));
        let mut item = if let Some(i) = existing { self.items.remove(i) } else {
            self.next = self.next.checked_add(1)?;
            StashItem { id: self.next, at, pinned: false, kind, picture: None }
        };
        item.at = at;
        item.pinned = false;
        let id = item.id;
        self.code_deadlines.insert(id, offer);
        self.items.insert(0, item);
        let mut n = 0;
        self.items.retain(|i| {
            if i.can_keep() { return true; }
            n += 1;
            if n <= Self::CODES { return true; }
            self.code_deadlines.remove(&i.id);
            false
        });
        Some(id)
    }
    pub fn next_code_expiry(&self) -> Option<Instant> { self.code_deadlines.values().map(|c| c.until).min() }
    pub fn expire_codes(&mut self, now: Instant) -> bool {
        let before = self.items.len();
        self.code_deadlines.retain(|_, c| c.until > now);
        self.items.retain(|i| i.can_keep() || self.code_deadlines.contains_key(&i.id));
        before != self.items.len()
    }
    /// Discard just legacy or session-only authentication codes, including
    /// old pinned ones. The ordinary history and its ID sequence stay intact.
    pub fn discard_codes(&mut self) -> bool {
        let before = self.items.len();
        self.items.retain(StashItem::can_keep);
        self.code_deadlines.clear();
        before != self.items.len()
    }
    /// OS notification permission was revoked. Preserve tray-derived session
    /// offers and ordinary user clipboard history, neither of which is part of
    /// that access grant. All provenance remains in memory only.
    pub fn discard_native_codes(&mut self) -> bool {
        let before = self.items.len();
        self.code_deadlines.retain(|_, c| !c.native_note);
        self.items.retain(|i| i.can_keep() || self.code_deadlines.contains_key(&i.id));
        before != self.items.len()
    }
    /// A messenger privacy change does not revoke unrelated tray, native,
    /// or manual clipboard offers; only the affected presentation rule.
    pub fn discard_messenger_codes(&mut self, rules: &std::collections::BTreeMap<String, crate::messenger::Preview>) -> bool {
        let before = self.items.len();
        self.code_deadlines.retain(|_, c| c.messenger.is_none_or(|app|
            rules.get(app).copied().unwrap_or_default() == crate::messenger::Preview::Message));
        self.items.retain(|i| i.can_keep() || self.code_deadlines.contains_key(&i.id));
        before != self.items.len()
    }
    pub fn contains_fresh_code(&self, text: &str, now: Instant) -> bool {
        self.items.iter().any(|i| matches!(&i.kind, StashKind::Code { code, .. } if code == text) && self.alive(i, now))
    }

    /// Admission bounds new file-list history, including pinned entries.
    /// Legacy over-budget/malformed lists are kept as-is. Re-copying an
    /// existing valid item adds no bytes. Failed admission changes nothing.
    fn admit_files(&self, paths: &[String], limit: usize) -> Result<(), FileBatchError> {
        let new = file_batch_cost(paths).ok_or(FileBatchError::Invalid)?;
        if self.items.iter().any(|i| matches!(&i.kind, StashKind::Files(f) if f == paths)) { return Ok(()); }
        let mut sum = new.history_bytes;
        for item in &self.items {
            if let StashKind::Files(old) = &item.kind {
                let cost = file_batch_cost(old).ok_or(FileBatchError::HistoryFull)?;
                sum = sum.checked_add(cost.history_bytes).ok_or(FileBatchError::HistoryFull)?;
                if sum > limit { return Err(FileBatchError::HistoryFull); }
            }
        }
        if sum > limit { Err(FileBatchError::HistoryFull) } else { Ok(()) }
    }
    /// The same thing copied again moves up. Returns image files that fell out.
    /// Call try_push when the user needs a whole-batch rejection notice.
    pub fn push(&mut self, kind: StashKind, at: i64, picture: Option<Picture>) -> Vec<String> {
        self.try_push(kind, at, picture).unwrap_or_default()
    }
    pub fn try_push(&mut self, kind: StashKind, at: i64, picture: Option<Picture>) -> Result<Vec<String>, FileBatchError> {
        self.try_push_at(kind, at, picture, Instant::now(), MAX_FILE_HISTORY_BYTES)
    }
    /// Only a fresh notification creates/renews a code offer. Copy and paste
    /// callers must not re-push one as an ordinary history item.
    pub fn push_at(&mut self, kind: StashKind, at: i64, picture: Option<Picture>, now: Instant) -> Vec<String> {
        self.try_push_at(kind, at, picture, now, MAX_FILE_HISTORY_BYTES).unwrap_or_default()
    }
    fn try_push_at(&mut self, kind: StashKind, at: i64, picture: Option<Picture>, now: Instant, file_limit: usize) -> Result<Vec<String>, FileBatchError> {
        if let StashKind::Files(paths) = &kind { self.admit_files(paths, file_limit)?; }
        if kind.is_code() {
            let _ = self.push_code(kind, at, now, CodeOffer { until: now + Self::CODE_TTL, native_note: false, messenger: None });
            // A code does not evict ordinary history.
            return Ok(vec![]);
        }
        let mut new = match self.items.iter().position(|x| x.kind == kind) {
            Some(i) => self.items.remove(i),
            None => {
                self.next += 1;
                StashItem { id: self.next, at, pinned: false, kind, picture: None }
            }
        };
        new.at = at;
        if let Some(p) = picture {
            new.picture = Some(Picture { shot: p.shot || new.shot(), ..p });
        }
        let image = new.is_image();
        self.items.insert(0, new);
        Ok(self.trim(image))
    }
    /// Let go of the oldest ones of a kind while there are too many. The newest always stays.
    fn trim(&mut self, image: bool) -> Vec<String> {
        let (most, bytes) = if image { (Self::PICTURES, Self::PICTURE_BYTES) } else { (Self::OTHERS, Self::TEXT_BYTES) };
        let mut gone = vec![];
        loop {
            let of: Vec<usize> = (0..self.items.len()).filter(|&i| !self.items[i].pinned && self.items[i].can_keep() && self.items[i].is_image() == image).collect();
            let sum: u64 = of.iter().map(|&i| self.items[i].weight()).sum();
            match of.last() {
                Some(&last) if of.len() > 1 && (of.len() > most || sum > bytes) => gone.push(self.items.remove(last)),
                _ => return images(&gone),
            }
        }
    }
    /// Legacy storage can contain an ambiguous ID. Never turn it into the
    /// first row's data, or remove multiple rows under one action identity.
    pub fn get(&self, id: u64) -> Option<&StashItem> {
        if id==0{return None;}
        let mut rows=self.items.iter().filter(|i|i.id==id);
        let one=rows.next()?;
        rows.next().is_none().then_some(one)
    }
    pub fn remove(&mut self, id: u64) -> Vec<String> {
        if self.get(id).is_none(){return vec![];}
        self.code_deadlines.remove(&id);
        let (gone, keep) = std::mem::take(&mut self.items).into_iter().partition(|i| i.id == id);
        self.items = keep;
        images(&gone)
    }
    /// Explicit idempotent pin state for a stable, ordinary history item.
    /// A repeated Keep command must never turn into Unpin; an ambiguous
    /// legacy ID or any ephemeral code is not an ordinary item.
    pub fn set_pinned(&mut self, id:u64, pinned:bool)->bool {
        if id==0{return false;}
        let mut rows=self.items.iter_mut().filter(|i|i.id==id);
        let Some(i)=rows.next()else{return false;};
        if rows.next().is_some() || !i.can_keep() || i.pinned==pinned{return false;}
        i.pinned=pinned;
        true
    }
    /// Live, unambiguous rows in their existing history order. A malformed
    /// duplicate (even one expired offer) cannot select either row by ID.
    pub fn live_items(&self,now:Instant)->Vec<&StashItem>{
        let mut known=std::collections::HashSet::new();
        let duplicates:std::collections::HashSet<_>=self.items.iter()
            .filter_map(|i|(!known.insert(i.id)).then_some(i.id)).collect();
        self.items.iter().filter(|i|i.id!=0 && !duplicates.contains(&i.id) && self.alive(i,now)).collect()
    }
    /// Exact complete displayed ID set, with no ambiguity hidden by filtering.
    pub fn live_snapshot(&self,now:Instant)->Option<Vec<u64>>{
        let mut known=std::collections::HashSet::new();
        let mut live=Vec::new();
        for i in &self.items{
            if i.id==0||!known.insert(i.id){return None;}
            if self.alive(i,now){live.push(i.id);}
        }
        live.sort_unstable();
        Some(live)
    }
    /// Exact identity of what a clear-unpinned affordance would remove.
    /// Sorting permits a harmless reorder, never a new, removed or newly
    /// pinned item. No title, code, path or clipboard contents are read.
    pub fn clear_snapshot(&self)->Option<Vec<u64>> {
        let mut known=std::collections::HashSet::new();
        let mut ids=Vec::new();
        for item in &self.items{
            if item.id==0 || !known.insert(item.id){return None;}
            if !item.pinned || !item.can_keep(){ids.push(item.id);}
        }
        ids.sort_unstable();
        (!ids.is_empty()).then_some(ids)
    }
    /// The rendered list may have changed between a pointer press and
    /// release, or during a queued accessibility invocation. Reject rather
    /// than silently deleting a different history set.
    pub fn clear_if_snapshot(&mut self, expected:&[u64])->Option<Vec<String>>{
        if self.clear_snapshot().as_deref()!=Some(expected){return None;}
        Some(self.clear())
    }
    /// Pinned things survive.
    pub fn clear(&mut self) -> Vec<String> {
        self.code_deadlines.clear();
        let (keep, gone) = std::mem::take(&mut self.items).into_iter().partition(|i| i.pinned && i.can_keep());
        self.items = keep;
        images(&gone)
    }
    /// What fits a query, pinned ones first, then the newest. Every word has to be in there somewhere.
    pub fn find(&self, query: &str, sort: Sort) -> Vec<u64> {
        let words: Vec<String> = query.split_whitespace().map(|w| w.chars().map(fold).collect()).collect();
        let now = Instant::now();
        let mut v: Vec<&StashItem> = self.live_items(now).into_iter().filter(|i| i.is(sort)).collect();
        if !words.is_empty() {
            v.retain(|i| {
                let t = i.words();
                words.iter().all(|w| t.contains(w.as_str()))
            });
        }
        v.sort_by_key(|i| !i.pinned);
        v.iter().map(|i| i.id).collect()
    }
    /// Only actual old image paths, never the underlying copied Files.
    /// A retained Image OR copied file reference can keep the same owned
    /// picture alive. Compare bounded conservative lexical Windows identity
    /// without probing a user's Files paths, network or filesystem. Unknown
    /// path form/reference count means preserve the old owned file.
    pub fn cleanup_candidates(&self,gone:Vec<String>)->Vec<String>{
        const MAX_REFS:usize=4096;
        if gone.is_empty(){return gone;}
        let mut known=std::collections::HashSet::new();
        let mut n=0usize;
        for i in &self.items{
            let refs=match &i.kind{
                StashKind::Image(p)=>std::slice::from_ref(p),
                StashKind::Files(p)=>p.as_slice(),
                _=>&[],
            };
            for p in refs{
                n+=1;
                if n>MAX_REFS{return vec![];}
                let Some(key)=cleanup_path_key(p)else{return vec![];};
                known.insert(key);
            }
        }
        let mut seen=std::collections::HashSet::new();
        gone.into_iter().filter(|p|cleanup_path_key(p)
            .is_some_and(|key|!known.contains(&key)&&seen.insert(key))).collect()
    }
}

/// Local drive spelling only. Normalize case, slash and the ordinary
/// extended-drive prefix; refuse special or ambiguous spelling rather than
/// guess which actual file it identifies. A false negative merely retains
/// an unused owned picture, not a removed pinned file.
fn cleanup_path_key(path:&str)->Option<String>{
    let slash=path.replace('/',"\\");
    let p=slash.strip_prefix(r"\\?\").unwrap_or(&slash);
    let b=p.as_bytes();
    if b.len()<4||!b[0].is_ascii_alphabetic()||b[1]!=b':'||b[2]!=b'\\'{return None;}
    for part in p.get(3..)?.split('\\'){
        if part.is_empty() || matches!(part,"."|"..") || part.ends_with(['.',' ']) ||
            part.chars().any(|c|c.is_control()||matches!(c,':'|'*'|'?'|'"'|'<'|'>'|'|'|'~')){return None;}
        let stem=part.split('.').next()?.to_ascii_uppercase();
        if matches!(stem.as_str(),"CON"|"PRN"|"AUX"|"NUL"|"CONIN$"|"CONOUT$") ||
            stem.strip_prefix("COM").or_else(||stem.strip_prefix("LPT"))
                .is_some_and(|d|matches!(d,"¹"|"²"|"³") || d.len()==1 && d.bytes().all(|b|b.is_ascii_digit())){return None;}
    }
    // Broad Unicode case folding can retain extra files (e.g. distinct
    // case-sensitive names), but must not remove one on a case alias.
    Some(p.to_lowercase().to_uppercase())
}

fn images(v: &[StashItem]) -> Vec<String> {
    v.iter()
        .filter_map(|i| match &i.kind {
            StashKind::Image(f) => Some(f.clone()),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retention_preview_is_count_only_and_ignores_pins_login_codes_and_bad_times(){
        let day=86_400i64;let now=40*day;
        let mut s=Stash::default();
        let other=|id,at|StashItem{id,at,pinned:false,kind:StashKind::Files(vec!["fixture-picture.png".into(),"fixture-file.txt".into()]),picture:None};
        for id in 1..=55{
            let at=match id{1=>now-7*day,2=>now-7*day-1,3=>now-30*day,4=>now-30*day-1,5=>0,6=>now+1,_=>now};
            s.items.push(other(id,at));
        }
        // Loaded entries, not a filesystem scan; unknown/huge byte weights
        // must not change the estimate of hypothetical entry-count limits.
        for id in 56..=78{s.items.push(StashItem{id,at:now,pinned:false,kind:StashKind::Image("fixture.png".into()),
            picture:Some(Picture{bytes:u64::MAX,..Default::default()})});}
        let mut pin=other(79,1);pin.pinned=true;s.items.push(pin);
        s.items.push(StashItem{id:80,at:1,pinned:false,kind:StashKind::Code{code:"fixture".into(),from:"fixture".into()},picture:None});
        s.items.push(StashItem{id:81,at:1,pinned:true,kind:StashKind::Code{code:"fixture".into(),from:"fixture".into()},picture:None});
        let before=s.items.clone();let serialized=serde_json::to_string(&s).unwrap();
        assert_eq!(s.retention_preview(now),Some(RetentionPreview{other_items:55,image_items:23,
            excess_count:[8,0,0],older_than:[3,1],unknown_age:2}));
        assert_eq!(s.items,before);assert_eq!(serde_json::to_string(&s).unwrap(),serialized);
        // Hypothetical estimates don't apply retention or trim at any age.
        assert_eq!(s.retention_preview(now+31*day).unwrap().older_than,[77,77]);
        assert_eq!(s.items,before);
    }

    #[test]
    fn retention_preview_refuses_ambiguous_or_unavailable_metadata(){
        let mut s=Stash::default();
        assert_eq!(s.retention_preview(0),None);
        assert_eq!(s.retention_preview(1),Some(RetentionPreview::default()));
        let item=StashItem{id:1,at:1,pinned:false,kind:StashKind::Text("fixture".into()),picture:None};
        s.items.push(item.clone());s.items.push(item.clone());
        assert_eq!(s.retention_preview(1),None);
        s.items.pop();s.items[0].id=0;
        assert_eq!(s.retention_preview(1),None);
        s.items=(1..=4097).map(|id|StashItem{id,..item.clone()}).collect();
        assert_eq!(s.retention_preview(1),None);
    }

    #[test]
    fn file_batches_keep_500_to_2000_exact_paths_or_none() {
        let read = |b: &[u8]| decode_file_batch(b, &|| true, |_,_| panic!("wide input must not use ANSI"));
        for n in [1,500,501,800,2000] {
            let paths: Vec<_> = (0..n).map(|i| format!(r"C:\fixture\путь😀\{i}.txt")).collect();
            let cost = file_batch_cost(&paths).unwrap();
            let bytes = encode_file_batch(&paths).unwrap();
            assert_eq!(cost.encoded_bytes, bytes.len());
            assert_eq!(file_list_count(&bytes), Some(n));
            assert_eq!(read(&bytes), Some(paths.clone()));
            let mut s = Stash::default();
            s.try_push(StashKind::Files(paths), 1, None).unwrap();
            assert!(cost.history_bytes >= serde_json::to_string_pretty(&s).unwrap().len());
        }
        let escape = vec![format!("{}{}{}😀", '\\', '"', '\u{001f}').repeat(128)];
        let cost = file_batch_cost(&escape).unwrap();
        let mut s = Stash::default();
        s.try_push(StashKind::Files(escape), 1, None).unwrap();
        assert!(cost.history_bytes >= serde_json::to_string_pretty(&s).unwrap().len());
        let many: Vec<_> = (0..2001).map(|n|format!("fixture-{n}")).collect();
        assert!(encode_file_batch(&many).is_none());
        let mut raw = vec![0;20]; raw[0] = 20;
        for path in &many { raw.extend(path.as_bytes()); raw.push(0); }
        raw.push(0);
        assert!(file_list_count(&raw).is_none());
        assert!(decode_file_batch(&raw, &||true, |_,_|panic!("reject count before decoding")).is_none());
        for path in ["", "fixture\0bad", &"x".repeat(MAX_PATH_UNITS+1)] {
            assert!(encode_file_batch(&[path.into()]).is_none());
        }
        assert!(exact_file_path(&[0xd800,0],1).is_none());
        assert!(exact_file_path(&[1,0,2,0],3).is_none());
        assert!(exact_file_path(&[1,2],1).is_none());
        let mut raw = encode_file_batch(&["😀".into()]).unwrap();
        raw[22..24].copy_from_slice(&0x0041u16.to_le_bytes()); // lone high surrogate
        assert!(read(&raw).is_none());
        let mut raw = encode_file_batch(&["a".into(),"b".into()]).unwrap();
        raw.truncate(raw.len()-2);
        assert!(read(&raw).is_none());
    }
    #[test]
    fn aggregate_wire_budget_is_checked_after_ansi_conversion() {
        let long = "x".repeat(MAX_PATH_UNITS);
        let paths = vec![long.clone();128];
        assert!(file_batch_cost(&paths).is_none());
        let mut raw = vec![0;20]; raw[0] = 20;
        for path in &paths { raw.extend(path.as_bytes()); raw.push(0); }
        raw.push(0);
        assert!(raw.len() < MAX_FILE_BYTES);
        assert_eq!(file_list_count(&raw), Some(128));
        let conversion = |b:&[u8], max| (b.len()<=max).then(||str::from_utf8(b).unwrap().to_owned());
        assert_eq!(decode_file_batch(&raw, &||true, conversion), None);
        raw.truncate(20+127*(MAX_PATH_UNITS+1));
        raw.push(0);
        assert_eq!(decode_file_batch(&raw, &||true, conversion), Some(vec![long;127]));
        raw.resize(MAX_FILE_BYTES+1, 0);
        assert_eq!(file_list_count(&raw), None);
        // Failed conversion/revocation cannot produce a prefix.
        let mut raw = vec![0;20]; raw[0] = 20; raw.extend(b"valid\0\xff\0\0");
        assert!(decode_file_batch(&raw, &||true, |b,_|str::from_utf8(b).ok().map(str::to_owned)).is_none());
        let live = std::cell::Cell::new(true);
        assert!(decode_file_batch(&raw, &||live.get(), |_,_|{ live.set(false); Some("valid".into()) }).is_none());
    }
    #[test]
    fn new_file_budget_includes_pinned_and_never_mutates_old_history_on_rejection() {
        let mut s = Stash::default();
        let now = Instant::now();
        let old = vec![r"C:\old".to_owned()];
        let new = vec![r"C:\new".to_owned()];
        let cost = file_batch_cost(&old).unwrap().history_bytes;
        s.try_push_at(StashKind::Files(old.clone()),1,None,now,cost).unwrap();
        s.items[0].pinned = true;
        let before = serde_json::to_string(&s).unwrap();
        assert_eq!(s.try_push_at(StashKind::Files(new.clone()),2,None,now,cost), Err(FileBatchError::HistoryFull));
        assert_eq!(s.try_push_at(StashKind::Files(vec!["bad\0path".into()]),3,None,now,cost), Err(FileBatchError::Invalid));
        assert_eq!(serde_json::to_string(&s).unwrap(), before);
        s.try_push_at(StashKind::Files(old.clone()),4,None,now,1).unwrap();
        assert!(s.items[0].pinned);
        assert_eq!(s.items[0].kind, StashKind::Files(old));
        assert_eq!(s.next, 1);
        let mut legacy: Stash = serde_json::from_str(r#"{"items":[{"id":7,"at":1,"pinned":true,"kind":{"Files":["bad\u0000path"]}}],"next":7}"#).unwrap();
        let before = serde_json::to_string(&legacy).unwrap();
        assert_eq!(legacy.try_push(StashKind::Files(new),5,None), Err(FileBatchError::HistoryFull));
        assert_eq!(serde_json::to_string(&legacy).unwrap(), before);
        legacy.try_push(StashKind::Text("ordinary fixture".into()),6,None).unwrap();
        assert_eq!(legacy.items.len(), 2);
        assert_eq!(legacy.items[1].id, 7);
    }

    #[test]
    fn explicit_pin_is_idempotent_and_never_accepts_ephemeral_codes() {
        let now=Instant::now();
        let mut st=Stash::default();
        st.push(StashKind::Text("ordinary fixture".into()),1,None);
        let id=st.items[0].id;
        assert!(st.set_pinned(id,true));
        assert!(!st.set_pinned(id,true));
        assert!(st.get(id).unwrap().pinned);
        assert!(st.set_pinned(id,false));
        assert!(!st.set_pinned(id,false));
        let (code,_)=st.offer_notification_code("fixture-auth".into(),"fixture".into(),2,2,now,false).unwrap();
        assert!(!st.set_pinned(code,true));
        assert!(!st.set_pinned(code,false));
        assert!(!st.get(code).unwrap().pinned);
        assert!(st.fresh(code,now+Stash::CODE_TTL).is_none());
        assert!(!serde_json::to_string(&st).unwrap().contains("fixture-auth"));
        // Duplicate legacy IDs are never an exact target.
        let mut duplicate=st.get(id).unwrap().clone();
        duplicate.pinned=true;
        st.items.push(duplicate);
        assert!(!st.set_pinned(id,true));
        assert!(st.clear_snapshot().is_none());
    }
    #[test]
    fn clear_snapshot_is_exact_and_preserves_every_kept_item() {
        let now=Instant::now();
        let mut st=Stash::default();
        st.push(StashKind::Text("kept fixture".into()),1,None);
        let keep=st.items[0].id;
        st.set_pinned(keep,true);
        st.push(StashKind::Text("recent fixture".into()),2,None);
        let recent=st.items[0].id;
        let (offer,_)=st.offer_notification_code("fixture-auth".into(),"fixture".into(),3,3,now,true).unwrap();
        let old=st.clear_snapshot().unwrap();
        assert_eq!(old,vec![recent,offer]);
        st.push(StashKind::Text("new fixture".into()),4,None);
        let added=st.items[0].id;
        assert!(st.clear_if_snapshot(&old).is_none());
        assert!(st.get(recent).is_some() && st.get(offer).is_some() && st.get(added).is_some());
        let next=st.clear_snapshot().unwrap();
        assert!(st.set_pinned(added,true));
        assert!(st.clear_if_snapshot(&next).is_none());
        assert_eq!(st.clear_snapshot().unwrap(),old);
        st.items.reverse();
        assert!(st.clear_if_snapshot(&old).is_some());
        assert!(st.fresh(offer,now).is_none());
        assert!(st.get(recent).is_none());
        assert!(st.get(keep).unwrap().pinned && st.get(added).unwrap().pinned);
        assert!(st.clear_snapshot().is_none());
        assert!(st.clear_if_snapshot(&[]).is_none());
    }

    #[test]
    fn duplicate_id_never_retargets_or_removes_a_distinct_kept_item() {
        let now=Instant::now();
        let mut st=Stash::default();
        st.push(StashKind::Text("kept fixture".into()),1,None);
        let id=st.items[0].id;
        assert!(st.set_pinned(id,true));
        let mut other=st.items[0].clone();
        other.kind=StashKind::Text("different fixture".into());
        other.pinned=false;
        st.items.insert(0,other);
        let before=st.items.clone();
        assert!(st.get(id).is_none());
        assert!(st.fresh(id,now).is_none());
        assert!(st.find("",Sort::All).is_empty());
        assert!(st.live_snapshot(now).is_none());
        assert!(st.remove(id).is_empty());
        assert!(!st.set_pinned(id,false));
        assert!(st.clear_snapshot().is_none());
        assert_eq!(st.items,before);
        let mut zero=st.items[0].clone();zero.id=0;
        st.items.push(zero);
        assert!(st.get(0).is_none());
        assert!(st.remove(0).is_empty());
    }
    #[test]
    fn retained_image_and_file_refs_prevent_physical_cleanup_candidates(){
        let mut st=Stash::default();
        let item=|id,pinned,kind|StashItem{id,at:1,pinned,kind,picture:None};
        let a=r"C:\Owned\Stash\a.png".to_owned();
        let b=r"C:\Owned\Stash\b.png".to_owned();
        let c=r"C:\Owned\Stash\c.png".to_owned();
        let extended=format!("{}{}",r"\\?\",b.to_ascii_lowercase());
        st.items=vec![
            item(1,true,StashKind::Image(a.clone())),
            item(2,false,StashKind::Image(a.clone())),
            item(3,true,StashKind::Files(vec![extended])),
            item(4,false,StashKind::Image(b.clone())),
            item(5,false,StashKind::Image(c.clone())),
        ];
        let snapshot=st.clear_snapshot().unwrap();
        assert_eq!(snapshot,vec![2,4,5]);
        let mut gone=st.clear_if_snapshot(&snapshot).unwrap();
        gone.push(c.replace('\\',"/").to_ascii_uppercase());
        assert_eq!(st.cleanup_candidates(gone),vec![c.clone()]);
        assert!(st.get(1).unwrap().pinned && st.get(3).unwrap().pinned);
        // Same underlying ordinary spelling, not just the same ID.
        st.items.push(item(6,false,StashKind::Image(a.replace('\\',"/").to_ascii_lowercase())));
        let gone=st.remove(6);
        assert!(st.cleanup_candidates(gone).is_empty());
        assert_eq!(cleanup_path_key(r"C:\Owned\Stash\ı.png"),cleanup_path_key(r"c:\owned\stash\I.PNG"));
        // UNC, relative, alternate streams, dot segments, device prefix,
        // short/aliased or trailing-dot spellings cannot establish safety.
        for bad in [r"relative.png",r"\\server\share\picture.png",r"\\.\C:\picture.png",
            r"C:\Owned\..\picture.png",r"C:\picture.png:stream",r"C:\OWNED~1\picture.png",
            r"C:\picture.png.",r"C:relative.png"]{
            st.items.push(item(7,true,StashKind::Files(vec![bad.into()])));
            assert!(st.cleanup_candidates(vec![c.clone()]).is_empty(),"{bad}");
            st.items.pop();
        }
    }

    #[test]
    fn notification_revocation_clears_only_native_ephemeral_codes() {
        let now = Instant::now();
        let mut st = Stash::default();
        st.push(StashKind::Text("ordinary fixture".into()), 999, None);
        let (native, _) = st.offer_notification_code("fixture-native".into(), "native".into(), 1000, 1000, now, true).unwrap();
        let (tray, _) = st.offer_notification_code("fixture-tray".into(), "tray".into(), 1000, 1000, now, false).unwrap();
        assert!(st.discard_native_codes());
        assert!(st.fresh(native, now).is_none());
        assert!(st.fresh(tray, now).is_some());
        assert_eq!(st.items.iter().filter(|i| i.can_keep()).count(), 1);
        assert!(!st.discard_native_codes());
    }
    #[test]
    fn messenger_privacy_removes_only_that_sources_offers_even_when_digits_match() {
        use crate::messenger::Preview;
        let now = Instant::now();
        let mut s = Stash::default();
        s.push(StashKind::Text("ordinary fixture".into()), 100, None);
        let (native, _) = s.offer_notification_code_from("fixture-auth".into(), "fixture".into(), 100, 100, now, true, Some("Telegram")).unwrap();
        let (tray, _) = s.offer_notification_code_from("fixture-auth".into(), "fixture".into(), 100, 100, now, false, Some("Telegram")).unwrap();
        let (other, _) = s.offer_notification_code_from("fixture-auth".into(), "fixture".into(), 100, 100, now, false, Some("Discord")).unwrap();
        let (ordinary, _) = s.offer_notification_code("fixture-auth".into(), "fixture".into(), 100, 100, now, false).unwrap();
        assert_ne!(native, tray); assert_ne!(tray, other); assert_ne!(other, ordinary);
        let rules = std::collections::BTreeMap::from([("Telegram".into(), Preview::App)]);
        assert!(s.discard_messenger_codes(&rules));
        assert!(s.fresh(native, now).is_none() && s.fresh(tray, now).is_none());
        assert!(s.fresh(other, now).is_some() && s.fresh(ordinary, now).is_some());
        assert_eq!(s.items.iter().filter(|i| i.can_keep()).count(), 1);
        assert!(!serde_json::to_string(&s).unwrap().contains("fixture-auth"));
        assert!(!s.discard_messenger_codes(&rules));
    }
    #[test]
    fn delayed_notification_only_gets_remaining_lifetime_and_invalid_age_is_not_offered() {
        let now = Instant::now();
        let mut st = Stash::default();
        let offer = |s: &mut Stash, arrived| s.offer_notification_code("synthetic-auth".into(), "fixture".into(), arrived, 1000, now, true);
        assert!(offer(&mut st, 400).is_none());
        assert!(offer(&mut st, 0).is_none());
        assert!(offer(&mut st, 1006).is_none());
        assert!(st.items.is_empty());
        let (id, until) = offer(&mut st, 410).unwrap();
        assert_eq!(until, now + Duration::from_secs(10));
        assert!(st.fresh(id, until).is_none());
        assert!(st.fresh(id, until - Duration::from_millis(1)).is_some());
    }
    #[test]
    fn session_codes_expire_monotonically_and_do_not_displace_real_history() {
        let now = Instant::now();
        let mut st = Stash::default();
        for n in 0..Stash::OTHERS { st.push(StashKind::Text(format!("ordinary fixture {n}")), n as i64, None); }
        let ordinary: Vec<_> = st.items.iter().map(|i| i.id).collect();
        for n in 0..=Stash::CODES {
            st.push_at(StashKind::Code { code: format!("synthetic{n}"), from: "fixture".into() }, -99, None, now);
        }
        assert_eq!(st.items.iter().filter(|i| !i.can_keep()).count(), Stash::CODES);
        assert_eq!(st.items.iter().filter(|i| i.can_keep()).map(|i| i.id).collect::<Vec<_>>(), ordinary);
        let id = st.items[0].id;
        assert!(st.fresh(id, now + Stash::CODE_TTL - Duration::from_millis(1)).is_some());
        assert!(st.fresh(id, now + Stash::CODE_TTL).is_none());
        assert!(st.expire_codes(now + Stash::CODE_TTL));
        assert_eq!(st.items.len(), Stash::OTHERS);
        assert!(st.next_code_expiry().is_none());
    }
    #[test]
    fn legacy_kept_codes_are_discarded_without_changing_ordinary_history_or_ids() {
        let legacy = r#"{"items":[{"id":7,"at":100,"pinned":true,"kind":{"Code":{"code":"synthetic-auth","from":"fixture"}}},{"id":2,"at":99,"pinned":true,"kind":{"Text":"keep this ordinary fixture"}},{"id":4,"at":98,"pinned":false,"kind":{"Files":["synthetic.txt"]}}],"next":7}"#;
        let mut st: Stash = serde_json::from_str(legacy).unwrap();
        assert!(st.fresh(7, Instant::now()).is_none());
        assert!(!format!("{st:?}").contains("synthetic-auth"));
        let ordinary = st.items[1..].to_vec();
        assert!(st.discard_codes());
        assert_eq!(st.items, ordinary);
        assert!(!st.discard_codes());
        let saved = serde_json::to_string(&st).unwrap();
        assert!(!saved.contains("synthetic-auth"));
        assert_eq!(serde_json::from_str::<Stash>(&saved).unwrap().items, ordinary);
        st.push(StashKind::Text("new fixture".into()), 101, None);
        assert_eq!(st.items[0].id, 8);
    }
    #[test]
    fn picture_hash_uses_the_last_odd_pixel_without_changing_even_legacy_hashes() {
        let even = [1u8; 8];
        let legacy = ((2u64 * 31 + 1).rotate_left(5) ^ u64::from_le_bytes(even)).wrapping_mul(0x517c_c1b7_2722_0a95);
        assert_eq!(picture_hash(2, 1, &even), Some(legacy));
        assert_ne!(picture_hash(1, 1, &[0,0,0,0]), picture_hash(1, 1, &[1,0,0,0]));
        assert!(picture_hash(1, 1, &[0,0,0]).is_none());
    }
    #[cfg(unix)]
    #[test]
    fn prepared_picture_never_follows_a_linked_hash_folder() {
        let base = std::env::temp_dir().join(format!("smooth-picture-links-{}", std::process::id()));
        std::fs::create_dir(&base).unwrap();
        let stash = base.join("stash"); let elsewhere = base.join("elsewhere");
        std::fs::create_dir(&stash).unwrap(); std::fs::create_dir(&elsewhere).unwrap();
        let link = stash.join(format!("{:016x}", 42));
        std::os::unix::fs::symlink(&elsewhere, &link).unwrap();
        assert!(store_prepared_picture(&stash, 42, "synthetic.png", b"\x89PNG\r\n\x1a\nfixture").is_err());
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
        std::fs::remove_file(link).unwrap(); std::fs::remove_dir(stash).unwrap(); std::fs::remove_dir(elsewhere).unwrap(); std::fs::remove_dir(base).unwrap();
    }
    #[test]
    fn shared_dropfiles_parser_rejects_missing_terminators_and_unbounded_paths() {
        let mut ansi = vec![0; 20];
        ansi[0] = 20;
        ansi.extend(b"synthetic.txt\0another.txt\0\0");
        assert_eq!(file_list_count(&ansi), Some(2));
        ansi.pop();
        assert_eq!(file_list_count(&ansi), None);
        let mut excessive = vec![0; 20]; excessive[0] = 20;
        excessive.extend(std::iter::repeat_n(b'a', MAX_PATH_UNITS + 1));
        excessive.extend([0,0]);
        assert_eq!(file_list_count(&excessive), None);
    }
    #[test]
    fn stale_picture_generation_never_creates_a_file_and_current_one_keeps_existing_picture() {
        let root = std::env::temp_dir().join(format!("smooth-prepared-picture-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let gate = ClipboardConsent::new(true);
        let old = gate.generation().unwrap();
        gate.set_enabled(false);
        gate.set_enabled(true);
        let fresh = gate.generation().unwrap();
        let bytes = b"\x89PNG\r\n\x1a\nsynthetic";
        assert!(gate.commit(old, || store_prepared_picture(&root, 42, "fixture.png", bytes)).is_none());
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        let path = gate.commit(fresh, || store_prepared_picture(&root, 42, "fixture.png", bytes)).unwrap().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        let reuse = gate.commit(fresh, || store_prepared_picture(&root, 42, "another.png", b"\x89PNG\r\n\x1a\nnot written")).unwrap().unwrap();
        assert_eq!(reuse, path);
        assert_eq!(std::fs::read(&reuse).unwrap(), bytes);
        gate.set_enabled(false);
        assert!(gate.commit(fresh, || store_prepared_picture(&root, 43, "new.png", bytes)).is_none());
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(path.parent().unwrap()).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
    #[test]
    fn disabled_or_reenabled_clipboard_drops_old_queued_worker_results_before_persisting() {
        let consent = ClipboardConsent::new(false);
        assert_eq!(consent.generation(), None);
        consent.set_enabled(true);
        let old = consent.generation().unwrap();
        consent.set_enabled(true);
        assert_eq!(consent.generation(), Some(old), "unrelated settings are not a revocation");
        let calls = std::cell::Cell::new(0);
        consent.set_enabled(false);
        assert!(!consent.accepts(old));
        assert_eq!(consent.commit(old, || calls.set(1)), None);
        consent.set_enabled(true);
        let next = consent.generation().unwrap();
        assert_ne!(old, next);
        assert_eq!(consent.commit(old, || calls.set(1)), None, "reenable must not revive queued data");
        assert_eq!(calls.get(), 0);
        assert_eq!(consent.commit(next, || calls.set(1)), Some(()));
        assert_eq!(calls.get(), 1);
    }
    #[test]
    fn notification_codes_never_enter_the_persistent_stash_even_if_marked_kept() {
        let mut st = Stash::default();
        st.push(StashKind::Text("ordinary synthetic note".into()), 100, None);
        st.push(StashKind::Code { code: "123456".into(), from: "synthetic auth fixture".into() }, 101, None);
        st.items[0].pinned = true;
        let saved = serde_json::to_string(&st).unwrap();
        assert!(saved.contains("ordinary synthetic note"));
        assert!(!saved.contains("123456"));
        assert!(!saved.contains("synthetic auth fixture"));
    }
    #[test]
    fn one_flight_per_capture_not_one_per_clipboard_message() {
        let mut offers = ShotOffers::default();
        let now = Instant::now();
        let at = |ms| now + Duration::from_millis(ms);
        assert!(!offers.recent(now));
        assert!(offers.accept(1, now));
        assert!(!offers.accept(1, at(140)));
        assert!(!offers.accept(1, at(600)));
        assert!(offers.accept(2, at(610)));
        assert!(!offers.accept(2, at(700)));
        assert!(offers.accept(2, at(1910)));
        assert!(offers.recent(at(1920)));
        assert!(!offers.recent(at(6910)));
    }

    fn text(t: &str) -> StashKind {
        StashKind::Text(t.into())
    }
    fn image(n: impl std::fmt::Display) -> StashKind {
        StashKind::Image(format!("{n}.png"))
    }
    const SHOT: Picture = Picture { w: 8, h: 6, bytes: 900, shot: true };

    #[test]
    fn moves_up_and_forgets() {
        let mut s = Stash::default();
        for i in 0..Stash::OTHERS {
            assert!(s.push(text(&format!("{i}")), 2, None).is_empty());
        }
        let id = s.items[5].id;
        let again = s.items[5].kind.clone();
        s.push(again, 3, None);
        assert_eq!((s.items.len(), s.items[0].id, s.items[0].at), (Stash::OTHERS, id, 3), "the same thing, higher up");
        s.push(text("one more"), 4, None);
        assert_eq!((s.items.len(), s.items.iter().any(|i| i.kind == text("0"))), (Stash::OTHERS, false));
        s.items[0].pinned = true;
        s.clear();
        assert_eq!(s.items.len(), 1);
    }
    #[test]
    fn texts_do_not_push_pictures_out() {
        let mut s = Stash::default();
        s.push(image("a"), 1, Some(SHOT));
        for i in 0..Stash::OTHERS + 5 {
            assert!(s.push(text(&format!("{i}")), 2, None).is_empty());
        }
        let gone: Vec<_> = (0..Stash::PICTURES).flat_map(|i| s.push(image(i), 3, Some(SHOT))).collect();
        assert_eq!(gone, ["a.png"]);
    }
    #[test]
    fn big_pictures_make_room() {
        let big = Some(Picture { bytes: Stash::PICTURE_BYTES / 2, ..SHOT });
        let mut s = Stash::default();
        assert!(s.push(image(1), 1, big).is_empty() && s.push(image(2), 2, big).is_empty());
        s.items[1].pinned = true;
        assert!(s.push(image(3), 3, big).is_empty(), "what is pinned does not count");
        assert_eq!(s.push(image(4), 4, big), ["2.png"]);
        assert_eq!(s.push(image(5), 5, Some(Picture { bytes: Stash::PICTURE_BYTES * 2, ..SHOT })), ["3.png", "4.png"], "the newest stays, whatever it weighs");
    }
    #[test]
    fn an_edit_preserves_the_stash_and_does_not_overwrite_other_edits() {
        use std::fs;
        let root = std::env::temp_dir().join(format!("smooth-edit-copy-{}", std::process::id()));
        let input = root.join("Pic with spaces (тест).PNG");
        assert!(edit_copy(&input, &root.join("bad"), 0).is_err());
        assert!(!root.join("bad").exists());
        fs::create_dir_all(&root).unwrap();
        fs::write(&input, b"original").unwrap();
        let out = root.join("Edits");
        let first = edit_copy(&input, &out, 0).unwrap();
        fs::write(&first, b"edited").unwrap();
        let second = edit_copy(&input, &out, 0).unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read(&first).unwrap(), b"edited");
        assert_eq!(fs::read(&second).unwrap(), b"original");
        assert_eq!(fs::read(&input).unwrap(), b"original");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn a_picture_stays_a_screenshot() {
        let mut s = Stash::default();
        s.push(image(1), 1, Some(SHOT));
        s.push(image(1), 2, Some(Picture { shot: false, ..SHOT }));
        s.push(image(1), 3, None);
        assert_eq!((s.items.len(), s.items[0].picture), (1, Some(SHOT)));
    }
    #[test]
    fn finds() {
        let mut s = Stash::default();
        s.push(text("Zażółć gęślą jaźń"), 1, None);
        s.push(image(1), 2, Some(SHOT));
        s.push(image(2), 3, Some(Picture { shot: false, ..SHOT }));
        s.push(StashKind::Files(vec![r"C:\Trip\Beach.JPG".into(), r"C:\Trip\plan.pdf".into()]), 4, None);
        s.push(text("https://example.com/plan"), 5, None);
        s.items[4].pinned = true;
        let all: Vec<u64> = s.find("", Sort::All);
        assert_eq!(all, [1, 5, 4, 3, 2], "pinned first, then the newest");
        assert_eq!(s.find("gesla ZAZ", Sort::All), [1]);
        assert_eq!(s.find("screenshot", Sort::All), [2]);
        assert_eq!(s.find("picture", Sort::All), [4, 3, 2]);
        assert_eq!(s.find("plan", Sort::All), [5, 4]);
        assert_eq!(s.find("plan", Sort::Files), [4]);
        assert_eq!(s.find("", Sort::Pictures), [4, 3, 2]);
        assert_eq!(s.find("", Sort::Texts), [1, 5]);
        assert!(s.find("plan nothing", Sort::All).is_empty());
    }
    #[test]
    fn knows_what_it_is() {
        let of = |k| StashItem { id: 1, at: 0, pinned: false, kind: k, picture: None };
        assert_eq!(of(text(" https://a.example/x \n")).link(), Some("https://a.example/x"));
        assert_eq!(of(text("see https://a.example/x")).link(), None);
        assert!(of(text("#7aa2f7")).color().is_some() && of(text("#7aa2f")).color().is_none() && of(text("#general")).color().is_none());
        assert_eq!(of(text("  one\r\n\ttwo  ")).line(), "one two");
        assert_eq!(of(StashKind::Files(vec!["a.txt".into(), "b.png".into()])).face(), Some("b.png"));
        assert!(is_picture(r"C:\a.b\c.PnG") && !is_picture(r"C:\a.png\c") && !is_picture("png"));
    }
    #[test]
    fn screenshots() {
        for (program, keys, is) in [
            (r"C:\Program Files\WindowsApps\Microsoft.ScreenSketch\SnippingTool\SnippingTool.exe", None, true),
            ("ShareX.exe", None, true),
            (r"C:\Windows\explorer.exe", Some(3), true),
            ("", Some(60), true),
            ("", Some(61), false),
            ("", None, false),
            // Someone pressed the keys, gave up, and copied a picture from a page.
            ("msedge.exe", Some(5), false),
        ] {
            assert_eq!(is_shot(program, keys), is, "{program}");
        }
    }
    #[test]
    fn reads_what_older_versions_wrote() {
        let s: Stash = serde_json::from_str(r#"{"items":[{"id":7,"at":5,"pinned":true,"kind":{"Image":"x.png"}}],"next":7}"#).unwrap();
        assert_eq!((s.items[0].picture, s.items[0].pinned), (None, true));
        assert!(!serde_json::to_string(&s).unwrap().contains("picture"));
    }
}
