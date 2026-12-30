//! The controls. A view is a function that draws itself and says what can be clicked;
//! anything that has to move is declared here and carried out by the compositor.
use crate::state::*;
use smooth_compose::{Align, Bitmap, Painter, TextStyle};
use smooth_core::color::{Color, Palette};
use smooth_core::{rect, Rect};
use std::rc::Rc;

pub mod g {
    //! Glyphs of Segoe Fluent Icons.
    pub const SETTINGS: char = '\u{E713}';
    pub const SEARCH: char = '\u{E721}';
    pub const WIFI: [char; 5] = ['\u{EB5E}', '\u{E872}', '\u{E873}', '\u{E874}', '\u{E701}'];
    pub const ETHERNET: char = '\u{E839}';
    pub const OFFLINE: char = '\u{F384}';
    pub const BLUETOOTH: char = '\u{E702}';
    pub const VOLUME: [char; 4] = ['\u{E992}', '\u{E993}', '\u{E994}', '\u{E995}'];
    pub const MUTE: char = '\u{E74F}';
    pub const POWER: char = '\u{E7E8}';
    pub const LOCK: char = '\u{E72E}';
    pub const MOON: char = '\u{E708}';
    pub const RESTART: char = '\u{E777}';
    pub const SIGN_OUT: char = '\u{F3B1}';
    pub const PLAY: char = '\u{F5B0}';
    pub const PAUSE: char = '\u{F8AE}';
    pub const NEXT: char = '\u{F8AD}';
    pub const PREV: char = '\u{F8AC}';
    pub const BELL: char = '\u{EA8F}';
    pub const CALENDAR: char = '\u{E787}';
    pub const ADD: char = '\u{E710}';
    pub const DOWNLOAD: char = '\u{E896}';
    pub const DELETE: char = '\u{E74D}';
    pub const PIN: char = '\u{E718}';
    pub const UNPIN: char = '\u{E77A}';
    pub const CLOSE: char = '\u{E711}';
    pub const CHECK: char = '\u{E73E}';
    pub const RIGHT: char = '\u{E76C}';
    pub const LEFT: char = '\u{E76B}';
    pub const DOWN: char = '\u{E70D}';
    pub const BACK: char = '\u{E72B}';
    pub const FOLDER: char = '\u{E8B7}';
    pub const FILE: char = '\u{E8A5}';
    pub const GLOBE: char = '\u{E774}';
    pub const CALC: char = '\u{E8EF}';
    pub const COPY: char = '\u{E8C8}';
    pub const PASTE: char = '\u{E77F}';
    pub const CAMERA: char = '\u{E722}';
    pub const MIC: char = '\u{E720}';
    pub const SUN: char = '\u{E706}';
    pub const NIGHT: char = '\u{F08C}';
    pub const TIMER: char = '\u{E916}';
    pub const CLOCK: char = '\u{E823}';
    pub const CPU: char = '\u{E950}';
    pub const MEMORY: char = '\u{EEA0}';
    pub const DISK: char = '\u{EDA2}';
    pub const NETWORK: char = '\u{E968}';
    pub const HEADPHONES: char = '\u{E7F6}';
    pub const SPEAKER: char = '\u{E7F5}';
    pub const KEYBOARD: char = '\u{E765}';
    pub const PERSON: char = '\u{E77B}';
    pub const BRUSH: char = '\u{E771}';
    pub const APPS: char = '\u{E71D}';
    pub const INFO: char = '\u{E946}';
    pub const LINK: char = '\u{E71B}';
    pub const SHIELD: char = '\u{EA18}';
    pub const PICTURE: char = '\u{E8B9}';
    pub const TEXT: char = '\u{E8D2}';
    pub const MORE: char = '\u{E712}';
    pub const LEAF: char = '\u{EC0A}';
    pub const SPEED: char = '\u{EC4A}';
    pub const CODE: char = '\u{E943}';
    pub const HOME: char = '\u{E80F}';
    pub const HIDE: char = '\u{ED1A}';
    pub const WINDOW: char = '\u{E8A7}';
    pub const FOCUS: char = '\u{F272}';
    pub const TODO: char = '\u{E9D5}';
    pub const STASH: char = '\u{F0E3}';
    pub const BOLT: char = '\u{E945}';
    pub const SCREEN: char = '\u{E7F4}';
    pub const PLACE: char = '\u{E707}';
    pub const CAST: char = '\u{EC15}';
    pub const PICKER: char = '\u{EF3C}';
    pub const ACCESS: char = '\u{E776}';
    pub const EDIT: char = '\u{E70F}';
    pub const KEY: char = '\u{E8D7}';
    pub const STOP: char = '\u{E71A}';
    pub const BATTERY: [char; 11] = ['\u{E850}', '\u{E851}', '\u{E852}', '\u{E853}', '\u{E854}', '\u{E855}', '\u{E856}', '\u{E857}', '\u{E858}', '\u{E859}', '\u{E83F}'];
    pub const CHARGING: [char; 11] = ['\u{E85A}', '\u{E85B}', '\u{E85C}', '\u{E85D}', '\u{E85E}', '\u{E85F}', '\u{E860}', '\u{E861}', '\u{E862}', '\u{E83E}', '\u{EA93}'];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Button,
    Toggle(bool),
    Radio(bool),
    Slider,
    Field,
    /// Descriptive, pointer-only or otherwise non-invokable content.
    Label,
    /// No primary activation; keyboard context menu remains available.
    Context,
}
impl Role {
    pub fn focusable(self) -> bool { self != Self::Label }
    pub fn invokes(self) -> bool { matches!(self, Self::Button | Self::Radio(_)) }
    pub fn pressable(self) -> bool { self.invokes() || matches!(self, Self::Toggle(_)) }
}
pub fn action_available(st: &State, act: &Act) -> bool {
    match act {
        Act::None | Act::SettingsGrip => false,
        Act::Session(Session::Hibernate(target))=>st.hibernate_target(target.scope())==Some(*target),
        Act::SystemTool(t)=>st.cfg.general.system_tools_key && smooth_platform::system_tools::available(*t),
        Act::MetricTaskManager(i)=>crate::views::widgets::metric_task_manager_available(*i),
        Act::MetricFileLocation(row)|Act::Open(What::Menu(Menu::MetricLocation(row)))=>row.current(st),
        Act::PillTransport(target)=>crate::pill_hover::available(st,*target),
        Act::Open(What::Menu(Menu::SystemTools))=>st.cfg.general.system_tools_key,
        Act::Field(_) | Act::WifiPasswordField(_) => st.field_for_action(act).is_some(),
        Act::StashColourCopy(target)=>st.cfg.feeds.clipboard&&target.current(&st.stash,std::time::Instant::now()),
        Act::StashCopy(id)|Act::StashDelete(id)|Act::Open(What::Menu(Menu::Stash(id)))=>
            st.stash.fresh(*id,std::time::Instant::now()).is_some(),
        Act::Paste(id)|Act::StashPin(id)=>st.stash.fresh(*id,std::time::Instant::now()).is_some_and(|i|i.can_keep()),
        Act::StashSetPinned(id,on)=>st.stash.fresh(*id,std::time::Instant::now()).is_some_and(|i|i.can_keep() && i.pinned!=*on),
        Act::CopyCode(id)=>st.code.as_ref().is_some_and(|c|c.copyable(*id,std::time::Instant::now()) &&
            st.stash.fresh(*id,std::time::Instant::now()).is_some_and(|i|matches!(&i.kind, smooth_core::stash::StashKind::Code{code,from} if code==&c.digits && from==&c.from))),
        Act::StashClearSnapshot(ids)=>crate::views::clips::clear_snapshot(st,std::time::Instant::now()).as_ref()==Some(ids),
        Act::OpenStartFolder(_) => crate::views::start::folder_links_visible(st),
        Act::StartListVisibility(edit)=>crate::views::start::visibility_edit_current(st,edit),
        Act::TimerExtend(target)=>st.timer_extension(std::time::Instant::now())==Some(*target),
        Act::OpenTimerPresets(revision)=>st.timer_preset_menu_current(*revision),
        Act::TimerPreset(target)=>st.timer_preset_current(*target),
        Act::TimerPresetEdit(edit)=>edit.apply(&st.cfg.home.timer_presets).is_some(),
        Act::RestoreApps(_,revision)=>crate::resume::available(st,*revision),
        Act::LocalCalendar(action) => st.local_calendar.current(*action),
        Act::Town(choice) => st.cfg.weather.town.is_none() && st.towns.choice(st.draft(crate::state::Field::Town), *choice).is_some(),
        Act::ForecastDay(day) => st.weather.as_ref().is_some_and(|w| st.weather_detail.current(w, *day)),
        Act::ForecastWeek(view) => st.weather.as_ref().is_some_and(|w| st.weather_detail.week_current(w,*view)),
        Act::StashQr(target, show) => target.available(st, *show),
        Act::StashOcr(target,cmd)=>st.cfg.feeds.clipboard
            && st.clips.get(st.selected)==Some(&target.id)
            && st.stash.fresh(target.id,std::time::Instant::now()).is_some_and(|i|target.matches(i))
            && st.clip_ocr.permits(target,*cmd),
        Act::DisplayProfile(edit) => st.display_profiles.valid(&st.cfg.bar,edit),
        Act::WorkspaceSuggestion(_)=>crate::views::settings::workspace_suggestion_action_current(st,act),
        Act::PanelMergeSelect(_)|Act::PanelMergeBack(_)|Act::PanelMerge(_)|Act::PanelMergeUndo(_)=>
            crate::views::settings::panel_merge_action_current(st,act),
        Act::PortableSettings(command)=>st.settings_choice==Some(crate::state::SettingsChoice::PortableSettings)
            &&st.draft(crate::state::Field::SettingsSearch).trim().is_empty()&&st.settings_file.available(*command),
        Act::CopyPalette|Act::CopyTheme|Act::ApplyPalette(_)|Act::UndoPalette(_)=>
            crate::views::settings::theme_share_action_current(st,act),
        Act::StatusSelect(..)|Act::StatusMove(..)=>crate::views::settings::status_order_action_current(st,act),
        Act::SoundControl(edit) => st.sound_control_current(edit),
        Act::Discord(v,ears)=>st.cfg.bar.discord_enabled&&(if *ears{st.cfg.bar.discord_ears}else{st.cfg.bar.discord_mic})
            &&st.discord==Some(*v)&&v.instance.is_some()&&v.value(*ears).is_some(),
        Act::DiskActivitySelect(edit)=>st.disk_activity_edit_current(*edit),
        Act::Slide(Slide::BrightnessGroup(target))=>st.brightness_group.feedback()!=Some(crate::brightness_group::Feedback::Pending)
            &&st.group_brightness_target(target.monitor).as_ref()==Some(target),
        Act::ApplyBrightnessGroup(apply)=>st.group_brightness_apply_current(apply),
        Act::GpuSelect(edit)=>st.gpu_select_current(*edit),
        Act::SpotifyVolume(source,_)|Act::Slide(Slide::SpotifyVolume(source))=>
            st.spotify_control().is_some_and(|(current,_)|current==source),
        Act::ShowAppAudioRouting(on) => st.cfg.general.show_app_audio_routing != *on,
        _ => true,
    }
}

#[derive(Clone)]
pub struct Spot {
    pub(crate) native_tray: Option<crate::app::tray_popup::RenderedTray>,
    pub r: Rect,
    pub act: Act,
    /// Right click.
    pub alt: Act,
    /// For screen readers.
    pub label: String,
    /// What it shows at the moment, also for them; may change while the button is held.
    pub detail: String,
    pub role: Role,
    /// Corner radius of the hover highlight; `None`: no highlight.
    pub glow: Option<f32>,
    /// A slider's value.
    pub value: f32,
    /// Shown in a bubble while hovering.
    pub tip: Option<String>,
    /// Can be dragged along the bar.
    pub drag: Option<String>,
    /// Typed identity of a control inside the resting Status island.
    pub status: Option<smooth_core::status_order::Item>,
    /// Something of the stash that can be dragged into other programs.
    pub take: Option<u64>,
    /// The sprite that gives way when this is pressed.
    pub pic: Option<String>,
}
impl Spot {
    /// A native tray action must still denote the registration that was drawn.
    /// Local controls and the headset's alternate local menu are unchanged.
    pub(crate) fn native_tray_snapshot_current(&self,st:&State)->bool {
        match self.act {
            Act::Tray(n)=>self.native_tray.is_some_and(|p|p.snapshot_current(st,n)),
            _=>true,
        }
    }
    pub(crate) fn native_tray_current(&self,st:&State)->bool {
        match self.act {
            Act::Tray(n)=>self.native_tray.is_some_and(|p|p.current(st,n)),
            _=>true,
        }
    }
    pub fn navigation_role(&self, st: &State) -> Role {
        if self.native_tray_snapshot_current(st) && action_available(st,&self.act) { self.role }
        else if !matches!(self.alt,Act::TrayMenu(_)) && action_available(st,&self.alt) { Role::Context }
        else { Role::Label }
    }
}

/// A picture that keeps its identity between redraws, so it can glide to its new place.
#[derive(Clone)]
pub struct Sprite {
    pub key: String,
    pub r: Rect,
    pub draw: Drawn,
    /// Grows when the pointer comes near.
    pub magnify: bool,
}
#[derive(Clone)]
pub enum Drawn {
    Icon(Rc<Bitmap>, f32),
    /// Name to take a letter from while there is no icon.
    Letter(String),
    Dot(Color),
    /// The mark of Start.
    Mark,
}
impl PartialEq for Drawn {
    fn eq(&self, o: &Self) -> bool {
        match (self, o) {
            (Drawn::Icon(a, x), Drawn::Icon(b, y)) => Rc::ptr_eq(a, b) && x == y,
            (Drawn::Letter(a), Drawn::Letter(b)) => a == b,
            (Drawn::Dot(a), Drawn::Dot(b)) => a == b,
            (Drawn::Mark, Drawn::Mark) => true,
            _ => false,
        }
    }
}

/// The date grid that was actually composed in Home. It excludes reminder,
/// agenda, and editable rows and carries the displayed date/mode.
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct CalendarWheelArea {
    pub rect: Rect,
    pub day: smooth_core::date::Date,
    pub month: bool,
}

/// Everything a view declares besides what it paints.
/// One actual composed Spotify collection/filter scope. Scrolling changes
/// its offset, not this lease; another collection, provider or filter cannot
/// inherit a held scrollbar merely because it has the same row count.
#[derive(Clone,PartialEq,Eq)]
pub struct MusicScrollScope{
    provider:Option<crate::spotify_volume::ProviderKey>,auth:Option<crate::spotify_web::Ticket>,view:u64,control_view:u64,
    filter:String,heading:String,collection:Option<String>,selection:Option<u64>,history:bool,
}
impl std::fmt::Debug for MusicScrollScope{
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.write_str("MusicScrollScope(<local list>)")}
}
impl MusicScrollScope{
    pub(crate) fn current(st:&State)->Self{
        Self{provider:st.spotify.provider,auth:st.spotify.auth,view:crate::spotify::view_epoch(),control_view:st.spotify.control_view,
            filter:st.draft(Field::MusicFilter).to_string(),heading:st.spotify.heading.clone(),
            collection:st.spotify.collection.clone(),selection:st.spotify.collection_paging.as_ref().map(|p|p.selection),
            history:st.spotify.history}
    }
    pub(crate) fn matches(&self,st:&State)->bool{
        self.provider==st.spotify.provider&&self.auth==st.spotify.auth&&self.view==crate::spotify::view_epoch()&&self.control_view==st.spotify.control_view
            &&self.filter==st.draft(Field::MusicFilter)&&self.heading==st.spotify.heading
            &&self.collection==st.spotify.collection&&self.selection==st.spotify.collection_paging.as_ref().map(|p|p.selection)
            &&self.history==st.spotify.history
    }
}
/// Only the selected Web collection's displayed prefix is frozen while an
/// actual scrollbar is captured. Accepted append-only pages may enter the
/// full snapshot; the filtered view/rail geometry stays unchanged until
/// release. The selection generation (not the changing page revision) is
/// the backend's proof of an append-only continuation.
#[derive(Clone,PartialEq,Eq)]
pub struct MusicScrollExtent{
    scope:MusicScrollScope,
    prefix_len:usize, // accepted display rows, NEVER the provider raw cursor
    more:Option<crate::spotify::paging::Receipt>,
}
impl std::fmt::Debug for MusicScrollExtent{
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.write_str("MusicScrollExtent(<local prefix>)")}
}
impl MusicScrollExtent{
    pub(crate) fn for_paint(st:&State)->Option<Self>{
        if !st.spotify.web||st.spotify.collection_paging.is_none(){return None;}
        if let Some(held)=st.music_scroll_extent.as_ref().filter(|held|held.still_current(st)){return Some(held.clone());}
        Some(Self{scope:MusicScrollScope::current(st),prefix_len:st.spotify.tracks.len(),more:st.spotify.more_collection()})
    }
    pub(crate) fn initial_current(&self,st:&State)->bool{
        self.still_current(st)&&self.prefix_len==st.spotify.tracks.len()&&self.more==st.spotify.more_collection()
    }
    pub(crate) fn still_current(&self,st:&State)->bool{
        st.spotify.web&&self.scope.selection.is_some()&&self.scope.matches(st)&&self.prefix_len<=st.spotify.tracks.len()
    }
    pub(crate) fn presented_len(&self,st:&State)->Option<usize>{self.still_current(st).then_some(self.prefix_len)}
    pub(crate) fn original_more(&self)->Option<&crate::spotify::paging::Receipt>{self.more.as_ref()}
}
#[derive(Default, Clone)]
pub struct Out {
    pub spots: Vec<Spot>,
    /// Where the scrolled part goes and how tall it is.
    pub body: Option<(Rect, f32)>,
    pub music_rails:[Option<crate::scrollbar::MusicRail>;3],
    pub music_rail_offsets:[usize;3],
    pub music_scroll_scope:Option<MusicScrollScope>,
    pub music_collection_extent:Option<MusicScrollExtent>,
    /// Explicit visible Stash list, even when empty; other controls do not accept drops.
    pub stash_drop: Option<Rect>,
    pub calendar_wheel: Option<CalendarWheelArea>,
    pub note_top:usize,
    pub note_lines: Vec<(Rect,usize,usize)>,
    pub caret: Option<Rect>,
    /// The selection frame; it glides between places.
    pub ring: Option<(Rect, f32)>,
    pub sprites: Vec<Sprite>,
    pub wave: Option<(Rect, Color)>,
    pub thumbs: Vec<(isize, Rect)>,
    /// Text too long for its place: it scrolls by.
    pub marquee: Option<(Rect, String, TextStyle)>,
    /// Text fields: where the text starts, how wide it is, its size.
    pub edits: Vec<(Field, Rect, f32)>,
}

pub struct Ui<'a, 'p> {
    pub p: &'a mut Painter<'p>,
    pub st: &'a State,
    pub c: Palette,
    pub out: Out,
    pub ctx: Ctx,
}

/// What depends on the screen the view is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ctx {
    /// How many app buttons fit in the bar.
    pub apps: usize,
    pub monitor: isize,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Primary,
    Normal,
    Quiet,
}

impl<'a, 'p> Ui<'a, 'p> {
    pub fn new(p: &'a mut Painter<'p>, st: &'a State, ctx: Ctx) -> Self {
        Ui { p, st, c: st.pal, out: Out::default(), ctx }
    }
    pub fn style(size: f32, weight: u16, color: Color, align: Align) -> TextStyle {
        TextStyle { size, weight, align, color, wrap: false }
    }
    pub fn text(&self, s: &str, r: Rect, size: f32, weight: u16, color: Color) {
        self.p.text(s, r, Self::style(size, weight, color, Align::Left));
    }
    pub fn center(&self, s: &str, r: Rect, size: f32, weight: u16, color: Color) {
        self.p.text(s, r, Self::style(size, weight, color, Align::Center));
    }
    pub fn right(&self, s: &str, r: Rect, size: f32, weight: u16, color: Color) {
        self.p.text(s, r, Self::style(size, weight, color, Align::Right));
    }
    /// Wrapped text. Returns its height.
    pub fn para(&self, s: &str, r: Rect, size: f32, color: Color) -> f32 {
        let h = self.p.shared().measure(s, size, 400, Some(r.w)).1;
        self.p.text(s, rect(r.x, r.y, r.w, h.min(r.h) + 1.0), TextStyle { size, weight: 400, align: Align::Left, color, wrap: true });
        h
    }
    pub fn card(&self, r: Rect) {
        self.p.fill(r, 16.0, self.c.card);
    }
    /// Make an area clickable.
    pub fn spot(&mut self, r: Rect, label: &str, glow: f32, act: Act) -> &mut Spot {
        let native_tray=if let Act::Tray(n)=act {crate::app::tray_popup::RenderedTray::capture(self.st,n)}else{None};
        self.out.spots.push(Spot {
            native_tray,
            r,
            act,
            alt: Act::None,
            label: label.into(),
            detail: String::new(),
            role: Role::Button,
            glow: Some(glow),
            value: 0.0,
            tip: None,
            drag: None,
            status: None,
            take: None,
            pic: None,
        });
        self.out.spots.last_mut().unwrap()
    }
    pub fn source_mute(&mut self,r:Rect,label:&str,exe:&str,muted:bool){
        let ink=if muted{self.c.bad}else{self.c.text};
        self.p.fill(r,12.,ink.alpha(if muted{0.16}else{0.07}));
        self.p.icon(if muted{g::MUTE}else{g::VOLUME[3]},r,19.,ink);
        let s=self.spot(r,label,12.,Act::MuteApp(exe.to_owned(),!muted));s.role=Role::Toggle(muted);s.tip=Some(label.into());
    }
    pub fn icon_button(&mut self, r: Rect, glyph: char, label: &str, act: Act) -> &mut Spot {
        self.p.icon(glyph, r, 15.0, self.c.dim);
        self.spot(r, label, r.h / 2.0, act)
    }
    pub fn button(&mut self, r: Rect, glyph: Option<char>, label: &str, kind: Kind, act: Act) -> &mut Spot {
        let (bg, fg) = match kind {
            Kind::Primary => (self.c.accent, self.c.on_accent),
            Kind::Normal => (self.c.track, self.c.text),
            Kind::Quiet => (Color::BLACK.alpha(0.0), self.c.dim),
        };
        let q = (r.h / 2.0).min(14.0);
        self.p.fill(r, q, bg);
        match glyph {
            Some(gl) if label.is_empty() => self.p.icon(gl, r, 14.0, fg),
            Some(gl) => {
                let w = self.p.measure(label, 13.0, 600) + 22.0;
                let mut row = r.center(w.min(r.w - 12.0), r.h);
                self.p.icon(gl, row.cut_left(16.0), 14.0, fg);
                row.cut_left(6.0);
                self.text(label, row, 13.0, 600, fg);
            }
            None => self.center(label, r.inset(8.0, 0.0), 13.0, 600, fg),
        }
        self.spot(r, label, q, act)
    }
    pub fn toggle(&mut self, r: Rect, on: bool, label: &str, act: Act) {
        self.toggle_card(r, r, 12.0, on, label, act);
    }
    /// A single toggle target, even on stacked settings rows. Only its switch
    /// is placed in the control lane; the whole card responds to the pointer.
    pub fn toggle_card(&mut self, card: Rect, control: Rect, radius: f32, on: bool, label: &str, act: Act) {
        let t = rect(control.right() - 42.0, control.cy() - 12.0, 42.0, 24.0);
        self.p.fill(t, 12.0, if on { self.c.accent } else { self.c.track });
        let x = if on { t.right() - 12.0 } else { t.x + 12.0 };
        self.p.circle(x, t.cy(), 8.5, if on { self.c.on_accent } else { self.c.dim });
        self.spot(card, label, radius, act).role = Role::Toggle(on);
    }
    /// A thick slider with an icon inside.
    pub fn slider(&mut self, r: Rect, value: f32, glyph: Option<char>, label: &str, slide: Slide) {
        let v = value.clamp(0.0, 1.0);
        let q = r.h / 2.0;
        self.p.fill(r, q, self.c.track);
        let fill = rect(r.x, r.y, (r.h + (r.w - r.h) * v).max(r.h), r.h);
        self.p.fill(fill, q, self.c.accent);
        if let Some(gl) = glyph {
            self.p.icon(gl, rect(r.x, r.y, r.h, r.h), (r.h * 0.44).min(17.0), self.c.on_accent);
        }
        let s = self.spot(r, label, q, Act::Slide(slide));
        s.role = Role::Slider;
        s.glow = None;
        s.value = v;
    }
    pub fn segments(&mut self, r: Rect, items: &[(String, bool, Act)]) {
        self.p.fill(r, 12.0, self.c.well);
        let cells = r.inset(3.0, 3.0).columns(items.len(), 3.0);
        for ((label, on, act), cell) in items.iter().zip(cells) {
            if *on {
                self.p.fill(cell, 9.5, self.c.raised);
            }
            self.center(label, cell.inset(4.0, 0.0), 12.5, if *on { 600 } else { 400 }, if *on { self.c.text } else { self.c.dim });
            let s = self.spot(cell, label, 9.5, act.clone());
            s.role = Role::Radio(*on);
        }
    }
    pub fn field(&mut self, r: Rect, f: Field, placeholder: &str, glyph: Option<char>, size: f32) {
        let on = self.st.field == Some(f);
        self.p.fill(r, (r.h / 2.0).min(14.0), if on { self.c.raised } else { self.c.well });
        let mut a = r.inset(14.0, 0.0);
        if let Some(gl) = glyph {
            self.p.icon(gl, a.cut_left(18.0), 15.0, self.c.dim);
            a.cut_left(8.0);
        }
        let act=if f==Field::WifiPassword {
            self.st.wifi_ask.as_ref().filter(|p|self.st.wifi_prompt_current(p)).cloned().map(Act::WifiPasswordField).unwrap_or(Act::None)
        }else{Act::Field(f)};
        let s = self.spot(r, placeholder, 14.0, act);
        s.role = Role::Field;
        s.glow = None;
        self.edit(a, f, placeholder, size);
    }
    /// The text of a field, its selection and caret.
    pub fn edit(&mut self, a: Rect, f: Field, placeholder: &str, size: f32) {
        let empty = Default::default();
        let t = self.st.drafts.get(&f).unwrap_or(&empty);
        let on = self.st.field == Some(f);
        let secret = f == Field::WifiPassword;
        // Avoid cloning the raw secret just to make a masked rendering.
        let composing=on && t.composing();
        let caret_at=if composing {t.display_caret()}else{t.caret};
        let shown=if secret {
            let (a,b)=t.selection();
            let len=if composing {t.len()-(b-a)+t.preedit.as_ref().map_or(0,|p|p.text.chars().count())}else{t.len()};
            "•".repeat(len)
        } else if composing {t.display_text()} else {t.text.clone()};
        if shown.is_empty() { self.text(placeholder, a, size, 400, self.c.faint); }
        let x=|at:usize|self.p.measure(&shown.chars().take(at).collect::<String>(),size,400);
        let caret=x(caret_at);
        let preedit=on.then(||t.preedit_range()).flatten().map(|(l,r)|(x(l),x(r)));
        let (l,r)=t.selection();
        let marked=(!composing && l!=r).then(||(x(l),x(r)));
        // Keep the caret in view.
        let shift = (caret - a.w + 4.0).max(0.0);
        self.out.edits.push((f, rect(a.x - shift, a.y, a.w + shift, a.h), size));
        self.p.clip(a.inset(-1.0, 0.0));
        if let Some((l, r)) = marked.filter(|_| on) {
            self.p.fill(rect(a.x + l - shift, a.cy() - size * 0.75, r - l, size * 1.5), 4.0, self.c.accent.alpha(0.35));
        }
        if !shown.is_empty() {
            self.text(&shown, rect(a.x - shift, a.y, a.w + shift + 1000.0, a.h), size, 400, self.c.text);
        }
        if let Some((l, r)) = preedit {
            let y = a.cy() + size * 0.65;
            self.p.fill(rect(a.x + l - shift, y, (r - l).max(2.0), 1.5), 0.75, self.c.accent.alpha(0.85));
        }
        self.p.unclip();
        if on {
            self.out.caret = Some(rect(a.x + caret - shift, a.cy() - size * 0.7, 1.6, size * 1.4));
        }
    }
    /// Draw an app or file picture, or its first letter until it arrives.
    pub fn picture(&self, i: &IconRef, r: Rect) {
        // Out of sight there is no need to load anything either.
        if !self.p.sees(r) {
            return;
        }
        match i {
            IconRef::Glyph(gl) => self.p.icon(*gl, r, r.h * 0.56, self.c.text),
            IconRef::AppWithChoice(id)=>match self.st.app_icon(id){
                Some(b)=>self.p.image_fit(&b,r,1.0),
                None=>letter(self.p,&self.c,&self.st.app_name(id),r),
            },
            IconRef::App(k) | IconRef::File(k) => match self.st.icon(k) {
                Some(b) => self.p.image_fit(&b, r, 1.0),
                None => letter(self.p, &self.c, &self.st.app_name(k), r),
            },
        }
    }
    /// Who a notification is from: their picture with the app in the corner, or just the app.
    pub fn sender(&self, n: &smooth_platform::notify::Note, r: Rect) {
        let app = if n.aumid.is_empty() { IconRef::Glyph(g::BELL) } else { IconRef::App(self.st.sender(n)) };
        match n.face.as_ref().filter(|_| self.p.sees(r)).and_then(|f| Some((self.st.icon(&format!("{}{}", crate::icons::FACE, f.path))?, f.round))) {
            Some((b, round)) => {
                self.p.image(&b, r, if round { r.h / 2.0 } else { r.h * 0.26 }, 1.0);
                if !n.aumid.is_empty() {
                    let s = (r.h * 0.5).round();
                    self.picture(&app, rect(r.right() - s + 3.0, r.bottom() - s + 3.0, s, s));
                }
            }
            None => self.picture(&app, r),
        }
    }
    pub fn empty(&self, r: Rect, glyph: char, title: &str, sub: &str) {
        let a = r.center(r.w - 40.0, 78.0);
        self.p.icon(glyph, rect(a.x, a.y, a.w, 26.0), 22.0, self.c.faint);
        self.center(title, rect(a.x, a.y + 32.0, a.w, 20.0), 13.0, 600, self.c.dim);
        self.center(sub, rect(a.x, a.y + 52.0, a.w, 18.0), 12.0, 400, self.c.faint);
    }
}

pub fn letter(p: &Painter, c: &Palette, name: &str, r: Rect) {
    p.fill(r, r.h * 0.26, c.track);
    let l: String = name.chars().next().unwrap_or('?').to_uppercase().collect();
    p.text(&l, r, Ui::style(r.h * 0.5, 600, c.dim, Align::Center));
}

pub fn draw_sprite(p: &Painter, c: &Palette, d: &Drawn, r: Rect) {
    match d {
        Drawn::Icon(b, o) => p.image_fit(b, r, *o),
        Drawn::Letter(n) => letter(p, c, n, r),
        Drawn::Dot(col) => p.fill(r, r.h / 2.0, *col),
        // Four drops around a point.
        Drawn::Mark => {
            for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let s = r.h * 0.425;
                let q = rect(r.cx() + if dx < 0.0 { -s - 1.0 } else { 1.0 }, r.cy() + if dy < 0.0 { -s - 1.0 } else { 1.0 }, s, s);
                p.fill(q, s * 0.38, if dx * dy > 0.0 { c.accent } else { c.accent.mix(c.text, 0.55) });
            }
        }
    }
}

/// `1,5 GB` style, short.
pub fn bytes(n: u64) -> String {
    let n = n as f64;
    let (v, u) = match n {
        n if n >= 1e12 => (n / 1099511627776.0, "TB"),
        n if n >= 1e9 => (n / 1073741824.0, "GB"),
        n if n >= 1e6 => (n / 1048576.0, "MB"),
        _ => (n / 1024.0, "KB"),
    };
    let s = if v >= 100.0 || u == "KB" { format!("{v:.0}") } else { format!("{v:.1}") };
    let u = match u {
        "TB" => smooth_core::i18n::tr("TB"),
        "GB" => smooth_core::i18n::tr("GB"),
        "MB" => smooth_core::i18n::tr("MB"),
        _ => smooth_core::i18n::tr("KB"),
    };
    format!("{} {u}", if smooth_core::i18n::decimal_comma() { s.replace('.', ",") } else { s })
}
