//! Which app buttons the bar shows, and matching windows to apps.

/// The app that is also the desktop.
pub const EXPLORER: &str = "Microsoft.Windows.Explorer";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Task {
    pub id: String,
    pub windows: Vec<isize>,
    pub pinned: bool,
}

/// `order` is the user's arrangement and survives between calls; new apps go to its end.
/// `windows` are `(window, app id)`, front to back. Local unpins of imported
/// pins exclude their idle icons, never their open windows.
pub fn arrange(order: &mut Vec<String>, pins: &[String], windows: &[(isize, String)], unpinned: &[String]) -> Vec<Task> {
    let mut seen = std::collections::HashSet::new();
    order.retain(|id| (pins.contains(id) || windows.iter().any(|w| w.1 == *id)) && seen.insert(id.clone()));
    for p in pins {
        if !order.contains(p) {
            // After the pin before it, so that pins keep their order when nothing was moved.
            let i = pins.iter().position(|x| x == p).unwrap_or(0);
            let at = pins[..i].iter().rev().find_map(|q| order.iter().position(|o| o == q)).map_or(0, |x| x + 1);
            order.insert(at, p.clone());
        }
    }
    // Older windows are at the back.
    for (_, id) in windows.iter().rev() {
        if !order.contains(id) {
            order.push(id.clone());
        }
    }
    order.iter().filter_map(|id| {
        let excluded = unpinned.iter().any(|h| h.eq_ignore_ascii_case(id));
        let windows: Vec<_> = windows.iter().filter(|w| w.1 == *id).map(|w| w.0).collect();
        if excluded && windows.is_empty() { return None; }
        Some(Task { id: id.clone(), windows, pinned: pins.contains(id) && !excluded })
    }).collect()
}

/// Undo only a cancelled drag preview, not a window arrival or deliberate
/// pin/unpin. Surviving original IDs regain their relative order; newly seen
/// IDs keep their current relative order at the end. An authoritative pin
/// change during the held gesture keeps the same pins-first semantics used
/// by the live task projection; it is not rolled back with the preview.
/// No native read or pin mutation is needed to restore the task records.
pub fn cancel_drag_preview(order:&mut [String],tasks:&mut [Task],before:&[String],changed_pins:Option<&[String]>){
    order.sort_by_key(|id|before.iter().position(|old|old==id).unwrap_or(usize::MAX));
    if let Some(pins)=changed_pins{pins_first(order,pins);}
    tasks.sort_by_key(|task|order.iter().position(|id|id==&task.id).unwrap_or(usize::MAX));
}

/// What is left of `tasks` for a screen that shows only its own windows. `pins`: whether pinned apps stay without one.
pub fn only(tasks: &[Task], pins: bool, here: impl Fn(isize) -> bool) -> Vec<Task> {
    let own = tasks.iter().map(|t| Task { id: t.id.clone(), windows: t.windows.iter().copied().filter(|w| here(*w)).collect(), pinned: t.pinned });
    own.filter(|t| !t.windows.is_empty() || pins && t.pinned).collect()
}

/// Pins first and in their order, then the rest as it was. For when the pins become known after the open windows.
pub fn pins_first(order: &mut [String], pins: &[String]) {
    order.sort_by_key(|id| pins.iter().position(|p| p == id).unwrap_or(pins.len()));
}

/// Valve's AppId_t is a positive u32. Do not normalize noncanonical
/// text, an extended GameID, arguments or another URI into an AppID.
pub fn steam_app_id(digits:&str)->Option<u32> {
    if digits.is_empty() || digits.len()>10 || digits.starts_with('0') || !digits.bytes().all(|b|b.is_ascii_digit()) {return None;}
    digits.parse::<u32>().ok()
}
pub fn manifest_steam_id(id:&str)->Option<u32> {steam_app_id(id.strip_prefix("steam://rungameid/")?)}
pub fn steam_manifest_file(name:&str)->Option<u32>{
    steam_app_id(name.strip_prefix("appmanifest_")?.strip_suffix(".acf")?)
}
/// A manifest's authoritative AppID must agree with its canonical file name;
/// ambiguous/missing/repeated appid records cannot generate a launch URI.
pub fn steam_manifest_id(name:&str,values:&[&str])->Option<u32>{
    let id=steam_manifest_file(name)?;
    let [value]=values else{return None;};
    (steam_app_id(value)==Some(id)).then_some(id)
}


/// Bounded, quoted KeyValues envelope used only for Steam files. Return
/// direct pairs at the requested object depth, never nested appid text
/// from a malformed or truncated file. Preserve raw string escapes.
enum SteamToken<'a>{Text(&'a str),Open,Close}
fn steam_token<'a>(text:&'a str,at:&mut usize)->Result<Option<SteamToken<'a>>,()>{
    let b=text.as_bytes();
    loop{
        while *at<b.len()&&b[*at].is_ascii_whitespace(){*at+=1;}
        if b.get(*at..).is_some_and(|t|t.starts_with(b"//")){
            while *at<b.len()&&b[*at]!=b'\n'{*at+=1;}
        }else{break;}
    }
    let Some(c)=b.get(*at).copied() else{return Ok(None);};
    *at+=1;
    match c{
        b'{'=>Ok(Some(SteamToken::Open)),
        b'}'=>Ok(Some(SteamToken::Close)),
        b'"'=>{
            let start=*at;
            while *at<b.len(){
                match b[*at]{
                    b'"'=>{let end=*at;*at+=1;return Ok(Some(SteamToken::Text(&text[start..end])));}
                    b'\\'=>{*at+=1;if *at>=b.len(){return Err(());}*at+=1;}
                    _=>*at+=1,
                }
            }
            Err(())
        }
        _=>Err(()),
    }
}
pub fn steam_vdf_pairs<'a>(text:&'a str,root:&str,wanted:usize)->Option<Vec<(&'a str,&'a str)>>{
    let text=text.trim_start_matches('\u{feff}');
    let mut at=0;
    let SteamToken::Text(name)=steam_token(text,&mut at).ok()?? else{return None;};
    if !name.eq_ignore_ascii_case(root)||!matches!(steam_token(text,&mut at).ok()??,SteamToken::Open){return None;}
    let mut depth=1usize;
    let mut pairs=Vec::new();
    while depth>0{
        match steam_token(text,&mut at).ok()??{
            SteamToken::Close=>depth-=1,
            SteamToken::Text(key)=>match steam_token(text,&mut at).ok()??{
                SteamToken::Text(value)=>{if depth==wanted{pairs.push((key,value));}}
                SteamToken::Open=>{depth+=1;if depth>32{return None;}}
                SteamToken::Close=>return None,
            },
            SteamToken::Open=>return None,
        }
    }
    steam_token(text,&mut at).ok()?.is_none().then_some(pairs)
}

/// Start's native catalogue is authoritative for every existing row, even
/// distinct custom shortcuts with the same title or ambiguous old rows.
/// Add only generated manifests with new exact Steam AppIDs. A matching
/// native URI keeps its original title, identity and metadata; no guessing
/// by titles/targets, replacing a shortcut, or enriching its location.
pub fn add_steam_catalog<T>(native:&mut Vec<T>,generated:impl IntoIterator<Item=T>,id:impl Fn(&T)->&str){
    let mut seen:std::collections::HashSet<_>=native.iter().filter_map(|row|manifest_steam_id(id(row))).collect();
    native.extend(generated.into_iter().filter(|row|manifest_steam_id(id(row)).is_some_and(|game|seen.insert(game))));
}

/// A failed native enumeration has no authority to replace last-known
/// launchers. With a complete native sample, unavailable Steam libraries
/// may retain generated manifest rows only, never stale native shortcuts.
/// In neither partial case may missing rows drive persisted pin repairs.
#[derive(Debug,PartialEq,Eq)]
pub enum CatalogUpdate<T>{Keep,Partial(Vec<T>),Complete(Vec<T>)}
/// Keep denied identities independently of rows presented from a partial
/// sample. A cached/manual pin may still reference an omitted duplicate.
pub fn duplicate_raw_ids<T>(rows:&[T],id:impl Fn(&T)->&str)->std::collections::HashSet<String>{
    let mut seen=std::collections::HashSet::new();
    let mut duplicate=std::collections::HashSet::new();
    for row in rows{
        let key=id(row).to_ascii_lowercase();
        if !seen.insert(key.clone()){duplicate.insert(key);}
    }
    duplicate
}
pub fn catalog_update<T:Clone>(previous:&[T],sample:Option<(Vec<T>,bool,bool)>,
    id:impl Fn(&T)->&str,generated:impl Fn(&T)->bool)->CatalogUpdate<T>{
    let Some((mut rows,native_complete,steam_complete))=sample else{return CatalogUpdate::Keep;};
    if rows.is_empty()&&!previous.is_empty(){return CatalogUpdate::Keep;}
    if !native_complete {
        if !previous.is_empty(){return CatalogUpdate::Keep;}
        // Cold partial observations can still be displayed and launched,
        // but never introduce a conflicting raw launcher ID.
        let duplicate=duplicate_raw_ids(&rows,&id);
        rows.retain(|row|!duplicate.contains(&id(row).to_ascii_lowercase()));
        return CatalogUpdate::Partial(rows);
    }
    if steam_complete{return CatalogUpdate::Complete(rows);}
    add_steam_catalog(&mut rows,previous.iter().filter(|row|generated(row)).cloned(),id);
    CatalogUpdate::Partial(rows)
}

/// Finds the installed app a window belongs to. `apps` are `(id, program behind the shortcut)`.
pub fn match_app(aumid: &str, exe: &str, apps: &[(&str, &str)]) -> Option<usize> {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    if !aumid.is_empty() {
        if let Some(i) = apps.iter().position(|a| same(a.0, aumid)) {
            return Some(i);
        }
    }
    if exe.is_empty() {
        return None;
    }
    // Folder windows do not say whose they are.
    if exe.to_lowercase().ends_with("\\explorer.exe") {
        if let Some(i) = apps.iter().position(|a| same(a.0, EXPLORER)) {
            return Some(i);
        }
    }
    if let Some(i) = apps.iter().position(|a| same(a.1, exe)) {
        return Some(i);
    }
    // Launchers that update themselves: `…\Name\Update.exe` or `…\Name\Name.exe` starts `…\Name\app-1.2\Name.exe`.
    let split = |p: &str| p.rfind('\\').map(|i| (p[..=i].to_lowercase(), p[i + 1..].to_lowercase()));
    let (dir, name) = split(exe)?;
    let same_name = apps.iter().position(|a| split(a.1).is_some_and(|(d, n)| (n == "update.exe" || n == name) && dir.starts_with(&d)));
    // Games are below the folder of Steam, but they are not Steam.
    if same_name.is_some() || dir.contains("\\steamapps\\") {
        return same_name;
    }
    // Programs that leave their windows to a helper further down: `…\Steam.exe` to `…\bin\steamwebhelper.exe`,
    // `…\Name.Launcher.exe` to `…\v1.2\Name.Client.exe`.
    apps.iter().position(|a| {
        split(a.1).is_some_and(|(d, n)| {
            let own = n.trim_end_matches(".exe").trim_end_matches("launcher").trim_end_matches(['.', '-', '_', ' ']);
            own.len() > 2 && name.starts_with(own) && dir.len() > d.len() && dir.starts_with(&d)
        })
    })
}

/// Which task owns a media session? Each window supplies (task, app id, executable).
/// Some players publish only a file name. Two browser profiles can share that file.
pub fn media_owner<'a>(source: &str, windows: impl Iterator<Item = (&'a str, &'a str, &'a str)> + Clone) -> Option<&'a str> {
    if source.is_empty() {
        return None;
    }
    let same = |s: &str| source.eq_ignore_ascii_case(s);
    let mut exact = windows.clone().filter_map(|(task, app, _)| (same(app) || same(task)).then_some(task));
    if let Some(first) = exact.next() {
        return exact.all(|id| id == first).then_some(first);
    }
    let file = source.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("exe"));
    let mut by_exe = windows.filter_map(|(task, _, exe)| (same(exe) || file && exe.rsplit('\\').next().is_some_and(same)).then_some(task));
    let first = by_exe.next()?;
    by_exe.all(|id| id == first).then_some(first)
}

/// The pins, with those that cannot be started exchanged for the app they stand for. That is a helper pinned
/// from its window, or a name that only the shortcut on the taskbar uses. `shortcuts` are what is pinned there,
/// `(id, program)`. If the program is in no list of apps, it goes by its path. A pin that nobody recognises stays as it is.
pub fn mend(pins: &[String], shortcuts: &[(String, String)], apps: &[(&str, &str)]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for p in pins {
        let known = apps.iter().any(|a| a.0 == p);
        let exe = if p.contains(":\\") { p } else { shortcuts.iter().find(|s| s.0 == *p).map_or("", |s| &s.1) };
        let app = if known { None } else { match_app("", exe, apps) };
        let id = match app {
            Some(i) => apps[i].0,
            None if known || exe.is_empty() || apps.is_empty() => p,
            None => exe,
        };
        let id = id.to_string();
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }
    fn ids(t: &[Task]) -> String {
        t.iter().map(|t| t.id.as_str()).collect()
    }
    #[test]
    fn pins_first_then_open_ones() {
        let mut o = vec![];
        let w = [(1, "x".to_string()), (2, "b".into()), (3, "y".into()), (4, "x".into())];
        let t = arrange(&mut o, &s(&["a", "b"]), &w, &[]);
        assert_eq!(ids(&t), "abxy");
        assert_eq!((t[2].windows.as_slice(), t[2].pinned, t[0].windows.len()), (&[1, 4][..], false, 0));
        // Moved by the user: the arrangement holds, a closed app leaves, a new pin finds its place.
        o = s(&["x", "a", "b", "y"]);
        let t = arrange(&mut o, &s(&["a", "c", "b"]), &w[..2], &[]);
        assert_eq!(ids(&t), "xacb");
        assert_eq!(ids(&arrange(&mut o, &s(&["a"]), &w, &s(&["x"]))), "xaby");
    }
    #[test]
    fn cancel_drag_preview_restores_only_order_and_keeps_new_running_windows() {
        let before=s(&["a","b","gone","x"]);
        let pins=s(&["a","b"]);
        let mut order=s(&["b","x","later","a","new"]);
        let windows=[(9,"new".into()),(2,"x".into()),(3,"later".into())];
        let mut rows=arrange(&mut order,&pins,&windows,&[]);
        let original_rows=rows.clone();
        cancel_drag_preview(&mut order,&mut rows,&before,None);
        assert_eq!(order,s(&["a","b","x","later","new"]));
        assert!(!order.contains(&"gone".into()));
        assert_eq!(rows.iter().map(|t|t.id.clone()).collect::<Vec<_>>(),order);
        for row in &rows{assert!(original_rows.contains(row));}
        assert_eq!(rows.iter().filter(|t|t.pinned).map(|t|t.id.clone()).collect::<Vec<_>>(),pins);
        // A genuine pin-list change while the drag was held is already a
        // committed edit. Its authority takes precedence over old order.
        let pins=s(&["new","b","a"]);
        let mut order=s(&["b","x","later","a","new"]);
        let mut rows=arrange(&mut order,&pins,&windows,&[]);
        let old=rows.clone();
        cancel_drag_preview(&mut order,&mut rows,&before,Some(&pins));
        assert_eq!(order,s(&["new","b","a","x","later"]));
        assert_eq!(rows.iter().map(|t|t.id.clone()).collect::<Vec<_>>(),order);
        for row in &rows{assert!(old.contains(row));}
        assert_eq!(rows.iter().filter(|t|t.pinned).map(|t|t.id.clone()).collect::<Vec<_>>(),pins);
    }
    #[test]
    fn excluded_imports_are_unpinned_not_hidden_and_raw_order_is_preserved() {
        let mut order = vec![];
        let pins = s(&["keep", "closed", "run"]);
        let excluded = s(&["CLOSED", "RUN", "unpinned"]);
        let windows = [(1, "run".into()), (2, "unpinned".into()), (3, "run".into())];
        let tasks = arrange(&mut order, &pins, &windows, &excluded);
        assert_eq!(tasks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["keep", "run", "unpinned"]);
        assert_eq!(tasks[1].windows, [1, 3]);
        assert!(!tasks[1].pinned, "locally unpinned import is a normal running task");
        assert!(!tasks[2].pinned);
        // Keep raw source/order so reopening a previously excluded pin is reversible.
        assert!(order.contains(&"closed".to_owned()));
        let closed = arrange(&mut order, &pins, &[], &excluded);
        assert_eq!(ids(&closed), "keep");
        let reopened = arrange(&mut order, &pins, &windows, &excluded);
        assert!(reopened.iter().any(|t| t.id == "run" && !t.pinned));
        // Explicitly repinning removes the local exclusion and shows the idle pin.
        let repin = arrange(&mut order, &pins, &[], &s(&["unpinned"]));
        assert_eq!(repin.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["keep", "closed", "run"]);
        assert!(repin.iter().all(|t| t.pinned));
    }

    #[test]
    fn legacy_28_exclusions_do_not_remove_running_apps_on_either_monitor() {
        // Synthetic reproduction of the aggregate live read: five pins, seven
        // running app groups, three of those on the old exclusion list.
        let pins = s(&["p1", "p2", "p3", "p4", "p5"]);
        let hidden: Vec<_> = (0..28).map(|i| format!("legacy{i}")).collect();
        let windows = [(1, "p1".into()), (2, "p2".into()), (3, "other1".into()), (4, "other2".into()),
            (5, "legacy0".into()), (6, "legacy1".into()), (7, "legacy2".into())];
        let mut order = vec![];
        let tasks = arrange(&mut order, &pins, &windows, &hidden);
        assert_eq!(tasks.len(), 10);
        assert_eq!(tasks.iter().filter(|t| !t.windows.is_empty()).count(), 7);
        assert_eq!(tasks.iter().filter(|t| t.pinned).count(), 5);
        let after_close = arrange(&mut order, &pins, &windows[..4], &hidden);
        assert_eq!(after_close.len(), 7);
        assert_eq!(hidden.len(), 28, "migration does not clear the user's local pin exclusions");
        // An ordinary custom unpin while running keeps the icon until its last window closes.
        let unpin = arrange(&mut order, &pins[1..], &windows[..4], &hidden);
        assert!(unpin.iter().any(|t| t.id == "p1" && !t.pinned && t.windows == [1]));
        let closed = arrange(&mut order, &pins[1..], &windows[1..4], &hidden);
        assert!(!closed.iter().any(|t| t.id == "p1"));
    }

    #[test]
    fn a_screen_with_only_its_own_windows() {
        let w = [(1, "x".to_string()), (2, "b".into()), (3, "y".into()), (4, "x".into())];
        let all = arrange(&mut vec![], &s(&["a", "b"]), &w, &[]);
        let there = only(&all, false, |h| h == 3 || h == 4);
        assert_eq!(ids(&there), "xy");
        assert_eq!(there[0].windows, [4], "not the one on the other screen");
        let main = only(&all, true, |h| h == 1);
        assert_eq!((ids(&main).as_str(), main[1].windows.len()), ("abx", 0), "pins stay, without a mark");
    }
    #[test]
    fn a_helper_belongs_to_its_app() {
        let apps = [("Steam", r"C:\Steam\steam.exe"), ("Vpn", r"C:\P\Vpn\Vpn.Launcher.exe"), ("Go", r"C:\P\go.exe")];
        assert_eq!(match_app("", r"C:\Steam\bin\cef\steamwebhelper.exe", &apps), Some(0));
        assert_eq!(match_app("", r"C:\P\Vpn\v5.1\Vpn.Client.exe", &apps), Some(1));
        assert_eq!(match_app("", r"C:\Steam\steamapps\common\World\steamworld.exe", &apps), None, "a game is not Steam");
        assert_eq!(match_app("", r"C:\Steam\steamreport.exe", &apps), None, "next to the app, not below it");
        assert_eq!(match_app("", r"C:\P\Other\gopher.exe", &apps), None, "too short a name to go by");
    }
    #[test]
    fn pins_that_cannot_be_started_are_exchanged() {
        let apps = [("Edge", r"C:\Edge\msedge.exe"), ("Steam", r"C:\Steam\steam.exe"), ("Vpn", r"C:\P\Vpn\Vpn.Launcher.exe")];
        let shortcuts = [("Vpn.Taskbar", r"C:\P\Vpn\Vpn.Launcher.exe"), ("Only.Pinned", r"D:\only.exe"), ("Edge", r"C:\old.exe")];
        let shortcuts = shortcuts.map(|(id, exe)| (id.to_string(), exe.to_string()));
        let pins = s(&["Edge", r"C:\Steam\bin\cef\steamwebhelper.exe", "Vpn.Taskbar", "Gone", r"C:\other.exe", "Steam", "Only.Pinned"]);
        let good = mend(&pins, &shortcuts, &apps);
        assert_eq!(good, s(&["Edge", "Steam", "Vpn", "Gone", r"C:\other.exe", r"D:\only.exe"]));
        assert_eq!(mend(&good, &shortcuts, &apps), good);
        assert_eq!(mend(&pins, &shortcuts, &[]), pins, "before the apps are known");
    }
    #[test]
    fn pins_that_come_late_still_lead() {
        let w = [(1, "c".to_string()), (2, "x".into()), (3, "a".into())];
        let mut o = vec![];
        arrange(&mut o, &[], &w, &[]);
        let pins = s(&["a", "b", "c"]);
        pins_first(&mut o, &pins);
        assert_eq!(ids(&arrange(&mut o, &pins, &w, &[])), "abcx");
    }
    #[test]
    fn media_owner_needs_one_task_even_with_several_windows() {
        let work = ("work.lnk", "Browser.Work", r"C:\Apps\Browser.exe");
        let home = ("home.lnk", "Browser.Home", work.2);
        let windows = [work, home, work];
        assert_eq!(media_owner("browser.WORK", windows.into_iter()), Some("work.lnk"));
        assert_eq!(media_owner("browser.exe", windows.into_iter()), None);
        assert_eq!(media_owner(work.2, windows.into_iter()), None);
        assert_eq!(media_owner("BROWSER.exe", [work, work].into_iter()), Some("work.lnk"));
        assert_eq!(media_owner("", [("task", "", "")].into_iter()), None);
    }

    #[test]
    fn whose_window() {
        let apps = [
            ("Brave", r"C:\Brave\brave.exe"),
            ("Discord.Discord", r"C:\L\Discord\Update.exe"),
            ("Edge", r"C:\Edge\msedge.exe"),
            ("Kit", r"C:\Windows\explorer.exe"),
            ("Microsoft.Windows.Explorer", ""),
        ];
        assert_eq!(match_app("", r"C:\Windows\Explorer.EXE", &apps), Some(4));
        assert_eq!(match_app("brave", r"C:\other.exe", &apps), Some(0));
        assert_eq!(match_app("", r"c:\edge\MSEDGE.exe", &apps), Some(2));
        assert_eq!(match_app("", r"C:\L\Discord\app-1.0\Discord.exe", &apps), Some(1));
        let apps = [("Discord.Discord", r"C:\L\Discord\Discord.exe")];
        assert_eq!(match_app("", r"C:\L\discord\app-1.0\Discord.exe", &apps), Some(0));
        assert_eq!(match_app("", r"C:\L\Discord\app-1.0\Tool.exe", &apps), None);
        assert_eq!(match_app("Unknown", r"C:\L\tool.exe", &apps), None);
        assert_eq!(match_app("", "", &[("a", "")]), None);
    }
}

#[cfg(test)]
mod steam_catalog_tests {
    use super::*;
    #[derive(Clone,Debug,PartialEq,Eq)]
    struct Row {id:&'static str,title:&'static str,metadata:&'static str}
    fn row(id:&'static str,title:&'static str,metadata:&'static str)->Row{Row{id,title,metadata}}
    #[test]
    fn same_exact_id_keeps_native_title_metadata_and_distinct_same_titles(){
        let native_row=row("steam://rungameid/100","Game (Steam shortcut)","kept original");
        let custom=row(r"C:\User\Custom.lnk","Game","custom args");
        let another=row("steam://rungameid/200","Game","another native game");
        let mut native=vec![native_row.clone(),custom.clone(),another.clone()];
        let generated=vec![row("steam://rungameid/100","Game","manifest folder"),
            row("steam://rungameid/200","Game ","manifest folder"),
            row("steam://rungameid/300","Game","different id"),
            row("steam://rungameid/300","Changed title","duplicate manifest")];
        add_steam_catalog(&mut native,generated,|a|a.id);
        assert_eq!(native,vec![native_row,custom,another,row("steam://rungameid/300","Game","different id")]);
    }
    #[test]
    fn malformed_generated_ids_reject_without_rewriting_native_rows(){
        let mut native=vec![row("steam://rungameid/0123","noncanonical user row","preserve"),
            row("steam://rungameid/4294967296","custom GameID","preserve"),
            row("steam://run/123","different user URI","preserve"),
            row("Steam://rungameid/123","different URI spelling","preserve"),
            row("steam://rungameid/123?arg=x","custom arguments","preserve")];
        let before=native.clone();
        let generated=["steam://rungameid/0","steam://rungameid/","steam://rungameid/0123",
            "steam://rungameid/4294967296","steam://rungameid/123?arg=x","steam://rungameid/12/3",
            "steam://rungameid/+123","steam://rungameid/１２３","steam://rungameid/123 ","Steam://rungameid/123",
            "steam://run/123","steam://rungameid/123","steam://rungameid/4294967295"]
            .into_iter().map(|id|row(id,"Game","manifest"));
        add_steam_catalog(&mut native,generated,|a|a.id);
        assert_eq!(&native[..before.len()],before.as_slice());
        assert_eq!(&native[before.len()..],&[row("steam://rungameid/123","Game","manifest"),row("steam://rungameid/4294967295","Game","manifest")]);
    }
    #[test]
    fn repeated_native_id_does_not_authorize_replacing_any_row_or_adding_third(){
        let mut native=vec![row("steam://rungameid/123","First","original 1"),row("steam://rungameid/123","Second","original 2")];
        let before=native.clone();
        add_steam_catalog(&mut native,[row("steam://rungameid/123","Third","manifest")],|a|a.id);
        assert_eq!(native,before);
    }
}


#[cfg(test)]
mod catalog_status_tests{
    use super::*;
    #[derive(Clone,Debug,PartialEq,Eq)]
    struct Row{identity:&'static str,launcher:&'static str,title:&'static str}
    fn row(identity:&'static str,launcher:&'static str,title:&'static str)->Row{Row{identity,launcher,title}}
    #[test]
    fn manifest_id_requires_canonical_filename_and_single_matching_appid(){
        for n in ["appmanifest_1.acf","appmanifest_4294967295.acf"]{
            let id=steam_manifest_file(n).unwrap();
            let digits=id.to_string();
            assert_eq!(steam_manifest_id(n,&[digits.as_str()]),Some(id));
        }
        for n in ["appmanifest_0.acf","appmanifest_0123.acf","appmanifest_4294967296.acf",
            "appmanifest_+123.acf","appmanifest_１２３.acf","appmanifest_123.acf.bak",
            "appmanifest_12/3.acf","AppManifest_123.acf"]{
            assert!(steam_manifest_id(n,&["123"]).is_none());
        }
        for ids in [&[][..],&["124"][..],&["0123"][..],&["123","123"][..],&["123","124"][..],&["123?x"][..]]{
            assert!(steam_manifest_id("appmanifest_123.acf",ids).is_none());
        }
        assert_eq!(steam_manifest_id("appmanifest_123.acf",&["123"]),Some(123));
    }
    #[test]
    fn manifest_keys_are_direct_and_complete_not_nested_or_truncated(){
        let text=r#""AppState" { "appid" "123" "name" "Game" "MountedDepots" { "appid" "987" } }"#;
        assert_eq!(steam_vdf_pairs(text,"AppState",1).unwrap(),vec![("appid","123"),("name","Game")]);
        let nested=r#""AppState" { "Other" { "appid" "123" } "name" "Game" }"#;
        assert!(!steam_vdf_pairs(nested,"AppState",1).unwrap().iter().any(|(k,_)|*k=="appid"));
        for invalid in [r#""AppState" { "appid" "123""#,r#""AppState" { "appid" }"#,
            r#""AppState" { "appid" "123" } "Other" { }"#,r#""Other" { "appid" "123" }"#]{
            assert!(steam_vdf_pairs(invalid,"AppState",1).is_none());
        }
        let libs=r#""libraryfolders" { "0" { "path" "C:\\Steam" "apps" { "path" "not a library" } } "1" { "path" "D:\\Games" } }"#;
        assert_eq!(steam_vdf_pairs(libs,"libraryfolders",2).unwrap(),vec![("path",r"C:\\Steam"),("path",r"D:\\Games")]);
    }
    #[test]
    fn failed_native_source_preserves_whole_previous_catalogue(){
        let old_native=row("native1","exact shortcut 1","Game");
        let old_steam=row("steam://rungameid/5","","Game");
        let prior=vec![old_native,old_steam];
        fn id(r:&Row)->&str{r.identity}
        fn generated(r:&Row)->bool{r.launcher.is_empty()}
        assert_eq!(catalog_update(&prior,None,id,generated),CatalogUpdate::Keep);
        assert_eq!(catalog_update(&prior,Some((vec![],true,true)),id,generated),CatalogUpdate::Keep);
        let fresh=row("native1","different command","Renamed");
        assert_eq!(catalog_update(&prior,Some((vec![fresh.clone()],false,true)),id,generated),CatalogUpdate::Keep);
        assert_eq!(catalog_update(&prior,Some((vec![fresh.clone()],true,true)),id,generated),CatalogUpdate::Complete(vec![fresh]));
    }
    #[test]
    fn cold_partial_only_accepts_unambiguous_raw_ids(){
        let a=row("same","one","Original");
        let b=row("SAME","two","Separate command");
        let good=row("other","three","Observed");
        let observed=vec![a,b,good.clone()];
        assert_eq!(duplicate_raw_ids(&observed,|r|r.identity),std::collections::HashSet::from(["same".to_string()]));
        let result=catalog_update(&[],Some((observed,false,true)),|r|r.identity,|r|r.launcher.is_empty());
        assert_eq!(result,CatalogUpdate::Partial(vec![good]));
    }
    #[test]
    fn incomplete_steam_never_retains_stale_native_launcher_or_replaces_current_native(){
        let native=row("native1","old shortcut","Old");
        let old_native_steam=row("steam://rungameid/8","Old native shortcut","Native");
        let retained=row("steam://rungameid/5","","Missing library");
        let duplicate=row("steam://rungameid/6","","Old manifest");
        let old=vec![native,old_native_steam,retained.clone(),duplicate];
        let fresh=row("native1","fresh shortcut","Current");
        let current_native=row("steam://rungameid/6","Current native shortcut","Current native");
        let generated=row("steam://rungameid/7","","Current manifest");
        let now=vec![fresh,current_native,generated];
        assert_eq!(catalog_update(&old,Some((now.clone(),true,false)),|r|r.identity,|r|r.launcher.is_empty()),
            CatalogUpdate::Partial(now.iter().cloned().chain([retained]).collect()));
        assert_eq!(catalog_update(&old,Some((now.clone(),true,true)),|r|r.identity,|r|r.launcher.is_empty()),CatalogUpdate::Complete(now));
    }
}
