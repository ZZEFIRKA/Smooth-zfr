//! Portable Settings panel resume policy across display topology/DPI rebuilds.
#[derive(Clone, Debug, PartialEq)]
pub struct Display {
    pub id: isize,
    pub name: String,
    pub primary: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub display: Display,
    pub anchor: Option<(f32,f32)>,
    pub scroll: f32,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub monitor: isize,
    pub anchor: Option<(f32,f32)>,
    pub scroll: f32,
}
/// Reopen on the same exact display if possible; a removed/reused monitor
/// cannot inherit the old placement. Retain logical scroll on either display.
pub fn plan(saved:&Saved,displays:&[Display])->Option<Plan>{
    let name_matches=|d:&Display|!saved.display.name.is_empty() && d.name.eq_ignore_ascii_case(&saved.display.name);
    let exact=displays.iter().find(|d|d.id==saved.display.id && name_matches(d));
    // HMONITOR can be recreated. Accept only a unique matching device name.
    let by_name=||{
        let mut matches=displays.iter().filter(|d|name_matches(d));
        let first=matches.next()?;
        matches.next().is_none().then_some(first)
    };
    let same=exact.or_else(by_name);
    let target=same.or_else(||displays.iter().find(|d|d.primary)).or_else(||displays.first())?;
    let anchor=same.and_then(|_|saved.anchor).filter(|(x,y)|x.is_finite()&&y.is_finite())
        .map(|(x,y)|(x.clamp(0.0,1.0),y.clamp(0.0,1.0)));
    let scroll=if saved.scroll.is_finite(){saved.scroll.max(0.0)}else{0.0};
    Some(Plan{monitor:target.id,anchor,scroll})
}

pub fn restores_keyboard(was_owned:bool,previous:isize,previous_pid:u32,current:isize,current_pid:u32,new_owned:bool)->bool{
    was_owned && (new_owned || (previous!=0 && current==previous && previous_pid!=0 && current_pid==previous_pid))
}

/// Non-persistent session identity; the actual drafts remain in shell State.
/// There is deliberately no command here that commits an edit or moves focus.
#[derive(Clone,Debug,PartialEq)]
pub struct Session<P,F> {
    pub page:P,
    pub placement:Saved,
    pub field:Option<F>,
    pub had_keyboard:bool,
    pub previous_foreground:isize,
    pub previous_pid:u32,
}
impl<P,F> Session<P,F>{
    /// A failed/delayed handover is not permission to take focus later.
    pub fn defer_keyboard(&mut self){self.had_keyboard=false;}
}
#[derive(Clone,Debug,PartialEq)]
pub struct Restored<P,F> {
    pub page:P,
    pub placement:Plan,
    pub field:Option<F>,
    pub keyboard:bool,
}
pub fn finish<P:Clone,F:Clone>(saved:&Session<P,F>, displays:&[Display], current:isize, current_pid:u32, new_owned:bool, may_focus:bool)->Option<Restored<P,F>>{
    let placement=plan(&saved.placement,displays)?;
    let keyboard=may_focus && restores_keyboard(saved.had_keyboard,saved.previous_foreground,saved.previous_pid,current,current_pid,new_owned);
    Some(Restored{page:saved.page.clone(),placement,field:if keyboard{saved.field.clone()}else{None},keyboard})
}

/// A restored exact Sheet reports whether its old field still exists. An
/// absent sheet/error reports None; that must never consume the saved scroll.
pub fn consume_scroll_after_apply(pending:&mut Option<f32>,composed:bool,applied:Option<bool>)->Option<bool>{
    if !composed{return None;}
    if applied.is_some(){*pending=None;}
    applied
}

#[cfg(test)]
mod tests {
    use super::*;
    fn display(id:isize,name:&str,primary:bool)->Display{Display{id,name:name.into(),primary}}
    fn saved()->Saved{Saved{display:display(2,"DISPLAY2",false),anchor:Some((0.8,0.7)),scroll:486.0}}
    #[test]
    fn open_settings_on_same_display_survives_dpi_or_geometry_rebuild(){
        let displays=[display(1,"DISPLAY1",true),display(2,"DISPLAY2",false)];
        assert_eq!(plan(&saved(),&displays),Some(Plan{monitor:2,anchor:Some((0.8,0.7)),scroll:486.0}));
        // Native HMONITOR may change after a topology reset.
        let recreated=[display(1,"DISPLAY1",true),display(5,"DISPLAY2",false)];
        assert_eq!(plan(&saved(),&recreated),Some(Plan{monitor:5,anchor:Some((0.8,0.7)),scroll:486.0}));
    }
    #[test]
    fn removed_or_reused_display_falls_back_to_visible_primary_without_losing_page_scroll(){
        let other=[display(2,"DISPLAY3",false),display(1,"DISPLAY1",true)];
        assert_eq!(plan(&saved(),&other),Some(Plan{monitor:1,anchor:None,scroll:486.0}));
        assert!(plan(&saved(),&[]).is_none());
        let unverified=Saved{display:display(2,"",false),..saved()};
        assert_eq!(plan(&unverified,&other),Some(Plan{monitor:1,anchor:None,scroll:486.0}));
        // Ambiguous device-name fallback is not an exact same display.
        let ambiguous=[display(7,"DISPLAY2",false),display(8,"DISPLAY2",false),display(1,"DISPLAY1",true)];
        assert_eq!(plan(&saved(),&ambiguous),Some(Plan{monitor:1,anchor:None,scroll:486.0}));
    }
    #[test]
    fn no_invalid_saved_geometry_is_reintroduced(){
        let displays=[display(2,"DISPLAY2",true)];
        let malformed=Saved{anchor:Some((f32::NAN,0.5)),scroll:f32::INFINITY,..saved()};
        assert_eq!(plan(&malformed,&displays),Some(Plan{monitor:2,anchor:None,scroll:0.0}));
        let dragged=Saved{anchor:Some((-0.8,1.2)),scroll:-1.0,..saved()};
        assert_eq!(plan(&dragged,&displays),Some(Plan{monitor:2,anchor:Some((0.0,1.0)),scroll:0.0}));
    }
    #[test]
    fn session_retains_page_and_scroll_across_retry_but_only_same_owner_gets_caret(){
        let session=Session{page:"Accounts",placement:saved(),field:Some("GitHub"),had_keyboard:true,previous_foreground:44,previous_pid:7};
        // Temporary no-monitor phase must not consume the saved session.
        assert!(finish(&session,&[],44,7,false,true).is_none());
        let displays=[display(3,"DISPLAY2",true)];
        let restored=finish(&session,&displays,44,7,false,true).unwrap();
        assert_eq!(restored.page,"Accounts");
        assert_eq!(restored.placement.monitor,3);
        assert_eq!(restored.placement.scroll,486.0);
        assert_eq!(restored.field,Some("GitHub"));
        assert!(restored.keyboard);
        let passive=finish(&session,&displays,99,9,false,true).unwrap();
        assert_eq!(passive.page,"Accounts");
        assert_eq!(passive.field,None);
        assert!(!passive.keyboard);
        assert_eq!(finish(&session,&displays,44,7,false,false).unwrap().field,None);
        assert_eq!(finish(&session,&displays,44,999,false,true).unwrap().field,None);
        let mut delayed=session.clone();
        delayed.defer_keyboard();
        let later=finish(&delayed,&displays,44,7,false,true).unwrap();
        assert_eq!(later.page,"Accounts");
        assert_eq!(later.placement.scroll,486.0);
        assert_eq!(later.field,None);
        assert!(!later.keyboard);
    }
    #[test]
    fn composition_error_or_wrong_sheet_never_consumes_pending_scroll(){
        let mut pending=Some(518.0);
        // Stale Sheet looks logically restored, but its newest composition failed.
        assert_eq!(consume_scroll_after_apply(&mut pending,false,Some(true)),None);
        assert_eq!(pending,Some(518.0));
        assert_eq!(consume_scroll_after_apply(&mut pending,true,None),None);
        assert_eq!(pending,Some(518.0));
        // Composed sheet succeeded, exact old field no longer exists.
        assert_eq!(consume_scroll_after_apply(&mut pending,true,Some(false)),Some(false));
        assert_eq!(pending,None);
    }
    #[test]
    fn passive_panel_or_changed_foreground_never_steals_keyboard(){
        assert!(!restores_keyboard(false,5,7,5,7,false));
        assert!(!restores_keyboard(true,5,7,8,9,false));
        assert!(!restores_keyboard(true,0,0,8,9,false));
        assert!(!restores_keyboard(true,5,7,5,999,false));
        assert!(!restores_keyboard(true,5,0,5,0,false));
        assert!(restores_keyboard(true,5,7,5,7,false));
        assert!(restores_keyboard(true,5,7,8,9,true));
    }
}
