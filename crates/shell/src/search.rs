//! What typing in Start finds.
use crate::state::*;
use crate::ui::g;
use smooth_core::i18n::tr;
use smooth_core::removal::Remove;
use smooth_core::{calc, quickadd, search};

/// Pages of Windows settings people look for, with words they might type.
const PAGES: &[(&str, &str, char)] = &[
    ("Display", "ms-settings:display", g::SCREEN),
    ("Sound", "ms-settings:sound", g::SPEAKER),
    ("Bluetooth and devices", "ms-settings:bluetooth", g::BLUETOOTH),
    ("Wi-Fi", "ms-settings:network-wifi", g::WIFI[4]),
    ("Network and internet", "ms-settings:network", g::NETWORK),
    ("Wallpaper", "ms-settings:personalization-background", g::PICTURE),
    ("Colours", "ms-settings:personalization-colors", g::BRUSH),
    ("Installed apps", "ms-settings:appsfeatures", g::APPS),
    ("Default apps", "ms-settings:defaultapps", g::APPS),
    ("Startup apps", "ms-settings:startupapps", g::APPS),
    ("Windows Update", "ms-settings:windowsupdate", g::RESTART),
    ("Power and sleep", "ms-settings:powersleep", g::POWER),
    ("Storage", "ms-settings:storagesense", g::DISK),
    ("Mouse", "ms-settings:mousetouchpad", g::SETTINGS),
    ("Keyboard", "ms-settings:easeofaccess-keyboard", g::KEYBOARD),
    ("Language and region", "ms-settings:regionlanguage", g::GLOBE),
    ("Date and time", "ms-settings:dateandtime", g::CLOCK),
    ("Printers and scanners", "ms-settings:printers", g::FILE),
    ("Accounts", "ms-settings:yourinfo", g::PERSON),
    ("Privacy and security", "ms-settings:privacy", g::SHIELD),
    ("Windows Security", "windowsdefender:", g::SHIELD),
    ("Night light", "ms-settings:nightlight", g::NIGHT),
    ("Taskbar", "ms-settings:taskbar", g::APPS),
    ("About this PC", "ms-settings:about", g::INFO),
];

fn hit(title: &str, sub: &str, icon: IconRef, kind: &'static str, act: Act, score: i32) -> Hit {
    let identity = crate::search_identity::Target::plain(&act);
    Hit { title: title.into(), sub: sub.into(), icon, act, identity, kind, more: vec![], score }
}

fn app_hit(app:&smooth_platform::apps::App,score:i32)->Hit {
    let id=&app.id;
    let mut h = hit(&app.name,"",IconRef::AppWithChoice(id.clone()),if id.starts_with("steam:"){tr("Game")}else{tr("App")},Act::Launch(id.clone()),score);
    h.identity = Some(crate::search_identity::Target::app(app));
    h
}

/// Generate only the selected result's actions. They always reflect current pins.
pub fn actions(st:&State,h:&Hit)->Vec<(char,&'static str,Act)> {
    if let Act::Launch(id)=&h.act {
        let mut actions=with_app(st,id).concat();actions.extend(start_visibility_action(st,id));actions
    } else { h.more.clone() }
}
/// Keep all existing card/menu commands in their original order; append the
/// new reversible visual-only choice rather than pushing legacy actions out.
pub(crate) fn start_visibility_action(st:&State,id:&str)->Option<(char,&'static str,Act)>{
    let edit=crate::views::start::visibility_edit(st,id)?;
    Some((if edit.hides(){g::HIDE}else{g::APPS},if edit.hides(){tr("Hide from All apps")}else{tr("Show in All apps")},Act::StartListVisibility(edit)))
}
/// Where the program of an app is.
pub fn place(st: &State, id: &str) -> Option<(char, &'static str, Act)> {
    // Do not reveal an executable or unverified link as the profile's shortcut.
    if st.known_browser_profile(id) { return None; }
    let a = st.app(id);
    let act = match a {
        // A pinned program goes by its path.
        None if id.contains(":\\") => Act::Reveal(id.into()),
        Some(a) if a.target.contains(":\\") => Act::Reveal(a.target.clone()),
        Some(a) if !a.place.is_empty() => Act::Url(a.place.clone()),
        _ => return None,
    };
    Some((g::FOLDER, tr("Open file location"), act))
}
/// Pin and unpin the visible Smooth bar, independent of Start. Native-follow
/// mode can locally unpin/restore an existing Windows pin without writing Windows.
pub fn bar_pin_action(st: &State, id: &str) -> (char, &'static str, Act) {
    let base = st.pins().iter().any(|pin| pin.eq_ignore_ascii_case(id));
    let excluded = st.dock_pin_excluded(id);
    if st.cfg.bar.native_taskbar_pins {
        return if base {
            if excluded { (g::PIN, tr("Pin to Smooth bar"), Act::Pin(id.into())) }
            else { (g::UNPIN, tr("Unpin from Smooth bar"), Act::Unpin(id.into())) }
        } else {
            (g::SETTINGS, tr("Windows taskbar pin settings"), Act::Open(What::Settings(Page::Bar)))
        };
    }
    if !excluded && (base || st.following_start_pin(id)) {
        (g::UNPIN, tr("Unpin from the bar"), Act::Unpin(id.into()))
    } else {
        (g::PIN, tr("Pin to the bar"), Act::Pin(id.into()))
    }
}

/// Optional legacy projection can still keep an app independently of Start;
/// the ordinary unpin action always removes the idle dock pin, not the Start pin.
pub fn bar_keep_action(st: &State, id: &str) -> Option<(char, &'static str, Act)> {
    (st.following_start_pin(id)
        && !st.dock_pin_excluded(id)
        && !st.pins().iter().any(|pin| pin.eq_ignore_ascii_case(id)))
        .then(|| (g::PIN, tr("Keep independently on the bar"), Act::Pin(id.into())))
}
/// Make the destination unambiguous in native-following mode: the command edits
/// the visible Smooth Start immediately without writing Windows shell settings.
pub fn start_pin_action(st: &State, id: &str) -> (char, &'static str, Act) {
    let aliases = st.start_aliases(id);
    let start = st.start_layout().pins.iter().any(|p| p.eq_ignore_ascii_case(id) || aliases.iter().any(|a| a.eq_ignore_ascii_case(p)));
    if start {
        (g::UNPIN, if st.cfg.bar.native_start_pins { tr("Unpin from Smooth Start") } else { tr("Unpin from Start") }, Act::StartPin(id.into(), false))
    } else {
        (g::PIN, if st.cfg.bar.native_start_pins { tr("Pin to Smooth Start") } else { tr("Pin to Start") }, Act::StartPin(id.into(), true))
    }
}
/// What else can be done with an app: to run it, to have it at hand, to be rid of it.
pub fn with_app(st: &State, id: &str) -> [Vec<(char, &'static str, Act)>; 3] {
    let mut run = vec![];
    if !id.starts_with("steam:") && !st.known_browser_profile(id) {
        run.push((g::SHIELD, tr("Run as administrator"), Act::Admin(id.into())));
    }
    run.extend(place(st, id));
    if let Some((family, _)) = id.split_once('!') {
        run.push((g::SETTINGS, tr("App settings"), Act::Url(format!("ms-settings:appsfeatures-app?{family}"))));
    }
    let mut v = vec![];
    v.push(start_pin_action(st, id));
    v.push(bar_pin_action(st, id));
    v.extend(bar_keep_action(st, id));

    let gone = match if st.known_browser_profile(id) { &Remove::No } else { st.app(id).map_or(&Remove::No, |a| &a.remove) } {
        Remove::No => vec![],
        // Steam asks by itself, and the list of Windows has a button of its own.
        Remove::Steam(_) => vec![(g::DELETE, tr("Uninstall…"), Act::Uninstall(id.into()))],
        Remove::List => vec![(g::DELETE, tr("Uninstall…"), Act::Url("ms-settings:appsfeatures".into()))],
        Remove::Package(_) | Remove::Entry(_) => vec![(g::DELETE, tr("Uninstall…"), Act::Open(What::Menu(Menu::Uninstall(id.into()))))],
    };
    [run, v, gone]
}
pub fn file_hit(f: &smooth_platform::files::Hit) -> Hit {
    let dir = std::path::Path::new(&f.path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let mut h = hit(&f.name, &dir, IconRef::File(f.path.clone()), if f.folder { tr("Folder") } else { tr("File") }, Act::Url(f.path.clone()), 60);
    h.more = vec![(g::FOLDER, tr("Show in folder"), Act::Reveal(f.path.clone())), (g::COPY, tr("Copy the path"), Act::Copy(f.path.clone()))];
    h
}

/// Only the Start app catalogue may try new spellings. Fall back only if
/// *none* of the existing display names match, so an upgrade cannot reorder
/// the user's learned results or turn a typo into a system command.
fn app_scores<'a>(st: &'a State, query: &str) -> Vec<(&'a smooth_platform::apps::App, i32)> {
    let direct: Vec<_> = st.apps.iter().filter_map(|app| {
        if query.is_empty() { Some((app, 0)) } else { search::score(query, &app.name).map(|s| (app, s)) }
    }).collect();
    if !direct.is_empty() { return direct; }
    let mut by_program = st.apps.iter().filter(|a| a.native.arguments.trim().is_empty() && search::program_name(query, &a.target));
    if let Some(app) = by_program.next() {
        if by_program.next().is_none() { return vec![(app, 270)]; }
    }
    search::AppFallback::new(query).map_or_else(Vec::new, |fallback| {
        st.apps.iter().filter_map(|a| fallback.score(&a.name).map(|s| (a, s))).collect()
    })
}

/// Everything that can be answered at once. Files arrive later, from `file_hit`.
pub fn results(st: &State, query: &str) -> Vec<Hit> {
    results_with_decimal(st, query, smooth_platform::util::decimal_style())
}
fn results_with_decimal(st: &State, query: &str, decimal: calc::DecimalStyle) -> Vec<Hit> {
    let q = query.trim();
    // A local command never falls through to a browser or Windows file search.
    if let Some(filter) = query.trim_start().strip_prefix('>') {
        use crate::projects::{self, Target};
        let (target, filter, projects_only) = Target::parse(filter.trim_start());
        let filter = filter.trim();
        let mut hits = Vec::new();
        let score = |name: &str| if filter.is_empty() { Some(0) } else { search::score(filter, name) };
        for path in &st.cfg.search.project_folders {
            let name = projects::title(path);
            if let Some(s) = score(name).or_else(|| score(path)) {
                let mut h = hit(name, path, IconRef::Glyph(g::FOLDER), target.label(),
                    Act::OpenProject(path.clone(), target), s + 3);
                for (other, icon) in [(Target::Explorer, g::FOLDER), (Target::Code, g::CODE), (Target::Cursor, g::CODE), (Target::Terminal, g::KEYBOARD)] {
                    if other != target {
                        h.more.push((icon, other.label(), Act::OpenProject(path.clone(), other)));
                    }
                }
                hits.push(h);
            }
        }
        if projects_only {
            sort(&mut hits);
            return hits;
        }
        for name in st.cfg.workspaces.keys() {
            if let Some(s) = score(name) {
                hits.push(hit(name, tr("Panel profile"), IconRef::Glyph(g::BRUSH), tr("Command"),
                    Act::ApplyWorkspace(name.clone()), s + 5));
            }
        }
        for page in Page::ALL {
            let (glyph, name) = crate::views::settings::page(page);
            if let Some(s) = score(name).or_else(|| score(&format!("{page:?}"))) {
                hits.push(hit(name, tr("Settings"), IconRef::Glyph(glyph), tr("Settings"),
                    Act::Open(What::Settings(page)), s));
            }
        }
        sort(&mut hits);
        return hits;
    }
    if st.browsing && (q.is_empty() || st.rank != Rank::Relevant) {
        let pins = crate::views::start::pinned(st);
        let mut apps: Vec<_> = app_scores(st, q)
            .into_iter()
            .filter_map(|(a, score)| {
                if q.is_empty() && ["uninstall", "remove ", "деинсталлировать", "удалить "].iter().any(|prefix| a.name.to_lowercase().starts_with(prefix)) {
                    return None;
                }
                let opens = st.opens.get(&a.id).copied().unwrap_or(0);
                let recent = st.screen.days.values().rev().take(14).filter_map(|d| d.get(&a.id)).sum::<i64>();
                let relevance = (st.tasks.iter().any(|t| t.id == a.id && !t.windows.is_empty()) as i64 * 50)
                    + (pins.contains(&a.id) as i64 * 20)
                    + i64::from(opens.saturating_add(1).ilog2()) * 10
                    + recent.min(7200) / 300;
                let key = match st.rank {
                    Rank::Relevant => relevance,
                    Rank::Frequent => opens.min(i64::MAX as u64) as i64,
                    Rank::Newest => a.installed_at,
                };
                Some((a, key, score, relevance))
            })
            .collect();
        apps.sort_by_key(|(_, key, score, relevance)| std::cmp::Reverse((*key, *score, *relevance)));
        return apps
            .into_iter()
            .map(|(a, _, score, _)| {
                let mut h = app_hit(a, score);
                h.sub = match st.rank {
                    Rank::Newest if a.installed_at > 0 => smooth_core::date::Date::of(a.installed_at).key(),
                    Rank::Frequent => match st.opens.get(&a.id).copied().unwrap_or(0) {
                        0 => tr("No openings recorded yet").into(),
                        1 => tr("Opened once").into(),
                        n => tr("Opened {n} times").replace("{n}", &n.to_string()),
                    },
                    _ => String::new(),
                };
                h
            })
            .collect();
    }
    if q.is_empty() {
        return vec![];
    }
    let mut v = vec![];
    if let Some(sum) = quickadd::day_sum(q, smooth_core::date::Date::of(st.now)) {
        let (shown, copy) = match sum {
            quickadd::DaySum::Date(date) => (date.key(), date.key()),
            quickadd::DaySum::Days(n) => (
                smooth_core::i18n::plural(n, "day", "days", ["dzień", "dni", "dni"], ["день", "дня", "дней"]),
                n.to_string(),
            ),
        };
        v.push(hit(&shown, q, IconRef::Glyph(g::CALC), tr("Result"), Act::Copy(copy), 1000));
    } else if let Some(x) = calc::eval_locale(q, decimal) {
        let s = calc::show(x);
        v.push(hit(&s, q, IconRef::Glyph(g::CALC), tr("Result"), Act::Copy(s.replace(' ', "")), 1000));
    }
    let words: Vec<&str> = q.split_whitespace().collect();
    if let Some(s) = quickadd::timer(q) {
        v.push(hit(&format!("{} {}", tr("Timer"), smooth_core::date::exact(s)), "", IconRef::Glyph(g::TIMER), tr("Command"), Act::Timer(s), 990));
    }
    if let Some((name, url)) = search::shortcut_enabled(q, &st.cfg.search.disabled_shortcuts) {
        v.push(hit(&format!("{}: {}", name, words[1..].join(" ")), "", IconRef::Glyph(g::GLOBE), tr("Web"), Act::Url(url), 950));
    }
    for (a, score) in app_scores(st, q) {
        // Something already open or pinned is more likely to be meant.
        let known = st.tasks.iter().any(|t| t.id == a.id) as i32 * 25;
        v.push(app_hit(a, score + known));
    }
    if st.timer.is_none() && [tr("Stopwatch"), "Stopwatch"].iter().any(|label| q.to_lowercase() == label.to_lowercase()) {
        v.push(hit(tr("Stopwatch"), "", IconRef::Glyph(g::TIMER), tr("Command"), Act::Stopwatch, 950));
    }
    let commands: [(&'static str, char, Act); 13] = [
        ("Settings", g::SETTINGS, Act::Open(What::Settings(Page::General))),
        ("Lock", g::LOCK, Act::Session(Session::Lock)),
        ("Sleep", g::MOON, Act::Session(Session::Sleep)),
        ("Restart", g::RESTART, Act::Session(Session::Restart)),
        ("Shut down", g::POWER, Act::Session(Session::ShutDown)),
        ("Sign out", g::SIGN_OUT, Act::Session(Session::SignOut)),
        ("Focus", g::FOCUS, Act::Focus),
        ("Quick settings", g::SETTINGS, Act::Open(What::Quick(Quick::Main))),
        ("Screenshot", g::PICTURE, Act::Url("ms-screenclip:".into())),
        ("Clipboard", g::STASH, Act::Open(What::Clips)),
        ("Colour picker", g::PICKER, Act::ColorPicker),
        ("Task Manager", g::SPEED, Act::Url("taskmgr.exe".into())),
        ("Weather", g::SUN, Act::Open(What::Weather)),
    ];
    for (name, glyph, act) in commands {
        if name == "Weather" && st.weather.is_none() {
            continue;
        }
        if let Some(s) = search::score(q, tr(name)).max(search::score(q, name)) {
            v.push(hit(tr(name), smooth_core::APP, IconRef::Glyph(glyph), tr("Command"), act, s - 30));
        }
    }
    if let Some(target)=st.hibernate_target(smooth_core::hibernate::Scope::Search){
        if let Some(s)=search::score(q,tr("Hibernate")).max(search::score(q,"Hibernate")){
            v.push(hit(tr("Hibernate"),smooth_core::APP,IconRef::Glyph(g::MOON),tr("Command"),Act::Session(Session::Hibernate(target)),s-30));
        }
    }
    for (name, url, glyph) in PAGES {
        if let Some(s) = search::score(q, tr(name)).max(search::score(q, name)) {
            v.push(hit(tr(name), tr("Windows settings"), IconRef::Glyph(*glyph), tr("Settings"), Act::Url(url.to_string()), s - 45));
        }
    }
    if q.chars().nth(2).is_some() {
        for w in &st.wins {
            if let Some(s) = search::score(q, &w.title).filter(|s| *s > 100) {
                let id = st.owner.get(&w.hwnd).cloned().unwrap_or_default();
                let mut h = hit(&w.title, &st.app_name(&id), IconRef::App(id), tr("Open window"), Act::Window(w.hwnd), s - 70);
                let raw_pid = smooth_platform::wins::pid(smooth_platform::util::hwnd(w.hwnd));
                h.identity = crate::search_identity::Target::window(w, raw_pid);
                if h.identity.is_some() { v.push(h); }
            }
        }
    }
    if let Some(u) = search::as_url(q) {
        v.push(hit(q, tr("Open in the browser"), IconRef::Glyph(g::GLOBE), tr("Web"), Act::Url(u), 940));
    }
    let e = st.cfg.search.engine;
    v.push(hit(q, &format!("{} {}", tr("Search with"), e.name()), IconRef::Glyph(g::GLOBE), tr("Web"), Act::Url(e.url(q)), 40));
    sort(&mut v);
    v
}
pub fn sort(v: &mut [Hit]) {
    v.sort_by(|a, b| b.score.cmp(&a.score).then(a.title.len().cmp(&b.title.len())));
}
/// Recompute search results after the app list changed, keeping file hits that arrived earlier.
pub fn refresh(st: &State, query: &str, previous: &[Hit]) -> Vec<Hit> {
    let mut v = results(st, query);
    let q = query.trim();
    if st.cfg.search.files && st.rank == Rank::Relevant && !q.starts_with('>') && q.chars().nth(1).is_some() {
        v.extend(previous.iter().filter(|h| matches!(h.icon, IconRef::File(_))).cloned());
        sort(&mut v);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hibernate_search_requires_current_opt_in_and_does_not_change_other_power_commands(){
        use smooth_core::hibernate::Scope;
        let mut st=state();
        let found=|st:&State,q:&str|results(st,q).into_iter().any(|h|matches!(h.act,Act::Session(Session::Hibernate(_))));
        st.hibernate_offers.refresh(Scope::Search,true,true);assert!(!found(&st,"hibernate"));
        st.cfg.general.hibernate_menu=true;st.hibernate_offers.retire(Scope::Search);assert!(!found(&st,"hibernate"));
        st.hibernate_offers.refresh(Scope::Search,true,true);assert!(found(&st,"hibernate"));
        let menu=st.hibernate_offers.refresh(Scope::Menu,true,true);assert!(menu);
        let target=st.hibernate_target(Scope::Search).unwrap();
        assert!(results(&st,"sleep").iter().any(|h|matches!(h.act,Act::Session(Session::Sleep))));
        st.hibernate_offers.retire(Scope::Search);
        assert!(!found(&st,"hibernate"));assert!(st.hibernate_target(Scope::Menu).is_some());
        assert!(!crate::ui::action_available(&st,&Act::Session(Session::Hibernate(target))));
    }

    fn state() -> State {
        let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En };
        let mut st = State::new(Default::default(), look);
        st.cfg.bar.native_start_pins = false;
        st.cfg.bar.native_taskbar_pins = false;
        st.cfg.bar.follow_start_pins = false;
        st.apps = ["Notepad", "Notion", "Steam", "Calculator"].iter().map(|n| smooth_platform::apps::App { id: n.to_lowercase(), name: n.to_string(), ..Default::default() }).collect();
        st
    }
    #[test]
    #[ignore="reads installed application catalogue without launching applications"]
    fn installed_search_timing() {
        unsafe { windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_SINGLETHREADED).unwrap(); }
        let mut st=state();
        st.browsing=true;
        st.apps=smooth_platform::apps::installed();
        let start=std::time::Instant::now();
        for _ in 0..30 {
            for q in ["","s","sp","spo","spot","spotif","spotify"]{
                std::hint::black_box(results(&st,q));
            }
        }
        println!("{} apps, 210 queries in {:?}",st.apps.len(),start.elapsed());
    }
    #[test]
    fn project_actions_keep_their_path_and_stop_after_unpin() {
        use crate::projects::Target;
        use crate::search_identity::{primary, resolve, secondary};
        let mut st = state();
        let path = r"D:\Work\Studio".to_string();
        st.cfg.search.project_folders.push(path.clone());
        let q = ">code studio";
        st.drafts.insert(Field::Search, smooth_core::edit::TextBox::new(q));
        st.results = results(&st, q);
        assert_eq!(st.results.len(), 1);
        let Act::Result(open) = primary(&st, 0, true) else { panic!() };
        let term = Act::OpenProject(path.clone(), Target::Terminal);
        let Act::Result(alt) = secondary(&st, 0, &term) else { panic!() };
        assert!(matches!(resolve(&st, &open), Some((0, Act::OpenProject(p, Target::Code))) if p==path));
        assert!(matches!(resolve(&st, &alt), Some((0, Act::OpenProject(p, Target::Terminal))) if p==path));
        assert_eq!(results(&st, ">wt ").len(), 1);
        st.cfg.search.project_folders.clear();
        assert!(resolve(&st, &open).is_none());
        assert!(resolve(&st, &alt).is_none());
        assert!(results(&st, ">dir studio").is_empty());
    }
    #[test]
    fn local_commands_override_app_sort_and_never_go_online() {
        let mut st = state();
        st.browsing = true;
        st.rank = Rank::Newest;
        st.cfg.save_workspace("Studio".into());
        let all = results(&st, ">");
        assert_eq!(all.len(), Page::ALL.len()+1);
        assert!(all.iter().all(|h| h.identity.is_some() && matches!(h.act, Act::Open(What::Settings(_)) | Act::ApplyWorkspace(_))));
        assert!(matches!(&results(&st, ">studio")[0].act, Act::ApplyWorkspace(n) if n=="Studio"));
        assert!(results(&st, ">xyzxyzxyz").is_empty());
    }
    #[test]
    fn private_search_sorts_and_filters() {
        let mut st = state();
        st.browsing = true;
        st.apps[1].installed_at = 45;
        st.opens.insert("steam".into(), 25);
        st.rank = Rank::Newest;
        assert_eq!(results(&st, "")[0].title, "Notion");
        st.rank = Rank::Frequent;
        assert_eq!(results(&st, "")[0].title, "Steam");
        assert_eq!(results(&st, "notep")[0].title, "Notepad");
        st.rank = Rank::Relevant;
        assert_eq!(results(&st, "2+4")[0].title, "6");
    }
    #[test]
    fn calculator_result_and_copied_value_follow_regional_separators() {
        let st = state();
        for (style,want) in [(calc::DecimalStyle::Dot,"5500"),(calc::DecimalStyle::Comma,"505")] {
            let hits=results_with_decimal(&st,"5,000+500",style);
            assert_eq!(hits[0].title,want);
            assert!(matches!(&hits[0].act,Act::Copy(value) if value==want));
        }
        let hits=results_with_decimal(&st,"5,000+500",calc::DecimalStyle::Unknown);
        assert!(!hits.iter().any(|h|matches!(&h.act,Act::Copy(_))));
    }
    #[test]
    fn stopwatch_search_is_an_explicit_action_only_without_a_timer() {
        let mut st = state();
        let hits = results(&st, "stopwatch");
        assert!(matches!(hits[0].act, Act::Stopwatch));
        assert!(hits[0].identity.is_some());
        assert!(!results(&st, "stop").iter().any(|h| matches!(h.act, Act::Stopwatch)));
        let now = std::time::Instant::now();
        st.timer = Some(Timer { total: 60, ends: now + std::time::Duration::from_secs(60), paused: None, focus: true });
        assert!(!results(&st, "stopwatch").iter().any(|h| matches!(h.act, Act::Stopwatch)));
    }
    #[test]
    fn date_arithmetic_returns_a_copyable_result_not_a_calendar_edit() {
        let mut st = state();
        st.now = smooth_core::date::Date::new(2026, 12, 24).at(0);
        let next = results(&st, "today+2");
        assert_eq!(next[0].title, "2026-12-26");
        assert!(matches!(&next[0].act, Act::Copy(s) if s == "2026-12-26"));
        let difference = results(&st, "today - 2027-01-01");
        assert!(matches!(&difference[0].act, Act::Copy(s) if s == "8"));
        assert!(!results(&st, "2027-01-01").iter().any(|h| matches!(h.act, Act::Copy(_))));
    }
    #[test]
    fn custom_aware_app_search_result_keeps_original_launcher_not_a_picture_path(){
        let mut st=state();let app=smooth_platform::apps::App{id:"fixture.app".into(),name:"Fixture".into(),..Default::default()};
        st.cfg.bar.icons.insert(app.id.clone(),r"C:\Pictures\missing.png".into());
        let hit=app_hit(&app,10);assert_eq!(hit.icon,IconRef::AppWithChoice(app.id.clone()));assert!(matches!(hit.act,Act::Launch(id) if id==app.id));
        st.cfg.bar.icons.insert(app.id.clone(),r"C:\Pictures\replacement.ico".into());
        assert_eq!(app_hit(&app,10).icon,IconRef::AppWithChoice(app.id.clone()));
    }
    #[test]
    fn added_start_spellings_only_find_existing_catalogue_apps() {
        let mut st = state();
        let app = |id: &str, name: &str, target: &str| smooth_platform::apps::App {
            id: id.into(), name: name.into(), target: target.into(), ..Default::default()
        };
        st.apps.extend([app("discord", "Discord", ""), app("registry", "Registry Editor", r"C:\Windows\regedit.exe")]);
        for q in ["вшысщкв", "discrod"] {
            assert_eq!(results(&st, q)[0].title, "Discord");
        }
        assert_eq!(results(&st, "regedit.exe")[0].title, "Registry Editor");
        st.apps.push(app("alt", "An unrelated shortcut", r"C:\Windows\regedit.exe"));
        assert!(!results(&st, "regedit.exe").iter().any(|h| h.title == "Registry Editor" || h.title == "An unrelated shortcut"));
        st.apps.push(app("literal", "Discrod", ""));
        assert_eq!(results(&st, "discrod")[0].title, "Discrod");
        assert!(!results(&st, "discrod").iter().any(|h| h.title == "Discord"));
        assert!(!results(&st, ">discrod").iter().any(|h| h.title == "Discord"));
    }
    #[test]
    fn the_obvious_answer_comes_first() {
        let st = state();
        let first = |q: &str| results(&st, q)[0].title.clone();
        assert_eq!(first("notep"), "Notepad");
        assert_eq!(first("2+2*3"), "8");
        assert_eq!(first("timer 10"), "Timer 10m");
        assert_eq!(first("yt lofi beats"), "YouTube: lofi beats");
        assert_eq!(first("rust-lang.org"), "rust-lang.org");
        assert_eq!(first("shut"), "Shut down");
        assert_eq!(first("how tall is the eiffel tower"), "how tall is the eiffel tower");
        assert!(results(&st, "  ").is_empty());
    }
    #[test]
    fn dock_exclusions_offer_normal_pin_actions_without_changing_start() {
        let mut st = state();
        st.cfg.bar.pins = Some(vec!["steam".into()]);
        let original_start = st.cfg.bar.start_pins.clone();
        st.cfg.bar.exclude_dock_pin("STEAM".into());
        st.cfg.bar.exclude_dock_pin("steam".into());
        assert_eq!(st.cfg.bar.dock_unpinned.len(), 1);
        assert!(matches!(bar_pin_action(&st, "steam").2, Act::Unpin(id) if id == "steam"), "manual pin ignores old imported override");
        assert!(st.active_dock_unpins().is_empty());
        let apply = |st: &mut State, id: &str, on: bool| {
            let mut cfg = st.cfg.clone();
            assert!(st.change_dock_pin(&mut cfg, id, on));
            st.cfg = cfg;
        };
        apply(&mut st, "steam", false);
        assert!(st.pins().is_empty());
        apply(&mut st, "steam", true);
        assert!(st.cfg.bar.dock_unpinned.is_empty());
        st.cfg.bar.native_taskbar_pins = true;
        st.native_taskbar_loaded = true;
        st.taskbar_pins = vec!["notepad".into()];
        assert!(matches!(bar_pin_action(&st, "notepad").2, Act::Unpin(id) if id == "notepad"));
        apply(&mut st, "notepad", false);
        assert!(matches!(bar_pin_action(&st, "notepad").2, Act::Pin(id) if id == "notepad"));
        assert_eq!(st.active_dock_unpins(), ["notepad"]);
        apply(&mut st, "notepad", true);
        assert!(st.active_dock_unpins().is_empty());
        assert!(matches!(bar_pin_action(&st, "steam").2, Act::Open(What::Settings(Page::Bar))));
        let mut cfg = st.cfg.clone();
        assert!(!st.change_dock_pin(&mut cfg, "steam", true));
        assert_eq!(cfg, st.cfg, "cannot pin an unrelated app to Windows through native mode");
        assert_eq!(st.cfg.bar.start_pins, original_start, "dock exclusions never edit Start");
        assert_eq!(st.cfg.bar.pins.as_deref().unwrap(), ["steam"], "native-following preserves custom fallback");
    }
    #[test]
    fn followed_start_pins_remain_independent_of_manual_and_native_pins() {
        let mut st = state();
        st.taskbar_pins = vec!["steam".into()];
        st.cfg.bar.start_pins = Some(vec!["notepad".into(), "missing".into()]);
        assert!(st.pins().is_empty());
        assert!(st.effective_pins().is_empty());
        st.cfg.bar.pins=Some(vec!["steam".into()]);
        st.cfg.bar.follow_start_pins=true;
        assert_eq!(st.pins(), &["steam".to_string()]);
        assert_eq!(st.effective_pins(), vec!["steam", "notepad"]);
        assert!(matches!(bar_pin_action(&st, "notepad").2, Act::Unpin(id) if id == "notepad"));
        assert!(matches!(bar_keep_action(&st, "notepad"), Some((_, _, Act::Pin(id))) if id == "notepad"));
        assert!(matches!(bar_pin_action(&st, "steam").2, Act::Unpin(id) if id == "steam"));
        let mut cfg = st.cfg.clone();
        assert!(st.change_dock_pin(&mut cfg, "notepad", false));
        st.cfg = cfg;
        assert!(matches!(bar_pin_action(&st, "notepad").2, Act::Pin(id) if id == "notepad"));
        assert_eq!(st.active_dock_unpins(), ["notepad"]);
        assert_eq!(st.cfg.bar.start_pins.as_deref().unwrap(), ["notepad", "missing"]);
        let mut order = vec![];
        let off = smooth_core::tasks::arrange(&mut order, &st.effective_pins(), &[], &st.active_dock_unpins());
        assert!(off.iter().all(|t| t.id != "notepad"));
        let on = smooth_core::tasks::arrange(&mut order, &st.effective_pins(), &[(9, "notepad".into())], &st.active_dock_unpins());
        assert!(on.iter().any(|t| t.id == "notepad" && !t.pinned && t.windows == [9]));
        let mut cfg = st.cfg.clone();
        assert!(st.change_dock_pin(&mut cfg, "notepad", true));
        st.cfg = cfg;
        assert_eq!(st.pins(), ["steam", "notepad"]);
        assert!(st.active_dock_unpins().is_empty());
        let mut order = vec![];
        let tasks = smooth_core::tasks::arrange(&mut order, &st.effective_pins(), &[], &[]);
        assert!(tasks.iter().any(|t| t.id == "notepad" && t.pinned));
        st.cfg.bar.start_pins = Some(vec![]);
        let tasks = smooth_core::tasks::arrange(&mut order, &st.effective_pins(), &[], &[]);
        assert!(tasks.iter().any(|t| t.id == "notepad" && t.pinned), "explicit repin keeps it independently of Start");
        let mut cfg = st.cfg.clone();
        assert!(st.change_dock_pin(&mut cfg, "notepad", false));
        st.cfg = cfg;
        let tasks = smooth_core::tasks::arrange(&mut order, &st.effective_pins(), &[], &st.active_dock_unpins());
        assert!(tasks.iter().all(|t| t.id != "notepad"));
        // Keeping a followed item manually survives deletion from Start.
        st.cfg.bar.pins = Some(vec!["steam".into(), "notepad".into()]);
        st.cfg.bar.start_pins = Some(vec![]);
        assert_eq!(st.effective_pins(), vec!["steam", "notepad"]);
        st.cfg.bar.pins = Some(vec!["steam".into()]);
        st.cfg.bar.start_pins = Some(vec!["notepad".into()]);
        st.cfg.bar.follow_start_pins = false;
        assert_eq!(st.effective_pins(), vec!["steam"]);
        st.cfg.bar.follow_start_pins = true;
        st.cfg.bar.start_pins = None;
        assert_eq!(st.effective_pins(), vec!["steam"], "inherited Start must not become its own source");
    }
    #[test]
    fn pinning_from_the_results_can_be_taken_back() {
        let mut st = state();
        st.results = results(&st, "notep");
        let can = |st: &State, on: bool| actions(st,&st.results[0]).iter().any(|m| matches!(&m.2, Act::StartPin(id, x) if id == "notepad" && *x == on));
        assert!(can(&st, true) && !can(&st, false));
        st.cfg.bar.start_pins = Some(vec!["notepad".into()]);
        assert!(can(&st, false) && !can(&st, true));
        assert!(st.results.iter().filter(|h| !matches!(h.act, Act::Launch(_))).all(|h| h.more.is_empty()));
    }
    #[test]
    fn an_app_can_be_found_and_removed() {
        let mut st = state();
        let what = |st: &State, id: &str| with_app(st, id).concat().iter().map(|m| m.1).collect::<Vec<_>>();
        let (at, off) = ("Open file location", "Uninstall…");
        assert!(![at, off].iter().any(|t| what(&st, "notepad").contains(t)));
        (st.apps[0].target, st.apps[0].remove) = (r"C:\Notes\n.exe".into(), Remove::Entry(Default::default()));
        assert!([at, off].iter().all(|t| what(&st, "notepad").contains(t)));
        // Nothing goes without a question.
        assert!(with_app(&st, "notepad")[2].iter().all(|m| matches!(&m.2, Act::Open(What::Menu(Menu::Uninstall(id))) if id == "notepad")));
        (st.apps[1].id, st.apps[1].place) = ("Notion_x!App".into(), r"C:\Apps\Notion".into());
        assert!([at, "App settings"].iter().all(|t| what(&st, "Notion_x!App").contains(t)));
        assert!(what(&st, r"D:\tool.exe").contains(&at));
    }
    fn source_translation_keys(s: &str) -> impl Iterator<Item = String> + '_ {
        s.match_indices("tr(\"").filter_map(|(start, marker)| {
            // A translator call has its own identifier. Methods such as
            // write_str are not translation calls, even if their suffix matches.
            if s[..start].chars().next_back().is_some_and(|c| c == '_' || c.is_alphanumeric()) {
                return None;
            }
            let t = &s[start + marker.len()..];
            Some(t[..t.find("\")")?].to_string())
        })
    }

    #[test]
    fn translation_scan_keeps_real_calls_but_not_identifier_suffixes() {
        // Generate the synthetic source, rather than injecting fake direct
        // calls into the source tree scanned by the next test.
        let source = [
            ("", "Settings"),
            ("smooth_core::i18n::", "Clipboard"),
            ("f.write_s", "TextValue(<redacted>)"),
            ("debug_", "synthetic internal message"),
            ("", "synthetic missing UI translation"),
        ].into_iter().map(|(prefix, key)| format!("{prefix}tr({key:?})")).collect::<Vec<_>>().join("\n");
        let keys: Vec<_> = source_translation_keys(&source).collect();
        assert_eq!(keys, ["Settings", "Clipboard", "synthetic missing UI translation"]);
        assert!(smooth_core::i18n::known(smooth_core::config::Lang::Ru, &keys[0]));
        assert!(!smooth_core::i18n::known(smooth_core::config::Lang::Ru, &keys[2]));
    }

    /// Reads the sources, so that no text of the interface is forgotten.
    #[test]
    fn everything_has_a_translation() {
        fn walk(dir: &std::path::Path, out: &mut Vec<String>) {
            for f in std::fs::read_dir(dir).unwrap().flatten() {
                if f.path().is_dir() {
                    walk(&f.path(), out);
                } else if f.path().extension().is_some_and(|e| e == "rs") {
                    let s = std::fs::read_to_string(f.path()).unwrap();
                    out.extend(source_translation_keys(&s));
                }
            }
        }
        let mut all: Vec<String> = PAGES.iter().map(|p| p.0.to_string()).chain(
            ["Settings", "Lock", "Sleep", "Restart", "Shut down", "Sign out", "Focus", "Quick settings", "Screenshot", "Clipboard", "Colour picker", "Task Manager", "Weather"].map(str::to_owned)
        ).collect();
        walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut all);
        all.retain(|t| !t.contains("\").skip"));
        assert!(all.len() > 300);
        // New source keys for Russian were previously English-only. Polish
        // keeps its original dictionary and falls back to English on new keys;
        // the target Russian dictionary must cover every direct and dynamic key.
        let missing: Vec<_> = all.iter().filter(|t| !smooth_core::i18n::known(smooth_core::config::Lang::Ru, t)).collect();
        assert!(missing.is_empty(), "{missing:?}");
    }
    #[test]
    fn the_web_is_always_an_option() {
        assert!(results(&state(), "zzzz").iter().any(|h| matches!(&h.act, Act::Url(u) if u.contains("zzzz"))));
    }
    #[test]
    fn refresh_drops_uninstalled_apps_and_keeps_files() {
        let mut st = state();
        let mut prev = results(&st, "notep");
        prev.push(file_hit(&smooth_platform::files::Hit { name: "notes.txt".into(), path: r"C:\notes.txt".into(), folder: false }));
        st.apps.retain(|a| a.id != "notepad");
        let after = refresh(&st, "notep", &prev);
        assert!(!after.iter().any(|h| matches!(&h.act, Act::Launch(id) if id == "notepad")));
        assert!(after.iter().any(|h| matches!(&h.icon, IconRef::File(p) if p == r"C:\notes.txt")));
    }
}
