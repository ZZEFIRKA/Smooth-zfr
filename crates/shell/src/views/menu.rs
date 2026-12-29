//! Right-click menus.
use crate::search;
use crate::state::*;
use crate::ui::*;
use smooth_compose::painter::Shared;
use smooth_core::i18n::tr;
use smooth_core::rect;
use smooth_core::removal::{self, Remove};
use smooth_core::stash::StashKind;

struct Item {
    glyph: char,
    label: String,
    act: Act,
    bad: bool,
}
const ROW: f32 = 34.0;
const GAP: f32 = 9.0;
/// Marks a line that only says something.
const QUESTION: char = ' ';

/// Names what the uninstaller belongs to, which may be more than the app that was clicked.
pub fn question(st: &State, id: &str) -> String {
    let name = match st.app(id).map(|a| &a.remove) {
        Some(Remove::Entry(e)) => removal::title(&st.app_name(id), e),
        _ => st.app_name(id),
    };
    tr("Uninstall {}?").replace("{}", &name)
}
fn items(st: &State, monitor: isize, m: &Menu) -> Vec<Option<Item>> {
    let i = |glyph, label: &str, act| Some(Item { glyph, label: label.into(), act, bad: false });
    let bad = |glyph, label: &str, act| Some(Item { glyph, label: label.into(), act, bad: true });
    match m {
        Menu::App(id) => {

            let windows = st.windows_on(id, monitor).len();
            let open = windows > 0;
            // Ambiguous profiles are running HWNDs, never persistent apps.
            if unresolved_window(id) {
                return if open { vec![i(g::CLOSE, tr("Close"), Act::CloseApp(id.clone()))] } else { vec![] };
            }
            let game = id.starts_with("steam:");
            let mut v = vec![];
            if let Some(app)=st.app(id) {
                use crate::projects::{self,Target};
                let exe=std::path::Path::new(&app.target).file_name().and_then(|v|v.to_str()).unwrap_or("").to_ascii_lowercase();
                let project=match exe.as_str(){
                    "explorer.exe"=>Some(Target::Explorer),"code.exe"=>Some(Target::Code),
                    "cursor.exe"=>Some(Target::Cursor),"windowsterminal.exe"|"wt.exe"=>Some(Target::Terminal),
                    _ if id=="Microsoft.Windows.Explorer"=>Some(Target::Explorer),
                    _ if id.starts_with("Microsoft.WindowsTerminal_")=>Some(Target::Terminal),
                    _=>None,
                };
                if let Some(target)=project{
                    for path in st.cfg.search.project_folders.iter().take(4){
                        v.push(i(g::FOLDER,projects::title(path),Act::OpenProject(path.clone(),target)));
                    }
                }
                if exe=="spotify.exe"||id.starts_with("SpotifyAB.SpotifyMusic_"){
                    v.push(i(g::PLAY,"Spotify",Act::Open(What::Music)));
                }
                if matches!(exe.as_str(),"outlook.exe"|"olk.exe"|"thunderbird.exe"){
                    v.push(i(g::WINDOW,tr("Calendar"),Act::Open(What::Calendar)));
                }
                if matches!(exe.as_str(),"discord.exe"|"telegram.exe"|"zoom.exe"|"teams.exe"|"ms-teams.exe"|"spotify.exe"|"chrome.exe"|"firefox.exe"|"msedge.exe"|"brave.exe"|"vlc.exe"|"obs64.exe"|"whatsapp.exe"){
                    v.push(i(g::VOLUME[2],tr("Volume mixer"),Act::Open(What::Quick(Quick::Sound))));
                }
            }
            if let Some(window)=st.discord_on_task(id,monitor).and_then(|v|v.instance){
                v.push(i(g::MIC,tr("Voice controls"),Act::Open(What::Menu(Menu::DiscordVoice(id.clone(),window)))));
            }
            if !v.is_empty(){v.push(None);}
            if open && !game {
                v.push(i(g::ADD, tr("New window"), Act::NewWindow(id.clone())));
            } else if !open {
                v.push(i(g::WINDOW, tr("Open"), Act::Launch(id.clone())));
            }
            if !game && !st.known_browser_profile(id) {
                v.push(i(g::SHIELD, tr("Run as administrator"), Act::Admin(id.clone())));
            }
            v.extend(search::place(st, id).map(|(glyph, label, act)| i(glyph, label, act)));
            if windows > 1 {
                // The way to them without a mouse to hover with.
                v.push(i(g::APPS, tr("All windows"), Act::Windows(id.clone())));
            }
            v.push(None);
            let (glyph, label, action) = search::bar_pin_action(st, id);
            v.push(i(glyph, label, action));
            if let Some((glyph, label, action)) = search::bar_keep_action(st, id) {
                v.push(i(glyph, label, action));
            }
            let (glyph, label, action) = search::start_pin_action(st, id);
            v.push(i(glyph, label, action));
            v.push(if st.cfg.bar.icons.contains_key(id) { i(g::RESTART, tr("Original icon"), Act::ResetIcon(id.clone())) } else { i(g::PICTURE, tr("Change icon…"), Act::ChooseIcon(id.clone())) });
            if open {
                v.push(None);
                v.push(i(g::CLOSE, if windows > 1 { tr("Close all windows") } else { tr("Close") }, Act::CloseApp(id.clone())));
                // Explorer is also the desktop.
                if !st.own_only(monitor) && !id.eq_ignore_ascii_case(smooth_core::tasks::EXPLORER) && !st.profile_end_task_blocked(id) {
                    v.push(bad(g::STOP, tr("End task"), Act::EndTask(id.clone())));
                }
            }
            v
        }
        Menu::DiscordVoice(id,window) => {
            let Some(v)=st.discord_on_task(id,monitor).filter(|v|v.instance==Some(*window)) else {
                return vec![i(QUESTION,tr("Discord controls unavailable"),Act::None)];
            };
            let mut rows=vec![i(QUESTION,&format!("Discord · {}",tr("Voice controls")),Act::None)];
            if let Some(muted)=v.muted.filter(|_|st.cfg.bar.discord_mic){
                rows.push(i(g::MIC,tr(if muted{"Unmute microphone"}else{"Mute microphone"}),Act::Discord(v,false)));
            }
            if let Some(deaf)=v.deaf.filter(|_|st.cfg.bar.discord_ears){
                rows.push(i(g::HEADPHONES,tr(if deaf{"Undeafen"}else{"Deafen"}),Act::Discord(v,true)));
            }
            rows
        }
        Menu::Folder(name) => {
            if !st.local_start_folders() { return vec![]; }
            let mut v = vec![
                i(g::EDIT, tr("Rename folder"), Act::NameFolder(name.clone(), true)),
                i(g::APPS, tr("Ungroup apps"), Act::Ungroup(name.clone())),
            ];
            v.push(i(g::DELETE, tr("Unpin folder and apps"), Act::RemoveGroup(name.clone())));
            v
        },
        Menu::MoveTo(id) => {
            if unresolved_window(id) { return vec![]; }
            let mut v = vec![i(g::ADD, tr("New folder…"), Act::NameFolder(id.clone(), false))];
            for (name, ids) in &st.start_layout().folders {
                if ids.contains(id) {
                    v.push(i(g::LEFT, tr("Move out of folder"), Act::MoveTo(id.clone(), None)));
                } else {
                    v.push(i(g::FOLDER, name, Act::MoveTo(id.clone(), Some(name.clone()))));
                }
            }
            v
        }
        Menu::StartApp(id) => {
            if unresolved_window(id) { return vec![]; }
            let [run, pins, gone] = search::with_app(st, id);
            let mut v = vec![i(g::WINDOW, tr("Open"), Act::Launch(id.clone()))];
            v.extend(run.into_iter().map(|(glyph, label, act)| i(glyph, label, act)));
            v.push(None);
            v.extend(pins.into_iter().map(|(glyph, label, act)| i(glyph, label, act)));
            if st.local_start_folders() && (!st.cfg.bar.native_start_pins || st.start_layout().pins.iter().any(|p| p.eq_ignore_ascii_case(id))) {
                v.push(i(g::FOLDER, tr("Move to folder…"), Act::Open(What::Menu(Menu::MoveTo(id.clone())))));
            }
            if !gone.is_empty() {
                v.push(None);
                v.extend(gone.into_iter().map(|(glyph, label, act)| bad(glyph, label, act)));
            }
            v
        }
        Menu::Uninstall(id) => {
            // The question comes first, right under the pointer, so a second click hits nothing.
            let first = Item { glyph: QUESTION, label: question(st, id), act: Act::None, bad: false };
            vec![Some(first), None, bad(g::DELETE, tr("Uninstall"), Act::Uninstall(id.clone())), i(g::CLOSE, tr("Cancel"), Act::CancelMenu)]
        }
        Menu::File(path) => {
            vec![i(g::WINDOW, tr("Open"), Act::Url(path.clone())), i(g::FOLDER, tr("Show in folder"), Act::Reveal(path.clone())), i(g::COPY, tr("Copy the path"), Act::Copy(path.clone()))]
        }
        Menu::Bar => {
            let mut v = vec![];
            if st.update.newer().is_some() {
                v = vec![i(g::DOWNLOAD, tr("Update Smooth"), Act::Open(What::Update)), None];
            }
            v.extend([
                i(g::SETTINGS, tr("Settings"), Act::Open(What::Settings(Page::General))),
                i(g::HOME, tr("Extra tools"), Act::Toggle(What::Home)),
                i(g::APPS, tr("What is on the bar"), Act::Open(What::Settings(Page::Bar))),
                None,
                i(g::SPEED, tr("Task Manager"), Act::Url("taskmgr.exe".into())),
                i(g::RESTART, tr("Restart Explorer"), Act::RestartExplorer),
                None,
                i(g::CLOSE, tr("Quit"), Act::Quit),
            ]);
            v
        }
        Menu::SystemTools => {
            use smooth_platform::system_tools::{self,Tool};
            if !st.cfg.general.system_tools_key {return vec![];}
            Tool::ALL.into_iter().filter(|t|system_tools::available(*t)).map(|t|{
                let icon=match t {
                    Tool::Apps=>g::APPS,Tool::Power=>g::POWER,Tool::About=>g::INFO,Tool::Network=>g::NETWORK,
                    Tool::Devices=>g::SETTINGS,Tool::Disks=>g::DISK,Tool::Events=>g::CLOCK,
                    Tool::Tasks=>g::SPEED,Tool::Explorer=>g::FOLDER,Tool::PowerShell=>g::WINDOW,
                };
                i(icon,tr(t.label()),Act::SystemTool(t))
            }).collect()
        },
        Menu::Power => vec![
            i(g::LOCK, tr("Lock"), Act::Session(Session::Lock)),
            i(g::MOON, tr("Sleep"), Act::Session(Session::Sleep)),
            i(g::SIGN_OUT, tr("Sign out"), Act::Session(Session::SignOut)),
            None,
            i(g::RESTART, tr("Restart"), Act::Session(Session::Restart)),
            i(g::POWER, tr("Shut down"), Act::Session(Session::ShutDown)),
        ],
        Menu::Tray(pid) => vec![bad(g::STOP, tr("End task"), Act::EndProcess(*pid))],
        Menu::TrayGroup(id) => {
            let Some(group) = st.cfg.bar.tray_group(*id) else { return vec![] };
            let mut v = vec![];
            if group.icons.len() > 1 {
                v.push(i(g::APPS, tr("Ungroup panel"), Act::TraySplit(*id)));
            }
            v.push(i(g::UNPIN, tr("Remove panel from bar"), Act::TrayRemove(*id)));
            for n in super::quick::tray_group(st, *id) {
                if let Some(key) = st.tray_keys.get(n) {
                    let name = st.tray[n].tip.lines().next().filter(|s| !s.is_empty()).unwrap_or(tr("Background app"));
                    v.push(i(g::CLOSE, &format!("{} {name}", tr("Remove")), Act::TrayUnpin(*id, key.clone())));
                }
            }
            v
        }
        Menu::Stash(id) => {
            let Some(x) = st.stash.fresh(*id,std::time::Instant::now()) else { return vec![] };
            let mut v = vec![];
            v.push(i(g::COPY, tr("Copy"), Act::StashCopy(*id)));
            if x.pinned { v.push(i(g::UNPIN,tr("Unpin"),Act::StashSetPinned(*id,false))); }
            v.push(None);
            match &x.kind {
                StashKind::Files(f) => {
                    if let Some(f) = f.first() {
                        v.push(i(g::WINDOW, tr("Open"), Act::Url(f.clone())));
                        v.push(i(g::FOLDER, tr("Show in folder"), Act::Reveal(f.clone())));
                    }
                }
                StashKind::Text(_) if st.cfg.feeds.clipboard && x.color().is_some() => {
                    use smooth_core::clipboard_colour::{Format,Target};
                    for target in [Format::Rgb,Format::Hsl].into_iter().filter_map(|format|Target::for_item(x,format)) {
                        v.push(i(g::COPY,&target.css(),Act::StashColourCopy(target)));
                    }
                }
                StashKind::Text(_) if x.link().is_some() => v.extend(x.link().map(|l| i(g::GLOBE, tr("Open link"), Act::Url(l.into())))),
                StashKind::Image(p) => {
                    v.extend([i(g::WINDOW, tr("Open"), Act::Url(p.clone())), i(g::EDIT, tr("Edit a copy"), Act::Edit(p.clone())), i(g::FOLDER, tr("Show in folder"), Act::Reveal(p.clone()))])
                }
                _ => {}
            }
            if v.last().is_some_and(|l| l.is_some()) {
                v.push(None);
            }
            v.push(bad(g::DELETE, tr("Delete"), Act::StashDelete(*id)));
            v
        }
    }
}

pub fn size(st: &State, sh: &Shared, ctx: Ctx, m: &Menu) -> (f32, f32) {
    let v = items(st, ctx.monitor, m);
    let w = v.iter().flatten().map(|i| sh.measure(&i.label, 13.0, if i.glyph == QUESTION { 600 } else { 400 }, None).0 - if i.glyph == QUESTION { 28.0 } else { 0.0 });
    let w = w.fold(120.0, f32::max).min(320.0);
    (w.ceil() + 68.0, v.iter().map(|i| if i.is_some() { ROW } else { GAP }).sum::<f32>() + 14.0)
}

pub fn draw(ui: &mut Ui, m: &Menu) {
    let c = ui.c;
    let mut a = ui.p.area().inset(7.0, 7.0);
    for i in items(ui.st, ui.ctx.monitor, m) {
        let Some(i) = i else {
            let r = a.cut_top(GAP);
            ui.p.fill(rect(r.x + 8.0, r.cy() - 0.5, r.w - 16.0, 1.0), 0.0, c.line);
            continue;
        };
        let r = a.cut_top(ROW);
        if i.glyph == QUESTION {
            ui.text(&i.label, r.inset(11.0, 0.0), 13.0, 600, c.text);
            continue;
        }
        ui.spot(r, &i.label, 11.0, i.act);
        let mut q = r.inset(11.0, 0.0);
        let col = if i.bad { c.bad } else { c.text };
        ui.p.icon(i.glyph, q.cut_left(16.0), 14.0, if i.bad { c.bad } else { c.dim });
        q.cut_left(12.0);
        ui.text(&i.label, q, 13.0, 400, col);
    }
}

#[test]
fn colour_menu_adds_only_explicit_verified_css_rows_and_keeps_old_actions() {
    use smooth_core::{config::{Config,Lang},stash::{StashItem,StashKind}};
    use smooth_platform::util::SystemLook;
    let mut st=State::new(Config::default(),SystemLook{dark:true,transparency:false,animations:false,h24:true,language:Lang::En});
    st.cfg.feeds.clipboard=true;
    st.stash.items=vec![StashItem{id:1,at:1,pinned:false,kind:StashKind::Text("#336699".into()),picture:None}];
    let values=items(&st,0,&Menu::Stash(1));
    let colour:Vec<_>=values.iter().flatten().filter_map(|row| match row.act {
        Act::StashColourCopy(target)=>Some((target,row.label.as_str())),_=>None,
    }).collect();
    assert_eq!(colour.len(),2);
    assert_eq!(colour[0].1,"rgb(51, 102, 153)");assert_eq!(colour[1].1,"hsl(210, 50%, 40%)");
    assert!(values.iter().flatten().any(|row|matches!(row.act,Act::StashCopy(1))));
    assert!(values.iter().flatten().any(|row|matches!(row.act,Act::StashDelete(1))));
    let stale=Act::StashColourCopy(colour[0].0);
    assert!(crate::ui::action_available(&st,&stale));
    st.cfg.feeds.clipboard=false;
    assert!(!crate::ui::action_available(&st,&stale));
    assert!(!items(&st,0,&Menu::Stash(1)).iter().flatten().any(|row|matches!(row.act,Act::StashColourCopy(_))));
    st.cfg.feeds.clipboard=true;
    st.stash.items[0].kind=StashKind::Text("#123456".into());
    assert!(!crate::ui::action_available(&st,&stale));
    st.stash.items[0].kind=StashKind::Text("#+12345".into());
    assert!(!items(&st,0,&Menu::Stash(1)).iter().flatten().any(|row|matches!(row.act,Act::StashColourCopy(_))));
}
