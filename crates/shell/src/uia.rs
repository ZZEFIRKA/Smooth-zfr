//! What screen readers and other tools see: every screen is a small tree of groups with buttons,
//! switches, sliders and fields in them.
//!
//! The answers come from a copy of what is shown, made after every repaint and repositioned after pointer scrolling. A question
//! never has to wait for the program or look into it halfway through a change.
// The names of the constants come from Windows.
#![allow(non_upper_case_globals)]
use crate::app::App;
use crate::overlay::Slot;
use crate::state::{Field, State, What};
use crate::surface::{Place,Surface};
use crate::ui::{Role, Spot};
use crate::win::{self, Ev};
use smooth_core::config::Island;
use smooth_core::accessibility::{self,Part,Surface as AccessSurface};
use smooth_core::Rect;
use smooth_platform::util::{hwnd, id as handle};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_I4};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

/// What somebody wants from a place.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Press(Option<crate::search_identity::ActivationKey>,Role),
    Focus(Option<crate::search_identity::ActivationKey>,Role),
    Value(Option<crate::search_identity::ActivationKey>,f32),
    Text(Option<crate::search_identity::ActivationKey>,TextValue),
}
impl Ask {
    pub fn matches(&self,current:&Option<crate::search_identity::ActivationKey>,role:Role)->bool{
        // Check the original capability as well as the target: a generic
        // Button and Toggle may share the same None key after a repaint.
        let (key,expected)=match self{
            Self::Press(key,role)|Self::Focus(key,role)=>(key,*role),
            Self::Value(key,_)=>(key,Role::Slider),
            Self::Text(key,_)=>(key,Role::Field),
        };
        key==current && std::mem::discriminant(&expected)==std::mem::discriminant(&role)
    }
}
/// Owned queued UIA text may contain a password. Never expose it through
/// Debug; erase it on stale/missing provider delivery unless moved to a field.
#[derive(Clone,PartialEq)]
pub struct TextValue(String);
impl TextValue {
    fn new(value:String)->Self{Self(value)}
    pub fn into_string(mut self)->String{std::mem::take(&mut self.0)}
}
impl std::fmt::Debug for TextValue {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.write_str("TextValue(<redacted>)")}
}
impl Drop for TextValue {
    fn drop(&mut self){smooth_platform::net::discard_wifi_password(Some(std::mem::take(&mut self.0)));}
}

#[derive(Clone)]
struct Node {
    id: usize,
    /// The group it is in; 0 for groups.
    parent: usize,
    name: String,
    role: Option<Role>,
    // Snapshot the immutable search action alongside the positional UIA id.
    search: Option<crate::search_identity::ActivationKey>,
    /// In pixels of the window.
    r: Rect,
    value: f32,
    text: Option<String>,
    secret: bool,
    hidden: bool,
}

#[derive(Clone,Default)]
struct Snap {
    nodes: Vec<Node>,
    focus: usize,
    /// Composition authority for position-only body scroll updates.
    body_epochs: HashMap<usize,u64>,
}
impl Snap {
    fn node(&self, id: usize) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }
    fn kids(&self, id: usize) -> impl DoubleEndedIterator<Item = &Node> {
        self.nodes.iter().filter(move |n| n.parent == id)
    }
}

thread_local! {
    static SNAPS: RefCell<HashMap<isize, Rc<Snap>>> = RefCell::default();
    /// What was chosen in a list last time, so that a change is said once.
    static CHOSEN: RefCell<String> = RefCell::default();
}
fn snap(win: isize) -> Rc<Snap> {
    SNAPS.with_borrow(|s| s.get(&win).cloned().unwrap_or_default())
}

// Exact surface including dynamic TrayGroup(u16), and body/chrome part.
fn surface_id(slot:Slot)->AccessSurface {
    match slot{Slot::Menu=>AccessSurface::Menu,Slot::Sheet=>AccessSurface::Sheet,
        Slot::Pop=>AccessSurface::Pop,Slot::Bar(i)=>AccessSurface::Bar(i)}
}
fn encode(slot:Slot,place:Place)->Option<usize>{
    let part=match place{Place::Chrome(i)=>Part::Chrome(i),Place::Body(i)=>Part::Body(i)};
    accessibility::encode(surface_id(slot),part)
}
pub fn decode(id:usize)->Option<(Slot,Place)>{
    let (slot,part)=accessibility::decode(id)?;
    let slot=match slot{AccessSurface::Menu=>Slot::Menu,AccessSurface::Sheet=>Slot::Sheet,
        AccessSurface::Pop=>Slot::Pop,AccessSurface::Bar(i)=>Slot::Bar(i)};
    let place=match part{Part::Chrome(i)=>Place::Chrome(i),Part::Body(i)=>Place::Body(i),Part::Group=>return None};
    Some((slot,place))
}
pub fn spot_key(st:&State,monitor:isize,slot:Slot,spot:&Spot,guard:Option<&crate::search_identity::MenuGuard>)
    ->Option<crate::search_identity::ActivationKey>{
    if !spot.native_tray_snapshot_current(st){return None;}
    match slot{
        Slot::Bar(Island::TrayGroup(id))=>crate::search_identity::tray_access(st,monitor,id,Some(&spot.act),spot.drag.as_deref()),
        _ if crate::search_identity::status_headset_spot(slot,spot)=>crate::search_identity::status_tray_access(st,monitor,spot),
        Slot::Bar(Island::Status) if spot.status.is_some()=>crate::search_identity::status_access(monitor,spot),
        _ if matches!(spot.act,crate::state::Act::Tray(_))=>crate::search_identity::raw_tray_access(st,monitor,slot,spot,false),
        _=>crate::search_identity::activation_key(&spot.act,guard),
    }
}
fn group_key(st:&State,monitor:isize,slot:Slot)->Option<crate::search_identity::ActivationKey>{
    match slot{Slot::Bar(Island::TrayGroup(id))=>crate::search_identity::tray_access(st,monitor,id,None,None),_=>None}
}
fn role_kind(role:Option<Role>)->Option<std::mem::Discriminant<Role>>{role.map(|r|std::mem::discriminant(&r))}

fn spot_role(st:&State,slot:Slot,spot:&Spot,key:&Option<crate::search_identity::ActivationKey>)->Role {
    let bound_tray=matches!(slot,Slot::Bar(Island::TrayGroup(_)))
        || crate::search_identity::status_headset_spot(slot,spot);
    if bound_tray&&key.is_none(){Role::Label}else{spot.navigation_role(st)}
}

/// Wheel, rail, Page keys and direct touch can move a body without a later
/// Draw. Update existing accessibility geometry on that exact composition;
/// do not create an action/provider, change focus, or announce a choice.
pub(crate) fn body_scrolled(a:&App,n:usize,slot:Slot,before:f32) {
    let Some(s)=a.screens.get(n).filter(|s|s.profile_inputs_ready())else{return;};
    if matches!(slot,Slot::Bar(i) if !s.side.shows(i)||!a.st.bar_shows(s.m.id,i)){return;}
    let Some(surface)=s.surface(slot)else{return;};
    reposition_body(s.input,slot,surface,s.scale,&a.st,s.m.id,a.search_menu_for(slot),before);
}

fn reposition_body(win:isize,slot:Slot,surface:&Surface,scale:f32,st:&State,monitor:isize,
    guard:Option<&crate::search_identity::MenuGuard>,before:f32) {
    let after=surface.page.offset_y();
    if !before.is_finite()||!after.is_finite()||before==after||surface.scroll_epoch==0{return;}
    let Some(group)=accessibility::encode(surface_id(slot),Part::Group)else{return;};
    let px=|r:Rect|crate::surface::px(r.offset(surface.rect.x,surface.rect.y),scale);
    SNAPS.with_borrow_mut(|snaps|{
        let Some(shared)=snaps.get_mut(&win)else{return;};
        if shared.body_epochs.get(&group)!=Some(&surface.scroll_epoch){return;}
        let snap=Rc::make_mut(shared);
        // Keep the installed key, role, name and text. If a lazy strip
        // recomposed a different row, retire that position until Draw can
        // issue a new snapshot; don't attach its bounds to an old target.
        snap.nodes.retain_mut(|node|{
            if node.parent!=group{return true;}
            let Some((_,place @ Place::Body(_)))=decode(node.id)else{return true;};
            let (Some(spot),Some(r))=(surface.page.spot(place),surface.page.place(place))else{return false;};
            let key=spot_key(st,monitor,slot,spot,guard);
            let name_matches=if spot.detail.is_empty(){node.name==spot.label}
                else{node.name.strip_prefix(spot.label.as_str()).and_then(|s|s.strip_prefix(", "))==Some(spot.detail.as_str())};
            if node.search!=key||role_kind(node.role)!=role_kind(Some(spot_role(st,slot,spot,&key)))||!name_matches{return false;}
            node.r=px(r);
            node.hidden=!surface.page.in_view(r);
            true
        });
        if snap.focus!=0&&snap.node(snap.focus).is_none(){snap.focus=0;}
    });
}

/// Copy what is shown now.
pub fn publish(a: &App) {
    let all = a.screens.iter().map(|s| {
        let mut out = Snap::default();
        let slots = [Slot::Menu, Slot::Sheet, Slot::Pop].into_iter().chain(s.bar.iter().map(|b| Slot::Bar(b.0)));
        for slot in slots {
            if !s.profile_inputs_ready(){continue;}
            let Some(f) = s.surface(slot).filter(|_| !matches!(slot, Slot::Bar(i) if !s.side.shows(i)||!a.st.bar_shows(s.m.id,i))) else { continue };
            let Some(group)=accessibility::encode(surface_id(slot),Part::Group) else{continue;};
            let group_search=group_key(&a.st,s.m.id,slot);
            if matches!(slot,Slot::Bar(Island::TrayGroup(_))) && group_search.is_none(){continue;}
            let px = |r: Rect| crate::surface::px(r, s.scale);
            let node = Node { id:group,parent:0,name:crate::views::title(&a.st,&f.what),role:None,search:group_search,r:px(f.rect),value:0.,text:None,secret:false,hidden:false };
            out.nodes.push(node.clone());
            if f.page.has_scroll_body(){out.body_epochs.insert(group,f.scroll_epoch);}
            for p in f.page.order() {
                let (Some(spot), Some(r)) = (f.page.spot(p), f.page.place(p)) else { continue };
                let field=a.st.field_for_action(&spot.act);
                let Some(id)=encode(slot,p) else{continue;};
                let search=spot_key(&a.st,s.m.id,slot,spot,a.search_menu_for(slot));
                let role=spot_role(&a.st,slot,spot,&search);
                if role.focusable() && field.is_some() && field==a.st.field {out.focus=id;}
                let hidden = matches!(p, Place::Body(_)) && !f.page.in_view(r);
                out.nodes.push(Node {
                    id,
                    parent: group,
                    name: if spot.detail.is_empty() { spot.label.clone() } else { format!("{}, {}", spot.label, spot.detail) },
                    role: Some(role),search,
                    r: px(r.offset(f.rect.x, f.rect.y)),
                    value: spot.value,
                    text: field.map(|x| if x == Field::WifiPassword { String::new() } else { a.st.draft(x).to_string() }),
                    secret: field == Some(Field::WifiPassword),
                    hidden,
                });
            }
        }
        if let Some((_, slot, p)) = a.focus.filter(|f| f.0 == s.input) {
            if let Some(id)=encode(slot,p).filter(|&id|out.node(id).is_some_and(|n|n.role.is_some_and(Role::focusable))){out.focus=id;}
        }
        (s.input, Rc::new(out))
    });
    let all: HashMap<_, _> = all.collect();
    SNAPS.set(all);
    // The keyboard stays in the field while the arrows move through a list: say what is chosen.
    let chosen = match a.panel() {
        Some(What::Start) => a.st.results.get(a.st.selected).map(|h| format!("{}, {}", h.title, h.kind)),
        Some(What::Clips) => a.st.clips.get(a.st.selected).and_then(|id| a.st.stash.fresh(*id,std::time::Instant::now())).map(|i|crate::views::clips::title(i,a.st.cfg.alerts.mask_codes)),
        Some(What::Switcher) => a.st.switch.get(a.st.switch_selected).and_then(|h| a.st.wins.iter().find(|w| w.hwnd == *h)).map(|w| w.title.clone()),
        _ => None,
    };
    let chosen = chosen.unwrap_or_default();
    if CHOSEN.with_borrow(|c| *c != chosen) {
        announce(a, &chosen);
        CHOSEN.set(chosen);
    }
}
/// Say something that has no place of its own, such as a notification.
pub fn announce(a: &App, text: &str) {
    if text.is_empty() || !listening() {
        return;
    }
    if let Some(s) = a.screens.iter().find(|s| s.m.id == a.st.monitor) {
        let root: IRawElementProviderSimple = Root { win: s.input }.into();
        unsafe {
            let _ = UiaRaiseNotificationEvent(&root, NotificationKind_Other, NotificationProcessing_ImportantMostRecent, &BSTR::from(text), &BSTR::from("smooth"));
        }
    }
}
fn listening() -> bool {
    unsafe { UiaClientsAreListening().as_bool() }
}
/// The keyboard is somewhere else now.
pub fn focused(a:&App){
    if let Some((win,slot,p))=a.focus{focused_place(a,win,slot,p);}
}
/// A newly revealed text field has a caret rather than a separate focus ring.
pub fn focused_place(a:&App,win:isize,slot:Slot,p:Place){
    if listening(){
        publish(a);
        let snap=snap(win);
        if let Some(n)=encode(slot,p).and_then(|id|snap.node(id)).filter(|n|n.role.is_some_and(Role::focusable)){
            let it:IRawElementProviderSimple=Item::new(win,n).into();
            unsafe{let _=UiaRaiseAutomationEvent(&it,UIA_AutomationFocusChangedEventId);}
        }
    }
}
/// The window is about to go.
pub fn forget(win: isize) {
    if SNAPS.with_borrow_mut(|s| s.remove(&win)).is_some() {
        unsafe {
            UiaReturnRawElementProvider(hwnd(win), WPARAM(0), LPARAM(0), None);
        }
    }
}

pub fn answer(h: HWND, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    let win = handle(h);
    if l.0 as i32 != UiaRootObjectId || !SNAPS.with_borrow(|s| s.contains_key(&win)) {
        return None;
    }
    let root: IRawElementProviderSimple = Root { win }.into();
    Some(unsafe { UiaReturnRawElementProvider(h, w, l, &root) })
}

fn missing() -> Error {
    Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))
}
/// "There is none" is not an error, but this is how it is said.
fn nothing<T>() -> Result<T> {
    Err(Error::empty())
}
fn on_screen(win: isize, r: Rect) -> UiaRect {
    let mut w = RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd(win), &mut w);
    }
    UiaRect { left: (w.left as f32 + r.x) as f64, top: (w.top as f32 + r.y) as f64, width: r.w as f64, height: r.h as f64 }
}
fn ask(win: isize, id: usize, a: Ask) {
    win::push(Ev::Ask(win, id, a));
    // The question may have come in the middle of waiting; look at the list again.
    win::nudge(win);
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IRawElementProviderFragmentRoot)]
struct Root {
    win: isize,
}
impl IRawElementProviderSimple_Impl for Root_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
    }
    fn GetPatternProvider(&self, _: UIA_PATTERN_ID) -> Result<IUnknown> {
        nothing()
    }
    fn GetPropertyValue(&self, p: UIA_PROPERTY_ID) -> Result<VARIANT> {
        Ok(match p {
            UIA_NamePropertyId => VARIANT::from(smooth_core::APP),
            UIA_ControlTypePropertyId => VARIANT::from(UIA_PaneControlTypeId.0),
            UIA_IsKeyboardFocusablePropertyId => VARIANT::from(true),
            _ => VARIANT::default(),
        })
    }
    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        unsafe { UiaHostProviderFromHwnd(hwnd(self.win)) }
    }
}
impl IRawElementProviderFragment_Impl for Root_Impl {
    fn Navigate(&self, d: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let s = snap(self.win);
        let to = match d {
            NavigateDirection_FirstChild => s.kids(0).next(),
            NavigateDirection_LastChild => s.kids(0).next_back(),
            _ => None,
        };
        to.map(|n| Item::new(self.win, n).into()).ok_or(Error::empty())
    }
    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }
    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let mut w = RECT::default();
        unsafe { GetWindowRect(hwnd(self.win), &mut w)? };
        Ok(UiaRect { left: w.left as f64, top: w.top as f64, width: (w.right - w.left) as f64, height: (w.bottom - w.top) as f64 })
    }
    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }
    fn SetFocus(&self) -> Result<()> {
        Ok(())
    }
    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(Root { win: self.win }.into())
    }
}
impl IRawElementProviderFragmentRoot_Impl for Root_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let zero = on_screen(self.win, Rect::default());
        let (x, y) = ((x - zero.left) as f32, (y - zero.top) as f32);
        let s = snap(self.win);
        // The groups come from the top layer down, and later places lie above earlier ones.
        let group = s.kids(0).find(|g| g.r.contains(x, y));
        let hit = group.map(|g| s.kids(g.id).rfind(|n| !n.hidden && n.r.contains(x, y)).unwrap_or(g));
        hit.map(|n| Item::new(self.win, n).into()).ok_or(Error::empty())
    }
    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let s = snap(self.win);
        s.node(s.focus).map(|n| Item::new(self.win, n).into()).ok_or(Error::empty())
    }
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IInvokeProvider, IToggleProvider, ISelectionItemProvider, IRangeValueProvider, IValueProvider)]
struct Item {
    win:isize,id:usize,search:Option<crate::search_identity::ActivationKey>,role:Option<Role>,
}
impl Item {
    fn new(win:isize,node:&Node)->Item{
        Item{win,id:node.id,search:node.search.clone(),role:node.role}
    }
    fn same_node(&self,n:&Node)->bool{n.search==self.search && role_kind(n.role)==role_kind(self.role)}
    fn get<T>(&self,f:impl FnOnce(&Node)->T)->Result<T>{
        snap(self.win).node(self.id).filter(|n|self.same_node(n)).map(f).ok_or_else(missing)
    }
    fn again(&self)->Item{
        Item{win:self.win,id:self.id,search:self.search.clone(),role:self.role}
    }
    fn press(&self,accepts:impl FnOnce(Role)->bool)->Result<()>{
        let Some(role)=self.get(|n|n.role)?.filter(|role|accepts(*role)) else{return Err(E_INVALIDARG.into());};
        ask(self.win,self.id,Ask::Press(self.search.clone(),role));
        Ok(())
    }
}
impl IRawElementProviderSimple_Impl for Item_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
    }
    fn GetPatternProvider(&self, p: UIA_PATTERN_ID) -> Result<IUnknown> {
        let role = self.get(|n| n.role)?;
        match (p, role) {
            (UIA_InvokePatternId, Some(Role::Button | Role::Radio(_))) => IInvokeProvider::from(self.again()).cast(),
            (UIA_TogglePatternId, Some(Role::Toggle(_))) => IToggleProvider::from(self.again()).cast(),
            (UIA_SelectionItemPatternId, Some(Role::Radio(_))) => ISelectionItemProvider::from(self.again()).cast(),
            (UIA_RangeValuePatternId, Some(Role::Slider)) => IRangeValueProvider::from(self.again()).cast(),
            (UIA_ValuePatternId, Some(Role::Field)) => IValueProvider::from(self.again()).cast(),
            _ => nothing(),
        }
    }
    fn GetPropertyValue(&self, p: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let focus = snap(self.win).focus == self.id;
        self.get(|n| match p {
            UIA_NamePropertyId => VARIANT::from(n.name.as_str()),
            UIA_ControlTypePropertyId => VARIANT::from(
                match n.role {
                    None => UIA_GroupControlTypeId,
                    Some(Role::Button) => UIA_ButtonControlTypeId,
                    Some(Role::Toggle(_)) => UIA_CheckBoxControlTypeId,
                    Some(Role::Radio(_)) => UIA_RadioButtonControlTypeId,
                    Some(Role::Slider) => UIA_SliderControlTypeId,
                    Some(Role::Field) => UIA_EditControlTypeId,
                    Some(Role::Label | Role::Context) => UIA_TextControlTypeId,
                }
                .0,
            ),
            UIA_IsKeyboardFocusablePropertyId => VARIANT::from(n.role.is_some_and(Role::focusable)),
            UIA_HasKeyboardFocusPropertyId => VARIANT::from(focus),
            UIA_IsEnabledPropertyId | UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId => VARIANT::from(true),
            UIA_IsOffscreenPropertyId => VARIANT::from(n.hidden),
            UIA_IsPasswordPropertyId => VARIANT::from(n.secret),
            UIA_AutomationIdPropertyId => VARIANT::from(format!("{:x}", n.id).as_str()),
            _ => VARIANT::default(),
        })
    }
    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        nothing()
    }
}
impl IRawElementProviderFragment_Impl for Item_Impl {
    fn Navigate(&self, d: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let s = snap(self.win);
        let me = s.node(self.id).filter(|n|self.same_node(n)).ok_or_else(missing)?;
        let near = |by: isize| {
            let all: Vec<&Node> = s.kids(me.parent).collect();
            let i = all.iter().position(|n| n.id == me.id)?;
            all.get(i.checked_add_signed(by)?).copied()
        };
        let to = match d {
            NavigateDirection_Parent if me.parent == 0 => return Ok(Root { win: self.win }.into()),
            NavigateDirection_Parent => s.node(me.parent),
            NavigateDirection_NextSibling => near(1),
            NavigateDirection_PreviousSibling => near(-1),
            NavigateDirection_FirstChild => s.kids(me.id).next(),
            NavigateDirection_LastChild => s.kids(me.id).next_back(),
            _ => None,
        };
        to.map(|n| Item::new(self.win, n).into()).ok_or(Error::empty())
    }
    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        self.get(|_|())?;
        let (surface,part)=accessibility::runtime_parts(self.id).ok_or_else(missing)?;
        // HWND-scoped runtime ID, separate full surface/part and detached
        // monitor/generation scope so no high-ID truncation or ID reuse.
        let mut components=vec![UiaAppendRuntimeId as i32,surface,part];
        if let Some((monitor,epoch))=crate::search_identity::tray_runtime_scope(self.search.as_ref()){
            let monitor=monitor as i64 as u64;
            components.extend([monitor as u32 as i32,(monitor>>32) as u32 as i32,epoch as u32 as i32,(epoch>>32) as u32 as i32]);
        }
        unsafe{
            let a=SafeArrayCreateVector(VT_I4,0,components.len() as u32);
            for(i,v)in components.iter().enumerate(){SafeArrayPutElement(a,&(i as i32),v as *const i32 as _)?;}
            Ok(a)
        }
    }
    fn BoundingRectangle(&self) -> Result<UiaRect> {
        self.get(|n| on_screen(self.win, n.r))
    }
    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }
    fn SetFocus(&self) -> Result<()> {
        let Some(role)=self.get(|n|n.role)?.filter(|r|r.focusable()) else{return Err(E_INVALIDARG.into());};
        ask(self.win,self.id,Ask::Focus(self.search.clone(),role));
        Ok(())
    }
    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(Root { win: self.win }.into())
    }
}
impl IInvokeProvider_Impl for Item_Impl {
    fn Invoke(&self) -> Result<()> {
        self.press(Role::invokes)
    }
}
impl IToggleProvider_Impl for Item_Impl {
    fn Toggle(&self) -> Result<()> {
        self.press(|r|matches!(r,Role::Toggle(_)))
    }
    fn ToggleState(&self) -> Result<ToggleState> {
        self.get(|n| if n.role == Some(Role::Toggle(true)) { ToggleState_On } else { ToggleState_Off })
    }
}
impl ISelectionItemProvider_Impl for Item_Impl {
    fn Select(&self) -> Result<()> {
        self.press(|r|matches!(r,Role::Radio(_)))
    }
    fn AddToSelection(&self) -> Result<()> {
        self.press(|r|matches!(r,Role::Radio(_)))
    }
    fn RemoveFromSelection(&self) -> Result<()> {
        Ok(())
    }
    fn IsSelected(&self) -> Result<BOOL> {
        self.get(|n| BOOL::from(n.role == Some(Role::Radio(true))))
    }
    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        nothing()
    }
}
impl IRangeValueProvider_Impl for Item_Impl {
    fn SetValue(&self, v: f64) -> Result<()> {
        if !self.get(|n|n.role==Some(Role::Slider))? || !v.is_finite(){return Err(E_INVALIDARG.into());}
        ask(self.win,self.id,Ask::Value(self.search.clone(),(v/100.0).clamp(0.0,1.0) as f32));
        Ok(())
    }
    fn Value(&self) -> Result<f64> {
        self.get(|n| (n.value as f64 * 100.0).round())
    }
    fn IsReadOnly(&self) -> Result<BOOL> {
        Ok(false.into())
    }
    fn Maximum(&self) -> Result<f64> {
        Ok(100.0)
    }
    fn Minimum(&self) -> Result<f64> {
        Ok(0.0)
    }
    fn LargeChange(&self) -> Result<f64> {
        Ok(10.0)
    }
    fn SmallChange(&self) -> Result<f64> {
        Ok(5.0)
    }
}
impl IValueProvider_Impl for Item_Impl {
    fn SetValue(&self, v: &PCWSTR) -> Result<()> {
        if !self.get(|n|n.role==Some(Role::Field))? {return Err(E_INVALIDARG.into());}
        ask(self.win,self.id,Ask::Text(self.search.clone(),TextValue::new(unsafe{v.to_string()?})));
        Ok(())
    }
    fn Value(&self) -> Result<BSTR> {
        self.get(|n| BSTR::from(n.text.as_deref().unwrap_or_default()))
    }
    fn IsReadOnly(&self) -> Result<BOOL> {
        Ok(false.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Act;
    #[test]
    #[ignore="Windows offscreen real Start body; synthetic accessibility snapshot, no desktop input"]
    fn pointer_scroll_repositions_only_same_uia_body_rows()->Result<()> {
        if crate::isolated_graphics_test(concat!(module_path!(),"::pointer_scroll_repositions_only_same_uia_body_rows")){return Ok(());}
        use crate::surface::Cx;
        use crate::ui::Ctx;
        use smooth_compose::{Backdrop,Gfx,GlassStyle,parts::Lens};
        use smooth_core::{config::{Config,Lang},rect};
        use smooth_motion::Motion;
        use smooth_platform::util::SystemLook;
        use windows::Win32::System::WinRT::*;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>() as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=Gfx::new()?;let lens=Lens::new(&gfx)?;
        let mut cfg=Config::default();cfg.bar.native_start_pins=false;cfg.bar.native_taskbar_pins=false;
        let mut st=State::new(cfg,SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
        st.apps=(0..60).map(|i|smooth_platform::apps::App{id:format!("uia-scroll-{i}"),name:format!("Fixture app {i:02}"),..Default::default()}).collect();
        st.browsing=true;st.results=crate::search::results(&st,"");assert_eq!(st.results.len(),60);
        let what=What::Start;let ctx=Ctx{apps:0,monitor:42,w:520.,h:480.};
        let slot=Slot::Pop;let group=accessibility::encode(surface_id(slot),Part::Group).unwrap();
        let win=-760;let another=-761;
        for scale in [1.0,1.5]{
            let cx=Cx{gfx:&gfx,st:&st,motion:Motion{reduced:true,..Default::default()},ctx,scale,lens:&lens};
            let style=GlassStyle::new(&gfx,Backdrop::Solid,scale,1.0)?;
            let (w,h)=crate::views::start::size(&st,ctx);
            let mut s=Surface::new(&cx,&style,(ctx.w*scale,ctx.h*scale),&what,rect(11.,17.,w,h),(0.5,0.5))?;
            let fixture_row=|i|{
                s.page.order().into_iter().find(|&p|{
                    matches!(p,Place::Body(_))&&s.page.spot(p).and_then(|sp|crate::search_identity::invocation(&sp.act))
                        .is_some_and(|candidate|candidate.is_primary()&&candidate.index_hint()==i)
                }).expect("actual scrollable search row")
            };
            let (first,last,obsolete)=(fixture_row(0),fixture_row(59),fixture_row(58));
            let original_node=|place:Place|{
                let spot=s.page.spot(place).unwrap();let r=s.page.place(place).unwrap();
                let key=spot_key(&st,ctx.monitor,slot,spot,None);
                let name=if spot.detail.is_empty(){spot.label.clone()}else{format!("{}, {}",spot.label,spot.detail)};
                Node{id:encode(slot,place).unwrap(),parent:group,name,role:Some(spot_role(&st,slot,spot,&key)),search:key,
                    r:crate::surface::px(r.offset(s.rect.x,s.rect.y),scale),value:spot.value,text:None,secret:false,
                    hidden:matches!(place,Place::Body(_))&&!s.page.in_view(r)}
            };
            let (first_node,last_node,mut obsolete_node,chrome)=(original_node(first),original_node(last),original_node(obsolete),original_node(Place::Chrome(0)));
            assert!(!first_node.hidden&&last_node.hidden);
            assert!(first_node.search.is_some()&&last_node.search.is_some()&&first_node.search!=last_node.search);
            obsolete_node.search=first_node.search.clone();
            let first_provider=Item::new(win,&first_node);let last_provider=Item::new(win,&last_node);
            let obsolete_provider=Item::new(win,&obsolete_node);
            let initial=Rc::new(Snap{nodes:vec![first_node.clone(),last_node.clone(),obsolete_node,chrome.clone()],
                focus:first_node.id,body_epochs:HashMap::from([(group,s.scroll_epoch)])});
            SNAPS.with_borrow_mut(|snaps|{snaps.insert(win,initial.clone());snaps.insert(another,initial.clone());});

            let before=s.page.offset_y();
            assert!(s.page.scroll(&cx,&what,-100.)?); // may accept input while clamped
            reposition_body(win,slot,&s,scale,&st,ctx.monitor,None,before);
            assert!(Rc::ptr_eq(&snap(win),&initial));
            assert!(s.page.scroll(&cx,&what,96.)?); // ordinary wheel layout path
            assert!(s.page.offset_y()>before);
            // Reject a replaced body even if the rectangle now looks the same.
            let exact_epoch=s.scroll_epoch;s.scroll_epoch=exact_epoch+1;
            reposition_body(win,slot,&s,scale,&st,ctx.monitor,None,before);
            assert!(Rc::ptr_eq(&snap(win),&initial));
            s.scroll_epoch=exact_epoch;
            reposition_body(win,slot,&s,scale,&st,ctx.monitor,None,before);
            let check=|provider:&Item,place:Place,surface:&Surface|{
                let current=surface.page.place(place).unwrap();
                assert_eq!(provider.get(|n|(n.r,n.hidden)).unwrap(),(crate::surface::px(current.offset(surface.rect.x,surface.rect.y),scale),
                    !surface.page.in_view(current)));
            };
            check(&first_provider,first,&s);check(&last_provider,last,&s);
            assert!(first_provider.get(|n|n.r.y).unwrap()<first_node.r.y);
            assert!(obsolete_provider.get(|_|()).is_err(),"an old activation key must not gain the replacement row bounds");
            assert!(Rc::ptr_eq(&snap(another),&initial),"no other window snap changed");
            assert_eq!(snap(win).node(chrome.id).unwrap().r,chrome.r);
            assert_eq!(snap(win).focus,first_node.id);

            let rail=s.page.body_rail().expect("actual Start scrollbar");
            let grip=rail.grip(rail.track.cx(),rail.track.y+1.,s.page.offset_y()).unwrap();
            let before=s.page.offset_y();
            assert!(s.page.drag_scrollbar(&cx,&what,rail.track.bottom()+100.,grip)?);
            reposition_body(win,slot,&s,scale,&st,ctx.monitor,None,before);
            check(&first_provider,first,&s);check(&last_provider,last,&s);
            assert!(first_provider.get(|n|n.hidden).unwrap());
            assert!(!last_provider.get(|n|n.hidden).unwrap());
            assert_eq!(last_provider.get(|n|n.search.clone()).unwrap(),last_node.search);

            // The generic Page Up and continuous touch routes also paint
            // this same body without a later full accessibility publish.
            let before=s.page.offset_y();
            let old_bounds=last_provider.get(|n|n.r).unwrap();
            assert!(s.page.page_scroll(&cx,&what,false)?);
            assert!(s.page.offset_y()<before);
            assert_eq!(last_provider.get(|n|n.r).unwrap(),old_bounds,"a body paint alone leaves the provider at old bounds");
            reposition_body(win,slot,&s,scale,&st,ctx.monitor,None,before);
            check(&first_provider,first,&s);check(&last_provider,last,&s);
            assert_ne!(last_provider.get(|n|n.r).unwrap(),old_bounds);

            let before=s.page.offset_y();
            let old_bounds=last_provider.get(|n|n.r).unwrap();
            assert!(s.page.touch_scroll(&cx,&what,-48.)?);
            assert!(s.page.offset_y()<before);
            reposition_body(win,slot,&s,scale,&st,ctx.monitor,None,before);
            check(&first_provider,first,&s);check(&last_provider,last,&s);
            assert_ne!(last_provider.get(|n|n.r).unwrap(),old_bounds);
            assert_eq!(last_provider.get(|n|n.search.clone()).unwrap(),last_node.search);
            assert!(Rc::ptr_eq(&snap(another),&initial));
            assert_eq!(snap(win).node(chrome.id).unwrap().r,chrome.r);
            assert_eq!(snap(win).focus,first_node.id);
            SNAPS.with_borrow_mut(|snaps|{snaps.remove(&win);snaps.remove(&another);});
        }
        Ok(())
    }

    #[test]
    fn positional_accessibility_item_cannot_activate_replacement_search_action() {
        use crate::state::{Hit, IconRef, State, Session};
        use crate::search_identity::{self, Target};
        use smooth_core::config::{Config, Lang};
        use smooth_platform::util::SystemLook;
        let mut st = State::new(Config::default(), SystemLook { dark: true, transparency: true,
            animations: false, h24: true, language: Lang::En });
        st.browsing = true;
        let make_hit = |act| Hit { title: "Open".into(), sub: String::new(), icon: IconRef::Glyph('x'),
            identity: Target::plain(&act), act, kind: "Result", more: vec![], score: 50 };
        st.results = vec![make_hit(Act::Url(r"C:\Preview\original.txt".into()))];
        let old_act = search_identity::primary(&st, 0, true);
        let win = -77;
        let id = encode(Slot::Sheet, Place::Chrome(0)).unwrap();
        let make_node = |act: &Act| Node { id, parent: 1, name: "Open".into(), role: Some(Role::Button),
            search: search_identity::activation_key(act, None), r: Rect::default(), value: 0.0,
            text: None, secret: false, hidden: false };
        let old = make_node(&old_act);
        let provider = Item::new(win, &old);
        let queued = Ask::Press(old.search.clone(),old.role.unwrap());
        SNAPS.with_borrow_mut(|s| s.insert(win, Rc::new(Snap { nodes: vec![old], focus: id, ..Snap::default() })));
        assert!(provider.get(|node| node.name == "Open").unwrap());
        st.results[0] = make_hit(Act::Session(Session::Lock));
        let new = make_node(&search_identity::primary(&st, 0, true));
        assert_ne!(queued, Ask::Press(new.search.clone(),new.role.unwrap()));
        SNAPS.with_borrow_mut(|s| s.insert(win, Rc::new(Snap { nodes: vec![new], focus: id, ..Snap::default() })));
        assert!(provider.get(|_| ()).is_err());
        assert!(provider.again().get(|_| ()).is_err());
        SNAPS.with_borrow_mut(|s| s.remove(&win));
    }

    #[test]
    fn positional_accessibility_copy_provider_and_queued_action_reject_new_code_or_item() {
        use crate::search_identity;
        let win = -78;
        let id = encode(Slot::Pop, Place::Chrome(0)).unwrap();
        let make_node = |act: &Act| Node { id, parent: 1, name: "Copy".into(), role: Some(Role::Button),
            search: search_identity::activation_key(act, None), r: Rect::default(), value: 0.0,
            text: None, secret: false, hidden: false };
        for (old_act, new_act) in [(Act::CopyCode(10), Act::CopyCode(11)), (Act::StashCopy(20), Act::StashCopy(21))] {
            let old = make_node(&old_act);
            assert!(old.search.is_some());
            let provider = Item::new(win, &old);
            let queued = Ask::Press(old.search.clone(),old.role.unwrap());
            let focused = Ask::Focus(old.search.clone(),old.role.unwrap());
            SNAPS.with_borrow_mut(|s| s.insert(win, Rc::new(Snap { nodes: vec![old], focus: id, ..Snap::default() })));
            assert!(provider.get(|node| node.name == "Copy").unwrap());
            let new = make_node(&new_act);
            let current = Item::new(win, &new);
            assert_ne!(queued, Ask::Press(new.search.clone(),new.role.unwrap()));
            assert_ne!(focused, Ask::Focus(new.search.clone(),new.role.unwrap()));
            SNAPS.with_borrow_mut(|s| s.insert(win, Rc::new(Snap { nodes: vec![new], focus: id, ..Snap::default() })));
            assert!(provider.get(|_| ()).is_err());
            assert!(provider.again().get(|_| ()).is_err());
            assert!(current.get(|_| ()).is_ok());
            SNAPS.with_borrow_mut(|s| s.remove(&win));
        }
    }

    #[test]
    fn stale_wifi_prompt_provider_text_and_submit_do_not_follow_replaced_prompt(){
        use crate::state::WifiPrompt;
        let win=-79;let id=encode(Slot::Sheet,Place::Body(0)).unwrap();
        let old_prompt=WifiPrompt{ssid:"private-fixture-ssid".into(),adapter:4,serial:1};
        let new_prompt=WifiPrompt{serial:2,..old_prompt.clone()};
        let make=|act:&Act|Node{id,parent:1,name:"Password".into(),role:Some(Role::Field),
            search:crate::search_identity::activation_key(act,None),r:Rect::default(),value:0.,text:Some(String::new()),secret:true,hidden:false};
        let old=make(&Act::WifiPasswordField(old_prompt.clone()));let provider=Item::new(win,&old);
        let queued=Ask::Text(old.search.clone(),TextValue::new("synthetic-secret".into()));
        assert!(!format!("{queued:?}").contains("synthetic-secret"));assert!(!format!("{queued:?}").contains("private-fixture-ssid"));
        SNAPS.with_borrow_mut(|s|s.insert(win,Rc::new(Snap { nodes: vec![old], focus: id, ..Snap::default() })));
        assert!(provider.get(|n|n.secret).unwrap());
        let replacement=make(&Act::WifiPasswordField(new_prompt.clone()));
        assert!(!queued.matches(&replacement.search,replacement.role.unwrap()));
        let submit=Ask::Press(crate::search_identity::activation_key(&Act::WifiPasswordSubmit(old_prompt),None),Role::Button);
        assert!(!submit.matches(&crate::search_identity::activation_key(&Act::WifiPasswordSubmit(new_prompt),None),Role::Button));
        let next=Item::new(win,&replacement);SNAPS.with_borrow_mut(|s|s.insert(win,Rc::new(Snap { nodes: vec![replacement], focus: id, ..Snap::default() })));
        assert!(provider.get(|_|()).is_err());assert!(next.get(|_|()).is_ok());SNAPS.with_borrow_mut(|s|s.remove(&win));
    }
    #[test]
    fn typed_settings_field_and_slider_providers_reject_positional_replacement(){
        use crate::state::{ColourSetting,Page,SettingSlider,Slide};
        use crate::search_identity::{activation_key,press_key};
        let win=-91;let id=encode(Slot::Sheet,Place::Body(0)).unwrap();
        let make=|act:&Act,role:Role|Node{id,parent:1,name:"Same label".into(),role:Some(role),
            search:activation_key(act,None),r:Rect::default(),value:0.5,text:None,secret:false,hidden:false};
        let pairs=[
            (Act::Field(Field::Github),Act::Field(Field::Calendar),Role::Field),
            (Act::Slide(Slide::Setting(SettingSlider::Scale)),Act::Slide(Slide::Setting(SettingSlider::Blur)),Role::Slider),
            (Act::Slide(Slide::Colour(ColourSetting::Accent,0)),Act::Slide(Slide::Colour(ColourSetting::Glass,0)),Role::Slider),
            (Act::Slide(Slide::Colour(ColourSetting::Accent,0)),Act::Slide(Slide::Colour(ColourSetting::Accent,1)),Role::Slider),
            (Act::Slide(Slide::Tint),Act::Slide(Slide::Setting(SettingSlider::GlassOpacity)),Role::Slider),
            (Act::Submit(Field::Github),Act::Submit(Field::Calendar),Role::Button),
            (Act::Open(What::Settings(Page::General)),Act::Open(What::Settings(Page::Bar)),Role::Button),
            (Act::SettingsColour(ColourSetting::Accent,"#111111".into()),Act::SettingsColour(ColourSetting::Accent,"#222222".into()),Role::Radio(false)),
            (Act::Autostart(true),Act::Autostart(false),Role::Toggle(false)),
        ];
        for (old_act,new_act,role) in pairs {
            let old=make(&old_act,role);
            let current_same=make(&old_act,role);
            let replacement=make(&new_act,role);
            assert!(old.search.is_some()&&replacement.search.is_some());
            assert_ne!(old.search,replacement.search);
            assert_ne!(press_key(&old_act,&Act::None,None),press_key(&new_act,&Act::None,None));
            let provider=Item::new(win,&old);
            let focus=Ask::Focus(old.search.clone(),role);
            let queued=match role {
                Role::Field=>Ask::Text(old.search.clone(),TextValue::new("synthetic-value".into())),
                Role::Slider=>Ask::Value(old.search.clone(),0.9),
                _=>Ask::Press(old.search.clone(),role),
            };
            assert!(queued.matches(&current_same.search,role));
            assert!(!queued.matches(&replacement.search,role));
            assert!(!focus.matches(&replacement.search,role));
            SNAPS.with_borrow_mut(|s|s.insert(win,Rc::new(Snap { nodes: vec![old], focus: id, ..Snap::default() })));
            assert!(provider.get(|_|()).is_ok());
            let next=Item::new(win,&replacement);
            SNAPS.with_borrow_mut(|s|s.insert(win,Rc::new(Snap { nodes: vec![replacement], focus: id, ..Snap::default() })));
            assert!(provider.get(|_|()).is_err());
            assert!(provider.again().get(|_|()).is_err());
            assert!(next.get(|_|()).is_ok());
            SNAPS.with_borrow_mut(|s|s.remove(&win));
        }
        let plain=Act::SettingsColour(ColourSetting::Accent,"synthetic-private-value".into());
        assert!(!format!("{:?}",activation_key(&plain,None)).contains("synthetic-private-value"));
        assert!(activation_key(&Act::Field(Field::WifiPassword),None).is_none());
    }
    #[test]
    fn stale_accessibility_slider_value_does_not_retarget_brightness_after_topology(){
        use crate::state::Slide;
        use smooth_platform::power::Target;
        let win=-80;let id=encode(Slot::Sheet,Place::Chrome(0)).unwrap();
        let make=|ticket|Node{id,parent:1,name:"Brightness".into(),role:Some(Role::Slider),
            search:crate::search_identity::activation_key(&Act::Slide(Slide::Brightness(Target{monitor:11,ticket})),None),
            r:Rect::default(),value:0.5,text:None,secret:false,hidden:false};
        let old=make(1);let provider=Item::new(win,&old);let request=Ask::Value(old.search.clone(),0.9);
        SNAPS.with_borrow_mut(|s|s.insert(win,Rc::new(Snap { nodes: vec![old], focus: id, ..Snap::default() })));
        assert!(provider.get(|_|()).is_ok());let next=make(2);assert!(!request.matches(&next.search,next.role.unwrap()));
        SNAPS.with_borrow_mut(|s|s.insert(win,Rc::new(Snap { nodes: vec![next], focus: id, ..Snap::default() })));
        assert!(provider.get(|_|()).is_err());SNAPS.with_borrow_mut(|s|s.remove(&win));
    }

    fn mock_spot(act:Act,alt:Act,control:Option<&str>)->Spot{
        Spot{native_tray:None,r:Rect::default(),act,alt,label:"Synthetic".into(),detail:String::new(),role:Role::Button,
            glow:None,value:0.,tip:None,drag:control.map(str::to_owned),status:None,take:None,pic:None}
    }
    #[test]
    fn passive_and_drag_only_items_are_readable_but_never_invokable(){
        use smooth_core::config::{Config,Lang};
        use smooth_platform::util::SystemLook;
        let st=State::new(Config::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
        for passive in [Act::None,Act::SettingsGrip]{
            let spot=mock_spot(passive,Act::None,None);
            assert_eq!(spot.navigation_role(&st),Role::Label);
            assert!(!spot.navigation_role(&st).focusable());
            assert!(!spot.navigation_role(&st).pressable());
        }
        let context=mock_spot(Act::None,Act::Open(What::Menu(crate::state::Menu::Bar)),None);
        assert_eq!(context.navigation_role(&st),Role::Context);
        assert!(context.navigation_role(&st).focusable());
        assert!(!context.navigation_role(&st).pressable());
        assert!(mock_spot(Act::CancelMenu,Act::None,None).navigation_role(&st).pressable());
        let win=-81;let id=encode(Slot::Sheet,Place::Chrome(4)).unwrap();
        let make=|role|Node{id,parent:1,name:"Synthetic".into(),role:Some(role),search:None,
            r:Rect::default(),value:0.,text:None,secret:false,hidden:false};
        let old=make(Role::Label);let provider=Item::new(win,&old);
        SNAPS.with_borrow_mut(|s|s.insert(win,Rc::new(Snap { nodes: vec![old], focus: 0, ..Snap::default() })));
        assert!(provider.get(|n|n.role==Some(Role::Label)).unwrap());
        assert!(provider.press(Role::invokes).is_err());
        let next=make(Role::Button);
        SNAPS.with_borrow_mut(|s|s.insert(win,Rc::new(Snap { nodes: vec![next], focus: id, ..Snap::default() })));
        assert!(provider.get(|_|()).is_err());
        assert!(provider.press(Role::invokes).is_err());
        SNAPS.with_borrow_mut(|s|s.remove(&win));
    }
    #[test]
    fn queued_generic_same_key_cannot_change_control_capability(){
        let button=Ask::Press(None,Role::Button);
        let toggle=Ask::Press(None,Role::Toggle(false));
        let field=Ask::Focus(None,Role::Field);
        assert!(button.matches(&None,Role::Button));
        assert!(!button.matches(&None,Role::Toggle(false)));
        assert!(!button.matches(&None,Role::Label));
        assert!(toggle.matches(&None,Role::Toggle(true)));
        assert!(!toggle.matches(&None,Role::Button));
        assert!(field.matches(&None,Role::Field));
        assert!(!field.matches(&None,Role::Button));
        assert!(!Ask::Value(None,0.5).matches(&None,Role::Field));
        assert!(!Ask::Text(None,TextValue::new("mock".into())).matches(&None,Role::Button));
    }
    #[test]
    fn weather_town_choose_button_is_bound_to_the_actual_batch() {
        use crate::state::Field;
        use smooth_core::{config::Lang, edit::TextBox, feeds::Town};
        let mut st = State::new(Default::default(), smooth_platform::util::SystemLook {
            dark: true, transparency: true, animations: false, h24: true, language: Lang::En,
        });
        let mut choose = |name: &str| {
            st.drafts.insert(Field::Town, TextBox::new(name));
            st.towns.retire();
            let id = st.towns.begin(name).unwrap();
            assert!(st.towns.finish(id, name, vec![Town {
                name: name.into(), region: String::new(), lat: 1.0, lon: 2.0,
            }]));
            let target = st.towns.choices(name).next().unwrap().0;
            mock_spot(Act::Town(target), Act::None, Some("Choose"))
        };
        let old = choose("London");
        let new = choose("Paris");
        let before = spot_key(&st, 1, Slot::Sheet, &old, None);
        let after = spot_key(&st, 1, Slot::Sheet, &new, None);
        assert!(before.is_some() && after.is_some());
        assert!(!Ask::Press(before, Role::Button).matches(&after, Role::Button));
        assert_ne!(crate::search_identity::pointer_key(&st,1,Slot::Sheet,&old,None),
            crate::search_identity::pointer_key(&st,1,Slot::Sheet,&new,None));
        assert!(!crate::ui::action_available(&st, &old.act));
        assert!(crate::ui::action_available(&st, &new.act));
    }

    #[test]
    fn status_access_is_bound_to_the_actual_same_named_pin(){
        use smooth_core::{config::Lang,status_order::Item as Key};
        let st=State::new(Default::default(),smooth_platform::util::SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
        let slot=Slot::Bar(Island::Status);
        let mut a=mock_spot(Act::Toggle(What::Quick(crate::state::Quick::Bluetooth)),Act::None,Some("control:headset"));
        a.status=Some(Key::Battery("receiver:one".into()));
        let mut b=a.clone();b.status=Some(Key::Battery("receiver:two".into()));
        let old=spot_key(&st,1,slot,&a,None);
        let new=spot_key(&st,1,slot,&b,None);
        assert!(old.is_some()&&new.is_some());
        assert!(!Ask::Press(old,Role::Button).matches(&new,Role::Button));
        assert_ne!(crate::search_identity::pointer_key(&st,1,slot,&a,None),crate::search_identity::pointer_key(&st,1,slot,&b,None));
    }
    #[test]
    fn inline_quick_tray_spot_is_not_a_legacy_headset_control() {
        use crate::search_identity::status_headset_spot;
        let slot = Slot::Bar(Island::Status);
        let regular = mock_spot(Act::Tray(1), Act::TrayMenu(1), Some("guid:fixture"));
        let unknown = mock_spot(Act::Tray(1), Act::TrayMenu(1), None);
        let headset = mock_spot(Act::Tray(1), Act::Open(What::Menu(crate::state::Menu::Bar)), Some("control:headset"));
        let measured = mock_spot(Act::Toggle(What::Quick(crate::state::Quick::Bluetooth)), Act::None, Some("control:headset"));
        assert!(!status_headset_spot(slot,&regular));
        assert!(!status_headset_spot(slot,&unknown));
        assert!(status_headset_spot(slot,&headset));
        assert!(!status_headset_spot(slot,&measured));
        assert!(!status_headset_spot(Slot::Pop,&headset));
        assert!(!status_headset_spot(Slot::Bar(Island::TrayGroup(3)),&headset));
        let st=State::new(Default::default(),smooth_platform::util::SystemLook{dark:true,transparency:true,animations:false,h24:true,language:smooth_core::config::Lang::En});
        assert!(spot_key(&st,17,slot,&regular,None).is_none());
        assert!(spot_key(&st,17,slot,&unknown,None).is_none());
        assert!(crate::search_identity::pointer_key(&st,17,slot,&regular,None).is_none());
        assert!(crate::search_identity::keyboard_key(&st,17,slot,&regular,None).is_none());
        assert_eq!(regular.navigation_role(&st),Role::Label);
    }

    #[test]
    fn detached_provider_and_queued_actions_keep_group_monitor_target_and_generation(){
        use crate::state::{Menu,Quick};
        use smooth_core::config::{Config,Lang};
        use smooth_platform::util::SystemLook;
        let mut st=State::new(Config::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
        let a=st.cfg.bar.place_tray_icon("control:clock".into(),None,None).unwrap();
        let b=st.cfg.bar.place_tray_icon("control:sound".into(),None,None).unwrap();
        let slot=Slot::Bar(Island::TrayGroup(a));let other=Slot::Bar(Island::TrayGroup(b));
        let clock=mock_spot(Act::Toggle(What::Calendar),Act::Open(What::Menu(Menu::Bar)),Some("control:clock"));
        let sound=mock_spot(Act::Toggle(What::Quick(Quick::Sound)),Act::Open(What::Menu(Menu::Bar)),Some("control:sound"));
        let key=spot_key(&st,17,slot,&clock,None).unwrap();
        let request=Ask::Press(Some(key.clone()),Role::Button);
        assert!(request.matches(&spot_key(&st,17,slot,&clock,None),Role::Button));
        assert!(!request.matches(&spot_key(&st,18,slot,&clock,None),Role::Button));
        assert!(!request.matches(&spot_key(&st,17,other,&sound,None),Role::Button));
        assert!(!request.matches(&spot_key(&st,17,slot,&sound,None),Role::Button));
        assert!(!request.matches(&spot_key(&st,17,Slot::Bar(Island::Status),&clock,None),Role::Button));
        let win=-82;let id=encode(slot,Place::Chrome(1)).unwrap();
        let make=|search|Node{id,parent:accessibility::encode(surface_id(slot),Part::Group).unwrap(),
            name:"Clock".into(),role:Some(Role::Button),search,r:Rect::default(),value:0.,text:None,secret:false,hidden:false};
        let old=make(Some(key));let provider=Item::new(win,&old);
        SNAPS.with_borrow_mut(|s|s.insert(win,Rc::new(Snap { nodes: vec![old], focus: id, ..Snap::default() })));
        assert!(provider.get(|_|()).is_ok());
        let old_group=group_key(&st,17,slot);
        st.cfg.bar.remove_tray_group(a);st.invalidate_tray_access();
        assert!(spot_key(&st,17,slot,&clock,None).is_none());
        let again=st.cfg.bar.place_tray_icon("control:clock".into(),None,None).unwrap();
        assert_eq!(again,a);
        st.invalidate_tray_access();
        let new=make(spot_key(&st,17,slot,&clock,None));
        assert_ne!(old_group,group_key(&st,17,slot));
        assert!(!request.matches(&new.search,new.role.unwrap()));
        SNAPS.with_borrow_mut(|s|s.insert(win,Rc::new(Snap { nodes: vec![new], focus: id, ..Snap::default() })));
        assert!(provider.get(|_|()).is_err());
        SNAPS.with_borrow_mut(|s|s.remove(&win));
    }

    #[test]
    fn numbers_lead_back_to_places() {
        let slots = [Slot::Menu,Slot::Sheet,Slot::Pop].into_iter().chain(Island::ALL.iter().map(|i|Slot::Bar(*i)))
            .chain([0,1,2048,u16::MAX].into_iter().map(|i|Slot::Bar(Island::TrayGroup(i))));
        for s in slots {
            for p in [Place::Chrome(0), Place::Chrome(7), Place::Body(0), Place::Body(900)] {
                assert_eq!(decode(encode(s, p).unwrap()), Some((s, p)));
            }
        }
        assert_eq!(decode(0), None);
    }
    #[test]
    fn queued_notification_provider_does_not_apply_to_same_id_after_regrant() {
        use crate::search_identity;
        let win = -80;
        let id = encode(Slot::Sheet, Place::Chrome(3)).unwrap();
        let make = |act: &Act| Node { id, parent: 1, name: "Notification action".into(), role: Some(Role::Button),
            search: search_identity::activation_key(act, None), r: Rect::default(), value: 0.,
            text: None, secret: false, hidden: false };
        let key = smooth_platform::notify::NoteKey::new(7, 100, "Fixture".into());
        let reused = smooth_platform::notify::NoteKey::new(7, 101, "Fixture".into());
        for (a, b) in [(Act::NoteOpen(key.clone(), Some(1)), Act::NoteOpen(key.clone(), Some(2))),
                       (Act::NoteDismiss(key.clone(), Some(1)), Act::NoteDismiss(key.clone(), Some(2))),
                       (Act::NotesClear(1, vec![key.clone()]), Act::NotesClear(2, vec![key.clone()])),
                       (Act::NoteDismiss(key.clone(), Some(1)), Act::NoteDismiss(reused.clone(), Some(1))),
                       (Act::NotesClear(1, vec![key]), Act::NotesClear(1, vec![reused]))] {
            let old = make(&a);
            assert!(old.search.is_some());
            let provider = Item::new(win, &old);
            let queued = Ask::Press(old.search.clone(),old.role.unwrap());
            SNAPS.with_borrow_mut(|s| s.insert(win, Rc::new(Snap { nodes: vec![old], focus: id, ..Snap::default() })));
            assert!(provider.get(|_| ()).is_ok());
            let replacement = make(&b);
            assert!(!queued.matches(&replacement.search,replacement.role.unwrap()));
            let current = Item::new(win, &replacement);
            SNAPS.with_borrow_mut(|s| s.insert(win, Rc::new(Snap { nodes: vec![replacement], focus: id, ..Snap::default() })));
            assert!(provider.get(|_| ()).is_err());
            assert!(provider.again().get(|_| ()).is_err());
            assert!(current.get(|_| ()).is_ok());
            SNAPS.with_borrow_mut(|s| s.remove(&win));
        }
    }

}
