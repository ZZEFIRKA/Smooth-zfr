//! What screen readers and other tools see: every screen is a small tree of groups with buttons,
//! switches, sliders and fields in them.
//!
//! The answers come from a copy of what is shown, made after every repaint, so a question never
//! has to wait for the program or look into it halfway through a change.
// The names of the constants come from Windows.
#![allow(non_upper_case_globals)]
use crate::app::App;
use crate::overlay::Slot;
use crate::state::{Field, What};
use crate::surface::Place;
use crate::ui::Role;
use crate::win::{self, Ev};
use smooth_core::config::Island;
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
    Press(Option<crate::search_identity::ActivationKey>),
    Focus(Option<crate::search_identity::ActivationKey>),
    Value(Option<crate::search_identity::ActivationKey>,f32),
    Text(Option<crate::search_identity::ActivationKey>,TextValue),
}
impl Ask {
    pub fn matches(&self,current:&Option<crate::search_identity::ActivationKey>)->bool{
        match self{Self::Press(key)|Self::Focus(key)|Self::Value(key,_)|Self::Text(key,_)=>key==current}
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

#[derive(Default)]
struct Snap {
    nodes: Vec<Node>,
    focus: usize,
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

// Numbers for places: the surface, whether it is the scrolled part, and which one in it.
const GROUP: usize = 0x7ffff;
fn surface_no(s: Slot) -> usize {
    match s {
        Slot::Menu => 1,
        Slot::Sheet => 2,
        Slot::Pop => 3,
        Slot::Bar(i) => 4 + Island::ALL.iter().position(|x| *x == i).unwrap_or(0),
    }
}
fn encode(s: Slot, p: Place) -> usize {
    let (body, n) = match p {
        Place::Chrome(n) => (0, n),
        Place::Body(n) => (1, n),
    };
    surface_no(s) << 20 | body << 19 | (n & 0x3ffff)
}
pub fn decode(id: usize) -> Option<(Slot, Place)> {
    let slot = match id >> 20 {
        1 => Slot::Menu,
        2 => Slot::Sheet,
        3 => Slot::Pop,
        n => Slot::Bar(*Island::ALL.get(n.checked_sub(4)?)?),
    };
    let n = id & 0x3ffff;
    Some((slot, if id >> 19 & 1 == 1 { Place::Body(n) } else { Place::Chrome(n) }))
}

/// Copy what is shown now.
pub fn publish(a: &App) {
    let all = a.screens.iter().map(|s| {
        let mut out = Snap::default();
        let slots = [Slot::Menu, Slot::Sheet, Slot::Pop].into_iter().chain(s.bar.iter().map(|b| Slot::Bar(b.0)));
        for slot in slots {
            let Some(f) = s.surface(slot).filter(|_| !matches!(slot, Slot::Bar(i) if !s.side.shows(i))) else { continue };
            let group = surface_no(slot) << 20 | GROUP;
            let px = |r: Rect| crate::surface::px(r, s.scale);
            let node = Node { id: group, parent: 0, name: crate::views::title(&a.st, &f.what), role: None, search: None, r: px(f.rect), value: 0.0, text: None, secret: false, hidden: false };
            out.nodes.push(node.clone());
            for p in f.page.order() {
                let (Some(spot), Some(r)) = (f.page.spot(p), f.page.place(p)) else { continue };
                let field=a.st.field_for_action(&spot.act);
                let id = encode(slot, p);
                if field.is_some() && field == a.st.field {
                    out.focus = id;
                }
                let hidden = matches!(p, Place::Body(_)) && !f.page.in_view(r);
                out.nodes.push(Node {
                    id,
                    parent: group,
                    name: if spot.detail.is_empty() { spot.label.clone() } else { format!("{}, {}", spot.label, spot.detail) },
                    role: Some(spot.role),
                    search: crate::search_identity::activation_key(&spot.act, a.search_menu_for(slot)),
                    r: px(r.offset(f.rect.x, f.rect.y)),
                    value: spot.value,
                    text: field.map(|x| if x == Field::WifiPassword { String::new() } else { a.st.draft(x).to_string() }),
                    secret: field == Some(Field::WifiPassword),
                    hidden,
                });
            }
        }
        if let Some((_, slot, p)) = a.focus.filter(|f| f.0 == s.input) {
            out.focus = encode(slot, p);
        }
        (s.input, Rc::new(out))
    });
    let all: HashMap<_, _> = all.collect();
    SNAPS.set(all);
    // The keyboard stays in the field while the arrows move through a list: say what is chosen.
    let chosen = match a.panel() {
        Some(What::Start) => a.st.results.get(a.st.selected).map(|h| format!("{}, {}", h.title, h.kind)),
        Some(What::Clips) => a.st.clips.get(a.st.selected).and_then(|id| a.st.stash.get(*id)).map(crate::views::clips::title),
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
pub fn focused(a: &App) {
    let Some((win, slot, p)) = a.focus else { return };
    if listening() {
        publish(a);
        let snap = snap(win);
        if let Some(n) = snap.node(encode(slot, p)) {
            let it: IRawElementProviderSimple = Item::new(win, n).into();
            unsafe {
                let _ = UiaRaiseAutomationEvent(&it, UIA_AutomationFocusChangedEventId);
            }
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
    win: isize,
    id: usize,
    search: Option<crate::search_identity::ActivationKey>,
}
impl Item {
    fn new(win: isize, node: &Node) -> Item {
        Item { win, id: node.id, search: node.search.clone() }
    }
    fn get<T>(&self, f: impl FnOnce(&Node) -> T) -> Result<T> {
        snap(self.win).node(self.id).filter(|n| n.search == self.search).map(f).ok_or_else(missing)
    }
    fn again(&self) -> Item {
        Item { win: self.win, id: self.id, search: self.search.clone() }
    }
    fn press(&self) -> Result<()> {
        self.get(|_| ())?;
        ask(self.win, self.id, Ask::Press(self.search.clone()));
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
                }
                .0,
            ),
            UIA_IsKeyboardFocusablePropertyId => VARIANT::from(n.role.is_some()),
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
        let me = s.node(self.id).filter(|n| n.search == self.search).ok_or_else(missing)?;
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
        unsafe {
            let a = SafeArrayCreateVector(VT_I4, 0, 2);
            for (i, v) in [UiaAppendRuntimeId as i32, self.id as i32].iter().enumerate() {
                SafeArrayPutElement(a, &(i as i32), v as *const i32 as _)?;
            }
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
        self.get(|_| ())?;
        ask(self.win, self.id, Ask::Focus(self.search.clone()));
        Ok(())
    }
    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(Root { win: self.win }.into())
    }
}
impl IInvokeProvider_Impl for Item_Impl {
    fn Invoke(&self) -> Result<()> {
        self.press()
    }
}
impl IToggleProvider_Impl for Item_Impl {
    fn Toggle(&self) -> Result<()> {
        self.press()
    }
    fn ToggleState(&self) -> Result<ToggleState> {
        self.get(|n| if n.role == Some(Role::Toggle(true)) { ToggleState_On } else { ToggleState_Off })
    }
}
impl ISelectionItemProvider_Impl for Item_Impl {
    fn Select(&self) -> Result<()> {
        self.press()
    }
    fn AddToSelection(&self) -> Result<()> {
        self.press()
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
        let id = encode(Slot::Sheet, Place::Chrome(0));
        let make_node = |act: &Act| Node { id, parent: 1, name: "Open".into(), role: Some(Role::Button),
            search: search_identity::activation_key(act, None), r: Rect::default(), value: 0.0,
            text: None, secret: false, hidden: false };
        let old = make_node(&old_act);
        let provider = Item::new(win, &old);
        let queued = Ask::Press(old.search.clone());
        SNAPS.with_borrow_mut(|s| s.insert(win, Rc::new(Snap { nodes: vec![old], focus: id })));
        assert!(provider.get(|node| node.name == "Open").unwrap());
        st.results[0] = make_hit(Act::Session(Session::Lock));
        let new = make_node(&search_identity::primary(&st, 0, true));
        assert_ne!(queued, Ask::Press(new.search.clone()));
        SNAPS.with_borrow_mut(|s| s.insert(win, Rc::new(Snap { nodes: vec![new], focus: id })));
        assert!(provider.get(|_| ()).is_err());
        assert!(provider.again().get(|_| ()).is_err());
        SNAPS.with_borrow_mut(|s| s.remove(&win));
    }

    #[test]
    fn positional_accessibility_copy_provider_and_queued_action_reject_new_code_or_item() {
        use crate::search_identity;
        let win = -78;
        let id = encode(Slot::Pop, Place::Chrome(0));
        let make_node = |act: &Act| Node { id, parent: 1, name: "Copy".into(), role: Some(Role::Button),
            search: search_identity::activation_key(act, None), r: Rect::default(), value: 0.0,
            text: None, secret: false, hidden: false };
        for (old_act, new_act) in [(Act::CopyCode(10), Act::CopyCode(11)), (Act::StashCopy(20), Act::StashCopy(21))] {
            let old = make_node(&old_act);
            assert!(old.search.is_some());
            let provider = Item::new(win, &old);
            let queued = Ask::Press(old.search.clone());
            let focused = Ask::Focus(old.search.clone());
            SNAPS.with_borrow_mut(|s| s.insert(win, Rc::new(Snap { nodes: vec![old], focus: id })));
            assert!(provider.get(|node| node.name == "Copy").unwrap());
            let new = make_node(&new_act);
            let current = Item::new(win, &new);
            assert_ne!(queued, Ask::Press(new.search.clone()));
            assert_ne!(focused, Ask::Focus(new.search.clone()));
            SNAPS.with_borrow_mut(|s| s.insert(win, Rc::new(Snap { nodes: vec![new], focus: id })));
            assert!(provider.get(|_| ()).is_err());
            assert!(provider.again().get(|_| ()).is_err());
            assert!(current.get(|_| ()).is_ok());
            SNAPS.with_borrow_mut(|s| s.remove(&win));
        }
    }

    #[test]
    fn stale_wifi_prompt_provider_text_and_submit_do_not_follow_replaced_prompt(){
        use crate::state::WifiPrompt;
        let win=-79;let id=encode(Slot::Sheet,Place::Body(0));
        let old_prompt=WifiPrompt{ssid:"private-fixture-ssid".into(),adapter:4,serial:1};
        let new_prompt=WifiPrompt{serial:2,..old_prompt.clone()};
        let make=|act:&Act|Node{id,parent:1,name:"Password".into(),role:Some(Role::Field),
            search:crate::search_identity::activation_key(act,None),r:Rect::default(),value:0.,text:Some(String::new()),secret:true,hidden:false};
        let old=make(&Act::WifiPasswordField(old_prompt.clone()));let provider=Item::new(win,&old);
        let queued=Ask::Text(old.search.clone(),TextValue::new("synthetic-secret".into()));
        assert!(!format!("{queued:?}").contains("synthetic-secret"));assert!(!format!("{queued:?}").contains("private-fixture-ssid"));
        SNAPS.with_borrow_mut(|s|s.insert(win,Rc::new(Snap{nodes:vec![old],focus:id})));
        assert!(provider.get(|n|n.secret).unwrap());
        let replacement=make(&Act::WifiPasswordField(new_prompt.clone()));
        assert!(!queued.matches(&replacement.search));
        let submit=Ask::Press(crate::search_identity::activation_key(&Act::WifiPasswordSubmit(old_prompt),None));
        assert!(!submit.matches(&crate::search_identity::activation_key(&Act::WifiPasswordSubmit(new_prompt),None)));
        let next=Item::new(win,&replacement);SNAPS.with_borrow_mut(|s|s.insert(win,Rc::new(Snap{nodes:vec![replacement],focus:id})));
        assert!(provider.get(|_|()).is_err());assert!(next.get(|_|()).is_ok());SNAPS.with_borrow_mut(|s|s.remove(&win));
    }
    #[test]
    fn stale_accessibility_slider_value_does_not_retarget_brightness_after_topology(){
        use crate::state::Slide;
        use smooth_platform::power::Target;
        let win=-80;let id=encode(Slot::Sheet,Place::Chrome(0));
        let make=|ticket|Node{id,parent:1,name:"Brightness".into(),role:Some(Role::Slider),
            search:crate::search_identity::activation_key(&Act::Slide(Slide::Brightness(Target{monitor:11,ticket})),None),
            r:Rect::default(),value:0.5,text:None,secret:false,hidden:false};
        let old=make(1);let provider=Item::new(win,&old);let request=Ask::Value(old.search.clone(),0.9);
        SNAPS.with_borrow_mut(|s|s.insert(win,Rc::new(Snap{nodes:vec![old],focus:id})));
        assert!(provider.get(|_|()).is_ok());let next=make(2);assert!(!request.matches(&next.search));
        SNAPS.with_borrow_mut(|s|s.insert(win,Rc::new(Snap{nodes:vec![next],focus:id})));
        assert!(provider.get(|_|()).is_err());SNAPS.with_borrow_mut(|s|s.remove(&win));
    }

    #[test]
    fn numbers_lead_back_to_places() {
        let slots = [Slot::Menu, Slot::Sheet, Slot::Pop].into_iter().chain(Island::ALL.iter().map(|i| Slot::Bar(*i)));
        for s in slots {
            for p in [Place::Chrome(0), Place::Chrome(7), Place::Body(0), Place::Body(900)] {
                assert_eq!(decode(encode(s, p)), Some((s, p)));
            }
        }
        assert_eq!(decode(0), None);
    }
    #[test]
    fn queued_notification_provider_does_not_apply_to_same_id_after_regrant() {
        use crate::search_identity;
        let win = -80;
        let id = encode(Slot::Sheet, Place::Chrome(3));
        let make = |act: &Act| Node { id, parent: 1, name: "Notification action".into(), role: Some(Role::Button),
            search: search_identity::activation_key(act, None), r: Rect::default(), value: 0.,
            text: None, secret: false, hidden: false };
        for (a, b) in [(Act::NoteOpen(7, Some(1)), Act::NoteOpen(7, Some(2))),
                       (Act::NoteDismiss(7, Some(1)), Act::NoteDismiss(7, Some(2))),
                       (Act::NotesClear(1), Act::NotesClear(2))] {
            let old = make(&a);
            assert!(old.search.is_some());
            let provider = Item::new(win, &old);
            let queued = Ask::Press(old.search.clone());
            SNAPS.with_borrow_mut(|s| s.insert(win, Rc::new(Snap { nodes: vec![old], focus: id })));
            assert!(provider.get(|_| ()).is_ok());
            let replacement = make(&b);
            assert!(!queued.matches(&replacement.search));
            let current = Item::new(win, &replacement);
            SNAPS.with_borrow_mut(|s| s.insert(win, Rc::new(Snap { nodes: vec![replacement], focus: id })));
            assert!(provider.get(|_| ()).is_err());
            assert!(provider.again().get(|_| ()).is_err());
            assert!(current.get(|_| ()).is_ok());
            SNAPS.with_borrow_mut(|s| s.remove(&win));
        }
    }

}
