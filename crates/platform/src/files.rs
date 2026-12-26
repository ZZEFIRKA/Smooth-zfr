//! Finding files through the index Windows already keeps. Nothing is indexed here.
use windows::core::*;
use windows::Storage::Search::*;
use windows::Storage::*;
use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};

#[path = "file_index_model.rs"]
mod model;
pub use model::Hit;
pub(super) use model::path_key as local_path_key;

const DRIVE_FIXED: u32 = 3;

pub(super) fn fixed_local_path(path: &str) -> bool {
    let Some(key) = model::path_key(path) else { return false };
    let Some(root) = key.get(..3) else { return false };
    unsafe { GetDriveTypeW(&HSTRING::from(root)) == DRIVE_FIXED }
}

fn logical_letters() -> impl Iterator<Item = char> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26).filter(move |i| mask & (1 << i) != 0).map(|i| (b'A' + i as u8) as char)
}

fn home() -> Option<String> {
    std::env::var("USERPROFILE").ok().filter(|h| model::path_key(h).is_some())
}

/// Files and folders under the user's local profile, newest indexed first.
pub fn search(query: &str, max: u32) -> Result<Vec<Hit>> {
    let Some((home, filter)) = home().zip(model::names(query)) else { return Ok(vec![]) };
    if max == 0 || !fixed_local_path(&home) {
        return Ok(vec![]);
    }
    let max = (max as usize).min(model::MAX_HITS);
    let hits = find(&home, &filter, (4 * max) as u32)?;
    Ok(model::profile_hits(hits, &home, max))
}

/// Additional indexed matches from fixed local drives, excluding previously
/// displayed/profile results. No folder crawling or checking network drives.
/// The caller still checks its query generation before publishing.
pub fn elsewhere(query: &str, max_extra: usize, known: &[Hit], current: impl FnMut() -> bool) -> Vec<Hit> {
    let Some((home, filter)) = home().zip(model::names(query)) else { return vec![] };
    model::extra_hits(logical_letters(), &home, known, max_extra, current, |root, limit| {
        if !fixed_local_path(root) { return vec![]; }
        find(root, &filter, limit).unwrap_or_default()
    })
}

fn find(dir: &str, filter: &str, max: u32) -> Result<Vec<Hit>> {
    let o = QueryOptions::new()?;
    o.SetFolderDepth(FolderDepth::Deep)?;
    o.SetIndexerOption(IndexerOption::OnlyUseIndexer)?;
    o.SetUserSearchFilter(&HSTRING::from(filter))?;
    let sort = o.SortOrder()?;
    sort.Clear()?;
    sort.Append(&SortEntry { PropertyName: h!("System.DateModified").clone(), AscendingOrder: false })?;
    let dir = StorageFolder::GetFolderFromPathAsync(&HSTRING::from(dir))?.join()?;
    let items = dir.CreateItemQueryWithOptions(&o)?.GetItemsAsync(0, max)?.join()?;
    Ok(items
        .into_iter()
        .filter_map(|i| Some(Hit { name: i.Name().ok()?.to_string(), path: i.Path().ok()?.to_string(), folder: i.IsOfType(StorageItemTypes::Folder).unwrap_or(false) }))
        .collect())
}
