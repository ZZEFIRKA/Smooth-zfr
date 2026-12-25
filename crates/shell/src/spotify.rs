//! Local Spotify Desktop integration. Only inspect the player controls and the queue.
//! UI Automation objects stay on the background MTA thread.
use smooth_platform::{util, wins};
use std::time::Duration;
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        System::{Com::*, Variant::VARIANT},
        UI::{Accessibility::*, WindowsAndMessaging::*},
    },
};
#[path = "spotify_art.rs"]
mod art;
type Element = IUIAutomationElement;

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Read,
    Queue,
    Shuffle,
    Repeat,
    History,
    Page(usize, bool),
    Browse(String),
    Pick(String),
    Like,
    Play(usize, String),
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub art: std::collections::HashMap<(usize, usize), String>,
    pub library: Vec<(String, String)>,
    pub tracks: Vec<(String, String)>,
    pub heading: String,
    pub history: bool,
    pub items: Vec<(String, String)>,
    pub status: String,
    pub shuffle: bool,
    pub repeat: bool,
    pub liked: bool,
    pub ready: bool,
    pub library_label: String,
}
fn window() -> Option<HWND> {
    unsafe extern "system" fn add(h: HWND, l: LPARAM) -> BOOL {
        if unsafe { IsWindowVisible(h).as_bool() && GetWindowTextLengthW(h) > 0 } {
            unsafe { (*(l.0 as *mut Vec<HWND>)).push(h) };
        }
        true.into()
    }
    let mut v: Vec<HWND> = vec![];
    unsafe { EnumWindows(Some(add), LPARAM(&mut v as *mut _ as isize)).ok()? };
    v.into_iter().find(|&h| util::process_path(wins::pid(h)).is_some_and(|p| p.to_lowercase().ends_with("\\spotify.exe")))
}
fn find(u: &IUIAutomation, el: &Element, prop: UIA_PROPERTY_ID, value: &str) -> Option<Element> {
    unsafe { el.FindFirst(TreeScope_Descendants, &u.CreatePropertyCondition(prop, &VARIANT::from(value)).ok()?).ok() }
}
fn press(el: &Element) -> Result<()> {
    unsafe {
        if let Ok(b) = el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
            return b.Invoke();
        }
        el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)?.Toggle()
    }
}
fn name(e: &Element) -> String {
    unsafe { e.CurrentName().unwrap_or_default().to_string() }
}
fn list(u: &IUIAutomation, el: &Element, kind: UIA_CONTROLTYPE_ID) -> Result<IUIAutomationElementArray> {
    unsafe { el.FindAll(TreeScope_Descendants, &u.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(kind.0))?) }
}
fn play_name(label: &str) -> Option<&str> {
    ["Play ", "Pause ", "Воспроизвести ", "Приостановить "].iter().find_map(|prefix| label.strip_prefix(prefix))
}
fn invoke_tab(el: &Element) -> Result<()> {
    if press(el).is_ok() {
        return Ok(());
    }
    unsafe {
        if let Ok(tab) = el.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) {
            return tab.Select();
        }
    }
    press(el)
}
fn read(cmd: &Command) -> Result<Snapshot> {
    let mut snap = Snapshot::default();
    let Some(h) = window() else {
        snap.status = "Open Spotify Desktop to see your queue".into();
        return Ok(snap);
    };
    unsafe {
        let u: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let root = u.ElementFromHandle(h)?;
        let bar = ["Now playing bar", "Панель воспроизведения", "Сейчас играет"].iter().find_map(|n| find(&u, &root, UIA_NamePropertyId, n));
        let Some(bar) = bar else {
            snap.status = "Open the Spotify window, then refresh".into();
            return Ok(snap);
        };
        let controls = bar.FindAll(TreeScope_Descendants, &u.CreateTrueCondition()?)?;
        snap.ready = true;
        let mut queue = None;
        let mut action = None;
        for i in 0..controls.Length()? {
            let el = controls.GetElement(i)?;
            if ![UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId].contains(&el.CurrentControlType()?) {
                continue;
            }
            let label = name(&el).to_lowercase();
            let kind = if label == "queue" || label == "очередь" {
                queue = Some(el.clone());
                Command::Queue
            } else if label.contains("shuffle") || label.contains("перемеш") {
                snap.shuffle = label.starts_with("disable") || label.contains("отключ");
                Command::Shuffle
            } else if label.contains("repeat") || label.contains("повтор") {
                snap.repeat = label.starts_with("disable")
                    || label.contains("one")
                    || label.contains("отключ")
                    || el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId).and_then(|t| t.CurrentToggleState()).is_ok_and(|v| v == ToggleState_On);
                Command::Repeat
            } else if label.contains("liked songs") || label.contains("понравившиеся") || label == "add to playlist" || label == "add to library" || label == "add to other playlist" {
                snap.library_label = name(&el);
                snap.liked = label.starts_with("remove") || label.starts_with("удал") || label.contains("playlist");
                Command::Like
            } else {
                continue;
            };
            if &kind == cmd {
                action = Some(el);
            }
        }
        let panel = || find(&u, &root, UIA_AutomationIdPropertyId, "queue-panel");
        if matches!(cmd, Command::Shuffle | Command::Repeat | Command::Like) {
            if let Some(el) = action {
                press(&el)?
            } else {
                snap.status = "This control is unavailable for this track".into();
                return Ok(snap);
            }
            std::thread::sleep(Duration::from_millis(320));
            return read(&Command::Read);
        }
        let mut covers = art::Covers::default();
        let bottom = bar.CurrentBoundingRectangle().map_or(0, |r| r.top);
        let grids = list(&u, &root, UIA_DataGridControlTypeId)?;
        for gi in 0..grids.Length()?.min(14) {
            let grid = grids.GetElement(gi)?;
            let heading = name(&grid);
            let library = matches!(heading.as_str(), "Your Library" | "Моя медиатека" | "Медиатека");
            if !library
                && (!snap.tracks.is_empty()
                    || heading.is_empty()
                    || matches!(heading.as_str(), "Now playing" | "Next up" | "Сейчас играет" | "Recently played" | "Недавно прослушано")
                    || list(&u, &grid, UIA_TreeItemControlTypeId)?.Length()? > 0)
            {
                continue;
            }
            let buttons = list(&u, &grid, UIA_ButtonControlTypeId)?;
            let mut previous = None;
            let mut edge = None;
            for i in 0..buttons.Length()?.min(480) {
                let b = buttons.GetElement(i)?;
                let label = name(&b);
                let Some(full) = play_name(&label) else {
                    previous = Some(b);
                    continue;
                };
                if let Command::Page(col, down) = cmd {
                    if *col == usize::from(!library) && (*down || edge.is_none()) {
                        edge = Some(b.clone());
                    }
                }
                let (title, artist) = full.split_once(" by ").unwrap_or((full, ""));
                if library {
                    if let Command::Browse(wanted) = cmd {
                        if wanted == full {
                            if let Some(el) = &previous {
                                press(el)?;
                                for _ in 0..10 {
                                    std::thread::sleep(Duration::from_millis(160));
                                    if find(&u, &root, UIA_NamePropertyId, full).is_some_and(|v| v.CurrentControlType().ok() == Some(UIA_DataGridControlTypeId)) {
                                        break;
                                    }
                                }
                                return read(&Command::Read);
                            }
                        }
                    }
                    if let Ok(r) = b.CurrentBoundingRectangle() {
                        covers.add(0, snap.library.len(), r);
                    }
                    snap.library.push((full.to_owned(), String::new()));
                } else {
                    if let Command::Pick(wanted) = cmd {
                        if wanted == full {
                            press(&b)?;
                            std::thread::sleep(Duration::from_millis(350));
                            return read(&Command::Read);
                        }
                    }
                    snap.heading = heading.clone();
                    if let Ok(r) = b.CurrentBoundingRectangle() {
                        covers.add(1, snap.tracks.len(), r);
                    }
                    snap.tracks.push((title.into(), artist.into()));
                }
            }
            if let Some(b) = edge {
                if let Ok(scroll) = b.GetCurrentPatternAs::<IUIAutomationScrollItemPattern>(UIA_ScrollItemPatternId) {
                    scroll.ScrollIntoView()?;
                    std::thread::sleep(Duration::from_millis(400));
                    return read(&Command::Read);
                }
            }
        }
        let mut q = panel();
        if q.is_none() && matches!(cmd, Command::Queue | Command::History) {
            if let Some(el) = queue {
                press(&el)?;
            }
            for _ in 0..5 {
                std::thread::sleep(Duration::from_millis(180));
                q = panel();
                if q.is_some() {
                    break;
                }
            }
        }
        let Some(q) = q else {
            covers.finish(h, bottom, &mut snap);
            snap.status = "Show the queue in Spotify to load upcoming tracks".into();
            return Ok(snap);
        };
        let tabs = list(&u, &root, UIA_TabItemControlTypeId)?;
        for i in 0..tabs.Length()? {
            let tab = tabs.GetElement(i)?;
            if !matches!(name(&tab).as_str(), "Recently played" | "Queue" | "Очередь" | "Недавно прослушано" | "Недавно прослушанные") {
                continue;
            }
            let history = matches!(name(&tab).as_str(), "Recently played" | "Недавно прослушано" | "Недавно прослушанные");
            let selected = tab.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId).and_then(|v| v.CurrentIsSelected()).is_ok_and(|b| b.as_bool());
            if selected {
                snap.history = history
            }
            if !selected && matches!((cmd, history), (Command::History, true) | (Command::Queue, false)) {
                invoke_tab(&tab)?;
                for _ in 0..10 {
                    std::thread::sleep(Duration::from_millis(160));
                    if tab.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId).and_then(|v| v.CurrentIsSelected()).is_ok_and(|b| b.as_bool()) {
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(150));
                return read(&Command::Read);
            }
        }
        let q = if snap.history { find(&u, &root, UIA_AutomationIdPropertyId, "history-panel").unwrap_or(q) } else { q };
        let rows = list(&u, &q, UIA_TreeItemControlTypeId)?;
        // The first tree item belongs to the separate 'Now playing' grid.
        let now = ["Now playing", "Сейчас играет"].iter().find_map(|n| find(&u, &q, UIA_NamePropertyId, n));
        let skip = if now.is_some() && !snap.history { 1 } else { 0 };
        for i in skip..rows.Length()?.min(51) {
            let row = rows.GetElement(i)?;
            let title = name(&row);
            let artists = list(&u, &row, UIA_HyperlinkControlTypeId)?;
            let artist = (0..artists.Length()?).filter_map(|j| artists.GetElement(j).ok().map(|e| name(&e))).collect::<Vec<_>>().join(", ");
            if let Command::Play(index, expected) = cmd {
                if *index == snap.items.len() && expected == &title {
                    let buttons = list(&u, &row, UIA_ButtonControlTypeId)?;
                    for j in 0..buttons.Length()? {
                        let b = buttons.GetElement(j)?;
                        let text = name(&b);
                        if text.starts_with("Play ") || text.starts_with("Воспроизвести ") {
                            press(&b)?;
                            std::thread::sleep(Duration::from_millis(450));
                            return read(&Command::Read);
                        }
                    }
                }
            }
            if let Ok(r) = row.CurrentBoundingRectangle() {
                covers.add(2, snap.items.len(), r);
            }
            snap.items.push((title, artist));
        }
        if snap.history && snap.items.is_empty() {
            let buttons = list(&u, &q, UIA_ButtonControlTypeId)?;
            for i in 0..buttons.Length()?.min(180) {
                let b = buttons.GetElement(i)?;
                let s = name(&b);
                let Some(full) = play_name(&s) else { continue };
                let (title, artist) = full.split_once(" by ").unwrap_or((full, ""));
                if let Command::Play(n, wanted) = cmd {
                    if *n == snap.items.len() && wanted == title {
                        press(&b)?;
                        std::thread::sleep(Duration::from_millis(350));
                        return read(&Command::Read);
                    }
                }
                snap.items.push((title.into(), artist.into()));
            }
        }
        if matches!(cmd, Command::Play(..)) {
            snap.status = "Queue changed. Select the track again.".into();
        } else if snap.items.is_empty() {
            snap.status = "No upcoming tracks".into();
        }
        covers.finish(h, bottom, &mut snap);
    }
    Ok(snap)
}
pub fn request(link: &crate::jobs::Link, cmd: Command) {
    use std::sync::mpsc::{sync_channel, SyncSender};
    use std::sync::OnceLock;
    static TX: OnceLock<SyncSender<Command>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = sync_channel(3);
        let link = link.clone();
        util::thread("spotify", move || {
            let mut web = crate::spotify_web::Library::default();
            for cmd in rx {
                if crate::app::file("spotify-session.dat").exists() {
                    if !matches!(cmd, Command::Page(..)) {
                        link.send(crate::jobs::Msg::Spotify(web.snapshot(&cmd)));
                    }
                    continue;
                }
                let result = read(&cmd).unwrap_or_else(|_| Snapshot { status: "Spotify did not respond. Refresh to retry.".into(), ..Snapshot::default() });
                link.send(crate::jobs::Msg::Spotify(result));
            }
        });
        tx
    });
    let _ = tx.try_send(cmd);
}
pub fn preview() -> Snapshot {
    read(&Command::Read).unwrap_or_default()
}
#[test]
#[ignore = "requires a running Spotify desktop client"]
fn live_queue() {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
    let q = read(&Command::Read).unwrap();
    for col in 0..3 {
        println!("art {col}: {}", q.art.keys().filter(|k| k.0 == col).count());
    }
    println!("{} library, {} tracks, {} rows, status {}", q.library.len(), q.tracks.len(), q.items.len(), q.status);
    assert!(q.ready && !q.items.is_empty());
}
