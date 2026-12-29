//! Draws any view into a file, without touching the screen: `smooth --render home out.png`.
//! Used to look at the interface while working on it, and for the pictures in the docs.
use crate::state::*;
use crate::ui::*;
use crate::{layout, views};
use smooth_compose::{Bitmap, Gfx, Painter};
use smooth_core::agents::{Agent, Phase};
use smooth_core::color::{rgb, Color, Palette};
use smooth_core::config::{Agents, Config, Island, Lang};
use smooth_core::date::Date;
use smooth_core::edit::TextBox;
use smooth_core::feeds::{Sky, Town, Weather};
use smooth_core::i18n::tr;
use smooth_core::ics::Event;
use smooth_core::release::{Note, Release, Version};
use smooth_core::removal::{Entry, Remove};
use smooth_core::stash::{Picture, Sort, StashKind};
use smooth_core::store::{OwnEvent, Todo};
use smooth_core::tasks::Task;
use smooth_core::usage::{Plan, Window};
use smooth_core::{rect, Rect};
use smooth_platform as os;
use smooth_platform::image::Pixels;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::Result;
use windows::Win32::System::WinRT::*;

/// `what out.png [light] [language-code] [scale=1.5] [wall=picture.jpg] [accent=#rrggbb]`; with an accent the
/// picture is used as it is, so that several views can be put back into one scene.
pub fn run(args: &[String]) -> Result<()> { run_inner(args,None) }

/// Review mode supplies only the fixed demo, with a retained create-new
/// output handle. No profile/extra render arguments or path-based WIC writes.
pub(crate) fn review_start(output:&mut std::fs::File)->Result<()> {
    run_inner(&["start".into(),String::new()],Some(output))
}

fn run_inner(args:&[String],mut review:Option<&mut std::fs::File>)->Result<()> {
    unsafe {
        RoInitialize(RO_INIT_SINGLETHREADED)?;
        let _queue = CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })?;
        let has = |f: &str| args.iter().any(|a| a == f);
        let val = |f: &str| args.iter().find_map(|a| a.strip_prefix(f)?.strip_prefix('='));
        let language = args.iter().skip(2).find_map(|s| Lang::from_code(s.strip_prefix("lang=").unwrap_or(s)))
            .unwrap_or(Lang::En).resolve(Lang::En);
        smooth_core::i18n::set_language(language);
        let gfx = Gfx::new()?;
        gfx.shared.set_locale(smooth_core::i18n::tag());
        let scale: f32 = val("scale").and_then(|s| s.parse().ok()).unwrap_or(1.0);
        let viewport = val("viewport").and_then(|s| s.split_once('x')).and_then(|(w, h)| {
            let (w, h) = (w.parse::<f32>().ok()?, h.parse::<f32>().ok()?);
            ((320.0..=4096.0).contains(&w) && (240.0..=2160.0).contains(&h)).then_some((w, h))
        }).unwrap_or((1920.0, 1080.0));
        let mut st = demo(!has("light"), val("wall"), val("accent").and_then(Color::parse));
        st.cfg.general.language = language;
        if has("language-menu") { st.settings_choice = Some(SettingsChoice::Language); }
        if has("themes") { st.settings_choice=Some(SettingsChoice::Themes); }
        if has("palette") {
            st.settings_choice = Some(SettingsChoice::PaletteShare);
            st.drafts.insert(Field::PaletteCode, TextBox::new("SZ1-D-8cd7ca-142127-081013-142127-_-_"));
        }
        if has("projects") {
            st.settings_choice = Some(SettingsChoice::Projects);
            st.cfg.search.project_folders = vec![r"D:\Studio\Film".into(),r"D:\Code\Sample".into()];
        }
        if has("diagnostics") {
            st.settings_choice = Some(SettingsChoice::Diagnostics);
        }
        if has("profiles") {
            st.settings_choice = Some(SettingsChoice::Workspaces);
            st.cfg.save_workspace("Studio".into());
            st.cfg.bar.order.reverse();
            st.cfg.look.accent = "#8FC5E8".into();
            st.cfg.save_workspace("Focus".into());
        }
        let name = args.first().map_or("bar", |s| s.as_str());
        if has("headset-battery") {
            st.cfg.bar.battery_pins=vec![smooth_core::config::BatteryPin{name:"Headphones".into(),id:None}];
        }
        if has("device-batteries") {
            device_batteries(&mut st, !has("bluetooth-off"));
        }
        if has("dense-pins") {
            for (i, name) in ["Project workspace", "Development environment", "Long application name", "Системные инструменты", "Резервное копирование", "Dodatkowe narzędzia"].into_iter().cycle().take(18).enumerate() {
                st.apps.push(os::apps::App { id: format!("preview-app-{i}"), name: format!("{name} {}", i + 1), ..Default::default() });
            }
            st.cfg.bar.start_pins = Some(st.apps.iter().map(|a| a.id.clone()).collect());
        }
        if let Some(status) = val("headsetcontrol") {
            // Synthetic offscreen-only approval states: no file selection, validation, or execution.
            use crate::headsetcontrol::Status;
            let path = r"C:\Preview\headsetcontrol-windows-x86_64.exe".to_owned();
            st.headsetcontrol_status = match status {
                "candidate" => Status::Candidate { version: "4.4.0", path: path.clone() },
                "verified" => Status::Verified { version: "4.4.0" },
                "invalid" => Status::Invalid,
                _ => Status::Disabled,
            };
            if matches!(status, "verified" | "invalid") {
                st.cfg.bar.headsetcontrol = Some(smooth_core::config::HeadsetControlApproval {
                    path, sha256: "preview-only-not-an-approved-digest".into(),
                });
            }
            if name.starts_with("settings-") {
                st.drafts.insert(Field::SettingsSearch, TextBox::new("HeadsetControl"));
            }
            if status == "verified" && has("device-batteries") {
                let device = &mut st.radio_devices.as_mut().expect("demo devices")[1];
                device.source = os::radio_battery::Source::HeadsetControl;
                device.estimated = true;
                st.cfg.bar.battery_pins.push(smooth_core::config::BatteryPin{name:device.name.clone(),id:Some(device.id.clone())});
            }
        }
        if has("app-output") {
            st.cfg.general.show_app_audio_routing = true;
            st.app_output_menu = st.sound.sessions.first().map(|s| s.exe.clone());
        }
        if name == "layers" {
            let dir = std::path::PathBuf::from(args.get(1).map_or(".", |s| s.as_str()));
            let names: Vec<_> = args[2.min(args.len())..].iter().filter(|a| *a != "light" && Lang::from_code(a).is_none() && *a != "language-menu" && !a.contains('=')).collect();
            // Sharp enough to be seen from up close.
            crate::icons::SIZE.store(256, std::sync::atomic::Ordering::Relaxed);
            let picture = |f: &str| val(f).and_then(|p| os::image::load(p, 512).ok()).map(|p| Bitmap::new(p.w, p.h, p.bgra));
            let mut icons = std::collections::HashMap::from([("Notes".to_string(), picture("icon"))]);
            icons.insert(format!("{}{}", crate::icons::FACE, val("face").unwrap_or("")), picture("face"));
            let staged = || {
                let mut st = demo(!has("light"), None, val("accent").and_then(Color::parse));
                st.cfg.general.language = language;
                if has("language-menu") { st.settings_choice = Some(SettingsChoice::Language); }
                st.notes[0].face = val("face").map(|f| smooth_core::toast::Face { path: f.into(), round: true });
                if let Some(p) = val("cover").and_then(|p| os::image::load(p, 640).ok()) {
                    let tint = smooth_core::color::accent(&p.rgba());
                    st.cover = Some((Arc::new(p.clone()), Bitmap::new(p.w, p.h, p.bgra), tint));
                }
                st
            };
            return layers(&gfx, staged, icons, &dir, &names, scale);
        }
        if has("private") {
            st.cfg = Config::load(&crate::app::file("config.toml")).map_err(|_| windows::core::Error::new(windows::Win32::Foundation::E_FAIL, tr("Smooth could not safely read or preserve settings. Your existing settings were not changed. Check file access and free space, then try again.")))?;
            st.apps = os::apps::installed();
            st.user = os::util::user_name();
            st.recent.clear();
            st.month = true;
            if name == "music" {
                st.spotify = crate::spotify::preview();
            }
        }
        let Some(list) = pick(&mut st, name) else {
            eprintln!("unknown view: {name}");
            std::process::exit(2);
        };
        let out = args.get(1).cloned().unwrap_or("out.png".into());
        // The first pass finds out which pictures are needed.
        for pass in 0..2 {
            let (w, h, px) = paint(&gfx, &st, &list, scale, viewport)?;
            let wanted: Vec<String> = st.wanted.borrow_mut().drain().collect();
            for k in wanted {
                let i = crate::icons::load(&k).map(|p| Bitmap::new(p.w, p.h, p.bgra));
                st.icons.borrow_mut().insert(k, i);
            }
            let pixels=Pixels{w,h,bgra:px};
            if let Some(file)=review.as_deref_mut(){
                if pass==1{
                    use std::io::Write;
                    let bytes=os::image::png_bytes(&pixels,16*1024*1024)?;
                    file.write_all(&bytes).and_then(|_|file.sync_all()).map_err(|_|windows::core::Error::new(
                        windows::Win32::Foundation::E_FAIL,"Review PNG output could not be written"))?;
                }
            }else{
                os::image::save_png(std::path::Path::new(&out),&pixels)?;
            }
        }
        Ok(())
    }
}

fn device_batteries(st: &mut State, bluetooth_on: bool) {
    use os::radio_battery::{Device, Kind, Source};
    st.radio_devices = Some(vec![
        Device { id: "receiver:preview-mouse".into(), name: "Wireless Mouse".into(), kind: Kind::Mouse, battery: Some(78),
            charging: None, source: Source::Hidpp, container: None, estimated: true },
        Device { id: "receiver:preview-headset".into(), name: "Wireless Headset".into(), kind: Kind::Headset, battery: Some(38),
            charging: Some(true), source: Source::WindowsProperty, container: None, estimated: false },
        Device { id: "receiver:preview-keyboard".into(), name: "Wireless Keyboard".into(), kind: Kind::Keyboard, battery: None,
            charging: None, source: Source::WindowsProperty, container: None, estimated: false },
    ]);
    st.net.bluetooth = Some(bluetooth_on);
    st.cfg.bar.battery_pins=st.radio_devices.as_ref().unwrap().iter().map(|d|smooth_core::config::BatteryPin{name:d.name.clone(),id:Some(d.id.clone())}).collect();
}

fn pick(st: &mut State, name: &str) -> Option<Vec<What>> {
    let page = |s: &str| Page::ALL.into_iter().find(|p| format!("{p:?}").to_lowercase() == s);
    let island = |s: &str| Island::ALL.iter().copied().find(|i| format!("{i:?}").to_lowercase() == s);
    Some(vec![match name {
        "bar" => return Some(vec![]),
        "music" => What::Music,
        "reminder"|"checklist"|"format"=>{
            use crate::state::Field;
            crate::notebook::fixture(st);
            st.drafts.entry(Field::NoteBody).or_default().set("Первая строка\n- [x] Сохранить\n- [ ] Проверить");
            if name=="format"{st.book.menu=Some((670.,220.));st.book.marks=vec![7;50];}
            if name=="reminder"{
                st.book.mode=crate::notebook::Mode::Reminder;
                st.book.date=Some(st.today());st.book.month=st.book.date;
                st.drafts.entry(Field::NotePrompt).or_default().set("16:30");
            }
            What::Notebook
        }
        "notebook" => {crate::notebook::fixture(st);What::Notebook}
        "calendar" => What::Calendar,
        "home" => What::Home,
        "month" => {
            st.month = true;
            st.tab = Tab::Todo;
            What::Home
        }
        "notes" => {
            st.tab = Tab::Notes;
            What::Home
        }
        "start" => What::Start,
        "search" => {
            st.drafts.insert(Field::Search, TextBox::new("no"));
            st.field = Some(Field::Search);
            st.results = crate::search::results(st, "no");
            What::Start
        }
        "search-file" => {
            // Fully synthetic selected-file fixture. No user file or actual
            // directory is read by this screenshot; the thumbnail is seeded.
            let path = r"C:\Preview\Design references\Selected image.png";
            st.drafts.insert(Field::Search, TextBox::new("image"));
            st.field = Some(Field::Search);
            st.results = vec![crate::search::file_hit(&os::files::Hit {
                name: "Selected image.png".into(), path: path.into(), folder: false
            })];
            st.selected = 0;
            let mut px = Vec::new();
            for y in 0..60 {
                for x in 0..80 {
                    px.extend_from_slice(if y < 36 && x < 54 { &[115, 166, 80, 255] }
                        else if y < 36 { &[192, 146, 92, 255] }
                        else { &[53, 83, 136, 255] });
                }
            }
            let thumbnail = Bitmap::new(80, 60, px);
            st.icons.borrow_mut().insert(format!("preview:{path}"), Some(thumbnail.clone()));
            st.icons.borrow_mut().insert(path.into(), Some(thumbnail));
            What::Start
        }
        "code" => What::Code,
        "update" | "updating" | "updated" | "stuck" => {
            st.update = new_version(name != "updated");
            match name {
                "updating" => st.update.stage = Stage::Fetching(0.46),
                "stuck" => st.update.stage = Stage::Failed(tr("What arrived is not what was published").into()),
                _ => {}
            }
            What::Update
        }
        "clips" | "clips-pictures" | "clips-search" | "clips-empty" | "shot" | "pill-shot" => {
            copy(st);
            if name.ends_with("pictures") {
                st.sort = Sort::Pictures;
            }
            if name.ends_with("search") {
                st.drafts.insert(Field::Clips, TextBox::new("the"));
            }
            if name.ends_with("empty") {
                st.stash = Default::default();
            }
            st.field = Some(Field::Clips);
            st.clips = st.stash.find(st.draft(Field::Clips), st.sort);
            st.selected = st.newest();
            match name {
                "shot" => What::Shot,
                "pill-shot" => {
                    (st.track, st.code) = (None, None);
                    What::Island(Island::Pill)
                }
                _ => What::Clips,
            }
        }
        "about" => {
            st.update = new_version(true);
            What::Settings(Page::About)
        }
        "newer" => {
            st.update = new_version(true);
            What::Home
        }
        "switcher" => What::Switcher,
        "browse" | "newest" => {
            st.browsing = true;
            st.field = Some(Field::Search);
            if name == "newest" {
                st.rank = Rank::Newest;
                for a in &mut st.apps {
                    a.installed_at = os::apps::install_time(a);
                }
            }
            st.results = crate::search::results(st, "");
            What::Start
        }
        "wide" => What::Windows(st.tasks[0].id.clone()),
        "windows" => What::Windows("Notes".into()),
        "media-preview" | "media-paused" => {
            let id = "MSEdge";
            st.players.push(os::media::Player { key: 1, app: id.into(), playing: name == "media-preview", can_play_pause: true, can_prev: true, can_next: true });
            st.owner.insert(401, id.into());
            st.wins.push(os::wins::Win { extent:(1920,1080), hwnd: 401, title: "Northern Lights – The Quiet Hours".into(), aumid: id.into(), exe: String::new(), pid: 1, minimized: true, monitor: 1 });
            What::Windows(id.into())
        }
        "carried" => What::Carried(61),
        "quick" => What::Quick(Quick::Main),
        "wifi" => What::Quick(Quick::Wifi),
        "bluetooth" => What::Quick(Quick::Bluetooth),
        "sound" => What::Quick(Quick::Sound),
        "power" => What::Quick(Quick::Power),
        "weather" => What::Weather,
        "menu" => What::Menu(Menu::App("Notes".into())),
        "menu-start" => What::Menu(Menu::StartApp("Notes".into())),
        "menu-uninstall" => What::Menu(Menu::Uninstall("Notes".into())),
        "tip" => What::Tip("Visual Studio Code".into()),
        "welcome0" => What::Welcome(0),
        "welcome1" => What::Welcome(1),
        "welcome2" => What::Welcome(2),
        _ => match name.split_once('-') {
            Some(("settings", p)) => What::Settings(page(p)?),
            Some(("widget", i)) => What::Widget(island(i)?),
            Some(("pill", mode)) => {
                if mode != "music" {
                    st.track = None;
                }
                let soon = Instant::now() + Duration::from_secs(60);
                match mode {
                    "toast" => st.toast = st.notes.first().map(|n| Toast { note: n.clone(), until: soon, to: To::Sender, native_lease: Some(1) }),
                    "agent" => st.agents = Some(vec![agent("Dark theme for the settings", Phase::Question)]),
                    "agents" => st.agents = Some(vec![agent("Dark theme for the settings", Phase::Working), agent("Release notes", Phase::Working)]),
                    "code" => {}
                    "volume" => st.volume_until = Some(soon),
                    "timer" => st.timer = Some(Timer { total: 1500, ends: Instant::now() + Duration::from_secs(1112), paused: None, focus: true }),
                    _ => {}
                }
                st.cfg.alerts.agents = Agents::All;
                if mode != "code" {
                    st.code = None;
                }
                if mode == "next" {
                    st.events[0].start = st.now + 720;
                }
                What::Island(Island::Pill)
            }
            _ => return None,
        },
    }])
}

/// Somebody has been copying for a while; the pictures are the ones Windows comes with.
fn copy(st: &mut State) {
    let utc = os::util::now();
    let mut put = |k, ago, p| {
        st.stash.push(k, utc - ago, p);
    };
    let mut at = 86400 * 3;
    for (i, name) in [
        "Screen\\img105",
        "Wallpaper\\ThemeB\\img25",
        "Wallpaper\\ThemeC\\img30",
        "Screen\\img104",
        "Wallpaper\\ThemeD\\img33",
        "Wallpaper\\ThemeA\\img21",
        "Wallpaper\\Windows\\img19",
        "Screen\\img101",
    ]
    .into_iter()
    .enumerate()
    {
        let path = format!("C:\\Windows\\Web\\{name}.jpg");
        if let Ok(Pixels { w, h, .. }) = os::image::load(&path, 4096) {
            let bytes = std::fs::metadata(&path).map_or(0, |m| m.len());
            put(StashKind::Image(path), at, Some(Picture { w, h, bytes, shot: i % 2 == 1 }));
            at /= 3;
        }
    }
    put(StashKind::Text("#2f7cf6".into()), 400, None);
    put(
        StashKind::Text("The harbour office opens at eight. Bring the blue folder and both sets of keys, and ask for the tide table at the desk.\n\nThe boat leaves from the second pier.".into()),
        200,
        None,
    );
    put(StashKind::Files(vec![r"C:\Windows\notepad.exe".into(), r"C:\Windows\win.ini".into()]), 120, None);
    put(StashKind::Text("https://www.rust-lang.org/learn".into()), 50, None);
    if let Some(i) = st.stash.items.iter().find(|i| i.shot()) {
        st.shot = Some(Shot { id: i.id, until: Instant::now() + Duration::from_secs(60), away: false });
    }
}

/// The parts of views, each in a file of its own and without the glass, for putting them together elsewhere.
/// `layers.json` says where everything goes. A view can have a value: `pill-volume:0.4`, `search:timer 10`.
fn layers(gfx: &Rc<Gfx>, demo: impl Fn() -> State, mut icons: std::collections::HashMap<String, Option<Rc<Bitmap>>>, dir: &std::path::Path, names: &[&String], scale: f32) -> Result<()> {
    let _ = std::fs::create_dir_all(dir);
    let sh = &gfx.shared;
    let four = |r: Rect| serde_json::json!([r.x, r.y, r.w, r.h]);
    let hex = |c: Color| serde_json::json!([c.r, c.g, c.b, c.a]);
    let mut all = serde_json::Map::new();
    for (n, full) in names.iter().enumerate() {
        let (name, value) = full.split_once(':').unwrap_or((full, ""));
        let mut st = demo();
        let Some(list) = pick(&mut st, name) else {
            eprintln!("unknown view: {name}");
            continue;
        };
        let number = value.parse::<f32>().ok();
        match (name, number) {
            ("pill-volume", Some(v)) => st.sound.volume = v,
            ("pill-timer", Some(v)) => st.timer = Some(Timer { total: 600, ends: Instant::now(), paused: None, focus: false }).map(|t| Timer { ends: t.ends + Duration::from_secs_f32(v), ..t }),
            ("switcher", Some(v)) => {
                st.switch_selected = v as usize;
                st.switch.truncate(6);
            }
            ("search", _) if !value.is_empty() => {
                st.drafts.insert(Field::Search, TextBox::new(value));
                st.results = crate::search::results(&st, value);
                st.selected = 0;
            }
            _ => {}
        }
        let mut ctx = Ctx { apps: 10, monitor: 1, w: 1920.0, h: 1080.0 };
        let whole = list.is_empty();
        let parts: Vec<(What, Rect)> = if whole {
            layout::islands(&st, sh, &mut ctx, None).into_iter().map(|(i, r)| (What::Island(i), r)).collect()
        } else {
            let s = views::size(&st, sh, ctx, &list[0]);
            vec![(list[0].clone(), rect(0.0, 0.0, s.0, s.1))]
        };
        for (what, r) in parts {
            let key = match &what {
                What::Island(i) if whole => format!("{full}/{}", format!("{i:?}").to_lowercase()),
                _ => full.to_string(),
            };
            let file = |k: &str| format!("{n}{}{k}.png", if whole { key.rsplit('/').next().unwrap_or("") } else { "" });
            let mut out = Out::default();
            // Twice: the first time finds out which pictures are needed.
            for _ in 0..2 {
                st.icons.borrow_mut().extend(icons.clone());
                let (w, h) = ((r.w * scale).ceil() as u32, (r.h * scale).ceil() as u32);
                let bgra = gfx.offscreen(w, h, scale, |p| {
                    p.inner(rect(0.0, 0.0, r.w, r.h), |p| {
                        let mut ui = Ui::new(p, &st, ctx);
                        views::draw(&mut ui, &what);
                        out = ui.out;
                    });
                    if let Some((a, h)) = out.body {
                        p.clip(a);
                        p.inner(rect(a.x, a.y, a.w, h), |p| views::body(&mut Ui::new(p, &st, ctx), &what));
                        p.unclip();
                    }
                })?;
                os::image::save_png(&dir.join(file("")), &Pixels { w, h, bgra })?;
                for k in st.wanted.borrow_mut().drain() {
                    icons.entry(k.clone()).or_insert_with(|| crate::icons::load(&k).map(|p| Bitmap::new(p.w, p.h, p.bgra)));
                }
            }
            let mut sprites = vec![];
            for (i, s) in out.sprites.iter().enumerate() {
                let (w, h) = ((s.r.w * scale * 1.5).ceil() as u32, (s.r.h * scale * 1.5).ceil() as u32);
                let bgra = gfx.offscreen(w, h, scale * 1.5, |p| draw_sprite(p, &st.pal, &s.draw, p.area()))?;
                let name = file(&format!("-{i}"));
                os::image::save_png(&dir.join(&name), &Pixels { w, h, bgra })?;
                sprites.push(serde_json::json!({ "key": s.key, "at": four(s.r), "file": name }));
            }
            let view = serde_json::json!({
                "file": file(""), "at": four(r), "radius": views::radius(&st, &what, r.h), "sprites": sprites,
                "ring": out.ring.map(|(r, q)| serde_json::json!([r.x, r.y, r.w, r.h, q])),
                "wave": out.wave.map(|(r, c)| serde_json::json!({ "at": four(r), "colour": hex(c) })),
                "caret": out.caret.map(four),
                "windows": out.thumbs.iter().map(|(h, r)| serde_json::json!({ "id": h, "at": four(*r) })).collect::<Vec<_>>(),
                "spots": out.spots.iter().map(|s| serde_json::json!({ "name": s.label, "at": four(s.r) })).collect::<Vec<_>>(),
            });
            all.insert(key, view);
        }
        let p = &st.pal;
        all.insert("palette".into(), serde_json::json!({ "accent": hex(p.accent), "text": hex(p.text), "dim": hex(p.dim), "rim": hex(p.rim), "top": hex(p.tint.0), "bottom": hex(p.tint.1) }));
    }
    let _ = std::fs::write(dir.join("layers.json"), serde_json::Value::Object(all).to_string());
    Ok(())
}

fn new_version(newer: bool) -> Update {
    let own = Version::own();
    let item = |t: &str| Note::Item(t.into());
    let notes = vec![
        Note::Head("New".into()),
        item("Smooth updates itself: the pill tells when there is a new version, one click brings it."),
        item("Windows can be moved to another screen by dragging their preview."),
        Note::Head("Better".into()),
        item("Alt+Tab lays windows out wider than tall."),
        item("Notifications show the picture of whoever wrote."),
    ];
    let version = if newer { Version(own.0, own.1 + 1, 0) } else { own };
    let release = Release { version, notes, url: String::new(), api: String::new(), size: 1, sum: String::new(), page: String::new() };
    Update { release: Some(release), stage: Stage::Rest, looked: Some(Date::new(2026, 5, 14).at(16 * 60)), ..Update::default() }
}

fn agent(title: &str, phase: Phase) -> Agent {
    Agent { id: title.into(), title: title.into(), project: "Notes".into(), run: String::new(), phase }
}

fn glass(p: &mut Painter, st: &State, r: Rect, radius: f32) {
    for i in (1..=14).rev() {
        let g = i as f32 * 1.6;
        p.fill(rect(r.x - g, r.y - g + 5.0, r.w + 2.0 * g, r.h + 2.0 * g), radius + g, Color::BLACK.alpha(if st.pal.dark { 0.018 } else { 0.007 }));
    }
    p.fill_gradient(r, radius, &[(0.0, st.pal.tint.0), (1.0, st.pal.tint.1)], false);
    p.stroke(r, radius, 1.0, st.pal.rim);
}

/// One view the way the compositor would show it.
pub fn view(p: &mut Painter, st: &State, ctx: Ctx, w: &What, r: Rect) -> Out {
    let mut out = Out::default();
    p.inner(r, |p| {
        let mut ui = Ui::new(p, st, ctx);
        views::draw(&mut ui, w);
        out = ui.out;
        if let Some((r, q)) = out.ring {
            p.stroke(r, q, 2.0, st.pal.accent);
        }
        for s in &out.sprites {
            draw_sprite(p, &st.pal, &s.draw, s.r);
        }
        if let Some((r, c)) = out.wave {
            for i in 0..5 {
                let h = r.h * [0.45, 0.8, 1.0, 0.6, 0.3][i];
                p.fill(rect(r.x + i as f32 * 5.6, r.cy() - h / 2.0, 3.4, h), 1.7, c);
            }
        }
        if let Some((r, t, s)) = &out.marquee {
            p.text(t, *r, *s);
        }
        if let Some(r) = out.caret {
            p.fill(r, 0.8, st.pal.accent);
        }
        for (_, r) in &out.thumbs {
            p.fill_gradient(*r, 9.0, &[(0.0, rgb(0x2b3350)), (1.0, rgb(0x10131f))], false);
        }
        if let Some((r, h)) = out.body {
            p.clip(r);
            p.inner(rect(r.x, r.y, r.w, h), |p| {
                let mut ui = Ui::new(p, st, ctx);
                views::body(&mut ui, w);
                let o = ui.out;
                if let Some((r, q)) = o.ring {
                    p.stroke(r, q, 2.0, st.pal.accent);
                }
                if let Some(c) = o.caret {
                    p.fill(c, 0.8, st.pal.accent);
                }
            });
            p.unclip();
        }
    });
    out
}
fn paint(gfx: &Rc<Gfx>, st: &State, list: &[What], scale: f32, viewport: (f32, f32)) -> Result<(u32, u32, Vec<u8>)> {
    let sh = &gfx.shared;
    let mut ctx = Ctx { apps: 10, monitor: 1, w: viewport.0, h: viewport.1 };
    let (w, h) = match list.first() {
        None => (viewport.0, 130.0),
        Some(x) => {
            let s = views::size(st, sh, ctx, x);
            (s.0 + 80.0, s.1 + 80.0)
        }
    };
    let (pw, ph) = ((w * scale) as u32, (h * scale) as u32);
    let px = gfx.offscreen(pw, ph, scale, |p| {
        match &st.wallpaper {
            Some(b) => p.image(b, p.area(), 0.0, 1.0),
            None => p.fill_gradient(p.area(), 0.0, &[(0.0, rgb(0x3a4a7a)), (1.0, rgb(0xb0688c))], true),
        }
        match list.first() {
            None => {
                let strip = layout::strip(st);
                p.fill(rect(0.0, h - strip, w, strip), 0.0, Color::BLACK);
                let all = layout::islands(st, sh, &mut ctx, None);
                for (i, r) in all {
                    let r = r.offset(0.0, h - ctx.h);
                    let what = What::Island(i);
                    p.fill(r, views::radius(st, &what, r.h), Color::BLACK);
                    p.stroke(r, views::radius(st, &what, r.h), 1.0, Color::WHITE.alpha(0.13));
                    view(p, st, ctx, &what, r);
                }
            }
            Some(x) => {
                let r = rect(40.0, 40.0, w - 80.0, h - 80.0);
                glass(p, st, r, views::radius(st, x, r.h));
                view(p, st, ctx, x, r);
            }
        }
    })?;
    Ok((pw, ph, px))
}

/// A made-up day, so that every view has something to show.
#[test]
#[ignore = "Windows native offscreen weather controls; run alone"]
fn weather_detail_keeps_the_existing_pane_and_targets_the_selected_local_day() -> Result<()> {
    if crate::isolated_graphics_test(concat!(module_path!(), "::weather_detail_keeps_the_existing_pane_and_targets_the_selected_local_day")) {
        return Ok(());
    }
    unsafe { RoInitialize(RO_INIT_SINGLETHREADED)?; }
    let _queue = unsafe {
        CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        })?
    };
    let gfx = Gfx::new()?;
    let mut st = demo(true, None, None);
    let ctx = Ctx { apps: 0, monitor: 0, w: 720.0, h: 600.0 };
    let forecast = st.weather.as_ref().unwrap();
    let tomorrow = forecast.today.add(1);
    let next = st.weather_detail.target(forecast, tomorrow).unwrap();
    let mut before = None;
    for selected in [false, true] {
        if selected {
            assert!(st.weather_detail.toggle(st.weather.as_ref().unwrap(), next));
        }
        assert_eq!(views::size(&st, &gfx.shared, ctx, &What::Weather), (400.0, 376.0));
        gfx.offscreen(400, 376, 1.0, |p| {
            let mut ui = Ui::new(p, &st, ctx);
            views::widgets::draw(&mut ui, &What::Weather);
            let rows: Vec<_> = ui.out.spots.iter().filter(|s| matches!(&s.act, Act::ForecastDay(_))).collect();
            assert_eq!(rows.len(), 4);
            let r = rows[0].r;
            let position = (r.x, r.y, r.w, r.h);
            assert!(r.x >= 0.0 && r.y >= 0.0 && r.right() <= 400.0 && r.bottom() <= 376.0);
            assert_eq!(rows[0].role, Role::Radio(selected));
            assert!(crate::search_identity::activation_key(&rows[0].act, None).is_some());
            if let Some(old) = before { assert_eq!(position, old); } else { before = Some(position); }
        })?;
    }
    let open=st.weather_detail.week_target(st.weather.as_ref().unwrap()).unwrap();
    assert!(st.weather_detail.toggle_week(st.weather.as_ref().unwrap(),open));
    for language in [smooth_core::config::Lang::En,smooth_core::config::Lang::Ru,smooth_core::config::Lang::Pl]{
        smooth_core::i18n::set_language(language);
        gfx.shared.set_locale(smooth_core::i18n::tag());
        st.cfg.general.language=language;
        assert_eq!(views::size(&st,&gfx.shared,ctx,&What::Weather),(400.0,376.0));
        gfx.offscreen(400,376,1.0,|p|{
            let mut ui=Ui::new(p,&st,ctx);
            views::widgets::draw(&mut ui,&What::Weather);
            let rows:Vec<_>=ui.out.spots.iter().filter(|s|matches!(&s.act,Act::ForecastDay(_))).collect();
            assert_eq!(rows.len(),7);
            assert!(rows.iter().all(|s|s.r.x>=0.0&&s.r.y>=0.0&&s.r.right()<=400.0&&s.r.bottom()<=376.0));
            let toggle=ui.out.spots.iter().find(|s|matches!(&s.act,Act::ForecastWeek(_))).unwrap();
            assert!(crate::search_identity::activation_key(&toggle.act,None).is_some());
        })?;
    }
    Ok(())
}

fn demo(dark: bool, wall: Option<&str>, accent: Option<Color>) -> State {
    let mut cfg = Config::default();
    cfg.general.name = "Ada".into();
    cfg.bar.native_start_pins = false;
    cfg.bar.native_taskbar_pins = false;
    cfg.bar.order = vec![Island::Wallpaper, Island::Github, Island::Cpu, Island::Memory, Island::Status, Island::Pill, Island::Apps, Island::Ai, Island::Disk];
    cfg.weather.town = Some(Town { name: "Kraków".into(), region: "Małopolskie, Polska".into(), lat: 50.0, lon: 20.0 });
    cfg.feeds.github = "ada".into();
    let mut st = State::new(cfg, os::util::SystemLook { dark, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En });
    let day = Date::new(2026, 5, 14);
    (st.now, st.day) = (day.at(16 * 60 + 29), day);
    st.user = "Ada Nowak".into();
    let picture = match wall {
        Some(f) => os::image::load(f, if accent.is_some() { 4096 } else { 480 }).ok(),
        None => None,
    };
    if let (None, Some(a)) = (&picture, accent) {
        st.accent = a;
        st.cfg.bar.order.retain(|i| *i != Island::Wallpaper);
    }
    if let Some(mut p) = picture {
        match accent {
            Some(a) => {
                st.accent = a;
                st.cfg.bar.order.retain(|i| *i != Island::Wallpaper);
            }
            None => {
                st.accent = smooth_core::color::accent(&p.rgba()).unwrap_or(st.accent);
                p.blur(9);
            }
        }
        st.wallpaper = Some(Bitmap::new(p.w, p.h, p.bgra));
    }
    st.pal = Palette::new(dark, st.accent, st.cfg.look.tint);
    let app = |id: &str, name: &str, t: &str| os::apps::App { id: id.into(), name: name.into(), target: t.into(), ..Default::default() };
    st.apps = vec![
        app("Microsoft.Windows.Explorer", "Explorer", ""),
        app("Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", "Notepad", ""),
        app("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", "Calculator", ""),
        app("Microsoft.Paint_8wekyb3d8bbwe!App", "Paint", ""),
        app("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", "Terminal", ""),
        app("MSEdge", "Microsoft Edge", ""),
        app("Notes", "Notes", ""),
        app("windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel", "Settings", ""),
    ];
    let notes = &mut st.apps[6];
    (notes.target, notes.remove) = (r"C:\Program Files\Notes\notes.exe".into(), Remove::Entry(Entry { name: "Notes".into(), ..Default::default() }));
    let ids: Vec<String> = st.apps.iter().map(|a| a.id.clone()).collect();
    st.taskbar_pins = ids[..5].to_vec();
    st.tasks = ids
        .iter()
        .enumerate()
        .map(|(i, id)| Task { id: id.clone(), windows: if i % 2 == 0 { (0..1 + i as isize / 3).map(|k| (i * 10) as isize + k + 1).collect() } else { vec![] }, pinned: i < 5 })
        .collect();
    for t in &st.tasks {
        for w in &t.windows {
            st.owner.insert(*w, t.id.clone());
            let title = match w {
                1 => "Pictures",
                21 => "Calculator",
                41 => "cargo build",
                42 => "~/projects",
                61 => "Packing list",
                62 => "Recipes",
                _ => "Ideas for the garden",
            };
            st.wins.push(os::wins::Win { hwnd: *w, title: title.into(), aumid: t.id.clone(), exe: String::new(), pid: 1, minimized: w % 4 == 3, extent: (3440, 1440), monitor: 1 });
        }
    }
    st.active = 21;
    st.attention.insert(61);
    st.switch = st.wins.iter().map(|w| w.hwnd).collect();
    st.switch_selected = 1;
    st.selected = 1;
    let mut cover = vec![];
    for y in 0..96u32 {
        for x in 0..96u32 {
            let d = ((x as f32 - 60.0).hypot(y as f32 - 38.0) / 26.0).min(1.0);
            cover.extend_from_slice(&[(150.0 - 70.0 * d) as u8, (120.0 + 60.0 * (1.0 - d)) as u8, (240.0 - 60.0 * d - y as f32 * 0.6) as u8, 255]);
        }
    }
    let cover = Arc::new(Pixels { w: 96, h: 96, bgra: cover });
    let tint = smooth_core::color::accent(&cover.rgba());
    st.cover = Some((cover.clone(), Bitmap::new(96, 96, cover.bgra.clone()), tint));
    st.track = Some(os::media::Track {
        app: "MSEdge".into(),
        title: "Northern Lights".into(),
        artist: "The Quiet Hours".into(),
        cover: Some(cover),
        playing: true,
        position: 83.0,
        duration: 214.0,
        at: Instant::now(),
        pill_progress: None,
        can_next: true,
        can_prev: true,
        can_toggle:true,
        can_seek: true,
        sources: 2,
    });
    let dev = |id: &str, name: &str, h| os::audio::Device { id: id.into(), name: name.into(), headphones: h };
    let ses = |exe: &str, volume, muted| os::audio::Session { exe: exe.into(), volume, muted, playing: true, output: None };
    st.sound = os::audio::Sound {
        inputs: vec![dev("mic", "Microphone", false)],
        input: "mic".into(),
        mic: 0.75,
        mic_muted: false,
        volume: 0.62,
        muted: false,
        device: "a".into(),
        devices: vec![dev("a", "Headphones", true), dev("b", "Desk speakers", false)],
        sessions: vec![
            os::audio::Session { output: Some("b".into()), ..ses(r"C:\Windows\explorer.exe", 0.8, false) },
            ses(r"C:\Windows\notepad.exe", 0.4, true),
            ses("", 0.5, false),
        ],
        routing: true,
        route_error: None,
    };
    let wifi = |s: &str, signal, secure, known, connected| os::net::Wifi { ssid: s.into(), signal, secure, known, connected, profile: String::new() };
    let bt = |n: &str, connected, battery| os::net::Bluetooth { id: format!("demo:{n}"), name: n.into(), connected, battery };
    st.net = os::net::Net {
        online: true,
        name: "Lighthouse".into(),
        wireless: true,
        bars: 3,
        wifi: Some(true),
        bluetooth: Some(true),
        networks: vec![wifi("Lighthouse", 90, true, true, true), wifi("Harbour Guest", 70, false, false, false), wifi("Library", 40, true, false, false)],
        wifi_scan: os::net::WifiScan::Fresh,
        wifi_adapter: Some(1),
        blocked: false,
        failed: Some("Harbour Guest".into()),
        devices: vec![bt("Headphones", true, Some(80)), bt("Keyboard", false, None)],
        devices_complete: true,
        battery_scan_started: None,
        battery_uncacheable_ids: Vec::new(),
        battery_os_cached_ids: Vec::new(),
    };
    st.wifi_prompt_serial=1;
    st.wifi_ask = Some(WifiPrompt{ssid:"Library".into(),adapter:1,serial:1});
    st.battery = Some(os::power::Battery { percent: 78, charging: false, plugged: false, saver: false, minutes: Some(312) });
    st.screens = vec![os::power::Screen { monitor: 1, ticket: 1, level: 0.7 }];
    st.mode = Some(os::power::Mode::Balanced);
    st.power_choices_ready = true;
    st.plans = vec![os::power::Plan { id: 1, name: "Balanced".into(), active: true }, os::power::Plan { id: 2, name: "High performance".into(), active: false }];
    const GB: u64 = 1 << 30;
    let disk = |letter, label: &str, free, total| os::stats::Disk { letter, label: label.into(), free: free * GB, total: total * GB, busy: None };
    st.stats = os::stats::Stats { cpu: 0.41, uptime: Some(26 * 3600), mem_used: 27 * GB, mem_total: 32 * GB, disks: vec![disk('C', "", 296, 953), disk('D', "Games", 120, 1862)], down: Some(1.4e6), up: Some(9.2e4) };
    st.cpu = (0..60).map(|i| 0.25 + 0.2 * (i as f32 * 0.35).sin().abs() + if i % 13 == 0 { 0.25 } else { 0.0 }).collect();
    st.traffic = (0..60).map(|i| (6e5 + 5e5 * (i as f32 * 0.3).sin(), 1e5 + 8e4 * (i as f32 * 0.5).cos())).collect();
    st.top = [("explorer", 0.12, 900), ("notepad", 0.06, 420), ("regedit", 0.02, 300), ("write", 0.01, 210), ("hh", 0.01, 120), ("splwow64", 0.0, 80)]
        .iter()
        .map(|p| os::stats::Process { exe: format!(r"C:\Windows\{}.exe", p.0), cpu: Some(p.1), memory: Some(p.2 << 20) })
        .collect();
    let utc = os::util::now();
    let note =
        |id, app: &str, aumid: &str, title: &str, body: &str, ago| os::notify::Note { link:None, id, app: app.into(), aumid: aumid.into(), title: title.into(), body: body.into(), at: utc - ago, arrival_ticks: (utc - ago + 11_644_473_600) * 10_000_000, face: None };
    st.notes_lease = Some(1);
    st.notes = vec![
        note(1, "Mail", "MSEdge", "Olek Kowal", "Are we still on for tomorrow? I can bring the prints.", 240),
        note(2, "Calendar", "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", "Design review", "Starts in 15 minutes in the small room", 3000),
    ];
    for (t, k) in [
        (500, StashKind::Text("https://www.rust-lang.org/learn".into())),
        (90, StashKind::Files(vec![r"C:\Windows\notepad.exe".into(), "b".into()])),
        (40, StashKind::Text("Meet at the north entrance, 13:00".into())),
        (5, StashKind::Code { code: "482913".into(), from: "Messages".into() }),
    ] {
        st.stash.push(k, utc - t, None);
    }
    st.stash.items[1].pinned = true;
    st.code = Some(Code { id: st.stash.items[0].id, digits: "482913".into(), from: "Messages".into(), copied: false, until: Instant::now() + Duration::from_secs(60) });
    st.todos = [("Send the invoice", false), ("Water the plants", false), ("Book train tickets", true)].iter().map(|t| Todo { text: t.0.into(), done: t.1, day }).collect();
    let ev = |t: &str, place: &str, d: i64, m: i64, len: i64| Event { title: t.into(), place: place.into(), link:None, start: day.add(d).at(m), end: day.add(d).at(m + len), start_utc: None, all_day: false, key: None };
    st.events = vec![ev("Design review", "Small room", 0, 990, 45), ev("Dinner with Ola", "", 0, 1140, 90), ev("Dentist", "", 2, 600, 30), ev("Release day", "", 4, 540, 60)];
    st.own = vec![OwnEvent::on_day("Call the bank".into(),day,Some(17*60+30))];
    st.weather = Some(Weather {
        today: day,
        daily_details:(0..7).map(|i|smooth_core::feeds::DailyDetail{date:day.add(i),
            rain:Some(i as f32 * 8.0),uv:(i!=3).then_some(2.0),sunrise:Some(360),sunset:Some(1080)}).collect(),
        drilldown: (1..=6).flat_map(|d| (1..=7).map(move |h| (day.add(d), (h * 3, 12.0, Sky::Partly, 0.0)))).collect(),
        temp: 17.0,
        feels: 15.4,
        wind: 14.0,
        humidity: 62.0,
        sky: Sky::Partly,
        day: true,
        hours: (0..24).map(|i| (((16 + i) % 24) as u8, 17.0 - i as f32 * 0.4, if i % 5 == 3 { Sky::Rain } else { Sky::Partly }, i as f32 * 7.0 % 60.0)).collect(),
        days: (0..7).map(|i| (day.add(i), 6.0 + i as f32, 15.0 + (i % 3) as f32 * 2.0, [Sky::Partly, Sky::Rain, Sky::Clear][i as usize % 3])).collect(),
    });
    let win = |label: &str, used, left, length| Window { label: label.into(), used, resets_at: utc + left, length };
    let plan = |id: &str, name: &str, maker: &str, windows, ago| Plan { id: id.into(), name: name.into(), maker: maker.into(), windows, seen: utc - ago, spare: 0 };
    st.accounts = vec![
        plan("claude", "Claude", "Claude", vec![win("", 58.0, 7200, 18000), win("", 34.0, 4 * 86400, 7 * 86400)], 0),
        plan("codex", "Codex", "Codex", vec![win("", 81.0, 9000, 18000), win("", 61.0, 2 * 86400, 7 * 86400)], 4000),
    ];
    st.found = crate::jobs::Found { t3: Some(2), own: vec![] };
    st.github = (0..200).map(|i| (day.add(i - 199), [0, 2, 1, 3, 4, 0, 1][(i * i) as usize % 7], (i * i) as u32 % 7 * 2)).map(|(d, l, n)| (d, l, if l == 0 { 0 } else { n.max(1) })).collect();
    for d in 0..7 {
        for (i, a) in ids.iter().enumerate().take(5) {
            st.screen.add(day.add(-d), a, 900 * (5 - i as i64) + d * 700);
        }
    }
    st.recent = vec![("notepad.exe".into(), r"C:\Windows\notepad.exe".into()), ("win.ini".into(), r"C:\Windows\win.ini".into())];
    st.wallpapers = os::wallpaper::choices(12);
    st.towns = vec![];
    st
}
