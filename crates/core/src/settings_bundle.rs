//! An explicitly portable, local settings file. This is not a Config export.
//! Every field is allowlisted; no raw profile, device, account, URL, path,
//! local font, shortcut, named theme or saved workspace crosses the boundary.
use crate::config::{Clock,Config,DateShows,Edge,Island,Lang,Size,Units};
use crate::palette_code::ThemeShare;
use serde::{Deserialize,Serialize};
use std::collections::BTreeSet;

pub const MAX_BYTES:usize=8192;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Selection { pub appearance:bool,pub layout:bool,pub preferences:bool }
impl Selection {
    pub const ALL:Self=Self{appearance:true,layout:true,preferences:true};
    fn any(self)->bool{self.appearance||self.layout||self.preferences}
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Error { TooLarge,Malformed,UnsupportedVersion,Empty,InvalidValue,Stale,Io }

/// Frozen v1 vocabulary. Extending an application's enum does not implicitly
/// extend this file format. No arbitrary strings in the portable layout.
macro_rules! mapped {
    ($wire:ident,$cfg:ident,[$($name:ident),+ $(,)?])=>{
        #[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
        #[serde(rename_all="kebab-case")]
        pub enum $wire { $($name),+ }
        impl From<$cfg> for $wire{
            fn from(v:$cfg)->Self{match v{$($cfg::$name=>Self::$name),+}}
        }
        impl From<$wire> for $cfg{
            fn from(v:$wire)->Self{match v{$($wire::$name=>Self::$name),+}}
        }
    }
}
mapped!(PortableEdge,Edge,[Top,Bottom]);
mapped!(PortableSize,Size,[Normal,Small,Large,Larger]);
mapped!(PortableClock,Clock,[Auto,H24,H12]);
mapped!(PortableDate,DateShows,[Day,Windows,Full,Off]);
mapped!(PortableUnits,Units,[Celsius,Fahrenheit]);
// Explicit reviewed v1 languages, including the queued LTR locale additions.
// A receiving binary without one of these languages must reject that
// selected preference, not silently choose another locale.
macro_rules! languages {
    ($($name:ident => $code:literal),+ $(,)?)=>{
        #[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
        pub enum PortableLanguage { $(#[serde(rename=$code)] $name),+ }
        impl PortableLanguage {
            pub fn code(self)->&'static str{match self{$(Self::$name=>$code),+}}
            fn capture(lang:Lang)->Option<Self>{match lang.code(){$($code=>Some(Self::$name),)+_=>None}}
            fn supported(self)->Option<Lang>{Lang::from_code(self.code())}
        }
    }
}
languages!{
    Auto=>"auto",En=>"en",Pl=>"pl",Ru=>"ru",Cs=>"cs",De=>"de",Es=>"es",Fr=>"fr",
    It=>"it",Hu=>"hu",Pt=>"pt",Vi=>"vi",Tr=>"tr",Ja=>"ja",ZhCn=>"zh-cn",ZhTw=>"zh-tw",Ko=>"ko",
    Bg=>"bg",Bn=>"bn",Ca=>"ca",Da=>"da",El=>"el",Et=>"et",Fi=>"fi",Hi=>"hi",Hr=>"hr",
    Id=>"id",Kk=>"kk",Lt=>"lt",Lv=>"lv",Nb=>"nb",Nl=>"nl",Ro=>"ro",Sk=>"sk",Sl=>"sl",
    Sr=>"sr",Sv=>"sv",Th=>"th",Uk=>"uk",
}

#[derive(Clone,Copy,Debug,PartialEq,Eq,PartialOrd,Ord,Serialize,Deserialize)]
#[serde(rename_all="kebab-case")]
pub enum BuiltIn {
    Status,Clipboard,Pill,Apps,Memory,Cpu,Disk,Network,Ai,Github,ScreenTime,Wallpaper,
}
impl BuiltIn {
    fn of(i:Island)->Option<Self>{
        Some(match i{
            Island::Status=>Self::Status,Island::Clipboard=>Self::Clipboard,Island::Pill=>Self::Pill,
            Island::Apps=>Self::Apps,Island::Memory=>Self::Memory,Island::Cpu=>Self::Cpu,
            Island::Disk=>Self::Disk,Island::Network=>Self::Network,Island::Ai=>Self::Ai,
            Island::Github=>Self::Github,Island::ScreenTime=>Self::ScreenTime,Island::Wallpaper=>Self::Wallpaper,
            // GPU is an opt-in local hardware integration. Preserve its
            // local slot; do not capture its activation or adapter identity.
            Island::Gpu|Island::TrayGroup(_)=>return None,
        })
    }
    fn island(self)->Island {
        match self{
            Self::Status=>Island::Status,Self::Clipboard=>Island::Clipboard,Self::Pill=>Island::Pill,
            Self::Apps=>Island::Apps,Self::Memory=>Island::Memory,Self::Cpu=>Island::Cpu,
            Self::Disk=>Island::Disk,Self::Network=>Island::Network,Self::Ai=>Island::Ai,
            Self::Github=>Island::Github,Self::ScreenTime=>Island::ScreenTime,Self::Wallpaper=>Island::Wallpaper,
        }
    }
}

/// Portable geometry and the relative order of *already present* built-in
/// islands. Per-display visibility/anchors, autohide/reservation, detached
/// groups and individual Status/device positions remain purely local.
#[derive(Clone,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub edge:PortableEdge,
    pub edge_offset:u8,
    pub panel_gap:u8,
    pub panel_radius:u8,
    pub magnify:bool,
    pub labels:bool,
    pub icon_size:u16,
    pub player_width:u16,
    pub preview_size:u16,
    pub preview_ms:u64,
    pub order:Vec<BuiltIn>,
}
impl Layout {
    fn capture(c:&Config)->Self{
        let b=&c.bar;
        Self{edge:b.edge.into(),edge_offset:b.edge_offset,panel_gap:b.panel_gap,panel_radius:b.panel_radius,
            magnify:b.magnify,labels:b.labels,icon_size:b.icon_size,player_width:b.player_width,
            preview_size:b.preview_size,preview_ms:b.preview_ms,
            order:b.order.iter().copied().filter_map(BuiltIn::of).collect()}
    }
    fn valid(&self)->bool{
        self.edge_offset<=36&&(2..=24).contains(&self.panel_gap)&&self.panel_radius<=24
            &&(16..=32).contains(&self.icon_size)&&(224..=320).contains(&self.player_width)
            &&(120..=260).contains(&self.preview_size)&&(40..=1000).contains(&self.preview_ms)
            &&self.order.len()<=12
            &&self.order.iter().copied().collect::<BTreeSet<_>>().len()==self.order.len()
            &&[BuiltIn::Status,BuiltIn::Pill,BuiltIn::Apps].iter().all(|i|self.order.contains(i))
    }
    fn apply_geometry(&self,c:&mut Config){
        let b=&mut c.bar;
        b.edge=self.edge.into();b.edge_offset=self.edge_offset;
        b.panel_gap=self.panel_gap;b.panel_radius=self.panel_radius;b.magnify=self.magnify;b.labels=self.labels;
        b.icon_size=self.icon_size;b.player_width=self.player_width;
        b.preview_size=self.preview_size;b.preview_ms=self.preview_ms;
    }
    /// Reorder only shared built-ins, in their pre-existing target slots.
    /// No enabling/disabling, no relocation/renumbering local groups.
    fn order_on(&self,local:&[Island])->Option<Vec<Island>>{
        let existing: BTreeSet<_>=local.iter().copied().collect();
        if existing.len()!=local.len(){return None;}
        let shared:Vec<_>=self.order.iter().copied().map(BuiltIn::island).filter(|i|existing.contains(i)).collect();
        let movable:BTreeSet<_>=shared.iter().copied().collect();
        let mut next=shared.into_iter();
        let mut result=local.to_vec();
        for key in &mut result{
            if movable.contains(key){*key=next.next()?;}
        }
        next.next().is_none().then_some(result)
    }
}

/// Preserve both the legacy named size and exact continuous override. A
/// required tagged choice prevents a missing field from resetting scaling.
#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(tag="kind",rename_all="kebab-case",deny_unknown_fields)]
pub enum Scale {
    Named{size:PortableSize},
    Custom{size:PortableSize,percent:u16},
}
impl Scale {
    fn capture(c:&Config)->Self {
        let size=c.general.size.into();
        match c.general.scale_percent{
            Some(percent)=>Self::Custom{size,percent},
            None=>Self::Named{size},
        }
    }
    fn valid(self)->bool{
        match self{Self::Custom{percent,..}=>(80..=140).contains(&percent),Self::Named{..}=>true}
    }
    fn apply(self,c:&mut Config){
        match self{
            Self::Named{size}=>{c.general.size=size.into();c.general.scale_percent=None;}
            Self::Custom{size,percent}=>{c.general.size=size.into();c.general.scale_percent=Some(percent);}
        }
    }
}

/// Formatting and UI-only preferences. Nothing here changes provider
/// access, routes, shortcut bindings, elevation, privacy, accounts, updates,
/// or automatically opens any external content.
#[derive(Clone,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub language:PortableLanguage,
    pub scale:Scale,
    pub clock:PortableClock,
    pub clock_seconds:bool,
    pub date:PortableDate,
    pub week_starts_monday:bool,
    pub temperature_units:PortableUnits,
    pub temperature_only:bool,
    pub quick_slider_percent:bool,
    pub show_app_audio_routing:bool,
}
impl Preferences {
    fn capture(c:&Config)->Option<Self>{
        let g=&c.general;
        Some(Self{language:PortableLanguage::capture(g.language)?,scale:Scale::capture(c),clock:g.clock.into(),clock_seconds:g.clock_seconds,
            date:g.status_date.into(),week_starts_monday:g.week_starts_monday,
            temperature_units:c.weather.units.into(),temperature_only:c.weather.temperature_only,
            quick_slider_percent:g.quick_slider_percent,show_app_audio_routing:g.show_app_audio_routing})
    }
    fn valid(&self)->bool{self.scale.valid()}
    fn apply(&self,c:&mut Config){
        self.scale.apply(c);
        let g=&mut c.general;
        if let Some(language)=self.language.supported(){g.language=language;}
        g.clock=self.clock.into();g.clock_seconds=self.clock_seconds;
        g.status_date=self.date.into();g.week_starts_monday=self.week_starts_monday;
        g.quick_slider_percent=self.quick_slider_percent;g.show_app_audio_routing=self.show_app_audio_routing;
        c.weather.units=self.temperature_units.into();c.weather.temperature_only=self.temperature_only;
    }
}

#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
enum Format{#[serde(rename="smooth-zfr.settings")]Settings}
#[derive(Clone,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire{
    format:Format,
    version:u32,
    #[serde(skip_serializing_if="Option::is_none")]
    appearance:Option<String>,
    #[serde(skip_serializing_if="Option::is_none")]
    layout:Option<Layout>,
    #[serde(skip_serializing_if="Option::is_none")]
    preferences:Option<Preferences>,
}
/// There is deliberately no public Deserialize or mutable wire field that
/// could bypass bounds and validation.
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Bundle(Wire);
impl Bundle {
    pub fn capture(c:&Config,pick:Selection)->Result<Self,Error>{
        if !pick.any(){return Err(Error::Empty);}
        let appearance=if pick.appearance{
            let captured=ThemeShare::capture(c,true);
            let code=captured.encode();
            // The compact encoding can sanitize unsupported local text; a
            // settings export must reject it instead of silently resetting.
            if ThemeShare::parse(&code).as_ref()!=Some(&captured){return Err(Error::InvalidValue);}
            Some(code)
        }else{None};
        Self::validated(Wire{format:Format::Settings,version:1,appearance,
            layout:pick.layout.then(||Layout::capture(c)),preferences:if pick.preferences{Some(Preferences::capture(c).ok_or(Error::InvalidValue)?)}else{None}})
    }
    fn validated(wire:Wire)->Result<Self,Error>{
        if wire.version!=1{return Err(Error::UnsupportedVersion);}
        if wire.appearance.is_none()&&wire.layout.is_none()&&wire.preferences.is_none(){return Err(Error::Empty);}
        if wire.layout.as_ref().is_some_and(|l|!l.valid())||wire.preferences.as_ref().is_some_and(|p|!p.valid()){
            return Err(Error::InvalidValue);
        }
        if let Some(code)=&wire.appearance{
            let Some(theme)=ThemeShare::parse(code)else{return Err(Error::InvalidValue);};
            if !theme.full()||theme.encode()!=*code{return Err(Error::InvalidValue);}
        }
        Ok(Self(wire))
    }
    pub fn decode(bytes:&[u8])->Result<Self,Error>{
        if bytes.len()>MAX_BYTES{return Err(Error::TooLarge);}
        let wire=serde_json::from_slice::<Wire>(bytes).map_err(|_|Error::Malformed)?;
        Self::validated(wire)
    }
    /// Bounded read of an already authorized stream. This function never
    /// opens a path. A future local file picker must supply the actual file.
    pub fn decode_reader(reader:impl std::io::Read)->Result<Self,Error>{
        use std::io::Read;
        let mut bytes=Vec::new();
        reader.take((MAX_BYTES+1) as u64).read_to_end(&mut bytes).map_err(|_|Error::Io)?;
        Self::decode(&bytes)
    }
    pub fn encode(&self)->Result<Vec<u8>,Error>{
        let bytes=serde_json::to_vec_pretty(&self.0).map_err(|_|Error::Malformed)?;
        if bytes.len()>MAX_BYTES{return Err(Error::TooLarge);}
        Ok(bytes)
    }
    pub fn selection(&self)->Selection{
        Selection{appearance:self.0.appearance.is_some(),layout:self.0.layout.is_some(),preferences:self.0.preferences.is_some()}
    }
    /// A preview caller may remove groups without reparsing or loading any
    /// other data. It cannot grant capabilities that weren't in the bundle.
    pub fn only(&self,pick:Selection)->Result<Self,Error>{
        let mut wire=self.0.clone();
        if !pick.appearance{wire.appearance=None;}
        if !pick.layout{wire.layout=None;}
        if !pick.preferences{wire.preferences=None;}
        Self::validated(wire)
    }
    pub fn preview(&self,c:&Config,revision:u64)->Result<Preview,Error>{
        Preview::new(c,self,revision)
    }
}

#[derive(Clone,PartialEq,Eq)]
struct LocalLayout{
    visible:Layout,
    // Captured locally for exact slot merge/undo, never serialized or exposed.
    actual_order:Vec<Island>,
}
#[derive(Clone,PartialEq,Eq)]
struct Scope{
    appearance:Option<ThemeShare>,
    layout:Option<LocalLayout>,
    preferences:Option<Preferences>,
}
impl Scope{
    fn capture(c:&Config,pick:Selection)->Option<Self>{
        let appearance=if pick.appearance{
            let share=ThemeShare::capture(c,true);
            if ThemeShare::parse(&share.encode()).as_ref()!=Some(&share){return None;}
            Some(share)
        }else{None};
        let layout=if pick.layout{
            let visible=Layout::capture(c);
            if !visible.valid()||c.bar.order.iter().copied().collect::<BTreeSet<_>>().len()!=c.bar.order.len(){return None;}
            Some(LocalLayout{visible,actual_order:c.bar.order.clone()})
        }else{None};
        let preferences=if pick.preferences{Some(Preferences::capture(c)?)}else{None};
        if preferences.as_ref().is_some_and(|p|!p.valid()){return None;}
        Some(Self{appearance,layout,preferences})
    }
    fn selection(&self)->Selection{
        Selection{appearance:self.appearance.is_some(),layout:self.layout.is_some(),preferences:self.preferences.is_some()}
    }
    fn apply(&self,c:&mut Config){
        if let Some(appearance)=&self.appearance{appearance.clone().apply(c);}
        if let Some(layout)=&self.layout{
            layout.visible.apply_geometry(c);c.bar.order.clone_from(&layout.actual_order);
        }
        if let Some(preferences)=&self.preferences{preferences.apply(c);}
        // Never call global Config::repair() or replace the profile; that
        // could mutate unrelated local membership, settings or migration.
    }
}

/// Safe before/after details for an explicit preview renderer. Appearance
/// is the existing SZ2-only object, so it cannot expose the local font.
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Changes{
    pub appearance:Option<(ThemeShare,ThemeShare)>,
    pub layout:Option<(Layout,Layout)>,
    pub preferences:Option<(Preferences,Preferences)>,
}
impl Changes {
    pub fn empty(&self)->bool{self.appearance.is_none()&&self.layout.is_none()&&self.preferences.is_none()}
}
/// In-memory only transaction; no raw configuration and no persisted preview.
/// The caller must pass a nonzero *settings* revision and retire it on a
/// workspace/display/profile switch or any imported-scope edit.
pub struct Preview{
    before:Scope,
    after:Scope,
    revision:u64,
    ignored_widgets:usize,
}
impl Preview {
    fn usable_revision(n:u64)->bool{n!=0&&n!=u64::MAX}
    fn new(c:&Config,bundle:&Bundle,revision:u64)->Result<Self,Error>{
        if !Self::usable_revision(revision){return Err(Error::Stale);}
        let before=Scope::capture(c,bundle.selection()).ok_or(Error::InvalidValue)?;
        let mut after=before.clone();
        if let Some(code)=&bundle.0.appearance{after.appearance=Some(ThemeShare::parse(code).ok_or(Error::InvalidValue)?);}
        let mut ignored_widgets=0;
        if let (Some(layout),Some(local))=(&bundle.0.layout,&mut after.layout){
            let next=layout.order_on(&local.actual_order).ok_or(Error::InvalidValue)?;
            ignored_widgets=layout.order.iter().filter(|i|!local.actual_order.contains(&i.island())).count();
            local.visible=layout.clone();
            local.visible.order=next.iter().copied().filter_map(BuiltIn::of).collect();
            local.actual_order=next;
        }
        if let Some(prefs)=&bundle.0.preferences{
            if prefs.language.supported().is_none(){return Err(Error::InvalidValue);}
            after.preferences=Some(prefs.clone());
        }
        Ok(Self{before,after,revision,ignored_widgets})
    }
    pub fn changes(&self)->Changes{
        let appearance=self.before.appearance.as_ref().zip(self.after.appearance.as_ref())
            .filter(|(a,b)|a!=b).map(|(a,b)|(a.clone(),b.clone()));
        let layout=self.before.layout.as_ref().zip(self.after.layout.as_ref())
            .filter(|(a,b)|a!=b).map(|(a,b)|(a.visible.clone(),b.visible.clone()));
        let preferences=self.before.preferences.as_ref().zip(self.after.preferences.as_ref())
            .filter(|(a,b)|a!=b).map(|(a,b)|(a.clone(),b.clone()));
        Changes{appearance,layout,preferences}
    }
    /// Source-only optional islands that will not be enabled on this PC.
    pub fn ignored_widgets(&self)->usize{self.ignored_widgets}
    pub fn current(&self,c:&Config,revision:u64)->bool{
        Self::usable_revision(revision)&&revision==self.revision
            &&Scope::capture(c,self.before.selection()).as_ref()==Some(&self.before)
    }
    /// Explicit confirmed Apply, never on decode or preview. Safety holds
    /// even if an unrelated local setting changed since the preview.
    pub fn apply(&self,c:&mut Config,revision:u64)->bool{
        if !self.current(c,revision)||self.before==self.after||self.after.preferences.as_ref().is_some_and(|p|p.language.supported().is_none()){return false;}
        self.after.apply(c);
        true
    }
    /// An exact observed successful commit may yield an Undo in its own
    /// newer revision. It cannot restore unrelated or changed live settings.
    pub fn inverse(&self,c:&Config,new_revision:u64)->Option<Self>{
        (Self::usable_revision(new_revision)&&new_revision>self.revision&&self.before!=self.after
            &&Scope::capture(c,self.after.selection()).as_ref()==Some(&self.after))
            .then(||Self{before:self.after.clone(),after:self.before.clone(),revision:new_revision,ignored_widgets:0})
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::config::{Appearance,BatteryPin,DisplayPanels,HeadsetControlApproval,IslandAnchor,IslandPosition,Seat,TrayGroup};
    use serde_json::{json,Value};

    fn private_profile(marker:&str)->Config{
        let mut c=Config::default();
        let private=|kind:&str|format!("PRIVATE-{marker}-{kind}");
        c.general.name=private("name");
        c.general.shortcuts.set(crate::custom_shortcuts::Action::Sound,"Ctrl+Shift+F1").unwrap();
        c.look.font=private("font");
        c.bar.pins=Some(vec![private("dock")]);c.bar.start_pins=Some(vec![private("start")]);
        c.bar.dock_unpinned=vec![private("unpinned")];
        c.bar.start_local_hidden=vec![private("hidden")];
        c.bar.icons.insert(private("icon-id"),private("icon-path"));
        c.bar.folders.insert(private("folder"),vec![private("folder-app")]);
        c.bar.avatar=private("avatar");
        c.bar.battery_pins=vec![BatteryPin{name:private("battery-name"),id:Some(private("battery-id"))}];
        c.bar.headsetcontrol=Some(HeadsetControlApproval{path:private("executable"),sha256:"01".repeat(32)});
        c.bar.tray_groups=vec![TrayGroup{id:91,icons:vec![private("tray-app")]}];
        c.bar.order=vec![Island::Status,Island::TrayGroup(91),Island::Pill,Island::Memory,Island::Apps,Island::Network];
        c.bar.positions.push(IslandPosition{island:Island::TrayGroup(91),anchor:IslandAnchor::Left});
        c.bar.tray_order=vec![private("tray-order")];
        c.bar.status_order=serde_json::from_value(json!(["clock",format!("battery:{}",private("battery-id"))])).unwrap();
        c.bar.displays.insert(private("display-name"),DisplayPanels{hidden:vec![Island::Network],local_apps:true,..Default::default()});
        c.search.project_folders=vec![private("path")];
        c.feeds.github=private("repo");
        c.feeds.calendars=vec![format!("https://example.invalid/{}",private("calendar-secret"))];
        c.ai.sources=vec![private("source-url")];
        c.ai.accounts.insert(private("account"),Seat::Hidden);
        c.games.exes=vec![private("game")];
        c.alerts.muted=vec![private("notification-id")];
        c.saved_themes.insert(private("saved-theme"),Appearance::capture(&c));
        c.save_workspace(private("workspace"));
        c
    }
    fn bundle_fixture()->Bundle{
        let mut source=private_profile("export");
        Appearance::preset(14).apply(&mut source);
        source.look.font="PRIVATE-export-current-font".into();
        source.bar.edge=Edge::Top;
        source.bar.edge_offset=25;
        source.bar.panel_radius=9;
        source.bar.order=vec![Island::Apps,Island::Ai,Island::Memory,Island::Status,Island::Pill,Island::TrayGroup(91)];
        source.general.language=Lang::Ru;source.general.clock_seconds=true;
        source.general.status_date=DateShows::Full;
        source.general.scale_percent=Some(115);
        source.weather.units=Units::Fahrenheit;
        Bundle::capture(&source,Selection::ALL).unwrap()
    }
    #[test]
    fn exact_allowlist_contains_no_private_profile_text_or_dynamic_ids(){
        let bytes=bundle_fixture().encode().unwrap();
        assert!(bytes.len()<MAX_BYTES);
        let text=std::str::from_utf8(&bytes).unwrap();
        assert!(!text.contains("PRIVATE"));
        for forbidden in ["https","tray-group","calendar-secret","headsetcontrol","shortcuts","workspace","font","avatar","accounts","pins","display-name"]{
            assert!(!text.contains(forbidden),"{forbidden}");
        }
        let v:Value=serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v.as_object().unwrap().len(),5);
        assert!(v["appearance"].as_str().unwrap().starts_with("SZ2-"));
        assert_eq!(Bundle::decode(&bytes).unwrap().encode().unwrap(),bytes);
        assert_eq!(Bundle::decode_reader(&bytes[..]).unwrap(),Bundle::decode(&bytes).unwrap());
    }
    #[test]
    fn preview_merge_and_exact_inverse_preserve_all_target_private_state(){
        let original=private_profile("target");
        let mut target=original.clone();
        let bundle=bundle_fixture();
        let preview=bundle.preview(&target,10).unwrap();
        assert_eq!(target,original,"decode and preview must be side-effect free");
        assert_eq!(preview.ignored_widgets(),1); // Ai was not on the target
        let changes=preview.changes();
        assert!(changes.appearance.is_some()&&changes.layout.is_some()&&changes.preferences.is_some());
        // A separate local change (the bundle has no authority over it).
        target.general.name="new private owner name".into();
        let before=target.clone();
        assert!(preview.apply(&mut target,10));
        assert_eq!(target.bar.order,vec![Island::Apps,Island::TrayGroup(91),Island::Memory,Island::Status,Island::Pill,Island::Network]);
        assert!(!target.bar.order.contains(&Island::Ai));
        assert_eq!(target.bar.edge,Edge::Top);
        assert_eq!(target.general.language,Lang::Ru);
        assert_eq!(target.general.scale_percent,Some(115));
        assert_eq!(target.general.name,before.general.name);
        assert_eq!(target.look.font,before.look.font);
        assert_eq!(target.general.shortcuts,before.general.shortcuts);
        assert_eq!(target.bar.pins,before.bar.pins);
        assert_eq!(target.bar.start_pins,before.bar.start_pins);
        assert_eq!(target.bar.start_local_hidden,before.bar.start_local_hidden);
        assert_eq!(target.bar.dock_unpinned,before.bar.dock_unpinned);
        assert_eq!(target.bar.folders,before.bar.folders);
        assert_eq!(target.bar.positions,before.bar.positions);
        assert_eq!(target.bar.displays,before.bar.displays);
        assert_eq!(target.bar.status_order,before.bar.status_order);
        assert_eq!(target.bar.tray_groups,before.bar.tray_groups);
        assert_eq!(target.bar.tray_order,before.bar.tray_order);
        assert_eq!(target.bar.battery_pins,before.bar.battery_pins);
        assert_eq!(target.bar.headsetcontrol,before.bar.headsetcontrol);
        assert_eq!(target.feeds,before.feeds);
        assert_eq!(target.search,before.search);
        assert_eq!(target.ai,before.ai);
        assert_eq!(target.alerts,before.alerts);
        assert_eq!(target.saved_themes,before.saved_themes);
        assert_eq!(target.workspaces,before.workspaces);
        let undo=preview.inverse(&target,11).unwrap();
        target.feeds.calendars.push("https://example.invalid/new-private-calendar".into());
        let mut expected=before.clone();
        expected.feeds.calendars=target.feeds.calendars.clone();
        assert!(undo.apply(&mut target,11));
        assert_eq!(target,expected);
    }
    #[test]
    fn stale_revision_or_dirty_target_layout_cannot_apply_or_undo(){
        let bundle=bundle_fixture();
        let original=private_profile("stale");
        let mut target=original.clone();
        let preview=bundle.preview(&target,22).unwrap();
        assert!(!preview.apply(&mut target,23));
        assert_eq!(target,original);
        // Detaching another local group changes the actual target slots even
        // if the exported relative built-in list would have looked the same.
        target.bar.order.insert(1,Island::TrayGroup(92));
        let changed=target.clone();
        assert!(!preview.apply(&mut target,22));
        assert_eq!(target,changed);
        target=original.clone();
        assert!(preview.apply(&mut target,22));
        assert!(preview.inverse(&target,22).is_none());
        let undo=preview.inverse(&target,23).unwrap();
        target.general.clock_seconds=false;
        let changed=target.clone();
        assert!(!undo.apply(&mut target,23));
        assert_eq!(target,changed);
        assert_eq!(bundle.preview(&target,0).err(),Some(Error::Stale));
        assert_eq!(bundle.preview(&target,u64::MAX).err(),Some(Error::Stale));
    }
    #[test]
    fn appearance_only_and_noop_cannot_change_existing_workspace_or_layout(){
        let bundle=bundle_fixture().only(Selection{appearance:true,layout:false,preferences:false}).unwrap();
        let mut c=private_profile("selected");let before=c.clone();
        let preview=bundle.preview(&c,1).unwrap();
        assert!(preview.changes().layout.is_none()&&preview.changes().preferences.is_none());
        let mut expected=before.clone();
        ThemeShare::parse(bundle.0.appearance.as_deref().unwrap()).unwrap().apply(&mut expected);
        assert!(preview.apply(&mut c,1));
        assert_eq!(c,expected);
        let noop=bundle.preview(&c,2).unwrap();
        assert!(noop.changes().empty());
        assert!(!noop.apply(&mut c,2));
        assert!(noop.inverse(&c,3).is_none());
    }
    #[test]
    fn invalid_or_forward_shape_is_never_an_import_of_the_actual_config(){
        let good=bundle_fixture().encode().unwrap();
        let raw:Value=serde_json::from_slice(&good).unwrap();
        for change in [
            ("version",json!(2)),("format",json!("different")),("calendar",json!("https://example.invalid/secret")),
            ("appearance",json!("SZ1-D-_-_-_-_-_-_")),("appearance",json!("https://example.invalid/secret")),
            ("layout",json!({})),("preferences",json!({})),
        ]{
            let mut bad=raw.clone();bad[change.0]=change.1;
            assert!(Bundle::decode(&serde_json::to_vec(&bad).unwrap()).is_err());
        }
        let mut bad=raw.clone();bad["layout"]["order"][0]=json!({"tray-group":91});
        assert!(Bundle::decode(&serde_json::to_vec(&bad).unwrap()).is_err());
        let mut bad=raw.clone();bad["layout"]["icon_size"]=json!(999);
        assert!(Bundle::decode(&serde_json::to_vec(&bad).unwrap()).is_err());
        let mut bad=raw.clone();bad["layout"]["order"]=json!(["status","pill","apps","status"]);
        assert!(Bundle::decode(&serde_json::to_vec(&bad).unwrap()).is_err());
        let mut bad=raw.clone();bad["layout"]["order"]=json!(["status","pill"]);
        assert!(Bundle::decode(&serde_json::to_vec(&bad).unwrap()).is_err());
        let mut bad=raw.clone();bad["preferences"]["calendar_url"]=json!("https://example.invalid/secret");
        assert!(Bundle::decode(&serde_json::to_vec(&bad).unwrap()).is_err());
        let mut bad=raw.clone();bad["preferences"]["scale"]=json!({"kind":"named","size":"normal","unexpected":true});
        assert!(Bundle::decode(&serde_json::to_vec(&bad).unwrap()).is_err());
        let duplicate=String::from_utf8(good).unwrap().replacen("\"version\": 1","\"version\": 1, \"version\": 1",1);
        assert!(Bundle::decode(duplicate.as_bytes()).is_err());
        assert_eq!(Bundle::decode_reader(&vec![b'x';MAX_BYTES+1][..]),Err(Error::TooLarge));
        assert!(Bundle::decode(&[0xff,0xff]).is_err());
        assert!(Bundle::decode(b"{\"format\":\"smooth-zfr.settings\",\"version\":1}").is_err());
        assert!(Bundle::decode(toml::to_string(&private_profile("actual-config")).unwrap().as_bytes()).is_err());
    }
    #[test]
    fn locale_values_neither_fall_back_nor_silently_expand(){
        for lang in Lang::ALL {
            let code=PortableLanguage::capture(*lang).unwrap();
            assert_eq!(code.supported(),Some(*lang));
        }
        let mut wire=bundle_fixture().0;
        wire.preferences.as_mut().unwrap().language=PortableLanguage::Uk;
        let bundle=Bundle::validated(wire).unwrap();
        let current=private_profile("language");
        if Lang::from_code("uk").is_none(){
            assert_eq!(bundle.preview(&current,7).err(),Some(Error::InvalidValue));
            let visual=bundle.only(Selection{appearance:true,layout:true,preferences:false}).unwrap();
            assert!(visual.preview(&current,7).is_ok());
        }else{assert!(bundle.preview(&current,7).is_ok());}
    }
    #[test]
    fn invalid_local_appearance_is_rejected_without_serializing_its_contents(){
        let mut c=Config::default();c.look.accent="https://example.invalid/private-source".into();
        assert_eq!(Bundle::capture(&c,Selection::ALL).err(),Some(Error::InvalidValue));
        c.look.accent="windows".into();
        assert!(Bundle::capture(&c,Selection::ALL).is_ok());
    }
}
