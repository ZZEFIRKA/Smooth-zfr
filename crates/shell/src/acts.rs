//! Doing what was asked for.
use crate::app::{App, Tick};
use crate::jobs;
use crate::overlay::{grows_from, Slot};
use crate::state::*;
use crate::surface::{Poke, STEP};
use crate::views::topic;
use smooth_core::edit::TextBox;
use smooth_core::i18n::tr;
use smooth_core::removal::Remove;
use smooth_core::stash::StashKind;
use smooth_core::store::{OwnEvent, Todo};
use smooth_core::{quickadd, Rect};
use smooth_platform::{audio, clipboard, media, net, notify, power, taskbar, tray, util, wallpaper, wins};
use std::time::{Duration, Instant};

/// Where an action was started.
#[derive(Clone, Copy)]
pub struct At {
    pub monitor: isize,
    pub slot: Slot,
    pub from: Rect,
    pub x: f32,
    pub y: f32,
    /// True for keyboard, hotkey, and accessibility actions; false for the pointer.
    pub keyboard: bool,
}

#[derive(Clone,Copy,PartialEq,Eq)]
enum TrayDispatch {Queued, Fallback, ToggleDenied, Failed}

/// Convert the menu action to the exact config transaction consumed by App::set.
/// Kept separate so the production commit path can be regression-tested without a live shell.
pub(crate) fn start_pin_edit(st: &State, id: &str, on: bool) -> impl FnOnce(&mut smooth_core::config::Config) + use<> {
    let mut cfg = st.cfg.clone();
    st.change_start_pin(&mut cfg, id, on);
    // Commit the entire transaction, including migration evidence added by
    // change_start_pin; a hand-picked list of fields silently lost new edits.
    move |c| *c = cfg
}

pub(crate) fn remove_start_group_edit(st: &State, name: &str) -> impl FnOnce(&mut smooth_core::config::Config) + use<> {
    let mut cfg = st.cfg.clone();
    // Use saved membership too: every explicitly removed folder member must
    // leave the manual fallback and future native view.
    let mut ids = cfg.bar.folders.get(name).cloned().unwrap_or_default();
    if let Some(members) = st.start_layout().folders.get(name) {
        for id in members { if !ids.contains(id) { ids.push(id.clone()); } }
    }
    for id in ids { st.change_start_pin(&mut cfg, &id, false); }
    cfg.bar.folders.remove(name);
    move |c| *c = cfg
}

impl App {
    fn dock_pin_action(&mut self, id: &str, on: bool) {
        let mut cfg = self.st.cfg.clone();
        if self.st.change_dock_pin(&mut cfg, id, on) { self.set(|c| *c = cfg);self.persist_pin_settings(); }
    }

    fn begin_spotify_login(&mut self,client:Option<&str>)->bool{
        match crate::spotify_web::begin_login(client){
            Ok(ticket)=>{
                self.reset_spotify_control();
                self.st.spotify=Default::default();
                self.dirty|=topic::MEDIA|topic::VIEW;
                let link=self.link.clone();
                util::thread("Spotify login",move||link.send(jobs::Msg::SpotifyLogin(ticket,crate::spotify_web::login(ticket))));
                true
            }
            Err(e)=>{self.say(tr("Spotify login"),&e);false}
        }
    }
    fn apply_brightness_group(&mut self,apply:crate::brightness_group::Apply,at:At){
        if self.run.hands_off||self.run.trial||!self.group_brightness_visible()||self.shown.menu.is_some()||!crate::win::display_inputs_current()
            ||at.monitor!=apply.target.monitor||!self.st.group_brightness_apply_current(&apply)
            ||!self.shown.panel.as_ref().is_some_and(|p|p.what==What::Quick(Quick::Main)&&p.monitor==at.monitor){return;}
        let Some(screen)=self.screen(at.monitor).filter(|s|s.profile_inputs_ready()&&s.side!=crate::overlay::Side::Gone&&!s.touch_workspace_blocked())else{return;};
        let visible=|h|unsafe{use windows::Win32::UI::WindowsAndMessaging::{IsIconic,IsWindowVisible};
            IsWindowVisible(util::hwnd(h)).as_bool()&&!IsIconic(util::hwnd(h)).as_bool()};
        if !visible(screen.show)||!visible(screen.input)||!self.front().is_some_and(|(n,slot)|slot==at.slot&&self.screens[n].m.id==at.monitor){return;}
        let Some(surface)=screen.surface(at.slot).filter(|s|s.what==What::Quick(Quick::Main))else{return;};
        let rendered=surface.page.order().into_iter().any(|place|{
            let Some(spot)=surface.page.spot(place)else{return false;};let Some(r)=surface.page.place(place)else{return false;};
            matches!(&spot.act,Act::ApplyBrightnessGroup(current) if current==&apply)
                &&(!matches!(place,crate::surface::Place::Body(_))||surface.page.in_view(r))
                &&r.offset(surface.rect.x,surface.rect.y)==at.from
        });
        if !rendered{return;}
        let (input,show)=(screen.input,screen.show);
        let Some(current)=self.st.group_brightness_target(at.monitor)else{return;};
        let Some(lease)=self.to.light.group_lease()else{return;};
        let Some(request)=self.st.brightness_group.begin(&current,&apply,lease)else{return;};
        let view=smooth_platform::power::GroupView::capture(input,show);
        // Bind actual native visibility only after one fresh explicit Apply
        // was admitted. No other group or individual slider is authorized.
        if !view.is_some_and(|view|self.to.light.send(smooth_platform::power::Cmd::SetGroup(request.clone(),view)).is_ok()){
            self.st.brightness_group.failed_send(&request);
        }
        self.dirty|=topic::SOUND;
    }
    fn select_gpu(&mut self,edit:smooth_core::gpu::Select,at:At){
        if self.run.hands_off||self.run.trial||!self.visible||!crate::win::display_inputs_current()||self.shown.menu.is_some()
            ||at.slot!=Slot::Sheet||at.monitor!=edit.monitor||!self.gpu_select_scope_current(edit){return;}
        let Some(panel)=self.shown.panel.as_ref().filter(|p|matches!(p.what,What::Settings(_))&&p.monitor==at.monitor)else{return;};
        let Some(screen)=self.screen(at.monitor).filter(|s|s.profile_inputs_ready()&&s.side!=crate::overlay::Side::Gone&&!s.touch_workspace_blocked())else{return;};
        let visible=|h|unsafe{use windows::Win32::UI::WindowsAndMessaging::{IsIconic,IsWindowVisible};IsWindowVisible(util::hwnd(h)).as_bool()&&!IsIconic(util::hwnd(h)).as_bool()};
        if !visible(screen.show)||!visible(screen.input)||!self.front().is_some_and(|(n,slot)|slot==at.slot&&self.screens[n].m.id==at.monitor){return;}
        let Some(surface)=screen.surface(at.slot).filter(|s|s.what==panel.what)else{return;};
        let rendered=surface.page.order().into_iter().any(|place|{
            let Some(spot)=surface.page.spot(place)else{return false;};let Some(r)=surface.page.place(place)else{return false;};
            matches!(&spot.act,Act::GpuSelect(current) if *current==edit)
                &&(!matches!(place,crate::surface::Place::Body(_))||surface.page.in_view(r))
                &&r.offset(surface.rect.x,surface.rect.y)==at.from
        });
        if !rendered||!self.st.gpu_select_current(edit){return;}
        // Retain the exact selected LUID only in this process. A replacement
        // of the same model before the next sample cannot take its place.
        self.st.gpu_explicit=edit.pick.explicit();
        self.set(|cfg|cfg.bar.gpu=edit.pick.selection());
    }
    fn sound_control(&mut self, edit: SoundEdit, at: At) {
        if self.run.hands_off || self.run.trial || self.shown.menu.is_some()
            || !self.st.sound_control_current(&edit) ||
            !self.shown.panel.as_ref().is_some_and(|p|p.what==What::Quick(Quick::Sound)&&p.monitor==at.monitor) {
            return;
        }
        let Some(screen)=self.screen(at.monitor).filter(|s|s.profile_inputs_ready()&&s.side!=crate::overlay::Side::Gone) else{return;};
        if self.st.display_profiles.pending() || matches!(at.slot,Slot::Bar(i) if !screen.side.shows(i)){return;}
        let visible=|h|unsafe{
            windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(util::hwnd(h)).as_bool()
        };
        if !visible(screen.show)||!visible(screen.input){return;}
        let Some(surface)=screen.surface(at.slot).filter(|s|s.what==What::Quick(Quick::Sound)) else{return;};
        // Every pointer, keyboard, and UIA action must still be the same
        // visible rendered choice on this mixer, not a retiring body row.
        let rendered=surface.page.order().into_iter().any(|place|{
            let Some(spot)=surface.page.spot(place) else{return false;};
            let Some(r)=surface.page.place(place) else{return false;};
            matches!(&spot.act,Act::SoundControl(current) if current==&edit) &&
                (!matches!(place,crate::surface::Place::Body(_))||surface.page.in_view(r)) &&
                r.offset(surface.rect.x,surface.rect.y)==at.from
        });
        if !rendered{return;}
        self.st.retire_sound_controls();
        match edit.choice {
            SoundChoice::EndpointMenu(kind,true)=>self.st.sound_endpoint_menu=Some(kind),
            SoundChoice::EndpointMenu(_,false)|SoundChoice::AppMenu(_,false)=>{},
            SoundChoice::Endpoint(kind,id)=>{
                // Choosing the selected Windows default only closes the list.
                if self.st.sound.selected_endpoint(kind)!=id.as_str(){
                    let _=self.to.audio.send(audio::Cmd::Device(kind,id));
                }
            }
            SoundChoice::AppMenu(exe,true)=>self.st.app_output_menu=Some(exe),
            SoundChoice::AppRoute(exe,output)=>{
                let _=self.to.audio.send(audio::Cmd::Route(exe,output));
            }
        }
        self.dirty|=topic::SOUND;
    }
    fn edit_agenda_event(&mut self,edit:AgendaEdit,at:At) {
        if !self.local_anchor_inputs_current()||self.shown.menu.is_some(){return;}
        let Some(panel)=self.shown.panel.as_ref().filter(|p|p.monitor==at.monitor
            &&matches!(p.what,What::Calendar|What::Home)
            &&(p.what!=What::Home||self.st.cfg.home.calendar))else{return;};
        let Some(screen)=self.screen(at.monitor).filter(|s|s.profile_inputs_ready()&&s.side!=crate::overlay::Side::Gone
            &&!s.touch_workspace_blocked()&&s.input!=s.show
            &&crate::hibernate::native_visible(s.input)&&crate::hibernate::native_visible(s.show))else{return;};
        let Some(surface)=screen.surface(at.slot).filter(|s|s.what==panel.what)else{return;};
        // The same positional UIA ID or "Delete" label can be recycled.
        // Match the exact current typed receipt on an unobstructed row, not
        // merely an old action with a still-valid vector index.
        let rows=surface.page.order().into_iter().filter(|place|screen.spot(at.slot,*place).is_some_and(|(spot,r)|
            r==at.from&&matches!(&spot.act,Act::AgendaEdit(current) if current==&edit)
            &&surface.page.whole_row_visible(*place,surface.rect)
            &&screen.hit(&self.st,r.cx(),r.cy())==Some((at.slot,Some(*place))))).count();
        if rows!=1||crate::win::hibernate_invalidation_pending(screen.input,screen.show,|_,_|true)
            ||!self.display_focus_current(){return;}
        match self.st.agenda_effect(&edit) {
            Some(AgendaEffect::DeleteOwn(index))=>{
                self.st.own.remove(index);
                self.events_changed();
            }
            Some(AgendaEffect::HideFeed(row))=>{
                let mut hidden=self.st.hidden_events.clone();
                hidden.push(row);
                self.save_calendar_visibility(hidden);
            }
            None=>{},
        }
    }
    fn open_calendar_event_link(&mut self,target:smooth_core::calendar_links::Target,at:At){
        if self.run.hands_off||self.run.trial||self.shown.menu.is_some()
            || !self.display_focus_current() || self.st.display_profiles.pending() {return;}
        let Some(panel)=self.shown.panel.as_ref().filter(|p|p.monitor==at.monitor&&matches!(p.what,What::Calendar|What::Home))else{return;};
        let Some(screen)=self.screen(at.monitor).filter(|s|s.profile_inputs_ready()&&s.side!=crate::overlay::Side::Gone)else{return;};
        let window_visible=|h|unsafe{
            use windows::Win32::UI::WindowsAndMessaging::{IsIconic,IsWindowVisible};
            IsWindowVisible(util::hwnd(h)).as_bool()&&!IsIconic(util::hwnd(h)).as_bool()
        };
        if !window_visible(screen.show)||!window_visible(screen.input){return;}
        let Some(surface)=screen.surface(at.slot).filter(|s|s.what==panel.what)else{return;};
        let rendered=surface.page.order().into_iter().any(|place|{
            let (Some(spot),Some(r))=(surface.page.spot(place),surface.page.place(place))else{return false;};
            matches!(&spot.act,Act::OpenCalendarEventLink(t) if t==&target)
                &&(!matches!(place,crate::surface::Place::Body(_))||surface.page.in_view(r))
                && r.offset(surface.rect.x,surface.rect.y)==at.from
        });
        if !rendered{return;}
        // A date, agenda page or source snapshot may have changed before a
        // new frame replaced the old action. Recheck the latest visible row.
        use crate::views::home::AGENDA_PAGE;
        let current=self.st.agenda(self.st.day);
        let page=self.st.agenda_page.min(current.len().div_ceil(AGENDA_PAGE).saturating_sub(1));
        if !current.iter().skip(page*AGENDA_PAGE).take(AGENDA_PAGE).any(|e|e.source_event.and_then(smooth_core::calendar_links::Target::bind).as_ref()==Some(&target)){return;}
        if wins::confirmed_elevated(std::process::id())!=Some(false){return;}
        let Some(url)=self.calendar_event_url(&target)else{return;};
        self.expect();self.close(false);
        util::thread("event website",move||{util::open_calendar_https(&url);});
    }
    fn weather_forecast(&mut self, action: Act, at: At) {
        if self.run.hands_off || self.run.trial || !self.weather_detail_visible()
            || self.shown.menu.is_some()
            || !self.shown.panel.as_ref().is_some_and(|p| p.what == What::Weather && p.monitor == at.monitor)
        { return; }
        let Some(surface) = self.screen(at.monitor).filter(|s| s.profile_inputs_ready())
            .and_then(|s| s.surface(at.slot)).filter(|surface| surface.what == What::Weather)
        else { return; };
        if !surface.page.order().into_iter().any(|place| {
            let (Some(spot), Some(r)) = (surface.page.spot(place), surface.page.place(place)) else { return false; };
            (match (&spot.act,&action){
                (Act::ForecastDay(a),Act::ForecastDay(b))=>a==b,
                (Act::ForecastWeek(a),Act::ForecastWeek(b))=>a==b,
                _=>false,
            })
                && (!matches!(place, crate::surface::Place::Body(_)) || surface.page.in_view(r))
                && r.offset(surface.rect.x, surface.rect.y) == at.from
        }) { return; }
        let Some(w) = &self.st.weather else { return; };
        let changed=match action{
            Act::ForecastDay(day)=>self.st.weather_detail.toggle(w,day),
            Act::ForecastWeek(view)=>self.st.weather_detail.toggle_week(w,view),
            _=>false,
        };
        if changed{self.dirty|=topic::WEATHER;}
    }

    /// One exact, still-visible Home/chooser or Settings action. An old
    /// click cannot replace a running countdown, restore removed presets,
    /// or use the same row number after its content changes.
    fn timer_preset_action(&mut self,action:Act,at:At){
        if !self.local_anchor_inputs_current(){return;}
        let Some(panel)=self.shown.panel.as_ref().filter(|p|p.monitor==at.monitor)else{return;};
        let expected=match &action{
            Act::OpenTimerPresets(revision) if panel.what==What::Home&&self.shown.menu.is_none()&&self.st.timer_preset_menu_current(*revision)=>What::Home,
            Act::TimerPreset(target) if panel.what==What::Home&&self.st.timer_preset_current(*target)=>{
                if target.menu{
                    let menu=What::Menu(Menu::TimerPresets(target.revision));
                    if at.slot!=Slot::Menu||!self.shown.menu.as_ref().is_some_and(|p|p.monitor==at.monitor&&p.what==menu){return;}
                    menu
                }else{if self.shown.menu.is_some(){return;}What::Home}
            }
            Act::TimerPresetEdit(edit) if at.slot==Slot::Sheet&&matches!(panel.what,What::Settings(_))&&self.shown.menu.is_none()
                &&edit.apply(&self.st.cfg.home.timer_presets).is_some()=>panel.what.clone(),
            _=>return,
        };
        let visible=|h|unsafe{
            use windows::Win32::UI::WindowsAndMessaging::{IsIconic,IsWindowVisible};
            IsWindowVisible(util::hwnd(h)).as_bool()&&!IsIconic(util::hwnd(h)).as_bool()
        };
        let Some(surface)=self.screen(at.monitor).filter(|s|s.profile_inputs_ready()&&s.side!=crate::overlay::Side::Gone&&visible(s.show)&&visible(s.input))
            .and_then(|s|s.surface(at.slot)).filter(|surface|surface.what==expected)else{return;};
        let rendered=surface.page.order().into_iter().any(|place|{
            let (Some(spot),Some(r))=(surface.page.spot(place),surface.page.place(place))else{return false;};
            (match (&spot.act,&action){
                (Act::OpenTimerPresets(a),Act::OpenTimerPresets(b))=>a==b,
                (Act::TimerPreset(a),Act::TimerPreset(b))=>a==b,
                (Act::TimerPresetEdit(a),Act::TimerPresetEdit(b))=>a==b,
                _=>false,
            })&&(!matches!(place,crate::surface::Place::Body(_))||surface.page.in_view(r))&&r.offset(surface.rect.x,surface.rect.y)==at.from
        });
        if !rendered{return;}
        match action{
            Act::OpenTimerPresets(_)=>{
                // A new chooser gets a fresh receipt, even when its values
                // and exact monitor geometry are identical to the last one.
                self.st.retire_timer_actions();let revision=self.st.timer_revision;
                if self.st.timer_preset_menu_current(revision){
                    self.open_menu_with_keyboard(What::Menu(Menu::TimerPresets(revision)),at.monitor,at.x,at.y,at.keyboard);
                    self.dirty|=topic::TIMER;
                }
            }
            Act::TimerPreset(target)=>{
                if self.st.timer_preset_current(target){
                    self.timer(i64::from(target.minutes)*60,false);
                    if target.menu{self.close_menu();}
                }
            }
            Act::TimerPresetEdit(edit)=>{
                if let Some(next)=edit.apply(&self.st.cfg.home.timer_presets){self.set(|c|c.home.timer_presets=next);}
            }
            _=>{},
        }
    }

    pub fn act(&mut self, a: Act, at: At) {
        // Never flow through generic app activation, panel close or focus forwarding.
        if matches!(&a,Act::OpenRecycleBin){self.open_recycle_bin(at);return;}
        // A retiring island or the hidden Start control is not a target,
        // even before the next composition rebuilds pointer/UIA maps.
        if let Slot::Bar(i)=at.slot {
            if !self.st.bar_shows(at.monitor,i) || !self.screen(at.monitor).is_some_and(|s|s.profile_inputs_ready()) {return;}
            if i==smooth_core::config::Island::Apps && self.st.hide_start(at.monitor) &&
                matches!(&a,Act::Toggle(What::Start)|Act::Open(What::Start)|Act::Open(What::Menu(Menu::Power))) {return;}
        }
        if !matches!(&a,Act::Tray(_)){self.cancel_pending_tray_toggle();}
        if let Act::PillTransport(target)=&a{self.press_pill_transport(*target,at);return;}
        if let Act::AgendaEdit(edit)=&a{self.edit_agenda_event(edit.clone(),at);return;}
        if let Act::Open(What::Menu(Menu::MetricLocation(row)))=&a {self.open_metric_location_menu(row.clone(),at);return;}
        if let Act::MetricFileLocation(row)=&a {self.open_metric_location(row.clone(),at);return;}
        if let Act::ReadAppRecent(target)=&a{self.open_app_recent(target.clone(),at);return;}
        if let Act::Session(Session::Hibernate(target))=&a{self.hibernate_from_menu(*target,at);return;}
        if matches!(&a,Act::OpenTimerPresets(_)|Act::TimerPreset(_)|Act::TimerPresetEdit(_)){
            self.timer_preset_action(a,at);return;
        }
        // Voice controls from a taskbar button inherit that exact app and
        // live native window, not whichever Discord client the next probe sees.
        let menu = self.shown.menu.as_ref().map(|p|(&p.what,p.monitor));
        let current_voice=|id:&str,proof:wins::WindowBirth|
            self.discord_fresh() && self.display_focus_current()
            && self.st.discord_on_task(id,at.monitor).is_some_and(|v|v.instance==Some(proof))
            && proof.live();
        if let Act::Open(What::Menu(Menu::DiscordVoice(id,proof)))=&a {
            if at.slot!=Slot::Menu || !matches!(menu,Some((What::Menu(Menu::App(old)),m)) if old==id&&m==at.monitor)
                || !current_voice(id,*proof){self.close_menu();return;}
        }
        if let Act::Discord(v,ears)=&a{
            if !self.discord_rendered_source(*v,*ears,at){if at.slot==Slot::Menu{self.close_menu();}return;}
        }
        // This is a fixed, typed, explicit menu action, not a command or URL
        // that any stale search/tray/config record can supply.
        if matches!(&a,Act::Open(What::Menu(Menu::SystemTools))|Act::SystemTool(_)) {
            if !self.st.cfg.general.system_tools_key||!self.local_anchor_inputs_current()
                ||!smooth_platform::elevated_input::medium_process(){self.close_menu();return;}
            if let Act::SystemTool(tool)=&a {
                if at.slot!=Slot::Menu||!matches!(menu,Some((What::Menu(Menu::SystemTools),m)) if m==at.monitor)
                    || !self.screen(at.monitor).is_some_and(|s|s.profile_inputs_ready()&&s.surface(Slot::Menu).is_some_and(|surface|
                        surface.what==What::Menu(Menu::SystemTools)&&surface.page.order().into_iter().any(|place|
                            surface.page.spot(place).is_some_and(|spot|matches!(spot.act,Act::SystemTool(t) if t==*tool))
                            &&surface.page.place(place).is_some_and(|r|r.offset(surface.rect.x,surface.rect.y)==at.from)))){
                    self.close_menu();return;
                }
            }
        }
        // This is a separate fixed metric action, not an exemption from the
        // Win+X menu guard. Require the exact currently rendered popup and
        // typed action on the same display for pointer/keyboard/UIA activation.
        if let Act::MetricTaskManager(i)=&a {
            let what=What::Widget(*i);
            if !self.local_anchor_inputs_current() || at.slot!=Slot::Pop || menu.is_some()
                || !crate::views::widgets::metric_task_manager_available(*i)
                || !smooth_platform::elevated_input::medium_process()
                || !self.shown.panel.as_ref().is_some_and(|p|p.what==what&&p.monitor==at.monitor)
                || !self.screen(at.monitor).is_some_and(|s|s.profile_inputs_ready()&&s.side!=crate::overlay::Side::Gone
                    &&s.surface(Slot::Pop).is_some_and(|surface|surface.what==what&&surface.page.order().into_iter().any(|place|
                        surface.page.spot(place).is_some_and(|spot|matches!(spot.act,Act::MetricTaskManager(old) if old==*i))
                        &&surface.page.place(place).is_some_and(|r|r.offset(surface.rect.x,surface.rect.y)==at.from)))) { return; }
        }
        // Colour conversion is offered only by an exact still-rendered
        // current stash context item, never a generic Copy(String) callback.
        if let Act::StashColourCopy(target)=&a {
            if !self.local_anchor_inputs_current()||!self.st.cfg.feeds.clipboard||at.slot!=Slot::Menu
                ||!matches!(menu,Some((What::Menu(Menu::Stash(id)),m)) if *id==target.id()&&m==at.monitor)
                ||!target.current(&self.st.stash,Instant::now())
                ||!self.shown.panel.as_ref().is_some_and(|p|p.monitor==at.monitor&&matches!(p.what,What::Clips|What::Home|What::Shot))
                ||!self.screen(at.monitor).is_some_and(|s|s.profile_inputs_ready()&&s.side!=crate::overlay::Side::Gone
                    &&s.surface(Slot::Menu).is_some_and(|surface|surface.what==What::Menu(Menu::Stash(target.id()))
                        &&surface.page.order().into_iter().any(|place|
                            surface.page.spot(place).is_some_and(|spot|matches!(spot.act,Act::StashColourCopy(t) if t==*target))
                            &&surface.page.place(place).is_some_and(|r|r.offset(surface.rect.x,surface.rect.y)==at.from)))){
                return;
            }
        }
        if let Act::StartListVisibility(edit)=&a{
            if at.slot==Slot::Menu&&!matches!(menu,Some((What::Menu(Menu::StartApp(id)),monitor)) if id==edit.target().id()&&monitor==at.monitor){return;}
        }
        // Closing a search-origin menu must not lose its exact target guard
        // before dispatch or before entering its uninstall confirmation.
        let inherited = if at.slot == Slot::Menu {
            if let Some(What::Menu(Menu::Stash(id)))=self.shown.menu.as_ref().map(|p|&p.what){
                if self.st.stash.fresh(*id,Instant::now()).is_none(){self.close_menu();return;}
            }
            let guard = self.search_menu_guard.take();
            if let Some(g) = &guard {
                let current = self.shown.menu.as_ref().and_then(|p| match &p.what { What::Menu(m) => Some(m), _ => None });
                if self.panel() != Some(&What::Start) || !g.allows(&self.st, current, &a) {
                    self.close_menu();
                    return;
                }
            }
            self.close_menu();
            guard
        } else { None };
        if matches!(a,Act::Open(What::Settings(_))) {
            self.st.drafts.remove(&Field::SettingsSearch);
            self.settings_y=Some(0.);
            self.dirty |= topic::VIEW;
        }
        match a {
            // Menu cancellation already closed the menu at the dispatch boundary.
            Act::None | Act::PillTransport(_) | Act::CancelMenu | Act::Slide(_) | Act::SettingsGrip | Act::ReadAppRecent(_) | Act::AgendaEdit(_) | Act::MetricFileLocation(_) => {}
            Act::SettingsChoice(k) => {
                if k==SettingsChoice::PortableSettings||self.st.settings_choice==Some(SettingsChoice::PortableSettings){
                    self.st.settings_file.retire_view();
                }
                if k==SettingsChoice::WorkspaceSuggestions||self.st.settings_choice==Some(SettingsChoice::WorkspaceSuggestions){self.st.retire_workspace_suggestion_edits();}
                if k==SettingsChoice::MergeTrayPanels||self.st.settings_choice==Some(SettingsChoice::MergeTrayPanels){
                    self.st.retire_panel_merge();
                }
                self.set_field(None);
                self.st.settings_choice = (self.st.settings_choice != Some(k)).then_some(k);
                self.dirty |= topic::VIEW;
            }
            Act::SettingsLanguage(language) => {
                self.st.settings_choice = None;
                self.dirty |= topic::VIEW;
                self.set(|c| c.general.language = language);
            }
            Act::HeadsetControlSettings => {
                self.open_with_keyboard(What::Settings(Page::Bar), Some(at.monitor), None, at.keyboard);
                self.st.drafts.insert(Field::SettingsSearch, TextBox::new("HeadsetControl"));
                self.settings_y = Some(0.0);
                self.dirty |= topic::VIEW;
            }
            Act::ChooseHeadsetControl => self.choose_headsetcontrol(at.monitor),
            Act::ApproveHeadsetControl => self.approve_headsetcontrol(),
            Act::RemoveHeadsetControl => self.remove_headsetcontrol(),
            Act::SettingsColour(k, hex) => {
                self.set_field(None);
                self.st.clear_colour_edit(k);
                self.settings_colour(k, hex);
            }
            Act::ApplyAppearance(appearance) => {
                self.st.clear_colour_edits();
                self.set(|c| appearance.apply(c));
                self.dirty |= topic::EDIT;
            }
            Act::SettingsHue(k) => {
                let (dx, dy) = (at.x - at.from.cx(), at.y - at.from.cy());
                let r = dx.hypot(dy);
                if (at.from.w * 0.34..=at.from.w * 0.52).contains(&r) {
                    let turn = dx.atan2(-dy).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
                    self.adjust_settings_colour(k, 0, turn);
                }
            }
            Act::Open(What::Menu(m)) => {
                if self.panel() == Some(&What::Start) {
                    if let Some(i) = crate::views::start::menu_result_index(&self.st, &m) {
                        self.st.selected = i;
                        self.dirty |= topic::SEARCH;
                    }
                }
                // A menu of the bar has nothing to do with the panel that is open next to it.
                if matches!(at.slot, Slot::Bar(i) if self.panel().is_some_and(|p| grows_from(&self.st,p) != Some(i))) {
                    // The old panel may have borrowed keyboard focus. Restore its previous
                    // foreground before opening a pointer-only context menu, not after losing it.
                    self.close(true);
                }
                let guard = inherited.as_ref().and_then(|g| g.transfer(&m));
                self.open_menu_with_keyboard(What::Menu(m), at.monitor, at.x, at.y, at.keyboard);
                self.search_menu_guard = guard;
            }
            // It must not take the keyboard from whatever the screenshot is for.
            Act::Open(What::Shot) => self.open_soft(What::Shot, at.monitor, at.from),
            Act::Open(w) => {
                if w == What::Start { self.accept_click_activation(); }
                let from = matches!(w, What::Windows(_)).then_some(at.from);
                self.open_with_keyboard(w, Some(at.monitor), from, at.keyboard)
            }
            Act::Toggle(w) => {
                if w == What::Start { self.accept_click_activation(); }
                if self.is_open(&w, at.monitor) && !self.soft {
                    self.close(true)
                } else {
                    let from = matches!(at.slot, Slot::Bar(_)).then_some(at.from);
                    self.open_with_keyboard(w, Some(at.monitor), from, at.keyboard)
                }
            }
            Act::Close => self.close(true),

            Act::App(id) => self.app(&id, at.monitor),
            Act::FocusApp(id) => self.focus_app(id, at.monitor),
            Act::Windows(id) => self.open_with_keyboard(What::Windows(id), Some(at.monitor), Some(at.from), at.keyboard),
            Act::Launch(id) | Act::NewWindow(id) => self.launch_requested(id, false, at.monitor),
            Act::Admin(id) => self.launch_requested(id, true, at.monitor),
            Act::RefreshPinSnapshot => self.refresh_pin_snapshot(),
            Act::EditWindowsStart => self.edit_windows_start(),
            Act::ResetShortcut(action)=>{
                if !matches!(self.panel(),Some(What::Settings(_))){return;}
                self.set_field(None);
                self.set(|c|{let _=c.general.shortcuts.set(action,"");});
                self.st.drafts.insert(Field::CustomShortcut(action),TextBox::default());
                self.dirty|=topic::VIEW|topic::EDIT;
            },
            Act::EnableElevatedInput => self.request_elevated_input(),
            Act::Pin(id) => self.dock_pin_action(&id, true),
            Act::Unpin(id) => self.dock_pin_action(&id, false),
            Act::Rank(rank) => {
                self.st.rank = rank;
                self.st.browsing = true;
                self.focus = None;
                self.set_field(Some(Field::Search));
                self.edited(Field::Search);
            }
            Act::Folder(name) => self.show_folder(name),
            Act::NameFolder(key, rename) => {
                if !self.st.local_start_folders() || !rename && unresolved_window(&key) { return; }
                self.show_folder(self.st.folder.clone());
                self.st.naming = Some((key.clone(), rename));
                let mut field = TextBox::new(if rename { &key } else { "" });
                field.select_all();
                self.st.drafts.insert(Field::FolderName, field);
                self.set_field(Some(Field::FolderName));
            }
            Act::MoveTo(id, name) => self.move_pin(id, name),
            Act::RemoveGroup(name) => {
                if !self.st.local_start_folders() { return; }
                let edit = remove_start_group_edit(&self.st, &name);
                self.set(edit);self.persist_pin_settings();
                self.show_folder(None);
            }
            Act::Ungroup(name) => {
                if !self.st.local_start_folders() { return; }
                self.set(|c| {
                    c.bar.folders.remove(&name);
                });
                self.persist_pin_settings();self.show_folder(None);
            }
            Act::StartListVisibility(edit)=>{
                let front=self.front().is_some_and(|(n,slot)|slot==at.slot&&self.screens[n].m.id==at.monitor);
                let allowed=self.shown.panel.as_ref().is_some_and(|p|p.monitor==at.monitor&&
                    (p.what==What::Start&&(at.slot==Slot::Menu||front)||
                        !edit.hides()&&front&&at.slot==Slot::Sheet&&matches!(p.what,What::Settings(_))));
                if !allowed||!self.local_anchor_inputs_current(){return;}
                let Some(next)=crate::views::start::apply_visibility_edit(&self.st,&edit)else{return;};
                self.set(|c|c.search.start_hidden_apps=next);
                self.dirty|=topic::VIEW|topic::SEARCH;
            }
            Act::StartPin(id, on) => {
                if on && unresolved_window(&id) { return; }
                let edit = start_pin_edit(&self.st, &id, on);
                self.set(edit);self.persist_pin_settings();
                self.dirty |= topic::VIEW | topic::SEARCH;
                if self.st.folder.as_ref().is_some_and(|n| !self.st.cfg.bar.folders.contains_key(n)) {
                    self.show_folder(None);
                }
            }
            Act::Uninstall(id) => {
                if self.st.catalog_partial || self.st.known_browser_profile(&id) { return; }
                if let Some(a) = self.st.app_action(&id).cloned() {
                    self.expect();
                    self.close(false);
                    if matches!(a.remove, Remove::Package(_)) {
                        self.say(&tr("Uninstalling {}").replace("{}", &a.name), "");
                    }
                    jobs::uninstall(&self.link, a);
                }
            }
            Act::ChooseIcon(id) => {
                if unresolved_window(&id) { return; }
                self.close(false);
                jobs::choose_icon(&self.link, id);
            }
            Act::ChooseAvatar => jobs::choose_avatar(&self.link),
            Act::ResetAvatar => {
                self.st.icons.borrow_mut().remove(crate::icons::ACCOUNT);
                self.set(|c| c.bar.avatar.clear());
                self.dirty |= topic::ICONS | topic::VIEW;
            }
            Act::ResetIcon(id) => self.set(|c| {
                c.bar.icons.remove(&id);
            }),
            Act::CloseApp(id) => {
                if self.run.hands_off || !self.st.catalog_id_unambiguous(&id) { return; }
                for w in self.st.windows_on(&id, at.monitor) {
                    if self.live_preview_pid(&id, w.hwnd, at.monitor).is_some()
                    {
                        wins::close(w.hwnd);
                    }
                }
            }
            Act::EndTask(id) => {
                // A close can be window-local, but killing a process cannot.
                if self.run.hands_off || self.st.own_only(at.monitor) || self.st.profile_end_task_blocked(&id)
                    || !self.st.catalog_id_unambiguous(&id) { return; }
                let mut pids: Vec<u32> = self.st.wins.iter().filter(|w| self.st.owner.get(&w.hwnd) == Some(&id)
                    && wins::matches_listed_pid(w.hwnd, w.pid)).map(|w| w.pid).collect();
                pids.sort_unstable();
                pids.dedup();
                let failed = pids.into_iter().filter(|p| !wins::end_task(*p)).count();
                if failed > 0 {
                    self.say(tr("Windows did not allow it"), &self.st.app_name(&id));
                }
            }
            Act::EndProcess(pid) => {
                if !wins::end_task(pid) {
                    self.say(tr("Windows did not allow it"), "");
                }
            }
            Act::Window(h) => {
                if at.slot == Slot::Sheet && self.panel() == Some(&What::Switcher) {
                    if let Some(target) = self.live_switch_target(h) { self.select_window_for_pid(h, at.monitor, Some(target.pid)); }
                } else if let Some(What::Windows(id)) = self.shown.panel.as_ref().filter(|p| p.monitor == at.monitor).map(|p| &p.what) {
                    if let Some(pid) = self.live_preview_pid(id, h, at.monitor) {
                        let id = id.clone();
                        self.select_task_window(&id, h, at.monitor, pid);
                    }
                } else { self.select_window(h, at.monitor); }
            }
            Act::CloseWindow(h) => {
                if at.slot == Slot::Sheet && self.panel() == Some(&What::Switcher) {
                    self.close_switch_window(h);
                } else {
                    if self.run.hands_off { return; }
                    if let Some(What::Windows(id)) = self.shown.panel.as_ref().filter(|p| p.monitor == at.monitor).map(|p| &p.what) {
                        if self.live_preview_pid(id, h, at.monitor).is_none() { return; }
                    }
                    wins::close(h);
                    self.after(Tick::Windows, 200);
                }
            }

            Act::SpotifyLogin => {self.begin_spotify_login(None);}
            Act::SpotifyDisconnect => {
                let result=crate::spotify_web::disconnect();
                self.reset_spotify_control();
                self.st.spotify = Default::default();
                self.st.spotify_volume = Default::default();
                if let Err(e)=result{self.say(tr("Spotify login"),&e);}
                if self.panel()==Some(&What::Music){crate::spotify::request(&self.link,crate::spotify::Command::Read);}
                self.dirty |= topic::MEDIA | topic::VIEW;
            }
            Act::SpotifyVolume(source, percent) => self.set_spotify_volume(source, percent),
            Act::Spotify(cmd,provider) => {
                use crate::spotify::Command as Sp;
                if self.panel()!=Some(&What::Music) || self.st.external_media() || self.run.hands_off || self.run.trial||!self.spotify_controls_current(){return;}
                if provider!=self.st.spotify.provider || provider.is_some_and(|p|p.view!=crate::spotify::view_epoch())
                    || (provider.is_none()&&!matches!(cmd,Sp::Read))
                    || (self.st.spotify.web && self.st.spotify.auth!=crate::spotify_web::connection())
                    || !self.st.spotify.native_footer_displayed(&cmd,self.st.track.as_ref())
                    || !self.st.spotify.current_command(&cmd,self.st.track.is_some()){
                    self.st.spotify.status=tr("Playback moved to another device. Try again.").into();
                    self.dirty|=topic::MEDIA;
                    crate::spotify::request(&self.link,Sp::Read);
                    return;
                }
                if matches!(cmd,Sp::Device(..)){
                    // An already-sent mutation can be accepted by Spotify even
                    // before playback is observed. Repeated physical/UIA hits
                    // from an old frame must not queue the opposite action.
                    if self.st.spotify_action_pending(){return;}
                    if let Some(ticket)=provider.and_then(|p|crate::spotify::request_action(&self.link,cmd,p)){
                        self.st.spotify_pending=Some(ticket);self.st.spotify_action_note=None;
                    }else{self.st.spotify_action_note=Some(tr("Spotify did not respond. Refresh to retry.").into());}
                    self.dirty|=topic::MEDIA;
                    return;
                }
                if matches!(cmd,Sp::Read){self.st.spotify_action_note=None;}
                if self.st.spotify.web{
                    // A queued mutation is not a confirmed playback result.
                    self.st.spotify.status.clear();
                    self.dirty|=topic::MEDIA;
                }
                if matches!(cmd, Sp::Browse(_)|Sp::Select(0,..)) {
                    self.st.music_offset[1] = 0;
                    self.st.drafts.remove(&Field::MusicFilter);
                }
                if matches!(cmd, crate::spotify::Command::Queue | crate::spotify::Command::History) {
                    self.st.music_offset[2] = 0;
                }
                crate::spotify::request_bound(&self.link,cmd,provider);
            }
            Act::Media(c) => {
                if let media::Cmd::Preview(session, button) = c {
                    if self.run.hands_off || self.run.trial { return; }
                    let Some(What::Windows(id)) = self.shown.panel.as_ref().filter(|p| p.monitor == at.monitor).map(|p| &p.what) else { return };
                    if !self.st.windows_on(id, at.monitor).iter().any(|w| self.live_preview_pid(id, w.hwnd, at.monitor).is_some())
                        || !crate::views::widgets::preview_command_is_current(&self.st, id, at.monitor, session, button)
                    {
                        return;
                    }
                    let _ = self.to.media.send(c);
                    return;
                }
                if let media::Cmd::Bound(source,action)=c {
                    if !media::transport_source(source,self.st.media_source,true){return;}
                    if at.slot==Slot::Pop && self.panel()==Some(&What::Music) && self.st.spotify.connect_selected(self.st.track.is_some()).is_some(){return;}
                    if !self.st.track.as_ref().is_some_and(|t|match action{
                        media::TransportAction::Toggle=>t.can_toggle,media::TransportAction::Next=>t.can_next,
                        media::TransportAction::Prev=>t.can_prev,media::TransportAction::Seek(_)=>t.can_seek,
                    }){return;}
                    // Do not display a changed playback state until the same
                    // native session actually reports it.
                    // Native rendered commands stay native and exact; never
                    // reroute a stale control into the Web provider.
                    let _=self.to.media.send(c);
                    return;
                }
                // Native Home/Music controls now always carry a rendered
                // source. Other selection remains the original action.
                if c==media::Cmd::Other{let _=self.to.media.send(c);}
            }
            Act::Timer(s) => self.timer(s, false),
            // Checked against the exact rendered surface before the generic
            // menu-closing boundary at the start of this dispatch.
            Act::OpenTimerPresets(_)|Act::TimerPreset(_)|Act::TimerPresetEdit(_)=>{},
            Act::Focus => self.timer(self.st.cfg.home.focus_minutes * 60, true),
            Act::Stopwatch => {
                if self.st.timer.is_none() {
                    self.start_timer(Timer::stopwatch(Instant::now()));
                }
            }
            Act::TimerPause => {
                if let Some(t) = &mut self.st.timer {
                    t.toggle_pause(Instant::now());
                    self.st.retire_timer_actions();
                    self.sync_volume_feedback();
                }
                self.cancel(Tick::Second);
                self.dirty |= topic::TIMER;
            }
            Act::TimerExtend(target)=>self.timer_extend(target,at),
            Act::TimerStop => {
                self.st.timer = None;
                self.st.retire_timer_actions();
                self.sync_volume_feedback();
                self.cancel(Tick::Second);
                self.dirty |= topic::TIMER;
            }

            Act::Tab(t) => {
                if self.st.tab!=t&&self.panel()==Some(&What::Home){self.st.retire_agenda_edits();}
                self.set_field(None);
                self.st.tab = t;
                self.dirty |= topic::VIEW;
            }
            Act::Paste(id) => self.copy_item(id),
            Act::StashCopy(id) => self.copy_item(id),
            Act::StashColourCopy(target)=>{
                // Recheck the item even after retiring the menu. Copy only,
                // no paste, history insertion or writing a derived item to disk.
                if !self.local_anchor_inputs_current()||!self.st.cfg.feeds.clipboard||!target.current(&self.st.stash,Instant::now()){return;}
                if clipboard::write_private_text(self.link_host(),&target.css()){
                    self.close(true);self.say(tr("Copied"),"");
                }
            }
            Act::StashQr(target, show) => self.clip_qr(target, show),
            Act::StashOcr(target,cmd) => self.clip_ocr_action(target,cmd,at),
            Act::Sort(s) => self.sort_clips(s),
            Act::Edit(p) => self.draw_on(p),
            Act::StashPin(id) => {
                let on=self.st.stash.fresh(id,Instant::now()).filter(|i|i.can_keep()).map(|i|!i.pinned);
                if on.is_some_and(|on|self.st.stash.set_pinned(id,on)){
                    self.forget_pictures(vec![]);
                }
            }
            Act::StashSetPinned(id,on) => {
                let shown=self.shown.panel.as_ref().is_some_and(|p|p.monitor==at.monitor &&
                    (matches!(p.what,What::Clips|What::Shot)||at.slot==Slot::Menu && p.what==What::Home));
                if !self.run.hands_off && shown &&
                    self.st.stash.fresh(id,Instant::now()).is_some_and(|i|i.can_keep()) &&
                    self.st.stash.set_pinned(id,on){
                    self.forget_pictures(vec![]);
                }
            }
            Act::StashDelete(id) => {
                if self.st.stash.fresh(id,Instant::now()).is_none(){return;}
                self.clear_deleted_code(id);
                let gone = self.st.stash.remove(id);
                self.forget_pictures(gone);
            }
            Act::StashClear => {
                self.clear_code_offers();
                let gone = self.st.stash.clear();
                self.forget_pictures(gone);
            }
            Act::StashClearSnapshot(ids) => {
                if self.run.hands_off || self.shown.menu.is_some() ||
                    !self.shown.panel.as_ref().is_some_and(|p|p.what==What::Clips && p.monitor==at.monitor) ||
                    crate::views::clips::clear_snapshot(&self.st,Instant::now()).as_ref()!=Some(&ids){
                    self.dirty|=topic::LISTS;
                    return;
                }
                if let Some(gone)=self.st.stash.clear_if_snapshot(&ids){
                    // Exactly the same OTP/picture cleanup as the existing
                    // Home clear, following current-set verification.
                    self.clear_code_offers();
                    self.forget_pictures(gone);
                }
            }
            Act::TodoDone(i) => {
                if let Some(t) = self.st.todos.get_mut(i) {
                    t.done ^= true;
                }
                self.todos_changed();
            }
            Act::TodoDelete(i) => {
                if i < self.st.todos.len() {
                    self.st.todos.remove(i);
                }
                self.todos_changed();
            }
            Act::Agent(id) => {
                if self.st.toast.as_ref().is_some_and(|t| t.to == To::Thread(id.clone())) {
                    self.st.toast = None;
                    self.dirty |= topic::NOTES;
                }
                if let Some(link) = smooth_platform::agents::root().and_then(|r| smooth_platform::agents::link(&r, &id)) {
                    self.act(Act::Url(link), at);
                } else if let Some(id) = self.st.t3().map(|a| a.id.clone()) {
                    self.focus_app(id, at.monitor);
                }
            }
            Act::NoteOpen(key, lease) => {
                if self.run.hands_off || self.run.trial { return; }
                // Synthetic activity hints are dismiss-only, even if an old
                // action label tries to route one through NoteOpen.
                if lease.is_none() && self.st.toast.as_ref().is_some_and(|t|
                    t.to == To::Activity && t.note.key() == key) { self.dismiss(key, lease); return; }
                if lease.is_some() && (self.st.notes_lease != lease || !self.notification_demand()) { return; }
                let note = if lease.is_some() {
                    self.st.notes.iter().find(|n| n.key() == key)
                } else { None }.or_else(|| self.st.toast.as_ref()
                    .filter(|t| !matches!(t.to,To::Calendar(_)) && t.native_lease == lease && t.note.key() == key).map(|t| &t.note)).cloned();
                let Some(n) = note else { return };
                self.dismiss(key, lease);
                if let Some(link) = n.link.as_deref().filter(|s| lease.is_some() && smooth_core::toast::safe_link(s)) {
                    self.act(Act::Url(link.to_owned()), at);
                } else if !n.aumid.is_empty() {
                    self.focus_app(self.st.sender(&n), at.monitor);
                }
            }
            Act::NoteDismiss(key, lease) => self.dismiss(key, lease),
            Act::ClearCenter(lease,keys,calendar,reminders)=>{
                if self.run.hands_off||self.run.trial||!matches!(self.panel(),Some(What::Calendar|What::Home)){return}
                let st=&mut self.st;
                for n in &st.calendar_notices{if calendar.contains(&n.key){st.cleared_calendar.push(n.key.clone());}}
                st.calendar_notices.retain(|n|!calendar.contains(&n.key));
                st.reminders.retain(|r|!reminders.contains(r));
                if st.toast.as_ref().is_some_and(|t|matches!(&t.to,To::Calendar(k) if calendar.contains(k))){st.toast=None;}
                st.center_page=0;
                self.dirty|=topic::AGENDA|topic::NOTES|topic::VIEW;
                if let Some(lease)=lease{self.act(Act::NotesClear(lease,keys),at);}
            }
            Act::NotesClear(lease, keys) => {
                if self.run.hands_off || self.run.trial || self.st.notes_lease != Some(lease) || !self.notification_demand() { return; }
                let Some(worker) = &self.to.notes else { return };
                let visible: Vec<_> = self.st.notes.iter().map(notify::Note::key).collect();
                let marked = self.to.note_dismissals.lock().unwrap().add_visible(&keys, &visible);
                if marked.is_empty() { return; }
                let _ = worker.send(notify::Cmd::Clear(marked.clone(), lease));
                self.st.notes.retain(|n| !marked.contains(&n.key()));
                if self.st.toast.as_ref().is_some_and(|t| t.native_lease == Some(lease) && marked.contains(&t.note.key())) { self.st.toast = None; }
                self.dirty |= topic::NOTES;
            }
            Act::CopyCode(id) => {
                let now=Instant::now();
                if let Some(c) = self.st.code.clone().filter(|c| c.copyable(id,now) &&
                    self.st.stash.fresh(id,now).is_some_and(|i|matches!(&i.kind,StashKind::Code{code,from} if code==&c.digits && from==&c.from))) {
                    if self.copy_code(&c.digits) {
                        self.st.code = Some(Code { copied: true, until: Instant::now() + Duration::from_millis(1800), ..c });
                        self.dirty |= topic::PILL;
                    }
                }
            }

            Act::CalendarNotice(key) => {
                if !self.st.cfg.alerts.calendar_reminders.enabled || self.run.hands_off || self.run.trial {return;}
                let Some(day)=self.calendar_notice_day(&key) else {return;};
                if self.st.toast.as_ref().is_some_and(|t|t.to==To::Calendar(key)) {
                    self.st.toast=None;self.dirty|=topic::NOTES;
                }
                if self.panel()!=Some(&What::Calendar) {self.open(What::Calendar,Some(at.monitor),None);}
                self.st.retire_agenda_edits();
                self.st.day=day;self.st.agenda_page=0;
                self.dirty|=topic::AGENDA|topic::VIEW;
            }
            Act::CalendarNoticeDismiss(key)=>{
                if !self.run.hands_off && !self.run.trial &&
                    self.st.toast.as_ref().is_some_and(|t|t.to==To::Calendar(key)) {
                    self.st.toast=None;self.dirty|=topic::NOTES;
                }
            }
            Act::CalendarReminderEnabled(on)=>{
                if !self.run.hands_off && !self.run.trial && matches!(self.panel(),Some(What::Settings(_))) {
                    self.set(|c|c.alerts.calendar_reminders.enabled=on);
                }
            }
            Act::CalendarReminderLead(minutes,on)=>{
                if !self.run.hands_off && !self.run.trial && matches!(self.panel(),Some(What::Settings(_)))
                    && self.st.cfg.alerts.calendar_reminders.enabled {
                    self.set(|c|{c.alerts.calendar_reminders.set(minutes,on);});
                }
            }
            action @ (Act::ForecastDay(_)|Act::ForecastWeek(_))=>self.weather_forecast(action,at),
            Act::Day(d) => {
                self.calendar_wheel.reset();
                self.st.center_page=0;
                self.st.retire_agenda_edits();
                self.st.day = d;
                self.st.agenda_page = 0;
                self.dirty |= topic::VIEW;
            }
            Act::Month => {
                self.calendar_wheel.reset();
                self.st.retire_agenda_edits();
                self.st.month ^= true;
                self.dirty |= topic::VIEW;
            }
            Act::CenterPage(p) => {self.st.center_page=p;self.dirty|=topic::VIEW;}
            Act::AgendaPage(p) => {
                self.st.retire_agenda_edits();
                self.st.agenda_page = p;
                self.dirty |= topic::VIEW;
            }
            Act::EventRestore(key) => {
                let hidden = self.st.hidden_events.iter().filter(|h| h.key != key).cloned().collect();
                self.save_calendar_visibility(hidden);
            }
            Act::OpenCalendarEventLink(target)=>self.open_calendar_event_link(target,at),
            Act::LocalCalendar(action)=>self.edit_local_calendar(action,at),
            Act::CalendarRefresh=>{
                if !self.run.hands_off && !self.st.calendar_busy && !self.st.cfg.feeds.calendars.is_empty(){
                    self.later(Tick::Calendars,0);
                }
            }
            Act::CalendarRemove(target)=>{
                let mut current=self.st.cfg.feeds.calendars.clone();
                if target.remove_from(&mut current,util::sha256){self.set(move|c|c.feeds.calendars=current);}
            }
            Act::Field(f) => {if f!=Field::WifiPassword{self.set_field(Some(f));}},
            Act::WifiPasswordField(prompt)=>{if self.st.wifi_prompt_current(&prompt){self.set_field(Some(Field::WifiPassword));}},
            Act::Submit(f) => {if f!=Field::WifiPassword{self.submit(f);}},
            Act::WifiPasswordSubmit(prompt)=>{if self.st.wifi_prompt_current(&prompt){self.submit(Field::WifiPassword);}},
            Act::Result(invocation) => {
                // A callback may arrive after file sorting, catalogue refresh,
                // a new query or an intervening selected-card repaint.
                if self.panel() != Some(&What::Start) { return; }
                if let Some((index, action)) = crate::search_identity::resolve(&self.st, &invocation) {
                    if let Act::Session(Session::Hibernate(target))=&action{
                        self.hibernate_from_search(*target,&invocation,index,at);return;
                    }
                    if invocation.is_context() {
                        self.st.selected = index;
                        self.dirty |= topic::SEARCH;
                    }
                    if let Act::Window(handle) = action {
                        if let Some((h, listed, raw)) = invocation.window_target() {
                            if invocation.matches_window_activation(handle, wins::matches_listed_pid(h, listed), wins::pid(util::hwnd(h))) {
                                self.select_searched_window(h, at.monitor, listed, raw);
                            }
                        }
                    } else {
                        let guard = crate::search_identity::MenuGuard::opening(&invocation, &action);
                        self.act(action, at);
                        if let Some(guard) = guard {
                            if self.shown.menu.as_ref().is_some_and(|p| p.what == What::Menu(guard.menu().clone())) {
                                self.search_menu_guard = Some(guard);
                            }
                        }
                    }
                }
            }

            Act::Session(s) => {
                self.close(false);
                self.save();
                match s {
                    Session::Lock => util::session::lock(),
                    Session::Sleep => util::session::sleep(),
                    Session::Hibernate(_) => {}, // handled only by exact menu/search source above
                    Session::SignOut => util::session::sign_out(),
                    Session::Restart => util::session::restart(),
                    Session::ShutDown => util::session::shut_down(),
                }
            }

            Act::ScanWifi=>{
                if self.panel()==Some(&What::Quick(Quick::Wifi)) && self.st.net.wifi==Some(true) && !self.st.net.blocked
                    && self.st.net.wifi_scan!=net::WifiScan::Scanning && self.to.net.send(net::Cmd::Scan).is_ok() {
                    self.st.net.wifi_scan=net::WifiScan::Scanning;
                    self.dirty|=topic::NET;
                }
            }
            Act::Wifi(on) => {
                self.forget_password();
                if self.st.field==Some(Field::WifiPassword){self.set_field(None);}
                self.st.net.wifi_adapter=None;self.st.net.networks.clear();self.st.net.wifi_scan=net::WifiScan::Idle;
                self.st.net.wifi = Some(on);
                let _ = self.to.net.send(net::Cmd::WifiPower(on));
                self.dirty |= topic::NET;
            }
            Act::Bluetooth(on) => {
                if self.st.net.bluetooth!=Some(on){self.retire_battery_edits();}
                self.st.net.bluetooth = Some(on);
                let _ = self.to.net.send(net::Cmd::BluetoothPower(on));
                self.dirty |= topic::NET;
            }
            Act::Connect(ticket,ssid,ask) => {
                if self.st.net.wifi_adapter!=Some(ticket) || self.st.net.wifi!=Some(true) || !self.st.net.networks.iter().any(|w|w.ssid==ssid&&!w.connected) {return;}
                self.forget_password();
                if ask {
                    if self.st.begin_wifi_prompt(ticket,ssid).is_none(){return;}
                    self.st.drafts.insert(Field::WifiPassword,TextBox::default());
                    self.set_field(Some(Field::WifiPassword));self.dirty|=topic::VIEW;
                }else{
                    if self.st.field==Some(Field::WifiPassword){self.set_field(None);}
                    let _=self.to.net.send(net::Cmd::Connect(ticket,ssid,None));
                }
            }
            Act::Disconnect(ticket,ssid) => {
                if self.st.net.wifi_adapter==Some(ticket) && self.st.net.wifi==Some(true)&&self.st.net.networks.iter().any(|w|w.ssid==ssid&&w.connected){let _=self.to.net.send(net::Cmd::Disconnect(ticket,ssid));}
            }
            Act::MuteMic => {
                let _ = self.to.audio.send(audio::Cmd::ToggleMic);
            }
            Act::SoundControl(edit) => self.sound_control(edit,at),
            Act::DiskActivitySelect(edit)=>self.edit_disk_activity(edit,at),
            Act::ApplyBrightnessGroup(apply)=>self.apply_brightness_group(apply,at),
            Act::GpuSelect(edit)=>self.select_gpu(edit,at),
            Act::ShowAppAudioRouting(on) => {
                if self.st.cfg.general.show_app_audio_routing != on {
                    self.set(|c|c.general.show_app_audio_routing=on);
                }
            }
            Act::Mute => {
                self.st.sound.muted ^= true;
                let _ = self.to.audio.send(audio::Cmd::ToggleMute);
                self.dirty |= topic::SOUND;
            }
            Act::MuteApp(exe, on) => {
                for s in self.st.sound.sessions.iter_mut().filter(|s| s.exe == exe) {
                    s.muted = on;
                }
                let _ = self.to.audio.send(audio::Cmd::SessionMute(exe, on));
                self.dirty |= topic::SOUND;
            }
            Act::Mode(m) => {
                if self.st.mode.is_none() || !self.begin_power_action(){return;}
                power::set_mode(m);
                self.st.mode = power::mode();
                self.dirty |= topic::POWER;
            }
            Act::Plan(id) => {
                if !self.st.plans.iter().any(|p|p.id==id) || !self.begin_power_action(){return;}
                power::set_plan(id);
                self.st.plans = power::plans();
                self.st.mode = power::mode();
                self.dirty |= topic::POWER;
            }

            Act::Tray(i) => {
                if self.run.hands_off { return; }
                let click_key = self.tray_click_key(i, at);
                if !self.tray_dispatch_allowed(i,at,click_key.as_ref()) {
                    self.say(tr("That did not work"),tr("Could not verify this tray icon. Open the app directly."));return;
                }
                let again = self.tray_click.take().is_some_and(|(k, t)| click_key.as_ref() == Some(&k) && t.elapsed() < tray::double_click_time());
                let toggle=click_key.as_ref().and_then(|key|self.tray_toggle_intent(key,at));
                let repeated=toggle.as_ref().is_some_and(|t|t.repeated());
                let began=Instant::now();
                let click=crate::app::tray_popup::native_repeat_click(again,repeated);
                let sent=self.tray_icon(i,at,click,click_key.as_ref(),repeated);
                // A proved repeat is its own native left/toggle gesture;
                // do not make a subsequent third click part of a double.
                if sent==TrayDispatch::Queued&&!again&&!repeated{
                    self.tray_click=click_key.map(|key|(key,began));
                    self.later(Tick::TrayClick,tray::double_click_time().as_millis()as u64);
                }
                if matches!(sent,TrayDispatch::Queued|TrayDispatch::ToggleDenied)&&self.panel()==Some(&What::Quick(Quick::Tray)){
                    self.close(false);
                }
                // Only this intentional close is exempt: form the new
                // deferred operation after it, not before.
                // Denied first-open fallback tracks its own exact focus
                // completion (possibly already synchronous), never polls an
                // arbitrary same-process foreground window.
                if sent!=TrayDispatch::Fallback{self.finish_tray_toggle(toggle,sent!=TrayDispatch::Failed);}
            }
            Act::TrayMenu(i) => { self.clear_tray_toggle();self.tray_icon(i, at, tray::Click::Right, None,false); }
            Act::OpenRecycleBin=>{}, // exclusively dispatched through its exact source above
            Act::ShowDesktop=>self.show_desktop(wins::foreground()),
            Act::Discord(v,ears)=>{
                let b=&self.st.cfg.bar;
                if !self.run.trial && !self.run.hands_off && b.discord_enabled && (if ears{b.discord_ears}else{b.discord_mic})
                    && self.discord_fresh() && self.display_focus_current() && self.st.discord==Some(v) && v.value(ears).is_some()
                    && v.instance.is_some_and(|p|p.live()){
                    if crate::discord::probe(&self.link,Some((v,ears)),b.discord_mode==2){self.after(Tick::Discord,260);}
                    else {self.say(tr("Try again"),"Discord");}
                }
            }
            Act::SwitchLayout=>{util::cycle_layout();self.after(Tick::KeyboardLayout,60);}
            Act::ClearSettingsSearch => {
                self.st.settings_file.retire_view();
                self.st.drafts.insert(Field::SettingsSearch, TextBox::default());
                self.st.settings_choice = None;
                self.settings_y = Some(0.);
                self.set_field(Some(Field::SettingsSearch));
                self.dirty |= topic::VIEW;
            }
            Act::PortableSettings(command)=>self.portable_settings_action(command,at),
            act @ (Act::CopyPalette|Act::CopyTheme|Act::ApplyPalette(_)|Act::UndoPalette(_)) => {
                if !self.theme_share_visible(&act, at) { return; }
                use smooth_core::palette_code::ThemeShare;
                match act {
                    Act::CopyPalette|Act::CopyTheme => {
                        let full=matches!(act,Act::CopyTheme);
                        let code=ThemeShare::capture(&self.st.cfg,full).encode();
                        let ok=self.copy(&code);
                        self.say(if full {
                            if ok {tr("Theme code copied")} else {tr("Could not copy theme code")}
                        } else {
                            if ok {tr("Palette copied")} else {tr("Could not copy palette")}
                        },"");
                    }
                    Act::ApplyPalette(plan) => {
                        self.set_field(None);
                        // Committing a previously focused colour/font field
                        // can change the appearance after the first proof.
                        if !crate::views::settings::theme_share_action_current(&self.st,&Act::ApplyPalette(plan.clone())){return;}
                        let rev=self.st.theme_share_revisions.get(plan.full());
                        let mut applied=false;
                        self.set(|c|applied=plan.apply(c,rev));
                        if applied {
                            self.st.clear_colour_edits();
                            self.st.previous_palette=plan.inverse(&self.st.cfg,self.st.theme_share_revisions.get(plan.full()));
                        }
                        self.st.drafts.remove(&Field::Background);
                        self.st.drafts.remove(&Field::PaletteCode);
                        self.dirty|=topic::VIEW;
                    }
                    Act::UndoPalette(undo) => {
                        self.set_field(None);
                        if !crate::views::settings::theme_share_action_current(&self.st,&Act::UndoPalette(undo.clone())){return;}
                        let rev=self.st.theme_share_revisions.get(undo.full());
                        let mut applied=false;
                        self.set(|c|applied=undo.apply(c,rev));
                        if applied { self.st.clear_colour_edits(); }
                        self.st.previous_palette=None;
                        self.st.drafts.remove(&Field::Background);
                        self.dirty|=topic::VIEW;
                    }
                    _=>unreachable!(),
                }
            }
            Act::DiagnosticsReset => {
                self.st.diagnostics.clear_counts();
                self.dirty |= topic::VIEW;
            }
            Act::DiagnosticsRefresh => self.dirty |= topic::VIEW,
            Act::ChooseProject => {
                if self.run.hands_off || self.st.choosing_project { return; }
                self.st.choosing_project = true;
                self.dirty |= topic::VIEW;
                let owner = self.screen(at.monitor).map_or(0, |s| s.input);
                crate::projects::choose(&self.link, owner);
            }
            Act::OpenProject(path, target) => {
                if !self.run.hands_off && self.st.cfg.search.project_folders.contains(&path) {
                    self.expect();
                    self.close(false);
                    crate::projects::launch(&self.link, path, target);
                }
            }
            Act::ApplyWorkspace(name) => {
                if self.st.cfg.workspaces.contains_key(&name) {
                    self.st.dismiss_current_workspace_suggestion();self.st.retire_theme_share();
                    self.st.retire_panel_merge();
                    // A Settings invocation keeps the sheet open, as before;
                    // a Start/search result closes it.
                    if !matches!(self.panel(),Some(What::Settings(_))) { self.close(true); }
                    self.st.clear_colour_edits();
                    self.set(|c| c.switch_workspace(&name));
                    self.dirty |= topic::EDIT;
                }
            }
            Act::UndoWorkspace => {
                if self.st.cfg.previous_workspace.is_some(){
                    self.st.dismiss_current_workspace_suggestion();self.st.retire_theme_share();
                    self.st.retire_panel_merge();
                    self.st.clear_colour_edits();
                    self.set(smooth_core::config::Config::undo_workspace);
                    self.dirty |= topic::EDIT;
                }
            }
            Act::SaveWorkspace => self.save_workspace(),
            Act::WorkspaceSuggestion(action)=>self.edit_workspace_suggestion(action,at),
            Act::SaveTheme=>self.save_theme(),
            Act::AdvancedLook=>{self.st.advanced_look^=true;self.dirty|=topic::VIEW;}
            Act::TrayPin(key) => {
                let keys = self.st.tray_keys.clone();
                if keys.index(&key).is_some() && keys.group_of(&self.st.cfg.bar, &key).is_none() {
                    self.set(|c| {
                        keys.migrate_one(&mut c.bar, &key);
                        c.bar.place_tray_icon(key, None, None);
                    });
                }
            }
            Act::TrayUnpin(id, key) => {
                let keys = self.st.tray_keys.clone();
                if keys.group_of(&self.st.cfg.bar, &key) == Some(id) {
                    self.set(|c| {
                        keys.migrate_one(&mut c.bar, &key);
                        c.bar.remove_tray_icon(id, &key);
                    });
                }
            }
            act @ (Act::PanelMergeSelect(_)|Act::PanelMergeBack(_)|Act::PanelMerge(_)|Act::PanelMergeUndo(_))=>self.edit_panel_merge(act,at),
            Act::TraySplit(id) => self.set(|c| c.bar.split_tray_group(id)),
            Act::TrayRemove(id) => self.set(|c| c.bar.remove_tray_group(id)),


            Act::SystemTool(tool)=>{
                self.expect();self.close(false);
                util::thread("system tool",move||{smooth_platform::system_tools::open(tool);});
            }
            Act::MetricTaskManager(_) => {
                self.expect(); self.close(false);
                util::thread("metric task manager", move || {
                    smooth_platform::system_tools::open(smooth_platform::system_tools::Tool::Tasks);
                });
            }
            Act::Wallpaper(p) => util::thread("set wallpaper", move || {
                wallpaper::set(&p);
            }),
            Act::ScreenDay(d) => {
                self.st.screen_day = d.clamp(-59, 0);
                self.dirty |= topic::VIEW | topic::SCREEN;
            }
            Act::OpenStartFolder(folder) => {
                if !self.local_anchor_inputs_current() || self.soft || at.slot!=Slot::Pop || self.shown.menu.is_some()
                    || !crate::views::start::folder_links_visible(&self.st)
                    || !self.shown.panel.as_ref().is_some_and(|p|p.what==What::Start&&p.monitor==at.monitor)
                    || !self.screen(at.monitor).is_some_and(|s|s.profile_inputs_ready()&&s.side!=crate::overlay::Side::Gone
                        &&s.surface(at.slot).is_some_and(|surface|surface.what==What::Start
                            &&surface.page.order().into_iter().any(|place|{
                                let (Some(spot),Some(r))=(surface.page.spot(place),surface.page.place(place))else{return false;};
                                matches!(&spot.act,Act::OpenStartFolder(current) if *current==folder)
                                    &&(!matches!(place,crate::surface::Place::Body(_))||surface.page.in_view(r))
                                    &&r.w>0.0&&r.h>0.0&&r.offset(surface.rect.x,surface.rect.y)==at.from
                            }))) {return;}
                self.expect();self.close(false);
                util::thread("open Start folder", move || {
                    if let Some(path)=folder.path(){util::open(&path);}
                });
            }
            Act::Url(u) => {
if !matches!(self.panel(),Some(What::Settings(_))){self.expect();self.close(false);}
                let shot = u.starts_with("ms-screenclip:");
                util::thread("open", move || {
                    if shot {
                        // Our own panel should not be in the picture.
                        std::thread::sleep(Duration::from_millis(350));
                    }
                    util::open(&u);
                });
            }
            Act::Reveal(p) => {
                self.expect();
                self.close(false);
                util::thread("open", move || util::reveal(&p));
            }
            Act::Copy(t) => {
                if self.copy(&t) {
                    self.close(true);
                    self.say(tr("Copied"), &t);
                }
            }
            Act::CopySetting(t) => {
                if self.copy(&t) {
                    self.say(tr("Copied"), &t);
                }
            }
            Act::Town(choice) => {
                if at.slot == Slot::Sheet && self.shown.panel.as_ref().is_some_and(|p| p.monitor == at.monitor)
                    && self.screen(at.monitor).and_then(|screen| screen.surface(Slot::Sheet)).is_some_and(|s| Some(&s.what) == self.panel()) {
                    self.choose_town(choice);
                }
            }
            Act::Set(f) => self.set(|c| f(c)),
            Act::DisplayProfile(edit) => self.edit_display_profile(edit,at),
            act @ (Act::StatusSelect(..)|Act::StatusMove(..))=>self.edit_status_order(act,at),
            Act::BatteryPin(edit) => self.edit_battery_pin(edit,at),
            Act::Autostart(on) => {
                if let Err(e) = crate::install::set_autostart(on) {
                    self.say(tr("That did not work"), &e.message());
                }
                self.st.autostart = crate::install::autostart();
                self.dirty |= topic::VIEW;
            }
            Act::ClaudeSetup => {
                if !self.claude_setup_allowed() { return; }
                match crate::install::claude_setup() {
                    Ok(()) => self.say("Claude Code", tr("Connected. The limits appear after its next answer.")),
                    Err(e) => self.say(tr("That did not work"), &e),
                }
                self.st.claude_ready = crate::install::claude_ready();
                self.dirty |= topic::VIEW | topic::LIMITS;
            }
            Act::Book(action)=>self.book_action(action),
            Act::RemoveReminder(at,title)=>{
                self.st.reminders.retain(|(t,s)|*t!=at||s!=&title);
                self.dirty|=topic::NOTES;
            }
            Act::RefreshTray=>{if !self.run.trial && !self.run.hands_off && self.st.cfg.general.replace_taskbar{smooth_platform::tray::refresh();}},
            Act::RestoreApps(yes,revision)=>self.answer_session(yes,revision,at),
            Act::ReleaseTour(show)=>{
                if !self.st.toast.as_ref().is_some_and(|t|t.to==To::Tour && t.until>std::time::Instant::now()){return;}
                self.st.toast=None;
                self.dirty|=topic::NOTES;
                self.st.tour=show;
                if show {self.open(What::Settings(Page::About),Some(at.monitor),None);}
                else {self.set(|c|c.general.update_tips=false);}
            }
            Act::SwitchDev => {
                if !self.run.trial && !self.run.hands_off && !self.st.update.busy() && crate::install::activate_dev().is_err(){
                    self.say(tr("That did not work"),"Smooth-zfr Dev");
                }
            }
            Act::LookForUpdate => self.look_for_update(),
            Act::LookForRollback if at.slot == Slot::Sheet => self.look_for_rollback(at.monitor),
            Act::ConfirmRollback(ticket) if at.slot == Slot::Sheet => self.confirm_rollback(ticket, at.monitor),
            Act::CancelRollback(ticket) if at.slot == Slot::Sheet => self.cancel_rollback(ticket, at.monitor),
            Act::LookForRollback | Act::ConfirmRollback(_) | Act::CancelRollback(_) => {}
            Act::Update => self.install_update(self.run.trial),
            Act::ColorPicker => {
                self.close(false);
                crate::pick::colour(&self.link);
            }
            Act::Quit => self.quit(),
            Act::RestartExplorer => util::thread("explorer", || {
                let mut pids: Vec<u32> = taskbar::explorer_bars().into_iter().map(wins::pid).collect();
                pids.dedup();
                for p in pids {
                    wins::end(p);
                }
                // Windows usually starts it again by itself.
                std::thread::sleep(Duration::from_secs(3));
                if taskbar::explorer_bars().is_empty() {
                    util::run("explorer.exe", "", false);
                }
            }),
        }
    }

    /// Reprove the actual visible originating widget/menu, not just a
    /// cached matching voice state and HWND. An explicit task menu remains
    /// available independently of the resting widget's hide/group setting.
    fn discord_rendered_source(&self,v:crate::discord::Voice,ears:bool,at:At)->bool{
        use smooth_core::config::Island;
        let bar=&self.st.cfg.bar;
        if !self.discord_fresh()||!self.local_anchor_inputs_current()||!bar.discord_enabled
            ||!(if ears{bar.discord_ears}else{bar.discord_mic})||self.st.discord!=Some(v)||v.value(ears).is_none()
            ||!v.instance.is_some_and(|p|p.live()){return false;}
        let Some(screen)=self.screen(at.monitor).filter(|s|s.profile_inputs_ready()&&s.side!=crate::overlay::Side::Gone
            &&!s.touch_workspace_blocked()&&s.input!=s.show&&crate::hibernate::native_visible(s.input)&&crate::hibernate::native_visible(s.show)
            &&!crate::win::hibernate_invalidation_pending(s.input,s.show,|_,_|true))else{return false;};
        let Some(surface)=screen.surface(at.slot)else{return false;};
        let hidden=bar.hidden_controls.iter().any(|k|k=="control:voice");
        let source=match at.slot{
            Slot::Menu=>self.shown.menu.as_ref().is_some_and(|p|p.monitor==at.monitor&&p.what==surface.what
                &&matches!(&p.what,What::Menu(Menu::DiscordVoice(id,proof)) if v.instance==Some(*proof)
                    &&self.st.discord_on_task(id,at.monitor).is_some_and(|voice|voice.instance==Some(*proof)))),
            Slot::Bar(i)=>{
                if self.shown.menu.is_some()||surface.what!=What::Island(i)||!screen.side.shows(i)||!self.st.bar_shows(at.monitor,i){return false;}
                match i{
                    Island::Status=>bar.discord_mode==0&&!hidden&&!self.st.time_only(at.monitor)
                        &&!bar.tray_groups.iter().any(|g|g.icons.iter().any(|k|k=="control:voice")),
                    Island::TrayGroup(id)=>bar.discord_mode==0&&!hidden
                        &&bar.tray_group(id).is_some_and(|g|g.icons.iter().any(|k|k=="control:voice")),
                    Island::Apps=>(match bar.discord_mode{1=>self.st.discord_hover==Some(at.monitor),2=>v.call,_=>false})
                        &&self.st.tasks_on(at.monitor).iter().filter(|task|self.st.discord_on_task(&task.id,at.monitor).is_some_and(|voice|voice.instance==v.instance)).count()==1,
                    _=>false,
                }
            }
            _=>false,
        };
        if !source{return false;}
        let rows=surface.page.order().into_iter().filter(|place|screen.spot(at.slot,*place).is_some_and(|(spot,r)|
            r==at.from&&matches!(&spot.act,Act::Discord(current,e) if *current==v&&*e==ears)
            &&surface.page.whole_row_visible(*place,surface.rect)&&screen.hit(&self.st,r.cx(),r.cy())==Some((at.slot,Some(*place))))).count();
        rows==1&&!crate::win::hibernate_invalidation_pending(screen.input,screen.show,|_,_|true)&&self.display_focus_current()
    }

    fn focus_app(&mut self, id: String, monitor: isize) {
        if id.is_empty() || self.run.hands_off || !self.st.catalog_id_unambiguous(&id) {
            return;
        }
        if let Some(h) = self.st.focus_app_window(&id).filter(|h| wins::exists(*h)) {
            if self.st.known_browser_profile(&id) {
                if let Some(pid) = self.st.wins.iter().find(|w| w.hwnd == h).map(|w| w.pid) {
                    self.select_profile_window(&id, h, monitor, pid);
                }
            } else { self.select_window(h, monitor); }
        } else {
            self.launch_requested(id, false, monitor);
        }
    }

    fn live_preview_pid(&self, id: &str, h: isize, monitor: isize) -> Option<u32> {
        let w = self.st.windows_on(id, monitor).into_iter().find(|w| w.hwnd == h)?;
        (wins::matches_listed_pid(h, w.pid)
            && (!self.st.own_only(monitor) || wins::on_monitor(h, monitor))
            && (!self.st.known_browser_profile(id) || self.st.browser_window_live(id, w))).then_some(w.pid)
    }
    /// A click on an app: start it, bring it forward, put it away, or go to its next window.
    fn app(&mut self, id: &str, monitor: isize) {
        if self.run.hands_off || !self.st.catalog_id_unambiguous(id) { return; }
        self.cancel_switch_for_action();
        let Some(task) = self.st.tasks_on(monitor).into_iter().find(|t| t.id == id) else { return };
        let w: Vec<_> = task.windows.iter().copied().filter(|h| self.live_preview_pid(id, *h, monitor).is_some()).collect();
        if w.is_empty() && !task.windows.is_empty() { return; }
        let current = wins::root_owner(wins::foreground());
        let external = if self.screens.iter().any(|s| s.input == current) { wins::root_owner(self.before()) } else { current };
        let front = w.iter().position(|h| *h == external);
        let away = front.is_some_and(|i| self.st.wins.iter().any(|x| x.hwnd == w[i] && x.minimized));
        let Some(first) = w.first().copied() else {
            return self.launch_requested(id.to_string(), false, monitor);
        };
        match front.filter(|_| !away) {
            Some(i) if w.len() == 1 => {
                self.accept_click_activation();
                self.close(false);
                self.poke(id, Poke::Dip);
                wins::minimize(w[i]);
            }
            Some(_) => {
                self.poke(id, Poke::Hop(STEP));
                // The one at the very back comes next, so clicking again goes through all of them.
                let h = *w.last().unwrap();
                if let Some(pid) = self.live_preview_pid(id, h, monitor) { self.select_task_window(id, h, monitor, pid); }
            }
            None => {
                self.poke(id, Poke::Hop(STEP));
                if let Some(pid) = self.live_preview_pid(id, first, monitor) { self.select_task_window(id, first, monitor, pid); }
            }
        }
    }
    fn timer(&mut self, secs: i64, focus: bool) {
        let secs = secs.max(1);
        self.start_timer(Timer { total: secs, ends: Instant::now() + Duration::from_secs(secs as u64), paused: None, focus });
    }
    fn timer_extend(&mut self,target:TimerExtension,at:At){
        if !self.local_anchor_inputs_current()||self.shown.menu.is_some()
            ||!self.shown.panel.as_ref().is_some_and(|p|p.what==What::Home&&p.monitor==at.monitor)
        {return;}
        let Some(surface)=self.screen(at.monitor).filter(|s|s.profile_inputs_ready())
            .and_then(|s|s.surface(at.slot)).filter(|surface|surface.what==What::Home)else{return;};
        if !surface.page.order().into_iter().any(|place|{
            let (Some(spot),Some(r))=(surface.page.spot(place),surface.page.place(place))else{return false;};
            matches!(&spot.act,Act::TimerExtend(receipt) if *receipt==target)
                &&(!matches!(place,crate::surface::Place::Body(_))||surface.page.in_view(r))
                &&r.offset(surface.rect.x,surface.rect.y)==at.from
        }){return;}
        let revision=self.st.timer_revision;
        if self.st.timer.as_mut().is_some_and(|t|t.extend(revision,target,Instant::now())){
            self.st.retire_timer_actions();
            self.cancel(Tick::Second);
            self.dirty|=topic::TIMER;
        }
    }
    fn start_timer(&mut self, timer: Timer) {
        self.st.retire_timer_actions();
        self.st.timer = Some(timer);
        self.sync_volume_feedback();
        self.cancel(Tick::Second);
        self.dirty |= topic::TIMER;
        if self.panel() == Some(&What::Start) {
            self.close(true);
        }
    }
    fn dismiss(&mut self, key: notify::NoteKey, lease: Option<u64>) {
        if let Some(lease) = lease {
            if self.run.hands_off || self.run.trial || self.st.notes_lease != Some(lease) || !self.notification_demand() { return; }
            let Some(worker) = &self.to.notes else { return };
            let visible: Vec<_> = self.st.notes.iter().map(notify::Note::key).collect();
            let marked = self.to.note_dismissals.lock().unwrap().add_visible(std::slice::from_ref(&key), &visible);
            if !marked.is_empty() {
                let _ = worker.send(notify::Cmd::Remove(key.clone(), lease));
                self.st.notes.retain(|n| n.key() != key);
            }
        }
        if self.st.toast.as_ref().is_some_and(|t| !matches!(t.to,To::Calendar(_)) && t.native_lease == lease && t.note.key() == key) { self.st.toast = None; }
        self.dirty |= topic::NOTES;
    }
    fn tray_icon(&mut self,i:usize,at:At,c:tray::Click,expected:Option<&crate::app::tray_popup::ClickKey>,repeated:bool)->TrayDispatch {
        use TrayDispatch::*;
        if self.run.hands_off{return Failed;}
        // Keyboard users can have their pointer on an entirely different monitor.
        let Some(key)=self.tray_click_key(i,at)else{
            self.say(tr("That did not work"),tr("Could not verify this tray icon. Open the app directly."));return Failed;
        };
        if expected.is_some_and(|old|old!=&key)||!self.tray_dispatch_allowed(i,at,Some(&key)) ||
            c==tray::Click::Right&&key.headset_target().is_some(){return Failed;}
        let (Some(t),Some(screen))=(key.current_icon(&self.st).cloned(),self.screen(at.monitor))else{return Failed;};
        let Some(owner)=tray::popup_owner(&t)else{return Failed;};
        let x=screen.m.x+(at.x*screen.scale).round() as i32;
        let y=screen.m.y+(at.y*screen.scale).round() as i32;
        let input=screen.input;
        let px=|v:f32|screen.m.x+(v*screen.scale).round() as i32;
        let py=|v:f32|screen.m.y+(v*screen.scale).round() as i32;
        let bounds=[px(at.from.x),py(at.from.y),px(at.from.right()),py(at.from.bottom())];
        let proof=if matches!(c,tray::Click::Left|tray::Click::Double){self.prepare_bar_popup(i,at)}else{
            self.clear_bar_popup();
            if c==tray::Click::Right {self.begin_tray_menu(i,at.monitor,input);}
            None
        };
        let callback_front=wins::foreground();
        let stamp=self.tray_release_stamp(&key,at,c).filter(|_|wins::foreground()==callback_front);
        let result=tray::click(&t,c,x,y,bounds,Some(&owner),key.headset_target());
        self.observe_bar_popup(proof,result.queued());
        if result.queued(){
            if !at.keyboard&&result.foreground_granted(){self.begin_tray_handoff(&key,owner,stamp);}
            return Queued;
        }
        // A partial/denied packet is never retried. The distinct, explicit
        // left-action fallback can only use an already-proven visible owner
        // window and never forwards arbitrary messages across integrity.
        if c==tray::Click::Right{self.clear_tray_menu();}
        if result.denied_without_delivery(){
            // The confirmed second click is a minimize intent. Do not
            // launch the original denied-open focus fallback and race it.
            if crate::app::tray_popup::repeated_denied_action(repeated,c,true){return ToggleDenied;}
            if self.tray_denied_fallback(i,at,c,result.delivery,&key,&owner,stamp,callback_front){return Fallback;}
            self.say(tr("That did not work"),tr("Windows blocked this tray action. Open the app directly."));
        }else if matches!(result.delivery,tray::Delivery::Partial{..}|tray::Delivery::Failed){
            self.say(tr("That did not work"),tr("The tray app did not accept the complete click."));
        }else if matches!(result.delivery,tray::Delivery::Stale|tray::Delivery::Invalid){
            self.say(tr("That did not work"),tr("Could not verify this tray icon. Open the app directly."));
        }
        Failed
    }
    pub fn copy(&self, t: &str) -> bool {
        // Automatic checks leave the user's clipboard alone.
        if self.run.hands_off {
            return true;
        }
        clipboard::write(self.link_host(), &clipboard::Clip::Text(t.into()))
    }
    fn todos_changed(&mut self) {
        self.unsaved.todos = true;
        self.after(Tick::Save, 500);
        self.dirty |= topic::LISTS;
    }
    fn save_calendar_visibility(&mut self, hidden: Vec<smooth_core::ics::HiddenEvent>) {
        if smooth_core::store::save(&crate::app::file("hidden-calendar-events.json"), &hidden).is_ok() {
            if self.st.hidden_events!=hidden {self.st.retire_agenda_edits();}
            self.st.hidden_events = hidden;
            self.calendar_inventory_changed();
            self.dirty |= topic::AGENDA | topic::VIEW;
        } else {
            self.say(tr("That did not work"), tr("Smooth could not save calendar visibility."));
        }
    }
    pub(crate) fn events_changed(&mut self) {
        self.st.retire_agenda_edits();
        self.calendar_inventory_changed();
        self.unsaved.own = true;
        self.after(Tick::Save, 500);
        self.dirty |= topic::AGENDA;
    }

    fn show_folder(&mut self, name: Option<String>) {
        crate::search_identity::advance(&mut self.st);
        self.st.naming = None;
        self.st.browsing = false;
        self.st.rank = Rank::Relevant;
        self.st.folder = name;
        self.st.drafts.insert(Field::Search, TextBox::default());
        self.focus = None;
        self.set_field(Some(Field::Search));
        self.dirty |= topic::VIEW | topic::SEARCH;
    }
    pub fn drop_pin(&mut self, id: String, target: Act, edge: Option<bool>) {
        if !self.st.local_start_folders() || unresolved_window(&id) || matches!(&target, Act::Launch(other) if unresolved_window(other)) { return; }
        if self.st.uses_native_start() {
            // The exported app order is read-only. Drag to a folder or the centre of
            // another app to edit local folder membership, never fake a native reorder.
            match target {
                Act::Folder(name) => self.move_pin(id, name),
                Act::Launch(other) if id != other && self.st.folder.is_none() && edge.is_none() => {
                    let id_aliases = self.st.start_aliases(&id);
                    let other_aliases = self.st.start_aliases(&other);
                    let aliases: Vec<_> = id_aliases.iter().chain(&other_aliases).cloned().collect();
                    let fallback = self.st.cfg.bar.start_pins.clone().unwrap_or_else(|| crate::views::start::pinned(&self.st));
                    self.set(|c| {
                        let mut pins = fallback;
                        smooth_core::pins::coalesce_local_alias(&mut pins, &other, &other_aliases);
                        smooth_core::pins::coalesce_local_alias(&mut pins, &id, &id_aliases);
                        for ids in c.bar.folders.values_mut() { ids.retain(|p| !aliases.iter().any(|a| a.eq_ignore_ascii_case(p))); }
                        let name = (1..).map(|n| tr("Folder {}").replace("{}", &n.to_string())).find(|s| !c.bar.folders.contains_key(s)).unwrap();
                        c.bar.folders.insert(name, vec![other, id]);
                        c.bar.start_pins = Some(pins);
                    });
                    self.persist_pin_settings();self.show_folder(None);
                }
                _ => {}
            }
            return;
        }
        match target {
            Act::Folder(name) => self.move_pin(id, name),
            Act::Launch(other) if id != other => {
                let mut pins = crate::views::start::pinned(&self.st);
                let inside = self.st.folder.clone();
                self.set(|c| {
                    if edge.is_some() || inside.is_some() {
                        let list = inside.as_ref().and_then(|n| c.bar.folders.get_mut(n)).unwrap_or(&mut pins);
                        list.retain(|v| v != &id);
                        let i = list.iter().position(|v| v == &other).unwrap_or_default();
                        list.insert((i + usize::from(edge.unwrap_or(false))).min(list.len()), id);
                    } else {
                        let name = (1..).map(|n| tr("Folder {}").replace("{}", &n.to_string())).find(|s| !c.bar.folders.contains_key(s)).unwrap();
                        c.bar.folders.insert(name, vec![other, id]);
                    }
                    c.bar.start_pins = Some(pins);
                });
                self.persist_pin_settings();self.show_folder(inside);
            }
            _ => {}
        }
    }
    fn move_pin(&mut self, id: String, name: Option<String>) {
        if !self.st.local_start_folders() || unresolved_window(&id) { return; }
        let visible = crate::views::start::pinned(&self.st);
        if self.st.cfg.bar.native_start_pins && !visible.iter().any(|p| p.eq_ignore_ascii_case(&id)) { return; }
        let aliases = self.st.start_aliases(&id);
        let mut pins = if self.st.uses_native_start() { self.st.cfg.bar.start_pins.clone().unwrap_or(visible) } else { visible };
        smooth_core::pins::coalesce_local_alias(&mut pins, &id, &aliases);
        self.set(|c| {
            c.bar.start_pins = Some(pins);
            for v in c.bar.folders.values_mut() {
                v.retain(|x| !aliases.iter().any(|a| a.eq_ignore_ascii_case(x)));
            }
            if let Some(n) = name {
                c.bar.folders.entry(n).or_default().push(id);
            }
        });
        self.persist_pin_settings();self.show_folder(None);
    }
    fn choose_town(&mut self, choice: smooth_core::feeds::TownChoice) {
        if !self.local_anchor_inputs_current() || self.shown.menu.is_some()
            || !matches!(self.panel(), Some(What::Settings(_))) || self.st.cfg.weather.town.is_some() {
            return;
        }
        let Some(town) = self.st.towns.choice(self.st.draft(Field::Town), choice).cloned() else { return; };
        self.st.drafts.insert(Field::Town, TextBox::default());
        self.set_field(None);
        self.set(|c| c.weather.town = Some(town));
    }

    /// Enter in a field, or the button next to it.
    pub fn submit(&mut self, f: Field) {
        if f==Field::WifiPassword {
            // Move the owned password, never create a generic trimmed clone.
            // The adapter lease is the one on which the password was asked.
            let password=self.st.drafts.remove(&f).map(|t|t.text);
            let request=self.st.wifi_ask.take().filter(|prompt|prompt.matches(&self.st.net));
            match (request,password){
                (Some(prompt),Some(password))=>{
                    if let Err(std::sync::mpsc::SendError(net::Cmd::Connect(_,_,password)))=self.to.net.send(net::Cmd::Connect(prompt.adapter,prompt.ssid,Some(password))){net::discard_wifi_password(password);}
                }
                (_,password)=>net::discard_wifi_password(password),
            }
            self.set_field(None);self.dirty|=topic::VIEW|topic::EDIT;
            return;
        }
        let text = self.st.draft(f).trim().to_string();
        let clear = |a: &mut App| {
            a.st.drafts.insert(f, TextBox::default());
            a.dirty |= topic::EDIT;
        };
        match f {
            Field::CustomShortcut(action)=>{
                if self.st.field!=Some(f)||!self.custom_shortcut_field_current(f){return;}
                use smooth_core::custom_shortcuts::BindError;
                let mut next=self.st.cfg.general.shortcuts.clone();
                match next.set(action,&text){
                    Ok(())=>{
                        self.set(|c|c.general.shortcuts=next);
                        self.set_field(None);
                        self.dirty|=topic::VIEW|topic::EDIT;
                    },
                    Err(BindError::Invalid)=>self.say(tr("Invalid extra shortcut"),tr("Use Ctrl+Shift with a letter, digit or F1–F12.")),
                    Err(BindError::Duplicate)=>self.say(tr("Shortcut already assigned"),tr("Choose a different combination.")),
                }
            },
            Field::TimerPresetMinutes=>{
                if self.st.field!=Some(f)||!self.settings_policy_field_current(f){return;}
                let Some(minutes)=smooth_core::timer_presets::parse(&text)else{
                    if !text.is_empty(){self.say(tr("Invalid timer preset"),tr("Enter a whole number from 1 to 1440 minutes."));}return;
                };
                let mut next=self.st.cfg.home.timer_presets.clone();
                if !smooth_core::timer_presets::add(&mut next,minutes){
                    self.say(tr("Could not add timer preset"),tr("Use a unique duration and at most 16 presets."));return;
                }
                self.set(|c|c.home.timer_presets=next);clear(self);self.set_field(None);
            },
            Field::CalendarLead=>{
                if self.st.field!=Some(f)||!self.settings_policy_field_current(f)||!self.st.cfg.alerts.calendar_reminders.enabled{return;}
                let Some(minutes)=smooth_core::calendar_reminders::parse_lead(&text) else {
                    if !text.is_empty() {self.say(tr("Invalid reminder time"),tr("Enter a whole number from 1 to 10080 minutes."));}
                    return;
                };
                let mut next=self.st.cfg.alerts.calendar_reminders.clone();
                if !next.set(minutes,true) {
                    self.say(tr("Too many reminders"),tr("Remove an interval before adding another."));
                    return;
                }
                self.set(|c|c.alerts.calendar_reminders=next);
                clear(self);
                self.set_field(None);
            }
            Field::PaletteCode => self.set_field(None),
            Field::WorkspaceName => self.save_workspace(),
            Field::ThemeName=>self.save_theme(),
            Field::SettingsSearch => self.set_field(None),
            Field::FolderName => {
                let Some((key, rename)) = self.st.naming.clone() else { return };
                if text.is_empty() || text.chars().count() > 48 || self.st.cfg.bar.folders.contains_key(&text) && (!rename || key != text) {
                    self.say(tr("Choose a unique folder name"), tr("1–48 characters"));
                    return;
                }
                if rename {
                    self.set(|c| {
                        if let Some(v) = c.bar.folders.remove(&key) {
                            c.bar.folders.insert(text.clone(), v);
                        }
                    });
                    self.persist_pin_settings();self.show_folder(Some(text));
                } else {
                    self.move_pin(key, Some(text));
                }
            }
            Field::NoteTitle|Field::NoteBody|Field::NotePrompt|Field::NoteSearch=>self.book_enter(f),
            Field::MusicFilter => {
                if !text.is_empty() {
                    self.act(Act::Url(format!("spotify:search:{}", smooth_core::search::encode(&text))), self.keyboard());
                }
            }
            Field::Search | Field::Filter | Field::Clips => {}
            Field::Todo | Field::Agenda => {
                let today = self.st.today();
                let Some(e) = quickadd::parse(&text, today) else { return };
                // On another day's page a day has to be named only to mean a different one.
                let day=e.day_or(if f==Field::Agenda {self.st.day}else{today});
                match (f, e.minutes) {
                    (Field::Todo, None) => {
                        self.st.todos.push(Todo { text: e.title, done: false, day });
                        self.todos_changed();
                    }
                    (_, m) => {
                        self.st.own.push(OwnEvent::on_day(e.title,day,m));
                        self.events_changed();
                        if f == Field::Todo {
                            self.st.day = day;
                            self.st.agenda_page = 0;
                        }
                    }
                }
                clear(self);
            }
            Field::Timer => {
                if let Some(s) = quickadd::duration(&text) {
                    clear(self);
                    self.set_field(None);
                    self.timer(s, false);
                }
            }
            Field::WifiPassword => {}, // handled above, without duplicating a secret

            Field::Town => {
                if self.st.field != Some(f) || !self.front().is_some_and(|(n,slot)| {
                    slot == Slot::Sheet && self.screens[n].surface(slot).is_some_and(|s|
                        Some(&s.what) == self.panel() && s.page.edit(f).is_some())
                }) { return; }
                let choice = self.st.towns.choices(&text).next().map(|(choice, _)| choice);
                if let Some(choice) = choice { self.choose_town(choice); }
            }
            Field::SpotifyClient => {
                if self.begin_spotify_login(Some(&text)){clear(self);self.set_field(None);}
            }
            Field::Calendar => {
                let url = text.replacen("webcal://", "https://", 1);
                if url.starts_with("http://") {
                    self.say(tr("Only addresses that start with https:// work"), "");
                } else if url.starts_with("https://") {
                    clear(self);
                    self.set_field(None);
                    self.set(|c| {
                        if !c.feeds.calendars.contains(&url) {
                            c.feeds.calendars.push(url)
                        }
                    });
                }
            }
            Field::Limits => {
                // Explorer copies paths in quotes.
                let from = text.trim().trim_matches('"').to_string();
                if from.starts_with("http://") {
                    self.say(tr("Only addresses that start with https:// work"), "");
                } else if from.starts_with("https://") || std::path::Path::new(&from).is_file() {
                    clear(self);
                    self.set_field(None);
                    self.set(|c| {
                        if !c.ai.sources.contains(&from) {
                            c.ai.sources.push(from)
                        }
                    });
                } else if !from.is_empty() {
                    self.say(tr("There is no such file"), &from);
                }
            }
            Field::Background | Field::Name | Field::Font | Field::Github | Field::IdlePillText => self.set_field(None),
        }
    }
    fn save_workspace(&mut self) {
        let name = self.st.draft(Field::WorkspaceName).trim().to_owned();
        if !smooth_core::workspace::valid_name(&name) {
            self.set_field(Some(Field::WorkspaceName));
            self.say(tr("Use a name of 1–40 characters"), "");
            return;
        }
        self.set_field(None);
        self.set(|c| { c.save_workspace(name); });
        self.st.drafts.remove(&Field::WorkspaceName);
        self.st.settings_choice = Some(SettingsChoice::Workspaces);
        self.dirty |= topic::VIEW;
    }
    fn save_theme(&mut self){
        let name:String=self.st.draft(Field::ThemeName).trim().chars().take(40).collect();
        if name.is_empty(){self.set_field(Some(Field::ThemeName));return;}
        self.set_field(None);
        self.set(|c|{c.saved_themes.insert(name,smooth_core::config::Appearance::capture(c));});
        self.st.drafts.remove(&Field::ThemeName);
        self.st.settings_choice=Some(SettingsChoice::Themes);
        self.dirty|=topic::VIEW;
    }
    pub(crate) fn adjust_settings_colour(&mut self, k: ColourSetting, axis: usize, value: f32) {
        // Finish any exact hex edit before recording the new HSL edit.
        self.set_field(None);
        let hex = k.adjust(&mut self.st, axis, value);
        self.settings_colour(k, hex);
    }
    fn settings_colour(&mut self, k: ColourSetting, hex: String) {
        if k == ColourSetting::Glass {
            self.st.drafts.insert(Field::Background, TextBox::new(&hex));
        }
        self.set(|c| k.put(c, hex));
        // A change in the picker can have the same encoded RGB. Repaint its
        // wheel and sliders without forcing a config save or shell restyle.
        self.dirty |= topic::EDIT;
    }

    /// Fields that hold a setting take effect when they are left.
    pub fn commit_field(&mut self) {
        let Some(f) = self.st.field else { return };
        if f==Field::WifiPassword{return;}
        let t = self.st.draft(f).trim().to_string();
        match f {
            // Saving is explicit with Enter. Leaving an unfinished or
            // invalid edit restores the last accepted binding.
            Field::CustomShortcut(action)=>{
                self.st.drafts.insert(f,TextBox::new(self.st.cfg.general.shortcuts.text(action)));
            },
            Field::Background => {
                if t.is_empty() || smooth_core::color::Color::parse(&t).is_some() {
                    self.set(|c| c.look.background = t)
                } else {
                    self.say(tr("Use #RRGGBB"), "");
                }
            }
            Field::Name => self.set(|c| c.general.name = t),
            Field::IdlePillText=>{
                let text=smooth_core::config::IdlePill::text(&t);
                self.st.drafts.insert(f,TextBox::new(&text));
                self.set(|c|c.bar.idle_pill_text=text);
            },
            Field::Font => self.set(|c| c.look.font = t),
            Field::Github => {
                // A pasted address of the profile is fine too.
                let name = t.trim_end_matches('/').rsplit(['/', '@']).next().unwrap_or("").to_string();
                self.set(|c| c.feeds.github = name)
            }
            _ => {}
        }
    }

    /// The colour under the pointer, and the click that takes it.
    pub fn picked(&mut self, p: Option<(smooth_core::color::Color, i32, i32, bool)>) {
        self.shown.picker = None;
        self.dirty |= topic::VIEW;
        let Some((c, x, y, taken)) = p else { return };
        let hex = c.hex();
        if taken {
            self.copy(&hex);
            self.keep(StashKind::Text(hex.clone()));
            self.say(tr("Copied"), &hex);
        } else {
            self.cursor_tip(hex, x, y);
        }
    }

    /// To-dos ticked off before today have done their duty.
    pub fn tidy(&mut self) {
        let today = self.st.today();
        self.st.todos.retain(|t| !(t.done && t.day < today));
        let old = self.st.now - 90 * 86400;
        self.st.own.retain(|e| e.start > old);
    }
}
