//! One screen: its two windows, the islands and whatever is open above them.
use crate::clips::Flight;
use crate::layout;
use crate::state::*;
use crate::surface::{px, Cx, Place, Surface};
use crate::ui::{Ctx, Spot};
use crate::views;
use crate::win;
use smooth_compose::parts::{Frame, Lens};
use smooth_compose::play::{Away, Carrier, Held, Touch};
use smooth_compose::{Backdrop, Bitmap, Gfx, GlassStyle, Layer, Thumbs};
use smooth_core::color::Color;
use smooth_core::config::{Edge, Island};
use smooth_core::{rect, Rect};
use smooth_motion::Motion;
use smooth_platform::taskbar::Strip;
use smooth_platform::util::Monitor;
use smooth_platform::wins::{self, Landing};
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::*;
use windows_numerics::{Vector2, Vector3};

// HostBackdrop may already be diffused by DWM. Fade in that layer instead
// of enabling its entire optical strength on the first step of the slider.
fn strip_blur(px:u8)->(f32,f32){
    let x=f32::from(px.min(30));
    (x*(0.30+0.70*x/30.),(x/18.).min(1.))
}
fn strip_fade(t:f32)->f32{
    let u=((t-0.08)/0.92).clamp(0.,1.);
    1.-u*u*(3.-2.*u)
}
#[test]
fn taskbar_blur_and_fade_are_continuous(){
    assert_eq!(strip_blur(0),(0.,0.));
    assert!(strip_blur(1).1<0.06);
    assert_eq!(strip_blur(30),(30.,1.));
    for n in 1..=30{
        let (a,b)=strip_blur(n-1);let (x,y)=strip_blur(n);
        assert!(x>a && y>=b && y-b<=0.06);
    }
    assert_eq!((strip_fade(0.),strip_fade(1.)),(1.,0.));
    for i in 1..=100{assert!(strip_fade(i as f32/100.)<=strip_fade((i-1)as f32/100.));}
}

/// Something open on a screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Panel {
    pub what: What,
    pub monitor: isize,
    /// What it belongs to: an island, a button, the point of a click.
    pub from: Rect,
}

/// A window taken from the bar by its picture, on its way to another place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cargo {
    pub win: isize,
    /// The pointer, on the desktop, and where on the picture it holds it, in units of the interface.
    pub at: (i32, i32),
    pub grip: (f32, f32),
    /// The part of the desktop where letting go puts it back.
    pub home: Rect,
    /// Where it goes when it is let go now, if anywhere.
    pub to: Option<Landing>,
}

/// Which island a panel grows out of, if it does.
pub fn grows_from(st: &State, w: &What) -> Option<Island> {
    if st.cfg.bar.floating_panels {
        None
    } else {
        panel_owner(w)
    }
}

/// The island that normally expands, even when the panel is set to float.
pub fn panel_owner(w: &What) -> Option<Island> {
    match w {
        What::Home | What::Code | What::Clips | What::Shot | What::Update => Some(Island::Pill),
        What::Quick(_) | What::Notebook => Some(Island::Status),
        _ => None,
    }
}
pub fn in_the_middle(w: &What) -> bool {
    matches!(w, What::Settings(_) | What::Welcome(_) | What::Switcher)
}

/// Only actions which deliberately take the user to an app or Start. Middle click
/// is a new app window only on a dock App spot; preview middle-click closes a window.
fn explicit_click_policy(act: &Act) -> win::ClickPolicy {
    use win::ClickPolicy::*;
    match act {
        Act::App(_) => App,
        Act::FocusApp(_) | Act::Window(_) | Act::Launch(_) | Act::Admin(_) | Act::NewWindow(_)
        | Act::Open(What::Start) | Act::Toggle(What::Start) => Left,
        _ => Passive,
    }
}
fn click_policy(st: &State, what:&What, slot:Slot, spot:&crate::ui::Spot) -> win::ClickPolicy {
    if let Act::Tray(n)=spot.act {
        use win::ClickPolicy::*;
        if !spot.native_tray_snapshot_current(st) {return Passive;}
        let quick=*what==What::Quick(crate::state::Quick::Tray) && matches!(slot,Slot::Pop|Slot::Bar(Island::Status));
        let bar=match slot {Slot::Bar(i) if *what==What::Island(i)=>crate::views::bar::tray_source(st,i,n,spot.drag.as_deref()),_=>None};
        if (quick || matches!(bar,Some(crate::views::bar::BarTraySource::NativeGroup(_)))) && matches!(spot.alt,Act::TrayMenu(i) if i==n){return NativeTray;}
        if matches!(bar,Some(crate::views::bar::BarTraySource::Headset(_))){return NativeTrayLeft;}
        return Passive;
    }
    let act=&spot.act;
    if let Act::Result(invocation) = act {
        // Only the immutable intended action is classified here. Its actual
        // authorization is checked at activation, not by a stale index.
        if crate::search_identity::takes_foreground(st, invocation) { win::ClickPolicy::Left }
        else { win::ClickPolicy::Passive }
    } else {
        explicit_click_policy(act)
    }
}

/// How much of the bar a screen shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Here,
    /// Only the pill, because it has something to say.
    Pill,
    /// Nothing of it, but there is a panel in the middle of the screen.
    Panel,
    /// Nothing at all, and the window is gone too.
    Gone,
}

/// What decides about that.
#[derive(Clone, Copy, Debug, Default)]
pub struct Scene {
    /// The bar is not wanted right now.
    pub away: bool,
    /// The pointer called it back.
    pub revealed: bool,
    /// Something belonging to the bar is open.
    pub used: bool,
    pub middle: bool,
    pub news: bool,
}
impl Side {
    pub fn of(s: Scene) -> Side {
        match s {
            _ if !s.away || s.revealed || s.used => Side::Here,
            _ if s.news => Side::Pill,
            _ if s.middle => Side::Panel,
            _ => Side::Gone,
        }
    }
    pub fn shows(self, i: Island) -> bool {
        match self {
            Side::Here => true,
            Side::Pill => i == Island::Pill,
            Side::Panel | Side::Gone => false,
        }
    }
}

#[derive(Default, Clone)]
pub struct Shown {
    pub panel: Option<Panel>,
    pub menu: Option<Panel>,
    pub tip: Option<Panel>,
    /// The colour preview outlives hover and the bar itself.
    pub picker: Option<Panel>,
    /// An island under the pointer while it is being dragged, and the pointer's place.
    pub held: Option<(isize, Island, f32)>,
    pub cargo: Option<Cargo>,
}

/// The layers of a screen, from the top.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Menu,
    Sheet,
    Pop,
    Bar(Island),
}

/// Only thumbnails emitted by the current rendered sheet/pop/cargo may
/// survive a frame delay. Keep both content and actual HWND-owner identity
/// (Store windows can use a separate frame PID), and local preview scope.
#[derive(Clone, Copy)]
struct ThumbSource {
    layer: usize,
    hwnd: isize,
    listed: u32,
    raw: u32,
    monitor: Option<isize>,
}
impl ThumbSource {
    fn live(self) -> bool {
        self.raw != 0 && wins::matches_listed_pid(self.hwnd, self.listed)
            && self.monitor.is_none_or(|m| wins::on_monitor(self.hwnd, m))
            && wins::pid(smooth_platform::util::hwnd(self.hwnd)) == self.raw
    }
}

/// A docked touch keyboard and an admitted upright bar both keep popup growth out of islands.
fn bar_panel_can_grow(vertical:bool,touch_height:Option<f32>)->bool{!vertical&&touch_height.is_none()}

#[cfg(test)]
#[test]
fn combined_side_or_docked_keyboard_never_grows_the_bar(){
    assert!(bar_panel_can_grow(false,None));
    assert!(!bar_panel_can_grow(true,None));
    assert!(!bar_panel_can_grow(false,Some(500.)));
    assert!(!bar_panel_can_grow(true,Some(500.)));
}

pub struct Overlay {
    pub m: Monitor,
    pub scale: f32,
    pub ctx: Ctx,
    touch_height: Option<f32>,
    pub show: isize,
    pub input: isize,
    pointer: SpriteVisual,
    gfx: Rc<Gfx>,
    _target: DesktopWindowTarget,
    /// The islands, and what opens above them.
    base: SpriteVisual,
    base_blur: SpriteVisual,
    frost: SpriteVisual,
    grain: std::cell::RefCell<Option<CompositionSurfaceBrush>>,
    bars: ContainerVisual,
    panels: ContainerVisual,
    touch: Touch,
    style: GlassStyle,
    wall: Option<Layer>,
    lens: Lens,
    thumbs: Thumbs,
    thumbs_at: Option<Instant>,
    thumb_sources: Vec<ThumbSource>,
    // DWM thumbnails live in a separate composition tree. Give both trees the same
    // physical pixel offset each frame instead of starting independent springs.
    slide: Option<(Instant, f32, f32)>,
    strip: Option<Strip>,
    pub bar: Vec<(Island, Surface)>,
    /// What takes each of them over the edge and back.
    carriers: Vec<(Island, Carrier)>,
    pop: Option<Surface>,
    sheet: Option<Surface>,
    /// A failed Settings resume may have advanced logical scroll without
    /// painting/attaching every strip. Do not trust that body on retry.
    retry_settings_sheet: bool,
    menu: Option<Surface>,
    /// A context menu anywhere makes a click outside it dismiss-only.
    click_menu_open: bool,
    profile_inputs_ready: bool,
    tip: Option<Surface>,
    /// The picture under the pointer, and the outline and the shade of the place the window goes to.
    cargo: Option<Surface>,
    target: Option<[Frame; 2]>,
    leaving: Vec<(Surface, Option<Carrier>)>,
    /// Drag previews fading out after a drop, and when to remove them.
    fading_drags: Vec<(ContainerVisual, Instant)>,
    /// Only one screenshot can own the pill. Fading clipboard drags are independent.
    shot_flight: Option<ContainerVisual>,
    /// What is being dragged out of the stash.
    held: Option<Held>,
    region: Vec<(i32, i32, i32, i32, i32)>,
    pub side: Side,
    /// The pill is out without the others, so it takes the middle of the screen.
    alone: bool,
    /// What was out of sight goes to its new place unseen.
    unseen: bool,
    warm_until:Instant,
    /// Something is full screen here, and the edge belongs to it.
    kept_off: bool,
    game_input_hidden: bool,
    /// Temporarily leave the hidden wake edge to an actual native move/size.
    native_move_edge: bool,
    hide_at: Option<Instant>,
}

/// A preview moves in only 64 milliseconds. Both compositor surfaces share this one integer-pixel step.
fn preview_step(elapsed: Duration, from: (f32, f32), scale: f32) -> (f32, f32, bool) {
    let t = (elapsed.as_secs_f32() / 0.064).min(1.0);
    let k = (1.0 - t).powi(3);
    ((from.0 * k * scale).round(), (from.1 * k * scale).round(), t >= 1.0)
}

/// The paint surface can finish an exit animation (or a brief hidden-edge
/// touch effect) while the input region has already changed.
fn desired_visibility(side: Side, hiding_later: bool, game_input_hidden: bool, native_move_edge:bool) -> (bool, bool) {
    (side != Side::Gone || hiding_later, !game_input_hidden && !(side==Side::Gone&&native_move_edge))
}
fn hidden_wake_edge(side:Side,kept_off:bool,native_move_edge:bool)->bool{
    side!=Side::Here&&!kept_off&&!native_move_edge
}

/// Touching the passive edge already wakes the old Gone paint/input windows
/// and grants their exit timer. A visual preference may gate only the glow.
fn edge_touch_effects(side:Side,native_move_edge:bool,animated:bool,glow:bool)->(bool,bool){
    if !animated||side==Side::Here||native_move_edge{return (false,false);}
    (side==Side::Gone,glow)
}

/// Fullscreen coverage may end while auto-hide still wants a Gone scene.
/// In that case neither a scene transition nor a new foreground event will
/// necessarily raise the newly restored edge. Rearm only that exact input.
fn hidden_edge_needs_raise(reclaimed: bool, was: Side, side: Side, kept_off: bool, game_input_hidden: bool, native_menu: bool) -> bool {
    reclaimed && was == Side::Gone && side == Side::Gone && !kept_off && !game_input_hidden && !native_menu
}

fn corner_enabled(side: Side, kept_off: bool, game_input_hidden: bool) -> bool {
    side == Side::Here && !kept_off && !game_input_hidden
}

fn corner_hit(r: Rect, scale: f32, x: f32, y: f32) -> bool {
    px(r, scale).contains((x * scale).round(), (y * scale).round())
}

impl Overlay {
    pub fn new(gfx: &Rc<Gfx>, st: &State, m: &Monitor) -> Result<Overlay> {
        let (show, input) = win::pair(m.x, m.y, m.w, m.h)?;
        Self::inside(gfx, st, m, show, input).inspect_err(|_| {
            win::destroy(input);
            win::destroy(show);
        })
    }
    fn inside(gfx: &Rc<Gfx>, st: &State, m: &Monitor, show: isize, input: isize) -> Result<Overlay> {
        let scale = m.scale * st.cfg.general.interface_scale();
        let c = &gfx.compositor;
        // Not the topmost layer: live pictures of windows go above it.
        let target = unsafe { c.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(smooth_platform::util::hwnd(show), false)? };
        let root = c.CreateContainerVisual()?;
        target.SetRoot(&root)?;
        let (bars, panels) = (c.CreateContainerVisual()?, c.CreateContainerVisual()?);
        let glow = st.pal.accent;
        let touch = Touch::new(gfx, (620.0 * scale, 150.0 * scale), glow.alpha(0.55))?;
        root.Children()?.InsertAtTop(&touch.visual)?;
        let base = c.CreateSpriteVisual()?;
        let base_blur = c.CreateSpriteVisual()?;
        base_blur.SetIsVisible(false)?;
        root.Children()?.InsertAtTop(&base_blur)?;
        root.Children()?.InsertAtTop(&base)?;
        // Grain must remain visible over an opaque tint, without covering controls.
        let frost=c.CreateSpriteVisual()?;
        frost.SetIsVisible(false)?;
        root.Children()?.InsertAtTop(&frost)?;
        root.Children()?.InsertAtTop(&bars)?;
        root.Children()?.InsertAtTop(&panels)?;
        let pointer=c.CreateSpriteVisual()?;
        pointer.SetIsVisible(false)?;
        root.Children()?.InsertAtTop(&pointer)?;
        let o = Overlay {
            ctx: Ctx { apps: 0, monitor: m.id, w: m.w as f32 / scale, h: m.h as f32 / scale },
            m: m.clone(),
            scale,
            show,
            input,
            gfx: gfx.clone(),
            _target: target,
            pointer,
            base,
            base_blur,frost,grain:Default::default(),
            bars,
            panels,
            touch,
            style: GlassStyle::with_shadow(gfx, Backdrop::Solid, scale, Self::shadow(st), ColourSetting::Shadow.color(st))?,
            wall: None,
            lens: Lens::new(gfx)?,
            thumbs: Thumbs::new(show, smooth_platform::util::rounded_thumbnails_supported()),
            thumbs_at: None,
            thumb_sources: vec![],
            slide: None,
            strip: None,
            bar: vec![],
            carriers: vec![],
            pop: None,
            sheet: None,
            retry_settings_sheet:false,
            touch_height: None,
            menu: None,
            click_menu_open: false,
            profile_inputs_ready:false,
            tip: None,
            cargo: None,
            target: None,
            leaving: vec![],
            fading_drags: vec![],
            shot_flight: None,
            held: None,
            region: vec![],
            side: Side::Here,
            alone: false,
            unseen: false,
            warm_until:Instant::now()+Duration::from_millis(850),
            kept_off: false,
            game_input_hidden: false,
            native_move_edge: false,
            hide_at: None,
        };
        win::visible(show, true);
        win::visible(input, true);
        Ok(o)
    }
    fn shadow(st: &State) -> f32 {
        if !st.cfg.look.shadow {
            return 0.0;
        }
        (if st.pal.dark { 1.0 } else { 0.62 }) * f32::from(st.cfg.look.shadow_opacity) / 100.0
    }
    /// Pixels of the window as units of the interface.
    pub fn point(&self, x: i32, y: i32) -> (f32, f32) {
        (x as f32 / self.scale, y as f32 / self.scale)
    }

    /// Glass made of a blurred picture of the wallpaper; `None` for live blur or a plain colour.
    pub fn restyle(&mut self, st: &State, motion: Motion, solid: bool, wall: Option<&Rc<Bitmap>>) -> Result<()> {
        let backdrop = match wall {
            _ if solid => Backdrop::Solid,
            Some(b) => {
                let l = self.gfx.layer()?;
                l.paint(b.w as f32, b.h as f32, 1.0, |p| p.image(b, p.area(), 0.0, 1.0))?;
                l.stretch()?;
                let brush = l.brush().cast()?;
                self.wall = Some(l);
                Backdrop::Wallpaper(brush)
            }
            None => Backdrop::Live,
        };
        self.style = GlassStyle::with_shadow(&self.gfx, backdrop, self.scale, Self::shadow(st), ColourSetting::Shadow.color(st))?;
        self.style.blur = f32::from(st.cfg.look.blur) * self.scale;
        self.style.opacity = f32::from(st.cfg.look.opacity) / 100.0;
        self.style.liquid = st.cfg.look.liquid && !solid;
        self.style_base(st)?;
        let cx = Cx { gfx: &self.gfx, st, motion, ctx: self.ctx, scale: self.scale, lens: &self.lens };
        for s in self.bar.iter_mut().map(|b| &mut b.1).chain([&mut self.pop, &mut self.sheet, &mut self.menu, &mut self.tip, &mut self.cargo].into_iter().flatten()) {
            s.redo(&cx, &self.style)?;
        }
        self.target = None;
        Ok(())
    }

    pub fn game_pointer(&self,at:Option<(i32,i32)>)->Result<()> {
        let Some((x,y))=at else{return self.pointer.SetIsVisible(false)};
        if self.pointer.Brush().is_err(){
            let layer=self.gfx.layer()?;
            let k=self.m.scale.max(1.);
            layer.paint(22.,28.,k,|p|{
                // Draw a high-contrast arrow with a one-pixel outline. Top-left is the hotspot.
                for (y,(left,right)) in [(1,1),(1,2),(1,3),(1,4),(1,5),(1,6),(1,7),(1,8),(1,9),(1,10),(1,11),(1,12),(1,13),(1,14),(1,15),(1,16),(1,10),(1,11),(1,11),(1,12),(1,12),(1,13),(8,13),(9,14),(9,13),(10,11)].into_iter().enumerate(){
                    let y=y as i32;
                    let stripe=|a:i32,b:i32|{
                        p.fill(rect((a-1)as f32,y as f32,(b-a+3)as f32,2.),0.,Color::BLACK);
                        if b>a {p.fill(rect(a as f32,y as f32,(b-a)as f32,1.),0.,Color::WHITE);}
                    };
                    if (16..22).contains(&y){stripe(1,22-y);stripe(y/2-2,right);}else{stripe(left,right);}
                }
            })?;
            self.pointer.SetSize(Vector2{X:22.*k,Y:28.*k})?;
            self.pointer.SetBrush(layer.brush())?;
        }
        self.pointer.SetOffset(Vector3{X:(x-self.m.x)as f32,Y:(y-self.m.y)as f32,Z:0.})?;
        self.pointer.SetIsVisible(true)
    }
    pub fn style_base(&self, st: &State) -> Result<()> {
        use smooth_compose::glass::{live_blur, ui_color};
        let c = &self.gfx.compositor;
        let cfg = &st.cfg.bar;
        let col = st.bar_colour();
        self.base.SetOpacity(f32::from(cfg.background_opacity) / 100.0)?;
        let fade = |color: Color| -> Result<CompositionLinearGradientBrush> {
            let g = c.CreateLinearGradientBrush()?;
            let side=layout::side(st,self.m.id);let (edge,away)=if side.far(){(1.,0.)}else{(0.,1.)};
            let (x1,y1)=side.turn((0.,edge));let (x2,y2)=side.turn((0.,away));
            g.SetStartPoint(Vector2{X:x1,Y:y1})?;
            g.SetEndPoint(Vector2{X:x2,Y:y2})?;
            let stops=g.ColorStops()?;
            for i in 0..=12 {
                let t=i as f32/12.0;
                stops.Append(&c.CreateColorGradientStopWithOffsetAndColor(t,ui_color(color.alpha(strip_fade(t))))?)?;
            }
            Ok(g)
        };
        if cfg.background_fade {
            self.base.SetBrush(&fade(col)?)?;
        } else {
            self.base.SetBrush(&c.CreateColorBrushWithColor(ui_color(col))?)?;
        }
        let frost=f32::from(cfg.background_frost.min(100))/100.;
        if cfg.flat_bar && frost>0. && st.look.transparency {
            let paint=||->Result<()>{
                let mut grain=self.grain.borrow_mut();
                if grain.is_none(){
                    *grain=Some(smooth_compose::glass::frost_texture(&self.gfx,(self.m.w as u32).clamp(1,4096),80)?);
                }
                if let Some(texture)=grain.as_ref(){
                    if cfg.background_fade{
                        let mask=c.CreateMaskBrush()?;
                        mask.SetSource(texture)?;
                        mask.SetMask(&fade(Color::WHITE)?)?;
                        self.frost.SetBrush(&mask)?;
                    }else{self.frost.SetBrush(texture)?;}
                }
                self.frost.SetOpacity(frost*0.68)
            };
            if paint().is_err(){self.frost.SetBrush(None::<&CompositionBrush>)?;}
        }else{
            self.frost.SetBrush(None::<&CompositionBrush>)?;
            self.grain.borrow_mut().take();
        }
        let (amount,opacity)=strip_blur(cfg.background_blur);
        self.base_blur.SetOpacity(opacity)?;
        if cfg.flat_bar && cfg.background_blur > 0 && st.look.transparency && smooth_platform::util::live_glass_supported() {
            let set_blur = || -> Result<()> {
                let brush = live_blur(c, amount * self.scale, 1.0-0.42*frost)?;
                if cfg.background_fade {
                    let mask = c.CreateMaskBrush()?;
                    mask.SetMask(&fade(Color::WHITE)?)?;
                    mask.SetSource(&brush)?;
                    self.base_blur.SetBrush(&mask)?;
                } else {
                    self.base_blur.SetBrush(&brush)?;
                }
                Ok(())
            };
            // The system may block live composition on a remote desktop. In that case keep the tint.
            if set_blur().is_err() {
                self.base_blur.SetBrush(None::<&CompositionBrush>)?;
            }
        } else {
            self.base_blur.SetBrush(None::<&CompositionBrush>)?;
        }
        Ok(())
    }

    pub fn tint_opacity(&self, percent:u8) {
        let _=self.base.SetOpacity(f32::from(percent)/100.);
    }

    /// The exact same rounded pixel band for the visual backing, native
    /// reservation and side input surface at negative origins/fractional DPI.
    fn physical_band(&self,st:&State)->Rect{
        let side=layout::side(st,self.m.id);
        if let Some(strip)=smooth_core::vertical_geometry::PixelStrip::from_dips(self.m.id,&self.m.name,
            self.m.x,self.m.y,self.m.w,self.m.h,side,layout::depth(st,self.ctx),self.scale){
            let [l,t,r,b]=strip.rect();return rect((l-self.m.x) as f32,(t-self.m.y) as f32,(r-l) as f32,(b-t) as f32);
        }
        // Existing tiny-display fallback; no invalid native reservation is made.
        px(layout::edge_strip(st,self.ctx),self.scale)
    }
    /// Keep maximised windows off the bar.
    pub fn reserve(&mut self, st: &State, on: bool) {
        if !on {
            self.strip = None;
            return;
        }
        let side=layout::side(st,self.m.id);let band=self.physical_band(st);
        let depth=if side.vertical(){band.w as i32}else{band.h as i32};
        let cross=if side.vertical(){self.m.w}else{self.m.h};
        if depth<=0||depth>=cross{self.strip=None;return;}
        self.strip.get_or_insert_with(|| Strip::new(self.show, win::STRIP)).set_side(&self.m,side,depth);
    }
    pub fn has_strip(&self) -> bool { self.strip.is_some() }
    pub fn recheck_strip(&mut self, explorer: (isize,u32)) -> Option<u64> {
        self.strip.as_mut()?.recheck(explorer)
    }
    /// The part of the monitor the bar needs, down to the edge: `left, top, right, bottom`.
    pub fn area(&self, st: &State) -> (i32, i32, i32, i32) {
        if layout::vertical(st,self.ctx){
            let r=self.physical_band(st);
            return (self.m.x+r.x as i32,self.m.y+r.y as i32,self.m.x+r.right() as i32,self.m.y+r.bottom() as i32);
        }
        let (m, h) = (&self.m, ((layout::strip(st) + 4.0 - layout::MARGIN) * self.scale).round() as i32);
        match st.cfg.bar.edge {
            Edge::Bottom => (m.x, m.y + m.h - h, m.x + m.w, m.y + m.h),
            Edge::Top => (m.x, m.y, m.x + m.w, m.y + h),
        }
    }
    pub fn forget_strip(&mut self) {
        self.strip = None;
    }

    pub(crate) fn retry_settings_sheet(&mut self){self.retry_settings_sheet=true;}

    /// Established by an accepted exact keyboard callback. It is the only
    /// keyboard-driven reason an attached editor may have moved to Pop.
    pub(crate) fn touch_keyboard_docked(&self)->bool{self.touch_height.is_some()}

    pub(crate) fn touch_viewport_height(&self)->Option<f32>{self.touch_height}
    pub(crate) fn touch_height_for(&self,bounds:Option<(i32,i32,i32,i32)>)->Option<f32>{
        let m=&self.m;
        bounds.map(|r|smooth_core::layout::above_keyboard((m.x,m.y,m.x.saturating_add(m.w),m.y.saturating_add(m.h)),r))
            .filter(|&h|h<m.h).map(|h|h as f32/self.scale)
    }
    /// Only floating panels and menus avoid a docked touch keyboard.
    pub fn touch_keyboard(&mut self, bounds: Option<(i32, i32, i32, i32)>) -> bool {
        self.touch_height=self.touch_height_for(bounds);
        let blocked=self.touch_workspace_blocked();
        if blocked { self.invalidate_profile_inputs(); }
        blocked
    }
    pub(crate) fn touch_workspace_blocked(&self)->bool {
        smooth_core::layout::touch_workspace_blocked(self.touch_height)
    }

    /// Bring everything on this screen in line with the state.
    pub fn refresh(&mut self, st: &State, motion: Motion, shown: &Shown, dirty: u32) -> Result<()> {
        if self.retry_settings_sheet{
            // Remove only the failed Settings visual. Keep the marker on
            // failure so a later refresh cannot use a logically advanced,
            // partially composed body as a successful scroll restoration.
            if let Some(s)=self.sheet.as_ref().filter(|s|matches!(s.what,What::Settings(_))){
                self.panels.Children()?.Remove(&s.glass.root)?;
                self.sheet=None;
            }
            self.retry_settings_sheet=false;
        }
        // Preserve the logical editor/draft but do not paint or accept stale
        // floating actions in space the observed native keyboard covers.
        let blocked=self.touch_workspace_blocked();
        self.click_menu_open = shown.menu.as_ref().is_some_and(|p|p.monitor!=self.m.id||!blocked);
        let sh = self.gfx.shared.clone();
        let mine = |p: &Option<Panel>| p.clone().filter(|p| p.monitor == self.m.id&&!blocked);
        let (panel, menu, tip) = (mine(&shown.panel), mine(&shown.menu), mine(&shown.picker).or_else(|| mine(&shown.tip)));
        let vertical=layout::vertical(st,self.ctx);
        let grown = panel.as_ref().filter(|_|bar_panel_can_grow(vertical,self.touch_height)).and_then(|p| Some((grows_from(st, &p.what)?, views::size(st, &sh, self.ctx, &p.what))))
            .filter(|(i,_)|st.bar_shows(self.m.id,*i));
        let mut places = layout::islands(st, &sh, &mut self.ctx, grown);
        // A keyboard shortcut still opens its explicit panel when its owner
        // is not in this display's bar. Use the existing floating geometry.
        let grown=grown.filter(|(i,_)|places.iter().any(|(k,_)|k==i));
        if self.alone && !vertical {
            if let Some(p) = places.iter_mut().find(|p| p.0 == Island::Pill) {
                p.1.x = ((self.ctx.w - p.1.w) / 2.0).round();
            }
        }
        let held_island = shown.held.filter(|h| h.0 == self.m.id);
        if let Some((_, i, x)) = held_island {
            if let Some(p) = places.iter_mut().find(|p| p.0 == i) {
                if vertical {p.1.y=(x-p.1.h/2.).clamp(layout::MARGIN,(self.ctx.h-p.1.h-layout::MARGIN).max(layout::MARGIN));}
                else{p.1.x = (x - p.1.w / 2.0).clamp(layout::MARGIN, (self.ctx.w - p.1.w - layout::MARGIN).max(layout::MARGIN));}
            }
        }
        // Optional append is performed after ordinary placement. It neither
        // feeds the fit loop nor rearranges an existing island or app.
        if st.cfg.bar.recycle_bin && !blocked && held_island.is_none() && grown.is_none() {
            crate::recycle_bin::append_space(&mut places,self.ctx.w,self.ctx.h,vertical,f32::from(st.cfg.bar.panel_gap));
        }
        let bottom = st.cfg.bar.edge == Edge::Bottom;
        let edge = layout::side(st,self.m.id).pivot();
        let cx = Cx { gfx: &self.gfx, st, motion, ctx: self.ctx, scale: self.scale, lens: &self.lens };
        let size = (self.m.w as f32, self.m.h as f32);
        let first = self.bar.is_empty();
        let warming=Instant::now()<self.warm_until && panel.is_none() && held_island.is_none();
        let unseen = std::mem::take(&mut self.unseen) || warming;

        let mut old = std::mem::take(&mut self.bar);
        for (i, r) in &places {
            let what = panel.as_ref().map(|p| &p.what).filter(|_| grown.is_some_and(|(owner, _)| owner == *i)).cloned().unwrap_or(What::Island(*i));
            match old.iter().position(|b| b.0 == *i) {
                Some(k) => {
                    let (_, mut s) = old.remove(k);
                    let held = held_island.is_some_and(|h| h.1 == *i);
                    let opens = matches!(s.what, What::Island(_)) && !matches!(what, What::Island(_));
                    // Growing swings a little, going back does not.
                    let axis_changed=s.glass.anchor()!=edge;
                    if axis_changed{s.glass.set_anchor(edge.0,edge.1)?;s.glass.lift(0.,None)?;}
                    let spring = match panel {
                        _ if held || unseen || axis_changed => None,
                        None if r.w <= s.rect.w && r.h <= s.rect.h => motion.retreat(),
                        _ => motion.panel(),
                    };
                    s.update(&cx, &what, *r, dirty, spring)?;
                    if opens || held {
                        s.glass.lift(0.0, motion.feedback())?;
                        // Panels lie above the other islands.
                        if let Some((_, c)) = self.carriers.iter().find(|c| c.0 == *i) {
                            self.bars.Children()?.Remove(&c.visual)?;
                            self.bars.Children()?.InsertAtTop(&c.visual)?;
                        }
                    }
                    if *i == Island::Apps {
                        s.page.turn(&cx, panel.as_ref().is_some_and(|p| p.what == What::Start))?;
                    }
                    self.bar.push((*i, s));
                }
                None => {
                    let s = Surface::new(&cx, &self.style, size, &what, *r, edge)?;
                    let c = Carrier::new(&self.gfx, &s.glass)?;
                    self.bars.Children()?.InsertAtTop(&c.visual)?;
                    if first || warming || !self.side.shows(*i) {
                        if !self.side.shows(*i) { c.stow()?; }
                        s.glass.show()?;
                    } else {
                        s.glass.pop_in(px(*r, self.scale).center_point(), motion.popover())?;
                    }
                    self.carriers.push((*i, c));
                    self.bar.push((*i, s));
                }
            }
        }
        for (i, s) in old {
            s.glass.pop_out(motion.popover())?;
            let c = self.carriers.iter().position(|c| c.0 == i).map(|k| self.carriers.remove(k).1);
            self.leaving.push((s, c));
        }

        if first {
            // Tray registrations and window discovery arrive in bursts. Reveal one
            // composed row instead of launching a spring per newly registered icon.
            let delay=if motion.reduced {Duration::ZERO} else {Duration::from_millis(125)};
            smooth_compose::glass::fade(&self.bars,Some(0.),1.,motion.content_in(),delay)?;
        }
        let cx = Cx { gfx: &self.gfx, st, motion, ctx: self.ctx, scale: self.scale, lens: &self.lens };

        // What floats: at most one popover, one sheet, one menu, one tooltip.
        let floating = |p: &Option<Panel>, sheet: bool| p.clone().filter(|p| grown.is_none() && in_the_middle(&p.what) == sheet);
        let apps = places.iter().find(|i| i.0 == Island::Apps && st.cfg.bar.magnify).map(|i| i.1);
        // Unlike the historical p.from, this is the current rendered anchor
        // on this exact monitor; hidden profiles/buttons/absent widgets may
        // not supply a guessed Start origin. No lookup is needed by default.
        use smooth_core::config::StartAt;
        let start_side=layout::start_side(st,self.ctx);
        // Docked touch owns the restricted pane. Its transient viewport must
        // not repurpose the old physical anchor, so use the admitted fallback.
        let (start_anchor,start_band)=if self.touch_height.is_none()&&panel.as_ref().is_some_and(|p|p.what==What::Start)&&!st.cfg.search.start_at.is_default(){
            let visible=self.bar.iter().filter(|(i,s)|s.what==What::Island(*i)&&self.side.shows(*i)&&st.bar_shows(self.m.id,*i));
            // A live alert/expanded resting pill can be deeper than the old
            // reservation. The optional pane must clear the actual islands.
            let band=visible.clone().try_fold(layout::depth(st,self.ctx),|d,(_,s)|
                layout::start_anchor_depth(start_side,self.ctx,s.rect).map(|edge|d.max(edge))).unwrap_or(0.0);
            let anchor=match st.cfg.search.start_at {
                StartAt::Pill=>visible.clone().find(|(i,_)|*i==Island::Pill).map(|(_,s)|s.rect),
                StartAt::Button if !st.hide_start(self.m.id)=>visible.clone().find(|(i,_)|*i==Island::Apps).and_then(|(_,s)|{
                    let mut buttons=s.page.out.spots.iter().filter(|spot|matches!(&spot.act,Act::Toggle(What::Start)));
                    let button=buttons.next()?;
                    buttons.next().is_none().then_some(button.r.offset(s.rect.x,s.rect.y))
                }),
                _=>None,
            };
            (anchor,band)
        }else{(None,0.0)};
        let panel_ctx = Ctx { h: self.touch_height.unwrap_or(cx.ctx.h), ..cx.ctx };
        let restricted=vertical||self.touch_height.is_some();
        let rect_of = |p: &Panel| {
            let near_bar = vertical && !in_the_middle(&p.what) || panel_owner(&p.what).is_some_and(|i|
                st.cfg.bar.floating_panels || !places.iter().any(|(k,_)|*k==i));
            let mut available = if near_bar { layout::popover_room(st, panel_ctx) } else { panel_ctx };
            if !near_bar && !in_the_middle(&p.what) {
                available.h -= layout::strip(st);
            }
            let mut s = views::size(st, &sh, available, &p.what);
            if restricted{if let What::Windows(id)=&p.what{s=views::widgets::restricted_preview_size(st,available,id,s);}}
            s.0 = s.0.min(available.w - 16.0);
            s.1 = s.1.min(available.h - 16.0);
            let r=match &p.what {
                What::Settings(_) => layout::settings(panel_ctx, s, st.settings_at),
                w if in_the_middle(w) => layout::middle(panel_ctx, s),
                What::Menu(_) => layout::at(st, panel_ctx, p.from.x, p.from.y, s),
                What::Start => layout::start_at(st,panel_ctx,s,start_side,start_band,start_anchor),
                // Magnified apps reach above the bar.
                What::Tip(_) => layout::above(st, panel_ctx, p.from, s, if apps.is_some_and(|a| a.contains(p.from.cx(), p.from.cy())) { 19.0 } else { 9.0 }),
                _ if near_bar => layout::popover(st, panel_ctx, p.from, s),
                _ => layout::above(st, panel_ctx, p.from, s, 10.0),
            };
            // Keep the exact logical viewport used by views::size for
            // every responsive floating view, leaving stock rendering alone.
            if restricted&&(![r.x,r.y,r.w,r.h].into_iter().all(f32::is_finite)
                ||r.w<=0.||r.h<=0.||r.x<0.||r.y<0.||r.right()>panel_ctx.w+0.1||r.bottom()>panel_ctx.h+0.1){return None;}
            Some((r,restricted.then_some(available)))
        };
        let old_preview = self.pop.as_ref().filter(|s| matches!(s.what, What::Windows(_))).map(|s| (s.what.clone(), s.glass.target().rect.cx()));
        let slots = [(&mut self.pop, floating(&panel, false), edge), (&mut self.sheet, floating(&panel, true), (0.5, 0.5)), (&mut self.menu, menu, (0.0, 0.0)), (&mut self.tip, tip, edge)];
        for (slot, want, anchor) in slots {
            let want=want.and_then(|p|rect_of(&p).map(|layout|(p,layout)));
            match (slot.as_mut(), want) {
                (Some(s), Some((p,(r,viewport)))) => {
                    let axis_changed=s.glass.anchor()!=anchor;
                    if axis_changed{s.glass.set_anchor(anchor.0,anchor.1)?;}
                    let jump = axis_changed||matches!(p.what, What::Windows(_) | What::Settings(_)) || matches!(p.what, What::Menu(_)) && s.what != p.what;
                    s.update_with_viewport(&cx,&p.what,r,dirty,if jump{None}else{motion.follow().filter(|_|s.what==p.what).or(motion.panel())},viewport)?;
                }
                (None, Some((p,(r,viewport)))) => {
                    let s=Surface::new_with_viewport(&cx,&self.style,size,&p.what,r,anchor,viewport)?;
                    self.panels.Children()?.InsertAtTop(&s.glass.root)?;
                    let at = match &p.what {
                        What::Menu(_) => (p.from.x, p.from.y),
                        _ if anchor == (0.5, 0.5) => (r.cx(), r.cy()),
                        _ => (p.from.cx(), if bottom { r.bottom() } else { r.y }),
                    };
                    let time = if matches!(p.what, What::Windows(_)) {
                        Duration::ZERO
                    } else if p.what == What::Switcher {
                        motion.popover().mul_f32(0.6)
                    } else {
                        motion.popover()
                    };
                    if let Err(err)=s.glass.pop_in((at.0*self.scale,at.1*self.scale),time){
                        // It was already inserted. Retain a failed Settings
                        // visual so its scoped retry can remove it exactly.
                        if matches!(p.what,What::Settings(_)){*slot=Some(s);}
                        return Err(err);
                    }
                    *slot=Some(s);
                }
                (Some(_), None) => {
                    let s = slot.take().unwrap();
                    s.glass.pop_out(if matches!(s.what, What::Windows(_)) { Duration::ZERO } else { motion.popover().mul_f32(0.8) })?;
                    self.leaving.push((s, None));
                }
                (None, None) => {}
            }
        }
        if let Some(s) = self.pop.as_ref().filter(|s| matches!(s.what, What::Windows(_)) && !motion.reduced) {
            if old_preview.as_ref().is_none_or(|(w, _)| *w != s.what) {
                let (dx, dy) = old_preview.map_or((0.0, if bottom { 5.0 } else { -5.0 }), |(_, x)| ((x / self.scale - s.rect.cx()).clamp(-62.0, 62.0), 0.0));
                self.slide = Some((Instant::now(), dx, dy));
            }
        } else {
            self.slide = None;
            if old_preview.is_some() && !self.pop.as_ref().is_some_and(|s| matches!(s.what, What::Windows(_))) {
                // Do not leave a live thumbnail from a previous preview above a newly opened panel.
                self.thumbs.clear();
            }
        }
        self.haul(st, motion, shown.cargo.as_ref(), dirty)?;
        if self.cargo.is_none() {
            self.capture_thumb_sources(st);
            self.pictures(motion);
        }
        self.profile_inputs_ready=!st.display_profiles.pending() && win::display_inputs_current();
        self.mask(st);
        Ok(())
    }

    /// Profile edits retire the old hit map immediately. Neither an aside
    /// transition nor a failed frame may expose its stale controls again.
    pub fn invalidate_profile_inputs(&mut self) {
        self.profile_inputs_ready=false;
        win::forget_click_map(self.input);
    }
    pub fn profile_inputs_ready(&self)->bool { self.profile_inputs_ready && win::display_inputs_current() }

    /// The picture of a carried window, if any of it is on this screen.
    fn card(&self, c: &Cargo) -> Option<Rect> {
        let (x, y) = self.point(c.at.0 - self.m.x, c.at.1 - self.m.y);
        let (w, h) = views::widgets::PREVIEW;
        let r = rect(x - c.grip.0 * w, y - c.grip.1 * h, w, h);
        (r.right() > 0.0 && r.x < self.ctx.w && r.bottom() > 0.0 && r.y < self.ctx.h).then_some(r)
    }
    pub fn concerns(&self, c: &Cargo) -> bool {
        c.to.is_some_and(|l| l.monitor == self.m.id) || self.card(c).is_some()
    }
    /// The pointer moves with a window, or without one again. Screens next to each other each show
    /// their part of the picture.
    pub fn haul(&mut self, st: &State, motion: Motion, cargo: Option<&Cargo>, dirty: u32) -> Result<()> {
        if cargo.is_none() && self.cargo.is_none() && self.target.is_none() {
            return Ok(());
        }
        let cx = Cx { gfx: &self.gfx, st, motion, ctx: self.ctx, scale: self.scale, lens: &self.lens };
        let size = (self.m.w as f32, self.m.h as f32);
        let card = cargo.and_then(|c| Some((What::Carried(c.win), self.card(c)?)));
        match (self.cargo.as_mut(), &card) {
            (Some(s), Some((what, r))) => s.update(&cx, what, *r, dirty, None)?,
            (None, Some((what, r))) => {
                // At once: it takes the place of what the pointer was on.
                let s = Surface::new(&cx, &self.style, size, what, *r, (0.0, 0.0))?;
                self.panels.Children()?.InsertAtTop(&s.glass.root)?;
                s.glass.show()?;
                self.cargo = Some(s);
            }
            (Some(_), None) => {
                let s = self.cargo.take().unwrap();
                s.glass.pop_out(motion.popover())?;
                self.leaving.push((s, None));
                self.thumbs.clear();
            }
            (None, None) => {}
        }
        if self.cargo.is_some() {
            self.thumbs_at = None;
            self.capture_thumb_sources(st);
            let list = self.wanted_pictures();
            self.thumbs.show(&list, 9.0 * self.scale);
        }

        let k = self.scale;
        let to = cargo.and_then(|c| c.to).filter(|l| l.monitor == self.m.id).map(|l| l.seen.offset(-self.m.x as f32, -self.m.y as f32).inset(3.0 * k, 3.0 * k));
        match (to, &self.target) {
            (Some(to), t) => {
                if t.is_none() {
                    let accent = st.pal.accent;
                    let f = [Frame::new(&self.gfx, size, (2.0 * k).round(), accent)?, Frame::new(&self.gfx, size, 0.0, accent.alpha(0.12))?];
                    for f in &f {
                        self.panels.Children()?.InsertAtBottom(&f.visual)?;
                    }
                    self.target = Some(f);
                }
                for f in self.target.iter().flatten() {
                    // It opens out of the picture.
                    if let (None, Some((_, r))) = (f.at(), &card) {
                        f.go(px(*r, k), 15.0 * k, None, motion.popover())?;
                    }
                    f.go(to, 11.0 * k, motion.follow(), motion.popover())?;
                }
            }
            (None, Some(t)) => {
                for f in t {
                    f.hide(motion.popover())?;
                }
            }
            (None, None) => {}
        }
        Ok(())
    }
    /// The open popover and what is between it and the edge, on the desktop.
    pub fn nest(&self, st: &State) -> Option<Rect> {
        let r = self.pop.as_ref()?.rect;
        let r = if layout::vertical(st,self.ctx){
            if layout::side(st,self.m.id).far(){rect(r.x,r.y,self.ctx.w-r.x,r.h)}else{rect(0.,r.y,r.right(),r.h)}
        }else if st.cfg.bar.edge == Edge::Bottom { rect(r.x, r.y, r.w, self.ctx.h - r.y) } else { rect(r.x, 0.0, r.w, r.bottom()) };
        Some(px(r, self.scale).offset(self.m.x as f32, self.m.y as f32))
    }
    /// Rebuild only from a new rendered scene; a device/display recovery
    /// must never replay a retiring surface or an old delayed thumbnail.
    pub(crate) fn invalidate_thumbs(&mut self) {
        self.thumbs_at = None;
        self.thumb_sources.clear();
        self.thumbs.recover();
    }
    pub(crate) fn thumbs_healthy(&self) -> bool { self.thumbs.healthy() }
    fn capture_thumb_sources(&mut self, st: &State) {
        let mut sources = vec![];
        for (layer, surface) in [&self.sheet, &self.pop, &self.cargo].into_iter().enumerate() {
            let Some(s) = surface.as_ref() else { continue; };
            let local = matches!(s.what, What::Windows(_)) && st.own_only(self.m.id);
            for (h, _) in &s.page.out.thumbs {
                // The live switch session and per-monitor app projection
                // determine the rendered candidates, not a global HWND scan.
                let eligible = match &s.what {
                    What::Switcher => st.switch.contains(h),
                    What::Windows(id) => st.windows_on(id, self.m.id).iter().any(|w| w.hwnd == *h),
                    What::Carried(window) => window == h,
                    _ => false,
                };
                if !eligible { continue; }
                let Some(w) = st.wins.iter().find(|w| w.hwnd == *h) else { continue; };
                let lease = ThumbSource { layer, hwnd: *h, listed: w.pid, raw: wins::pid(smooth_platform::util::hwnd(*h)),
                    monitor: local.then_some(self.m.id) };
                if lease.live() { sources.push(lease); }
            }
        }
        self.thumb_sources = sources;
    }

    /// Live pictures of windows belong to the compositor, not to our glass, so they are placed by hand.
    fn pictures(&mut self, motion: Motion) {
        let list = self.wanted_pictures();
        if self.pop.as_ref().is_some_and(|s| matches!(s.what, What::Windows(_))) {
            self.thumbs_at = None;
            // Update both the shell geometry and live thumbnail before returning to the message loop.
            // Waiting for the first timer tick exposes the new frame with the old app's thumbnail.
            if self.slide.is_some() {
                self.step_preview(Instant::now());
            } else {
                self.thumbs.show(&list, 10.0 * self.scale);
            }
        } else if list.is_empty() {
            self.thumbs.clear();
            self.thumbs_at = None;
        } else {
            self.thumbs_at.get_or_insert_with(|| Instant::now() + if self.sheet.is_some() { motion.content_out() / 2 } else { motion.popover() / 2 });
        }
    }
    fn wanted_pictures(&self) -> Vec<(isize, u32, Rect)> {
        self.pictures_with_offset((0.0, 0.0))
    }
    fn pictures_with_offset(&self, offset: (f32, f32)) -> Vec<(isize, u32, Rect)> {
        let k = self.scale;
        let fixed = (0.0, 0.0);
        [(&self.sheet, fixed), (&self.pop, offset), (&self.cargo, fixed)]
            .into_iter().enumerate()
            .filter_map(|(layer, (s, by))| Some((layer, s.as_ref()?, by)))
            .flat_map(|(layer, s, by)| s.page.out.thumbs.iter().filter_map(move |(h, r)| {
                let source = self.thumb_sources.iter().find(|source| source.layer == layer && source.hwnd == *h && source.live())?;
                Some((*h, source.raw, px(r.offset(s.rect.x, s.rect.y), k).offset(by.0, by.1)))
            }))
            .collect()
    }

    fn step_preview(&mut self, now: Instant) -> Option<Instant> {
        let ((start, dx, dy), s) = (self.slide?, self.pop.as_ref()?);
        let (x, y, done) = preview_step(now.saturating_duration_since(start), (dx, dy), self.scale);
        let mut shape = s.glass.target();
        shape.rect = px(s.rect, self.scale).offset(x, y);
        let _ = s.glass.move_to(shape, None);
        // Both rounded glass and DWM live pictures use exactly the same pixel displacement.
        let list = self.pictures_with_offset((x, y));
        self.thumbs.show(&list, 10.0 * self.scale);
        if done {
            self.slide = None;
            None
        } else {
            Some(now + Duration::from_millis(7))
        }
    }

    /// Take clicks exactly where there is glass.
    fn mask(&mut self, st: &State) {
        // Match the physical appbar reservation exactly, including fractional scaling.
        let band=self.physical_band(st);

        let shown = self.side == Side::Here && st.cfg.bar.flat_bar;
        for (v, visible) in [(&self.base, shown), (&self.frost,shown&&st.cfg.bar.background_frost>0&&st.look.transparency), (&self.base_blur, shown && st.cfg.bar.background_blur > 0 && st.look.transparency)] {
            let _ = v.SetSize(Vector2 { X: band.w, Y: band.h });
            let _ = v.SetOffset(Vector3 { X: band.x, Y: band.y, Z: 0.0 });
            let _ = v.SetIsVisible(visible);
        }
        let k = self.scale;
        let mut v: Vec<_> = vec![];
        let mask_rect = |r| {
            let r = px(r, k);
            (r.x as i32, r.y as i32, r.right() as i32, r.bottom() as i32, 0)
        };
        if let Some(corner) = self.desktop_corner(st) {
            v.push(mask_rect(corner));
        }
        if self.side == Side::Here && !self.kept_off {
            v.push((band.x as i32,band.y as i32,band.right() as i32,band.bottom() as i32,0));
            for (_, s) in self.bar.iter().filter(|b| st.bar_shows(self.m.id,b.0) && matches!(b.1.what, What::Island(_))) {
                v.push(mask_rect(layout::grip(st,self.ctx,s.rect)));
            }
        }
        if hidden_wake_edge(self.side,self.kept_off,self.native_move_edge) {
            // A thread at the edge brings the bar back.
            let strip = (2.0 * k).round().max(2.0) as i32;
            let y = if st.cfg.bar.edge == Edge::Bottom { self.m.h - strip } else { 0 };
            if layout::vertical(st,self.ctx){
                let x=if layout::side(st,self.m.id).far(){self.m.w-strip}else{0};
                v.push((x,0,x+strip,self.m.h,0));
            }else{v.push((0, y, self.m.w, y + strip, 0));}
        }
        let resting: Vec<Rect> = self.bar.iter().filter(|b| self.side.shows(b.0) && st.bar_shows(self.m.id,b.0) && matches!(b.1.what, What::Island(_))).map(|b| b.1.rect).collect();
        for r in resting {
            // The actually visible alert pill remains interactive, but its
            // invisible extension must not compete with a native snap edge.
            if self.native_move_edge&&self.side!=Side::Here{continue;}
            let r = px(self.to_the_edge(st, r), k);
            v.push((r.x as i32, r.y as i32, r.right() as i32, r.bottom() as i32, 0));
        }
        for s in self.bar.iter().filter(|b| self.side.shows(b.0) && st.bar_shows(self.m.id,b.0)).map(|b| &b.1).chain([&self.pop, &self.sheet, &self.menu].into_iter().flatten()) {
            let r = px(s.rect, k);
            v.push((r.x as i32, r.y as i32, r.right() as i32, r.bottom() as i32, (views::radius(st, &s.what, s.rect.h) * k) as i32));
        }
        if v != self.region {
            win::region(self.input, &v);
            self.region = v;
        }
        self.publish_click_map(st);
    }

    fn drop_policy(&self,st:&State,act:&Act)->crate::drop_policy::Policy {
        use crate::drop_policy::Policy;
        if self.kept_off || st.cfg.bar.drag_delay==0 {return Policy::Reject;}
        let exists=match act {
            Act::App(id) => !st.windows_on(id, self.m.id).is_empty(),
            Act::Window(h) => st.wins.iter().any(|w| w.hwnd == *h && (!st.own_only(self.m.id) || w.monitor == self.m.id)),
            _=>false,
        };
        if exists {Policy::Hover}else{Policy::Reject}
    }
    fn publish_click_map(&self, st: &State) {
        if !self.profile_inputs_ready() {win::forget_click_map(self.input);return;}
        let layers = self.hit_slots(st).into_iter()
            // A click *outside* an open menu only dismisses it, even if a lower
            // island is under the pointer. This mirrors App::press.
            .filter(|slot| !self.click_menu_open || *slot == Slot::Menu)
            .filter_map(|slot| {
            let f = self.surface(slot)?;
            Some(win::ClickLayer {
                rect: f.rect,
                edge: matches!(f.what, What::Island(_)).then(|| (self.to_the_edge(st,f.rect),layout::vertical(st,self.ctx))),
                page: f.page.click_page(f.scroll_epoch,|spot| click_policy(st,&f.what,slot,spot),|act|self.drop_policy(st,act),
                    if !self.kept_off && st.cfg.home.stash {
                        use crate::drop_policy::Policy;
                        if f.what==What::Island(Island::Pill) {Some((rect(0.0,0.0,f.rect.w,f.rect.h),Policy::Pill))}
                        else if f.what==What::Home && st.tab==Tab::Stash {f.page.out.stash_drop.map(|r|(r,Policy::Stash))}
                        else {None}
                    } else {None}),
            })
        }).collect();
        let desktop = (!self.click_menu_open).then(|| self.desktop_corner(st)).flatten().map(|r| px(r, self.scale));
        win::publish_click_map(self.input, win::ClickMap { scale: self.scale, layers, desktop });
    }

    /// The part between the middle of an island and the edge of the screen. It belongs to the island
    /// too: the edge is easy to hit, and the pointer is there when it has called the bar.
    fn to_the_edge(&self, st: &State, r: Rect) -> Rect {
        let side=layout::side(st,self.m.id);
        if side.vertical(){return if side.far(){rect(r.cx(),r.y,self.ctx.w-r.cx(),r.h)}else{rect(0.,r.y,r.cx(),r.h)}}
        match st.cfg.bar.edge {
            Edge::Bottom => rect(r.x, r.cy(), r.w, self.ctx.h - r.cy()),
            Edge::Top => rect(r.x, 0.0, r.w, r.cy()),
        }
    }

    /// The places whose list changed under its chrome since anyone asked.
    pub fn swapped(&mut self) -> Vec<Slot> {
        let mut out = vec![];
        for (i, s) in &mut self.bar {
            if std::mem::take(&mut s.swapped) {
                out.push(Slot::Bar(*i));
            }
        }
        for (slot, s) in [(Slot::Pop, &mut self.pop), (Slot::Sheet, &mut self.sheet), (Slot::Menu, &mut self.menu)] {
            if let Some(s) = s {
                if std::mem::take(&mut s.swapped) {
                    out.push(slot);
                }
            }
        }
        for s in [&mut self.tip, &mut self.cargo].into_iter().flatten() {
            s.swapped = false;
        }
        out
    }
    pub fn surface(&self, s: Slot) -> Option<&Surface> {
        match s {
            Slot::Menu => self.menu.as_ref(),
            Slot::Sheet => self.sheet.as_ref(),
            Slot::Pop => self.pop.as_ref(),
            Slot::Bar(i) => self.bar.iter().find(|b| b.0 == i).map(|b| &b.1),
        }
    }
    /// Do something to a surface that may paint.
    pub fn with<R>(&mut self, st: &State, motion: Motion, s: Slot, f: impl FnOnce(&Cx, &mut Surface) -> R) -> Option<R> {
        let cx = Cx { gfx: &self.gfx, st, motion, ctx: self.ctx, scale: self.scale, lens: &self.lens };
        let surface = match s {
            Slot::Menu => self.menu.as_mut(),
            Slot::Sheet => self.sheet.as_mut(),
            Slot::Pop => self.pop.as_mut(),
            Slot::Bar(i) => self.bar.iter_mut().find(|b| b.0 == i).map(|b| &mut b.1),
        }?;
        let scroll = surface.page.offset_y();
        let result = f(&cx, surface);
        if scroll != surface.page.offset_y() {
            // Hover and feedback don't alter hit geometry; scrolling/focus/reveal can.
            // Refresh immediately instead of waiting for a later Draw.
            self.publish_click_map(st);
        }
        Some(result)
    }
    fn hit_slots(&self,st:&State) -> Vec<Slot> {
        if !self.profile_inputs_ready(){return vec![];}
        let blocked=self.touch_workspace_blocked();
        let mut slots = if blocked{Vec::new()}else{vec![Slot::Menu, Slot::Sheet, Slot::Pop]};
        // An open panel covers its neighbours. Temporary keyboard occlusion
        // never permits the stale pre-refresh grown editor's actions.
        let (open, rest): (Vec<_>, Vec<_>) = self.bar.iter().filter(|b| self.side.shows(b.0)
            && st.bar_shows(self.m.id,b.0)&&(!blocked||matches!(b.1.what,What::Island(_))))
            .partition(|b| !matches!(b.1.what, What::Island(_)));
        slots.extend(open.into_iter().chain(rest).map(|b| Slot::Bar(b.0)));
        slots
    }
    /// What is at a point, from the top layer down.
    pub fn hit(&self, st: &State, x: f32, y: f32) -> Option<(Slot, Option<Place>)> {
        self.hit_slots(st).into_iter().find_map(|s| {
            let f = self.surface(s)?;
            let below = || matches!(f.what, What::Island(_)).then(|| self.to_the_edge(st, f.rect)).filter(|e| e.contains(x, y)).map(|_| smooth_core::vertical_geometry::edge_local(f.rect,x,y,layout::vertical(st,self.ctx)));
            let (lx, ly) = f.local(x, y).or_else(below)?;
            Some((s, f.page.hit(lx, ly)))
        })
    }
    fn desktop_corner(&self, st: &State) -> Option<Rect> {
        corner_enabled(self.side, self.kept_off, self.game_input_hidden)
            .then(|| layout::desktop_corner(st, self.ctx))
    }
    pub fn desktop_corner_at(&self, st: &State, x: f32, y: f32) -> bool {
        // Hit the exact physical pixels used by the region, even when DPI scaling
        // rounds the six-unit boundary between two pixels.
        self.desktop_corner(st).is_some_and(|r| corner_hit(r, self.scale, x, y))
    }
    pub fn edge_strip_at(&self, st: &State, x: f32, y: f32) -> bool {
        self.side==Side::Here&&!self.kept_off&&if layout::vertical(st,self.ctx){self.physical_band(st).contains(x*self.scale,y*self.scale)}else{layout::edge_strip(st,self.ctx).contains(x,y)}
    }
    /// Local anchor capture may outlive the click map's visibility. Keep
    /// private auto-hide/game-input state in the owning overlay proof; a
    /// still allocated or visible HWND is not enough to commit a placement.
    pub(crate) fn local_anchor_surface_current(&self,st:&State,island:Island)->bool {
        self.side==Side::Here&&!self.kept_off&&!self.game_input_hidden&&self.profile_inputs_ready()&&st.bar_shows(self.m.id,island)&&
            self.surface(Slot::Bar(island)).is_some_and(|s|s.what==What::Island(island)&&
                [s.rect.x,s.rect.y,s.rect.w,s.rect.h].into_iter().all(f32::is_finite)&&s.rect.w>0.&&s.rect.h>0.)
    }
    pub fn island_grip_at(&self, st: &State, x: f32, y: f32) -> Option<Island> {
        if self.side != Side::Here || self.kept_off || !self.profile_inputs_ready() {
            return None;
        }
        self.bar.iter().find_map(|(i, s)| {
            (st.bar_shows(self.m.id,*i) && matches!(s.what, What::Island(_)) && layout::grip(st,self.ctx,s.rect).contains(x, y)).then_some(*i)
        })
    }
    /// Remove the tray pane immediately, not after the exit animation, before a native tray menu opens.
    pub fn clear_tray_popup(&mut self, st: &State) {
        if self.pop.as_ref().is_some_and(|s| s.what == What::Quick(Quick::Tray)) {
            let s = self.pop.take().unwrap();
            let _ = self.panels.Children().and_then(|p| p.Remove(&s.glass.root));
            self.mask(st);
        }
    }
    pub fn spot(&self, s: Slot, p: Place) -> Option<(&Spot, Rect)> {
        let f = self.surface(s)?;
        Some((f.page.spot(p)?, f.page.place(p)?.offset(f.rect.x, f.rect.y)))
    }
    pub fn island(&self, i: Island) -> Option<Rect> {
        self.bar.iter().find(|b| b.0 == i).map(|b| b.1.rect)
    }

    /// The pointer is over the apps, at `x` in units of the interface, or no longer there.
    pub fn magnify(&self, x: Option<f32>, motion: Motion) {
        let _ = match x {
            Some(x) => {
                let left = self.island(Island::Apps).map_or(0.0, |r| r.x);
                self.lens.follow((x - left) * self.scale)
            }
            None => Ok(()),
        }
        .and_then(|_| self.lens.strength(x.is_some() as u8 as f32, motion.popover()));
    }
    pub fn lens_to(&self, x: f32) {
        let left = self.island(Island::Apps).map_or(0.0, |r| r.x);
        let _ = self.lens.follow((x - left) * self.scale);
    }

    pub fn levels(&self, v: &[f32; 5], time: Duration) {
        for (_, s) in &self.bar {
            s.page.levels(v, time);
        }
    }
    pub fn has_wave(&self,st:&State) -> bool {
        self.profile_inputs_ready() && self.bar.iter().any(|b| self.side.shows(b.0) && st.bar_shows(self.m.id,b.0) && b.1.page.has_wave())
    }

    /// Send islands over the edge (`false`) or bring them back (`true`), in a wave that starts at
    /// `from`, a place along the bar, or ends there. Returns how long the last one is on its way.
    fn carry(&self, st: &State, motion: Motion, from: Option<f32>, which: impl Fn(Island) -> Option<bool>) -> Duration {
        let cx = Cx { gfx: &self.gfx, st, motion, ctx: self.ctx, scale: self.scale, lens: &self.lens };
        let side=layout::side(st,self.m.id);let vertical=side.vertical();
        let x=from.unwrap_or(if vertical{self.ctx.h/2.}else{self.ctx.w/2.});
        let (dx,dy)=side.inward(-76.*self.scale);
        let far=|r:Rect|if self.alone{0.}else if vertical{(r.y-x).max(x-r.bottom()).max(0.)}else{(r.x-x).max(x-r.right()).max(0.)};
        let list: Vec<_> = self.bar.iter().filter_map(|(i, s)| Some((*i, s, &self.carriers.iter().find(|c| c.0 == *i)?.1, which(*i)?))).collect();
        let (first, last) = list.iter().map(|l| far(l.1.rect)).fold((f32::MAX, 0.0f32), |a, f| (a.0.min(f), a.1.max(f)));
        let mut longest = Duration::ZERO;
        for (i, s, c, on) in list {
            let f = far(s.rect);
            // Reverse on the same vertical line even if fullscreen ends mid-flight.
            let _ = if on {
                let after = motion.wave(f - first);
                if i == Island::Apps {
                    let _=s.page.emerge(&cx,x-if vertical{s.rect.y}else{s.rect.x},after);
                }
                // What grows from less swings further, so the place of the pointer stands out.
                let near = (1.0 - f / 600.0).max(0.0);
                c.enter(Away { x: dx, y: dy, scale: 0.66 - 0.36 * near }, motion.emerge(near), after, motion.content_out())
            } else {
                // The furthest go first, the last one is where the pointer was.
                let after = motion.wave((last - f) * 0.4);
                longest = longest.max(after);
                c.leave(Away { x: dx, y: dy, scale: 0.72 }, motion.sink(), after, motion.popover())
            };
        }
        longest + motion.popover()
    }

    /// Step aside, or come back. `from`: where along the bar the pointer is, if it is on this screen.
    pub fn step_aside(&mut self, st: &State, motion: Motion, side: Side, from: Option<f32>) {
        let was = std::mem::replace(&mut self.side, side);
        if was == side {
            return;
        }
        if side.shows(Island::Pill) {
            let alone = side == Side::Pill;
            self.unseen |= !was.shows(Island::Pill) && self.alone != alone;
            self.alone = alone;
        }
        let time = self.carry(st, motion, from, |i| Some(side.shows(i)).filter(|on| *on != was.shows(i)));
        if side == Side::Gone {
            // Gone from the screen altogether, so the system can hand it to the video or the game.
            self.hide_at = Some(Instant::now() + time + Duration::from_millis(60));
            if !self.kept_off&&!self.native_move_edge {
                win::raise(self.input);
            }
        } else if was == Side::Gone {
            self.wake();
        }
        self.mask(st);
    }
    fn wake(&mut self) {
        self.hide_at = None;
        win::visible(self.show, true);
        win::raise(self.show);
        win::raise(self.input);
    }
    /// Leave the edge to what is full screen: neither the pointer nor clicks end up with us there.
    /// Return true only when this monitor gets its edge back.
    pub fn keep_off(&mut self, st: &State, on: bool) -> bool {
        let was = std::mem::replace(&mut self.kept_off, on);
        if was != on {
            self.mask(st);
        }
        was && !on
    }
    /// This does not touch any foreign window. A Gone scene has no actual
    /// control to receive input; remove its wake region and let reconcile
    /// hide the full-monitor input HWND, not merely its two-pixel region.
    pub fn yield_native_edge(&mut self,st:&State,on:bool)->bool{
        let was=std::mem::replace(&mut self.native_move_edge,on);
        if was!=on{self.mask(st);}
        was&&!on
    }
    /// A deliberate keyboard-opened panel precedes its next scene paint.
    /// Restore only the requested input HWND, not idle edges on other screens.
    pub fn wake_explicit_input(&self){
        if self.native_move_edge&&self.side==Side::Gone{win::visible(self.input,true);}
    }
    /// Reclaim a still-hidden edge after mask and visibility reconciliation;
    /// never raise the paint HWND, disturb a native tray menu or take focus.
    pub fn rearm_hidden_edge(&self, reclaimed: bool, was: Side, native_menu: bool) {
        if !self.native_move_edge&&hidden_edge_needs_raise(reclaimed, was, self.side, self.kept_off, self.game_input_hidden, native_menu) {
            win::raise(self.input);
        }
    }
    /// The pointer touches the edge where the bar is hidden: answer at once.
    pub fn touched(&mut self, st: &State, motion: Motion, along: f32) {
        let time = motion.bloom();
        let (wake,glow)=edge_touch_effects(self.side,self.native_move_edge,!time.is_zero(),st.cfg.bar.edge_glow);
        if wake {
            self.wake();
            self.hide_at = Some(Instant::now() + time);
        }
        if glow {
            let side=layout::side(st,self.m.id);let along=along*self.scale;
            let cross=if side.far(){if side.vertical(){self.m.w as f32}else{self.m.h as f32}}else{0.};
            let (x,y)=side.turn((along,cross));let _=self.touch.at(x,y,time);
        }
    }
    /// Stop a previously running decorative animation when the user turns
    /// it off. Never change HWND visibility, hit masks, focus or edge timers.
    pub(crate) fn clear_edge_glow(&self){
        let _=self.touch.visual.StopAnimation(h!("Opacity"));
        let _=self.touch.visual.SetOpacity(0.0);
    }
    /// An island rises to meet the pointer.
    pub fn lift(&self, st: &State, i: Island, up: bool, motion: Motion) {
        let Some(s) = self.surface(Slot::Bar(i)).filter(|s| i != Island::Apps && (!up || matches!(s.what, What::Island(_)))) else { return };
        let dy=if layout::vertical(st,self.ctx){0.}else{(if st.cfg.bar.edge==Edge::Bottom{-3.}else{3.})*self.scale};
        let _=s.glass.lift(if up&&!motion.reduced{dy.round()}else{0.},motion.follow());
    }
    /// Would something of this size show here, with the pointer there on the desktop?
    pub fn touches(&self, (w, h): (f32, f32), at: (i32, i32)) -> bool {
        // As it leans, it takes a little more.
        let (x, y, r) = (at.0 - self.m.x, at.1 - self.m.y, (w.max(h) * self.scale) as i32 + 40);
        x > -r && x < self.m.w + r && y > -r && y < self.m.h + r
    }
    /// Something of the stash hangs on the pointer. Screens next to each other show their part of it.
    pub fn hold(&mut self, motion: Motion, b: &Bitmap, size: (f32, f32), at: (i32, i32), lean: f32) -> Result<()> {
        let k = self.scale;
        if self.held.is_none() {
            if !self.touches(size, at) {
                return Ok(());
            }
            let (w, h) = ((size.0 * k).round(), (size.1 * k).round());
            // By its lower part, so that the place it goes to can be seen.
            let v = Held::new(&self.gfx, b, (w, h), (w / 2.0, h * 0.86), k, motion.follow())?;
            self.panels.Children()?.InsertAtTop(&v.root)?;
            self.held = Some(v);
            // Over windows that stay on top as well.
            self.raise();
        }
        let v = self.held.as_ref().unwrap();
        v.at((at.0 - self.m.x) as f32, (at.1 - self.m.y) as f32)?;
        v.lean(lean, motion.swing())
    }
    /// The button is up. What was held goes into the program below, or is gone at once.
    pub fn let_go(&mut self, motion: Motion, gently: bool) {
        let Some(v) = self.held.take() else { return };
        let time = if gently { motion.popover() } else { Duration::ZERO };
        if !time.is_zero() {
            let _ = v.leave(motion.retreat(), time);
        }
        self.fading_drags.push((v.root, Instant::now() + time));
    }
    pub fn end_flight(&mut self) -> bool {
        let Some(v) = self.shot_flight.take() else { return false };
        let _ = self.panels.Children().and_then(|c| c.Remove(&v));
        true
    }
    /// The picture of a screenshot flies from the pointer into the pill. Says when it is there; `None`
    /// if it cannot go.
    pub fn fly(&mut self, st: &State, motion: Motion, f: &Flight) -> Option<Duration> {
        if st.pill() != Pill::Shot {
            return None;
        }
        let (b, at) = (&f.picture, f.at);
        let time = motion.flight();
        let k = self.scale;
        let pill = self.surface(Slot::Bar(Island::Pill)).filter(|s| !time.is_zero() && self.side.shows(Island::Pill) && matches!(s.what, What::Island(_)))?.rect;
        let to = px(views::bar::shot_place(st)?.offset(pill.x, pill.y), k);
        // As large as the pointer can hold, and all of it on the screen.
        let w = (f.width * k).min(self.m.w as f32 / 3.0);
        let h = w * to.h / to.w;
        let on = |at: i32, size: f32, all: i32| (at as f32 - size / 2.0).clamp(12.0 * k, (all as f32 - size - 12.0 * k).max(12.0 * k));
        let from = rect(on(at.0 - self.m.x, w, self.m.w), on(at.1 - self.m.y, h, self.m.h), w, h);
        let v = smooth_compose::play::fly(&self.gfx, b, k, from, to, views::bar::SHOT_ROUND * k, f.fresh, time).ok()?;
        self.panels.Children().and_then(|c| c.InsertAtTop(&v)).ok()?;
        self.shot_flight = Some(v);
        Some(time)
    }
    /// For games: not even the thread at the edge stays. A keyboard-opened panel may wake
    /// its own input HWND here before the next paint, so focus never targets a hidden HWND.
    pub fn vanish(&mut self, gone: bool) {
        if std::mem::replace(&mut self.game_input_hidden, gone) != gone {
            win::visible(self.input, !gone);
        }
    }

    /// A native Show Desktop action does not update our logical Side by itself.
    /// Once coverage is recomputed, keep exactly the HWNDs the scene expects.
    pub fn reconcile_visibility(&self) {
        let (paint, input) = desired_visibility(self.side, self.hide_at.is_some(), self.game_input_hidden,self.native_move_edge);
        win::reconcile_visibility(self.show, paint);
        win::reconcile_visibility(self.input, input);
    }

    /// Retire a failed explicit input loan without revealing its paint HWND.
    pub(crate) fn reconcile_input_visibility(&self) {
        let (_,input) = desired_visibility(self.side, self.hide_at.is_some(), self.game_input_hidden, self.native_move_edge);
        win::reconcile_visibility(self.input, input);
    }

    /// Finish what was scheduled. Returns when to look again.
    pub fn tick(&mut self, now: Instant) -> Option<Instant> {
        let mut next: Option<Instant> = None;
        let mut soon = |t: Option<Instant>| {
            if let Some(t) = t {
                next = Some(next.map_or(t, |n| n.min(t)));
            }
        };
        for s in self.bar.iter_mut().map(|b| &mut b.1).chain([&mut self.pop, &mut self.sheet, &mut self.menu, &mut self.tip, &mut self.cargo].into_iter().flatten()) {
            soon(s.tick(now));
        }
        self.leaving.retain_mut(|(s, c)| {
            let t = s.tick(now);
            soon(t);
            // A surface on its way out lives until its glass is hidden.
            let keep = s.glass.leaving();
            if !keep {
                let _ = match c {
                    Some(c) => self.bars.Children().and_then(|k| k.Remove(&c.visual)),
                    None => self.panels.Children().and_then(|k| k.Remove(&s.glass.root)),
                };
            }
            keep
        });
        soon(self.step_preview(now));
        if self.thumbs_at.is_some_and(|t| now >= t) {
            self.thumbs_at = None;
            let list = self.wanted_pictures();
            self.thumbs.show(&list, 9.0 * self.scale);
        }
        soon(self.thumbs_at);
        let panels = &self.panels;
        self.fading_drags.retain(|(v, t)| {
            if now >= *t {
                let _ = panels.Children().and_then(|c| c.Remove(v));
            }
            now < *t
        });
        soon(self.fading_drags.iter().map(|f| f.1).min());
        if self.hide_at.is_some_and(|t| now >= t) {
            self.hide_at = None;
            win::visible(self.show, false);
        }
        soon(self.hide_at);
        next
    }
    pub fn raise(&self) {
        if self.side != Side::Gone {
            win::raise(self.show);
            win::raise(self.input);
        } else if !self.kept_off&&!self.native_move_edge {
            win::raise(self.input);
        }
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        self.thumbs.clear();
        let had_strip=self.strip.is_some();
        self.strip = None;
        if had_strip {
            // Give the queued exact live-window REMOVE its opportunity
            // before destroying the HWND. Never wait indefinitely for Explorer.
            let _=smooth_platform::taskbar::finish(Duration::from_millis(80));
        }
        crate::uia::forget(self.input);
        crate::drop::refuse(self.input);
        win::destroy(self.input);
        win::destroy(self.show);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decorative_edge_toggle_never_changes_the_original_wake_effect(){
        for side in [Side::Here,Side::Pill,Side::Panel,Side::Gone] {
            for guarded in [true,false] {for animated in [true,false] {
                let eligible=animated&&side!=Side::Here&&!guarded;
                let wake=eligible&&side==Side::Gone;
                assert_eq!(edge_touch_effects(side,guarded,animated,true),(wake,eligible));
                assert_eq!(edge_touch_effects(side,guarded,animated,false),(wake,false));
            }}
        }
    }
    #[test]
    fn only_a_reclaimed_still_hidden_edge_needs_a_raise() {
        assert!(hidden_edge_needs_raise(true, Side::Gone, Side::Gone, false, false, false));
        assert!(!hidden_edge_needs_raise(false, Side::Gone, Side::Gone, false, false, false), "no persistent topmost fight");
        assert!(!hidden_edge_needs_raise(true, Side::Gone, Side::Gone, true, false, false), "still fullscreen");
        assert!(!hidden_edge_needs_raise(true, Side::Gone, Side::Gone, false, true, false), "input still hidden");
        assert!(!hidden_edge_needs_raise(true, Side::Gone, Side::Gone, false, false, true), "native tray handoff");
        for side in [Side::Here, Side::Pill, Side::Panel] {
            assert!(!hidden_edge_needs_raise(true, Side::Gone, side, false, false, false), "normal scene wake");
            assert!(!hidden_edge_needs_raise(true, side, Side::Gone, false, false, false), "normal hide transition");
        }
    }

    #[test]
    fn foreground_click_actions_are_narrow() {
        use win::ClickPolicy::*;
        assert_eq!(explicit_click_policy(&Act::App("a".into())), App);
        for act in [Act::FocusApp("a".into()), Act::Launch("a".into()), Act::Admin("a".into()), Act::NewWindow("a".into()), Act::Window(1), Act::Open(What::Start), Act::Toggle(What::Start)] {
            assert_eq!(explicit_click_policy(&act), Left);
        }
        for act in [Act::None, Act::Close, Act::CloseWindow(1), Act::Mute, Act::Tray(0)] {
            assert_eq!(explicit_click_policy(&act), Passive);
        }
    }

    #[test]
    fn window_preview_moves_on_a_shared_pixel_grid() {
        let from = (-40.0, 6.0);
        assert_eq!(preview_step(Duration::ZERO, from, 1.25), (-50.0, 8.0, false));
        assert_eq!(preview_step(Duration::from_millis(32), from, 1.25), (-6.0, 1.0, false));
        assert_eq!(preview_step(Duration::from_millis(64), from, 1.25), (0.0, 0.0, true));
        assert_eq!(preview_step(Duration::from_secs(1), from, 1.25), (0.0, 0.0, true));
    }
    #[test]
    fn desktop_corner_uses_actual_dpi_boundary_and_only_visible_bar() {
        for (w, h) in [(1920, 1080), (3440, 1440)] {
            for scale in [0.75, 1.0, 1.25, 1.5, 2.0] {
                let (dw, dh) = (w as f32 / scale, h as f32 / scale);
                for r in [rect(dw - 6., dh - 64., 6., 64.), rect(dw - 6., 0., 6., 64.)] {
                    let q = px(r, scale);
                    assert!(q.w >= 4. && q.w <= 12.);
                    assert_eq!(q.right(), w as f32);
                    let hit = |x: f32, y: f32| corner_hit(r, scale, x / scale, y / scale);
                    assert!(hit(q.x, q.y)); // first physical pixel, including fractional DPI
                    assert!(hit(q.right() - 1., q.bottom() - 1.));
                    assert!(!hit(q.x - 1., q.y));
                    assert!(!hit(q.x, q.y - 1.));
                    assert!(!hit(q.right(), q.y));
                    assert!(!hit(q.x, q.bottom()));
                }
            }
        }
        for side in [Side::Here, Side::Pill, Side::Panel, Side::Gone] {
            assert_eq!(corner_enabled(side, false, false), side == Side::Here);
            assert!(!corner_enabled(side, true, false));
            assert!(!corner_enabled(side, false, true));
        }
    }

    #[test]
    fn visibility_repair_respects_the_hidden_bar_and_game_input() {
        assert_eq!(desired_visibility(Side::Here, false, false,false), (true, true));
        assert_eq!(desired_visibility(Side::Gone, false, false,false), (false, true));
        assert_eq!(desired_visibility(Side::Gone, false, true,false), (false, false));
        assert_eq!(desired_visibility(Side::Gone, true, true,false), (true, false));
        assert_eq!(desired_visibility(Side::Panel, false, false,false), (true, true));
        assert_eq!(desired_visibility(Side::Pill, false, true,false), (true, false));
    }

    #[test]
    fn native_move_yields_only_hidden_wake_edges_and_restores_normal_visibility(){
        for side in [Side::Gone,Side::Pill,Side::Panel]{
            assert!(hidden_wake_edge(side,false,false));
            assert!(!hidden_wake_edge(side,false,true));
            assert!(!hidden_wake_edge(side,true,false));
        }
        assert_eq!(desired_visibility(Side::Gone,false,false,true),(false,false));
        assert_eq!(desired_visibility(Side::Gone,true,false,true),(true,false));
        assert_eq!(desired_visibility(Side::Gone,false,false,false),(false,true));
        for side in [Side::Here,Side::Pill,Side::Panel]{
            assert_eq!(desired_visibility(side,false,false,true),(true,true));
        }
        assert_eq!(desired_visibility(Side::Gone,false,true,false),(false,false));
    }
    #[test]
    fn the_bar_leaves_only_when_nobody_needs_it() {
        let away = Scene { away: true, ..Default::default() };
        assert_eq!(Side::of(Scene { news: true, middle: true, ..Default::default() }), Side::Here);
        assert_eq!(Side::of(away), Side::Gone);
        assert_eq!(Side::of(Scene { revealed: true, ..away }), Side::Here);
        assert_eq!(Side::of(Scene { used: true, news: true, ..away }), Side::Here);
        assert_eq!(Side::of(Scene { news: true, middle: true, ..away }), Side::Pill);
        assert_eq!(Side::of(Scene { middle: true, ..away }), Side::Panel);
        assert!(Side::Pill.shows(Island::Pill) && !Side::Pill.shows(Island::Apps));
    }
}
