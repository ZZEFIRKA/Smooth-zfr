//! A piece of glass together with what is in it. Painting happens only here; everything that
//! moves is handed to the compositor.
use crate::state::{Act, Field, State, What};
use crate::ui::{draw_sprite, Ctx, Drawn, Out, Role, Spot, Sprite, Ui};
use crate::views;
use smooth_compose::glass::{fade, go, scale, zoom};
use smooth_compose::parts::{glide, soft_edges, Caret, Frame, Lens, Marquee, Wave};
use smooth_compose::play;
use smooth_compose::{Gfx, Glass, GlassStyle, Layer, Shape};
use smooth_core::color::Color;
use smooth_core::config::Edge;
use smooth_core::{rect, Rect};
use smooth_motion::{Motion, Spring};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::UI::Composition::*;
use windows_numerics::{Vector2, Vector3};

/// What painting needs to know.
pub struct Cx<'a> {
    pub gfx: &'a Rc<Gfx>,
    pub st: &'a State,
    pub motion: Motion,
    pub ctx: Ctx,
    pub scale: f32,
    pub lens: &'a Lens,
}

const TILE: f32 = 480.0;
/// How much an icon grows right under the pointer.
const GROWTH: f32 = 1.4;

pub fn px(r: Rect, k: f32) -> Rect {
    let (x, y) = ((r.x * k).round(), (r.y * k).round());
    rect(x, y, (r.right() * k).round() - x, (r.bottom() * k).round() - y)
}

/// One of the clickable places of a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Chrome(usize),
    Body(usize),
}

/// Page navigation is only used by a Settings panel without an active
/// editor; ordinary text Home/End, search and menu navigation stay separate.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum PageKey { Up, Down, Home, End }
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum PageNavigation { Unavailable, Scrolled, ClearFocus, Focus(Place) }
fn page_offset(key:PageKey,at:f32,height:f32,limit:f32)->f32{
    match key {
        PageKey::Home=>0.0,PageKey::End=>limit,
        PageKey::Up=>(at-height*0.9).clamp(0.0,limit),
        PageKey::Down=>(at+height*0.9).clamp(0.0,limit),
    }
}
/// Pick an actually visible body control in the new viewport. Page jumps
/// retain a similar horizontal/vertical position; Home/End use reading
/// order. An unseen or non-editing-incompatible control is never selected.
fn page_focus(key:PageKey,at:f32,area:Rect,old:Rect,spots:impl Iterator<Item=(Place,Rect)>)->Option<Place>{
    let x=old.cx()-area.x;
    let y=at+(old.cy()-area.y).clamp(0.0,area.h);
    let visible=spots.filter(|(_,r)|r.w>0.0&&r.h>0.0&&r.cx().is_finite()&&r.cy().is_finite()
        &&r.right()>0.0&&r.x<area.w&&r.bottom()>at+2.0&&r.y<at+area.h-2.0);
    match key{
        PageKey::Home=>visible.min_by(|(_,a),(_,b)|a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x))).map(|(p,_)|p),
        PageKey::End=>visible.max_by(|(_,a),(_,b)|a.bottom().total_cmp(&b.bottom()).then(a.right().total_cmp(&b.right()))).map(|(p,_)|p),
        _=>visible.min_by(|(_,a),(_,b)|{
            let score=|r:&Rect|(r.cy()-y).abs()+(r.cx()-x).abs()*0.4;
            score(a).total_cmp(&score(b))
        }).map(|(p,_)|p),
    }
}
#[test]
fn keyboard_page_navigation_keeps_focus_in_current_viewport(){
    let area=rect(20.,40.,200.,200.);
    let p=|i,y| (Place::Body(i),rect(10.,y,80.,36.));
    let spots=[p(0,0.),p(1,180.),p(2,270.),p(3,360.),p(4,510.)];
    let old=rect(30.,130.,80.,36.);
    assert_eq!(page_offset(PageKey::Down,0.,200.,360.),180.);
    assert_eq!(page_focus(PageKey::Down,180.,area,old,spots.into_iter()),Some(Place::Body(2)));
    assert_eq!(page_focus(PageKey::Up,0.,area,old,spots.into_iter()),Some(Place::Body(0)));
    assert_eq!(page_focus(PageKey::Home,0.,area,old,spots.into_iter()),Some(Place::Body(0)));
    assert_eq!(page_focus(PageKey::End,360.,area,old,spots.into_iter()),Some(Place::Body(4)));
    assert_eq!(page_focus(PageKey::Down,200.,area,old,[p(0,0.),p(4,510.)].into_iter()),None);
    assert_eq!(page_offset(PageKey::Up,5.,200.,360.),0.);
    assert_eq!(page_offset(PageKey::Down,355.,200.,360.),360.);
}

/// The scrolled part. It is painted in strips, and only the ones near the view exist.
static TOUCH_RENDER:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(1);
fn next_touch_render()->u64{
    use std::sync::atomic::Ordering::SeqCst;
    TOUCH_RENDER.fetch_update(SeqCst,SeqCst,|old|old.checked_add(1)).ok().unwrap_or(0)
}
#[test]
fn touch_render_receipts_are_distinct_positive_generations(){
    let a=next_touch_render();let b=next_touch_render();assert!(a>0&&b>a);
}
struct Body {
    touch_render:u64,
    clip: ContainerVisual,
    scroller: ContainerVisual,
    strips: BTreeMap<i32, Layer>,
    hover: Frame,
    ring: Option<Frame>,
    focus: Option<Frame>,
    caret: Option<Caret>,
    thumb: SpriteVisual,
    rail_width: f32,
    area: Rect,
    total: f32,
    scroll: f32,
    out: Out,
}

impl Body {
    fn new(cx: &Cx, host: &ContainerVisual, area: Rect, total: f32, rail_width: f32) -> Result<Body> {
        let c = &cx.gfx.compositor;
        let k = cx.scale;
        let a = px(area, k);
        // Separate clip for content and thumb: the existing body retains its
        // exact measure/paint width while the grab lives in the page margin.
        let clip = c.CreateContainerVisual()?;
        clip.SetOffset(Vector3 { X: a.x, Y: a.y, Z: 0.0 })?;
        clip.SetSize(Vector2 { X: a.w + (rail_width*k).round(), Y: a.h })?;
        clip.SetClip(&c.CreateInsetClip()?)?;
        let content = c.CreateContainerVisual()?;
        content.SetSize(Vector2 {X:a.w,Y:a.h})?;
        content.SetClip(&c.CreateInsetClip()?)?;
        clip.Children()?.InsertAtTop(&content)?;
        let scroller = c.CreateContainerVisual()?;
        content.Children()?.InsertAtTop(&scroller)?;
        let hover = Frame::new(cx.gfx, (a.w, total * k), 0.0, cx.st.pal.glow)?;
        scroller.Children()?.InsertAtTop(&hover.visual)?;
        let thumb = c.CreateSpriteVisual()?;
        thumb.SetBrush(&c.CreateColorBrushWithColor(smooth_compose::glass::ui_color(cx.st.pal.faint))?)?;
        thumb.SetOpacity(if rail_width > 0.0 && crate::scrollbar::thumb(area.h,total,0.0).is_some() {0.45} else {0.0})?;
        clip.Children()?.InsertAtTop(&thumb)?;
        host.Children()?.InsertAtTop(&clip)?;
        Ok(Body { touch_render:0,clip, scroller, strips: BTreeMap::new(), hover, ring: None, focus: None, caret: None, thumb, rail_width, area, total, scroll: 0.0, out: Out::default() })
    }
    fn paint(&mut self, cx: &Cx, w: &What, again: bool) -> Result<()> {
        // Retire the old hit-map before any partial renderer failure.
        self.touch_render=0;
        let k = cx.scale;
        let last = ((self.total / TILE).ceil() as i32 - 1).max(0);
        let from = (((self.scroll - TILE * 0.5) / TILE).floor() as i32).clamp(0, last);
        let to = (((self.scroll + self.area.h + TILE * 0.5) / TILE).floor() as i32).clamp(0, last);
        let kids = self.scroller.Children()?;
        self.strips.retain(|i, l| {
            let keep = (from - !again as i32..=to + !again as i32).contains(i);
            if !keep {
                let _ = kids.Remove(&l.visual);
            }
            keep
        });
        for i in from..=to {
            if self.strips.contains_key(&i) && !again {
                continue;
            }
            let y = i as f32 * TILE;
            let h = TILE.min(self.total - y).max(1.0);
            let fresh = !self.strips.contains_key(&i);
            if fresh {
                self.strips.insert(i, cx.gfx.layer()?);
            }
            let l = &self.strips[&i];
            let out = &mut self.out;
            l.paint(self.area.w, h, k, |p| {
                p.inner(rect(0.0, -y, self.area.w, self.total), |p| {
                    let mut ui = Ui::new(p, cx.st, cx.ctx);
                    views::body(&mut ui, w);
                    *out = ui.out;
                })
            })?;
            if fresh {
                let top = (y * k).round();
                l.visual.SetOffset(Vector3 { X: 0.0, Y: top, Z: 0.0 })?;
                if self.limit() > 0.0 {
                    soft_edges(cx.gfx, l, &self.scroller.cast()?, top, self.area.h * k, self.total * k, 26.0 * k)?;
                }
                kids.InsertAtBottom(&l.visual)?;
            }
        }
        self.update_ring(cx, w)?;
        match (self.out.caret, &self.caret) {
            (Some(r), Some(c)) => c.place(px(r, k))?,
            (Some(r), None) => {
                let c = Caret::new(cx.gfx, cx.st.pal.accent)?;
                kids.InsertAtTop(&c.visual)?;
                c.place(px(r, k))?;
                self.caret = Some(c);
            }
            (None, _) => {
                if let Some(c) = self.caret.take() {
                    kids.Remove(&c.visual)?;
                }
            }
        }
        self.touch_render=next_touch_render();
        Ok(())
    }
    fn update_ring(&mut self, cx: &Cx, w: &What) -> Result<()> {
        let k = cx.scale;
        let kids = self.scroller.Children()?;
        match self.out.ring {
            Some((r, q)) => {
                if self.ring.is_none() {
                    let f = Frame::new(cx.gfx, (self.area.w * k, self.total * k), (2.0 * k).round(), cx.st.pal.accent)?;
                    kids.InsertAtTop(&f.visual)?;
                    self.ring = Some(f);
                }
                self.ring.as_ref().unwrap().go(px(r, k), q * k, if matches!(w, What::Clips) { None } else { cx.motion.follow() }, Duration::ZERO)?;
            }
            None => {
                if let Some(f) = self.ring.take() {
                    kids.Remove(&f.visual)?;
                }
            }
        }
        Ok(())
    }
    /// Hover changes selection metadata and the separate ring, not the expensive list textures.
    fn select_clip(&mut self, cx: &Cx) -> Result<()> {
        let selected = cx.st.clips.get(cx.st.selected).copied();
        self.out.ring = clip_selection(&mut self.out.spots, selected);
        self.update_ring(cx, &What::Clips)
    }
    /// Scroll no further than it takes to see all of `r`.
    fn show(&mut self, cx: &Cx, w: &What, r: Rect) -> Result<()> {
        let spring = cx.motion.follow().map(|s| Spring::new(s.omega, 1.0));
        // Clear of the edges, where everything fades. At the top the heading above it comes along.
        const EDGE: f32 = 24.0;
        if r.y < 60.0 {
            self.go(cx, w, 0.0, spring)
        } else if r.y - EDGE < self.scroll {
            self.go(cx, w, r.y - EDGE, spring)
        } else if r.bottom() + EDGE > self.scroll + self.area.h {
            self.go(cx, w, r.bottom() + EDGE - self.area.h, spring)
        } else {
            Ok(())
        }
    }
    fn limit(&self) -> f32 {
        (self.total - self.area.h).max(0.0)
    }
    /// Put the mark on the right edge where the scrolling has got to.
    fn mark(&self, k: f32, spring: Option<Spring>) -> Result<()> {
        let Some(thumb) = crate::scrollbar::thumb(self.area.h,self.total,self.scroll) else {
            self.thumb.SetOpacity(0.0)?;
            return self.thumb.SetSize(Vector2 {X:0.0,Y:0.0});
        };
        let width = if self.rail_width > 0.0 {4.0} else {3.0};
        let x = if self.rail_width > 0.0 {self.area.w+(self.rail_width-width)/2.0} else {(self.area.w-4.0).max(0.0)};
        self.thumb.SetSize(Vector2 { X: (width*k).round(), Y: thumb.height*k })?;
        glide(&self.thumb,(x*k).round(),thumb.top*k,spring)
    }
    fn go(&mut self, cx: &Cx, w: &What, to: f32, spring: Option<Spring>) -> Result<()> {
        let to = to.clamp(0.0, self.limit());
        if to == self.scroll {
            return Ok(());
        }
        self.scroll = to;
        self.paint(cx, w, false)?;
        glide(&self.scroller, 0.0, -(to * cx.scale).round(), spring)?;
        // Show for a moment where we are.
        self.mark(cx.scale, spring)?;
        if cx.motion.reduced { return self.thumb.SetOpacity(if self.rail_width > 0.0 {0.45}else{0.0}); }
        let a = cx.gfx.compositor.CreateScalarKeyFrameAnimation()?;
        for (t, v) in [(0.1, 1.0), (0.6, 1.0), (1.0, if self.rail_width > 0.0 {0.45} else {0.0})] {
            a.InsertKeyFrame(t, v)?;
        }
        a.SetDuration(smooth_compose::glass::span(Duration::from_millis(900)))?;
        self.thumb.StartAnimation(h!("Opacity"), &a)
    }
    /// Begin where the page before this one had got to.
    fn resume(&mut self, cx: &Cx, w: &What, at: f32) -> Result<()> {
        self.scroll = at.clamp(0.0, self.limit());
        self.paint(cx, w, false)?;
        glide(&self.scroller, 0.0, -(self.scroll * cx.scale).round(), None)?;
        self.mark(cx.scale, None)
    }
}

fn clip_selection(spots: &mut [Spot], selected: Option<u64>) -> Option<(Rect, f32)> {
    let mut ring = None;
    for s in spots {
        // Row action icons may also copy the same item. Only the primary
        // Radio spot owns the selected ring and selection metadata.
        if !matches!(s.role,Role::Radio(_)){continue;}
        if let Act::Paste(id) | Act::StashCopy(id) = s.act {
            let on = selected == Some(id);
            s.role = Role::Radio(on);
            if on {
                ring = Some((s.r, s.glow.unwrap_or(14.0)));
            }
        }
    }
    ring
}

/// A sprite on screen. A picture has two parts: the outer one glides to its place and grows under
/// the pointer, the picture inside gives way and hops.
struct Live {
    sprite: Sprite,
    theme: Option<(Color, Color)>,
    pic: Option<(ContainerVisual, Layer)>,
    dot: Option<Frame>,
}

/// A palette-only change redraws themed art, but never reloads an unchanged app bitmap.
fn sprite_colors(d: &Drawn, palette: &smooth_core::color::Palette) -> Option<(Color, Color)> {
    match d {
        Drawn::Mark => Some((palette.accent, palette.text)),
        Drawn::Letter(_) => Some((palette.track, palette.dim)),
        _ => None,
    }
}

/// What can happen to a picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Poke {
    Down,
    Up,
    /// So many units high.
    Hop(f32),
    Dip,
}
/// How far a hop goes when something opens, and when it only comes to the front.
pub const LEAP: f32 = 15.0;
pub const STEP: f32 = 6.0;

/// One content of the glass. Another panel is a new page fading in; another list under the
/// same chrome keeps this page and cross-fades only the list.
pub struct Page {
    touch_render:u64,
    root: ContainerVisual,
    above: ContainerVisual,
    chrome: Layer,
    size: Rect,
    body: Option<Body>,
    hover: Option<Frame>,
    ring: Option<Frame>,
    focus: Option<Frame>,
    caret: Option<Caret>,
    wave: Option<(Rect, Color, Wave)>,
    marquee: Option<(Rect, String, Marquee)>,
    sprites: HashMap<String, Live>,
    /// On their way out: from where to take them, and when.
    gone: Vec<(ContainerVisual, Visual, Instant)>,
    turned: bool,
    /// Follows the pointer, so it is not told where to be.
    pub held: Option<String>,
    pub out: Out,
}

impl Page {
    fn new(cx: &Cx, glass: &Glass) -> Result<Page> {
        let c = &cx.gfx.compositor;
        let (root, above) = (c.CreateContainerVisual()?, c.CreateContainerVisual()?);
        let chrome = cx.gfx.layer()?;
        root.Children()?.InsertAtTop(&chrome.visual)?;
        glass.content.Children()?.InsertAtTop(&root)?;
        glass.above.Children()?.InsertAtTop(&above)?;
        Ok(Page {
            touch_render:0,
            root,
            above,
            chrome,
            size: Rect::default(),
            body: None,
            hover: None,
            ring: None,
            focus: None,
            caret: None,
            wave: None,
            marquee: None,
            sprites: HashMap::new(),
            gone: vec![],
            turned: false,
            held: None,
            out: Out::default(),
        })
    }

    fn drop_part(&self, v: &impl Interface) {
        if let Ok(v) = v.cast::<Visual>() {
            let _ = self.root.Children().and_then(|c| c.Remove(&v));
        }
    }

    /// The list that was there fades out under the new one, then goes.
    fn retire(&mut self, cx: &Cx, old: Body) -> Result<()> {
        let out = cx.motion.content_out();
        fade(&old.clip, None, 0.0, out, Duration::ZERO)?;
        self.gone.push((self.root.clone(), old.clip.cast()?, Instant::now() + out));
        Ok(())
    }

    /// `at`: the glass' target in units of the interface. `swap`: another list under the same
    /// chrome, so the list cross-fades and starts at its top, however alike the two lists are.
    fn paint(&mut self, cx: &Cx, glass: &Glass, w: &What, at: Rect, swap: bool) -> Result<()> {

        self.paint_with_body(cx, glass, w, at, true, swap)
    }
    fn paint_with_body(&mut self, cx: &Cx, glass: &Glass, w: &What, at: Rect, redraw_body: bool, swap: bool) -> Result<()> {
        self.touch_render=0;
        let k = cx.scale;
        let p = px(at, k);
        if (p.w, p.h) != (self.size.w, self.size.h) {
            self.size = p;
            glass.pin(&self.root, p.w, p.h)?;
            glass.pin(&self.above, p.w, p.h)?;
            // These are as large as the page.
            for f in [self.hover.take(), self.ring.take(), self.focus.take()].into_iter().flatten() {
                self.drop_part(&f.visual);
            }
        }
        let mut out = Out::default();
        self.chrome.paint(at.w, at.h, k, |p| {
            let mut ui = Ui::new(p, cx.st, cx.ctx);
            if matches!(w, What::Island(_)) {
                ui.c = cx.st.island_palette();
            }
            views::draw(&mut ui, w);
            out = ui.out;
        })?;
        self.out = out;
        self.parts(cx)?;
        let sprite_palette = if matches!(w, What::Island(_)) { cx.st.island_palette() } else { cx.st.pal };
        self.sprites(cx, &sprite_palette)?;
        match self.out.body {
            Some((area, total)) => {
                let rail_width=crate::scrollbar::safe_rail_width(area,at.w,self.out.spots.iter().map(|s|s.r));
                let rebuild = self.body.as_ref().is_none_or(|b| b.area != area || b.total != total || b.rail_width != rail_width);
                if rebuild || swap {
                    let was = self.body.take();
                    let mut b = Body::new(cx, &self.root, area, total,rail_width)?;
                    if swap {
                        b.scroll = 0.0;
                        fade(&b.clip, Some(0.0), 1.0, cx.motion.content_in(), Duration::ZERO)?;
                        if let Some(old) = was {
                            self.retire(cx, old)?;
                        }
                    } else if let Some(old) = was {
                        self.drop_part(&old.clip);
                        b.scroll = old.scroll.clamp(0.0, b.limit());
                        glide(&b.scroller, 0.0, -(b.scroll * k).round(), None)?;
                    }
                    // It must be in its place before it is seen for the first time.
                    b.mark(k, None)?;
                    self.body = Some(b);
                }
                let body = self.body.as_mut().unwrap();
                if redraw_body || rebuild {
                    body.paint(cx, w, true)?;
                } else {
                    body.select_clip(cx)?;
                }
            }
            None => {
                if let Some(b) = self.body.take() {
                    if swap {
                        self.retire(cx, b)?;
                    } else {
                        self.drop_part(&b.clip);
                    }
                }
            }
        }
        if swap {
            // Places have new numbers: no frame may stay on the place it had.
            self.hover(cx, None)?;
            self.focus(cx, w, None)?;
        }
        self.touch_render=next_touch_render();
        Ok(())
    }

    fn parts(&mut self, cx: &Cx) -> Result<()> {
        let (k, pal, kids) = (cx.scale, &cx.st.pal, self.root.Children()?);
        let area = (self.size.w, self.size.h);
        match self.out.ring {
            Some((r, q)) => {
                if self.ring.is_none() {
                    let f = Frame::new(cx.gfx, area, (2.0 * k).round(), pal.accent)?;
                    kids.InsertAtTop(&f.visual)?;
                    self.ring = Some(f);
                }
                self.ring.as_ref().unwrap().go(px(r, k), q * k, cx.motion.follow(), Duration::ZERO)?;
            }
            None => {
                if let Some(f) = self.ring.take() {
                    self.drop_part(&f.visual);
                }
            }
        }
        match self.out.wave {
            Some((r, c)) => {
                let r = px(r, k);
                match &mut self.wave {
                    Some((at, col, w)) if *at == r => {
                        if *col != c {
                            *col = c;
                            w.color(cx.gfx, c)?;
                        }
                    }
                    _ => {
                        if let Some(w) = self.wave.take() {
                            self.drop_part(&w.2.visual);
                        }
                        let w = Wave::new(cx.gfx, r, c)?;
                        kids.InsertAtTop(&w.visual)?;
                        self.wave = Some((r, c, w));
                    }
                }
            }
            None => {
                if let Some(w) = self.wave.take() {
                    self.drop_part(&w.2.visual);
                }
            }
        }
        match self.out.marquee.clone() {
            Some((r, t, s)) => {
                let r = px(r, k);
                if self.marquee.as_ref().is_none_or(|m| m.0 != r || m.1 != t) {
                    if let Some(m) = self.marquee.take() {
                        self.drop_part(&m.2.visual);
                    }
                    let m = Marquee::new(cx.gfx, r, k, &t, s)?;
                    kids.InsertAtTop(&m.visual)?;
                    self.marquee = Some((r, t, m));
                }
            }
            None => {
                if let Some(m) = self.marquee.take() {
                    self.drop_part(&m.2.visual);
                }
            }
        }
        match self.out.caret {
            Some(r) => {
                if self.caret.is_none() {
                    let c = Caret::new(cx.gfx, pal.accent)?;
                    kids.InsertAtTop(&c.visual)?;
                    self.caret = Some(c);
                }
                self.caret.as_ref().unwrap().place(px(r, k))?;
            }
            None => {
                if let Some(c) = self.caret.take() {
                    self.drop_part(&c.visual);
                }
            }
        }
        Ok(())
    }

    /// Match the sprites on screen with the ones the view declared: move, change, add, remove.
    fn sprites(&mut self, cx: &Cx, palette: &smooth_core::color::Palette) -> Result<()> {
        let k = cx.scale;
        let kids = self.above.Children()?;
        let list = std::mem::take(&mut self.out.sprites);
        let first = self.sprites.is_empty();
        let mut old = std::mem::take(&mut self.sprites);
        for s in &list {
            let r = px(s.r, k);
            let was = old.remove(&s.key);
            let fresh = was.is_none();
            let theme = sprite_colors(&s.draw, palette);
            let mut live = was.unwrap_or(Live { sprite: s.clone(), theme, pic: None, dot: None });
            let q = r.h / 2.0;
            match &s.draw {
                Drawn::Dot(col) => {
                    if live.dot.is_none() {
                        let f = Frame::new(cx.gfx, (self.size.w * 4.0, self.size.h * 2.0), 0.0, *col)?;
                        kids.InsertAtBottom(&f.visual)?;
                        live.dot = Some(f);
                    }
                    let d = live.dot.as_ref().unwrap();
                    if live.sprite.draw != s.draw {
                        d.color(cx.gfx, *col)?;
                    }
                    d.go(r, q, cx.motion.follow(), cx.motion.content_in())?;
                }
                _ => {
                    let changed = live.sprite.draw != s.draw || live.sprite.r.w != s.r.w || live.theme != theme;
                    if live.pic.is_none() {
                        let (holder, l) = (cx.gfx.compositor.CreateContainerVisual()?, cx.gfx.layer()?);
                        holder.Children()?.InsertAtTop(&l.visual)?;
                        kids.InsertAtTop(&holder)?;
                        live.pic = Some((holder, l));
                    }
                    let (holder, l) = live.pic.as_ref().unwrap();
                    if fresh || changed || l.stale() {
                        // Twice the pixels where the picture may grow.
                        let more = if s.magnify { 2.0 } else { 1.0 };
                        l.paint(s.r.w, s.r.h, k * more, |p| {
                            let a = p.area();
                            draw_sprite(p, palette, &s.draw, a)
                        })?;
                        l.stretch()?;
                        l.visual.SetSize(Vector2 { X: r.w, Y: r.h })?;
                        holder.SetSize(Vector2 { X: r.w, Y: r.h })?;
                    }
                    if fresh {
                        // It stands on the edge of the screen; the mark turns around its middle.
                        let ground = if s.draw == Drawn::Mark { r.h / 2.0 } else { self.ground(cx, r.h) };
                        l.visual.SetCenterPoint(Vector3 { X: r.w / 2.0, Y: ground, Z: 0.0 })?;
                    }
                    if fresh && s.magnify {
                        holder.SetCenterPoint(Vector3 { X: r.w / 2.0, Y: self.ground(cx, r.h), Z: 0.0 })?;
                        if cx.st.cfg.bar.magnify && !cx.motion.reduced {
                            cx.lens.attach(&holder.cast()?, 92.0 * k, GROWTH)?;
                        }
                    }
                    if self.held.as_deref() != Some(&s.key) {
                        glide(holder, r.x, r.y, cx.motion.follow().filter(|_| !fresh))?;
                    }
                    if fresh && !first {
                        fade(holder, Some(0.0), 1.0, cx.motion.content_in(), Duration::ZERO)?;
                        scale(&l.visual, Some(0.35), 1.0, cx.motion.bounce(), Duration::ZERO)?;
                    }
                }
            }
            live.sprite = s.clone();
            live.theme = theme;
            self.sprites.insert(s.key.clone(), live);
        }
        let out = cx.motion.popover();
        for (_, l) in old {
            let v: Visual = match (&l.pic, &l.dot) {
                (Some((holder, l)), _) => {
                    zoom(&l.visual, None, 0.4, out)?;
                    holder.cast()?
                }
                (_, Some(d)) => d.visual.cast()?,
                _ => continue,
            };
            fade(&v, None, 0.0, out, Duration::ZERO)?;
            self.gone.push((self.above.clone(), v, Instant::now() + out));
        }
        self.out.sprites = list;
        Ok(())
    }
    /// Put a held sprite under the pointer.
    pub fn carry(&self, key: &str, x: f32, k: f32) -> Result<()> {
        if let Some((l, s)) = self.sprites.get(key).and_then(|l| Some((l.pic.as_ref()?, &l.sprite))) {
            glide(&l.0, ((x - s.r.w / 2.0) * k).round(), (s.r.y * k).round(), None)?;
        }
        Ok(())
    }

    /// The side of a picture that is towards the edge of the screen.
    fn ground(&self, cx: &Cx, h: f32) -> f32 {
        if cx.st.cfg.bar.edge == Edge::Bottom {
            h
        } else {
            0.0
        }
    }
    /// Let a picture feel what happened to it.
    pub fn poke(&self, cx: &Cx, key: &str, p: Poke) -> Result<()> {
        let Some((_, l)) = self.sprites.get(key).and_then(|l| l.pic.as_ref()) else { return Ok(()) };
        let up = if cx.st.cfg.bar.edge == Edge::Bottom { cx.scale } else { -cx.scale };
        let v: Visual = l.visual.cast()?;
        match p {
            _ if cx.motion.reduced => Ok(()),
            Poke::Down => scale(&v, None, 0.8, cx.motion.feedback(), Duration::ZERO),
            Poke::Up => scale(&v, None, 1.0, cx.motion.bounce(), Duration::ZERO),
            Poke::Hop(_) if cx.motion.hop().is_zero() => scale(&v, None, 1.0, cx.motion.bounce(), Duration::ZERO),
            // A smaller hop takes less time.
            Poke::Hop(high) => play::hop(&v, high * up, cx.motion.hop().mul_f32((high / LEAP).sqrt().min(1.0))),
            Poke::Dip => play::dip(&v, 7.0 * up, cx.motion.bounce()),
        }
    }
    /// The pictures come out one after another, starting at the pointer. `x` is where that is on the page.
    pub fn emerge(&self, cx: &Cx, x: f32, after: Duration) -> Result<()> {
        let down = if cx.st.cfg.bar.edge == Edge::Bottom { 30.0 } else { -30.0 } * cx.scale;
        for l in self.sprites.values().filter(|l| l.sprite.magnify) {
            let Some((_, p)) = &l.pic else { continue };
            let far = (l.sprite.r.cx() - x).abs();
            let after = after + cx.motion.wave(far * 2.2);
            let on = cx.motion.emerge((1.0 - far / 400.0).max(0.0));
            go(&p.visual, h!("Offset.Y"), on.map(|_| down), 0.0, on, after)?;
            scale(&p.visual, on.map(|_| 0.3), 1.0, on, after)?;
        }
        Ok(())
    }
    /// The mark lies on its side while Start is open.
    pub fn turn(&mut self, cx: &Cx, on: bool) -> Result<()> {
        if std::mem::replace(&mut self.turned, on) == on {
            return Ok(());
        }
        match self.sprites.values().find(|l| l.sprite.draw == Drawn::Mark).and_then(|l| l.pic.as_ref()) {
            Some((_, l)) => go(&l.visual, h!("RotationAngleInDegrees"), None, if on { 90.0 } else { 0.0 }, cx.motion.panel(), Duration::ZERO),
            None => Ok(()),
        }
    }

    /// A place gives way under the finger and lights up from there; `None` when it is let go.
    pub fn press(&mut self, cx: &Cx, p: Place, at: Option<(f32, f32)>) -> Result<()> {
        let k = cx.scale;
        let frame = match p {
            Place::Chrome(_) => self.hover.as_ref(),
            Place::Body(_) => self.body.as_ref().map(|b| &b.hover),
        };
        if let Some(f) = frame {
            let (by, on) = if at.is_some() { (2.0 * k, cx.motion.feedback()) } else { (0.0, cx.motion.bounce()) };
            f.squeeze(by, on)?;
        }
        let time = cx.motion.bloom();
        let Some(((x, y), (r, q))) = at.zip(self.spot(p).and_then(|s| Some((s.r, s.glow?)))).filter(|_| !time.is_zero()) else { return Ok(()) };
        let c = cx.st.pal.glow;
        let light = c.alpha((c.a * 3.2).min(0.5));
        // Above what is painted, below what moves.
        let (host, above, x, y): (_, Visual, _, _) = match (p, &self.body) {
            (Place::Body(_), Some(b)) => (b.scroller.clone(), b.hover.visual.cast()?, x - b.area.x, y - b.area.y + b.scroll),
            _ => (self.root.clone(), self.chrome.visual.cast()?, x, y),
        };
        let v = play::bloom(cx.gfx, px(r, k), q * k, (x * k, y * k), light, time)?;
        host.Children()?.InsertAbove(&v, &above)?;
        self.gone.push((host, v.cast()?, Instant::now() + time));
        Ok(())
    }

    pub fn levels(&self, v: &[f32; 5], time: Duration) {
        if let Some(w) = &self.wave {
            let _ = w.2.set(v, time);
        }
    }
    pub fn has_wave(&self) -> bool {
        self.wave.is_some()
    }

    /// What is at a point of the page. Later spots lie on top of earlier ones.
    pub fn body_at(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        let b = self.body.as_ref()?;
        Some((x - b.area.x, y - b.area.y + b.scroll))
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<Place> {
        if let Some(b) = self.body.as_ref().filter(|b| b.area.contains(x, y)) {
            let (bx, by) = (x - b.area.x, y - b.area.y + b.scroll);
            return b.out.spots.iter().rposition(|s| s.r.contains(bx, by)).map(Place::Body);
        }
        self.out.spots.iter().rposition(|s| s.r.contains(x, y)).map(Place::Chrome)
    }
    /// Snapshot the same exact spot/body geometry used by hit(), including the scroll
    /// position and occluding passive spots. WndProc can read it without borrowing App.
    pub(crate) fn click_page(&self, classify: impl Fn(&Spot) -> crate::win::ClickPolicy, drop:impl Fn(&Act)->crate::drop_policy::Policy, stash:Option<(Rect,crate::drop_policy::Policy)>) -> crate::win::ClickPage {
        use crate::win::{ClickBody, ClickPage, ClickSpot};
        let spots = |out: &Out| out.spots.iter().map(|s| ClickSpot { native_tray:s.native_tray, rect: s.r, policy: classify(s), drop:drop(&s.act) }).collect();
        ClickPage {
            chrome: spots(&self.out),
            body: self.body.as_ref().map(|b| ClickBody { area: b.area, scroll: b.scroll, spots: spots(&b.out) }),
            stash,
        }
    }
    /// Inspect actual composed controls without building an allocated reading-order list.
    pub fn has_action(&self, accepts: impl Fn(&Act) -> bool) -> bool {
        self.out.spots.iter().any(|s| accepts(&s.act)) ||
            self.body.as_ref().is_some_and(|b| b.out.spots.iter().any(|s| accepts(&s.act)))
    }
    pub fn spot(&self, p: Place) -> Option<&Spot> {
        match p {
            Place::Chrome(i) => self.out.spots.get(i),
            Place::Body(i) => self.body.as_ref()?.out.spots.get(i),
        }
    }
    /// Where a spot is on the page, scrolling included.
    pub fn place(&self, p: Place) -> Option<Rect> {
        let r = self.spot(p)?.r;
        Some(match (p, &self.body) {
            (Place::Body(_), Some(b)) => r.offset(b.area.x, b.area.y - b.scroll),
            _ => r,
        })
    }
    /// Whether something in the scrolled part can be seen.
    pub fn in_view(&self, r: Rect) -> bool {
        self.body.as_ref().is_none_or(|b| r.bottom() > b.area.y + 2.0 && r.y < b.area.bottom() - 2.0)
    }
    /// All places in reading order: what is above the scrolled part, the part itself, the rest.
    pub fn order(&self) -> Vec<Place> {
        let chrome = (0..self.out.spots.len()).map(Place::Chrome);
        let Some(b) = &self.body else { return chrome.collect() };
        let (top, bottom): (Vec<_>, Vec<_>) = chrome.partition(|p| matches!(p, Place::Chrome(i) if self.out.spots[*i].r.y < b.area.y));
        top.into_iter().chain((0..b.out.spots.len()).map(Place::Body)).chain(bottom).collect()
    }
    /// Retain context-only spots but exclude informational/drag-only targets.
    pub fn focus_order(&self, st: &State) -> Vec<Place> {
        self.order().into_iter().filter(|p|self.spot(*p).is_some_and(|s|s.navigation_role(st).focusable())).collect()
    }
    /// The place of a field's text on the page and the size of its letters.
    pub fn edit(&self, f: Field) -> Option<(Rect, f32)> {
        let find = |o: &Out| o.edits.iter().find(|e| e.0 == f).map(|e| (e.1, e.2));
        find(&self.out).or_else(|| {
            let b = self.body.as_ref()?;
            find(&b.out).map(|(r, s)| (r.offset(b.area.x, b.area.y - b.scroll), s))
        })
    }
    /// The caret on the page, for input methods.
    pub fn caret(&self) -> Option<Rect> {
        self.out.caret.or_else(|| {
            let b = self.body.as_ref()?;
            b.out.caret.map(|r| r.offset(b.area.x, b.area.y - b.scroll))
        })
    }

    pub fn hover(&mut self, cx: &Cx, p: Option<Place>) -> Result<()> {
        let k = cx.scale;
        let glow = p.and_then(|p| self.spot(p).and_then(|s| Some((p, s.r, s.glow?))));
        let (time, spring) = if p.is_some_and(|v| self.spot(v).is_some_and(|s| s.take.is_some())) { (Duration::ZERO, None) } else { (cx.motion.content_in().mul_f32(0.6), cx.motion.feedback()) };
        // Within a list the highlight slides, across the page it does not.
        let near = |f: &Frame, r: Rect| {
            spring.filter(|_| {
                f.at().is_some_and(|a| (a.w - r.w).abs() < 1.0 && (a.cx() - r.cx()).abs().min((a.cy() - r.cy()).abs()) < 1.0 && (a.cx() - r.cx()).hypot(a.cy() - r.cy()) < r.w.max(r.h) * 1.6)
            })
        };
        let mut done = [false; 2];
        match glow {
            Some((Place::Chrome(_), r, q)) => {
                if self.hover.is_none() {
                    let f = Frame::new(cx.gfx, (self.size.w, self.size.h), 0.0, cx.st.pal.glow)?;
                    self.root.Children()?.InsertAbove(&f.visual, &self.chrome.visual)?;
                    self.hover = Some(f);
                }
                let f = self.hover.as_ref().unwrap();
                let r = px(r, k);
                f.go(r, q * k, near(f, r), time)?;
                done[0] = true;
            }
            Some((Place::Body(_), r, q)) => {
                if let Some(b) = &self.body {
                    let r = px(r, k);
                    b.hover.go(r, q * k, near(&b.hover, r), time)?;
                    done[1] = true;
                }
            }
            None => {}
        }
        if let Some(f) = self.hover.as_ref().filter(|_| !done[0]) {
            f.hide(time)?;
        }
        if let Some(b) = self.body.as_ref().filter(|_| !done[1]) {
            b.hover.hide(time)?;
        }
        Ok(())
    }

    /// The frame that shows where the keyboard is.
    pub fn focus(&mut self, cx: &Cx, w: &What, p: Option<Place>) -> Result<()> {
        self.focus_impl(cx,w,p,true)
    }
    /// Page navigation already scrolled and re-proved the new visible
    /// control. Drawing its ring must not initiate a second body repaint.
    pub(crate) fn focus_visible(&mut self,cx:&Cx,w:&What,p:Option<Place>)->Result<()>{
        self.focus_impl(cx,w,p,false)
    }
    fn focus_impl(&mut self,cx:&Cx,w:&What,p:Option<Place>,reveal:bool)->Result<()>{
        if let Some(f) = &self.focus {
            f.hide(Duration::ZERO)?;
        }
        if let Some(f) = self.body.as_ref().and_then(|b| b.focus.as_ref()) {
            f.hide(Duration::ZERO)?;
        }
        let Some((p, r, q)) = p.and_then(|p| self.spot(p).map(|s| (p, s.r, s.glow.unwrap_or(10.0)))) else { return Ok(()) };
        let k = cx.scale;
        let make = |w: f32, h: f32| Frame::new(cx.gfx, (w, h), (2.0 * k).round(), cx.st.pal.text);
        match p {
            Place::Chrome(_) => {
                if self.focus.is_none() {
                    let f = make(self.size.w, self.size.h)?;
                    self.root.Children()?.InsertAtTop(&f.visual)?;
                    self.focus = Some(f);
                }
                self.focus.as_ref().unwrap().go(px(r, k), q * k, None, Duration::ZERO)
            }
            Place::Body(_) => {
                let Some(b) = &mut self.body else { return Ok(()) };
                if b.focus.is_none() {
                    let f = make(b.area.w * k, b.total * k)?;
                    b.scroller.Children()?.InsertAtTop(&f.visual)?;
                    b.focus = Some(f);
                }
                b.focus.as_ref().unwrap().go(px(r, k), q * k, None, Duration::ZERO)?;
                if reveal{b.show(cx,w,r)}else{Ok(())}
            }
        }
    }

    /// Reveal an edit row without drawing a duplicate focus ring.
    pub fn reveal_place(&mut self,cx:&Cx,w:&What,p:Place)->Result<()> {
        if let Place::Body(_)=p {
            if let Some(r)=self.spot(p).map(|s|s.r) {
                if let Some(b)=&mut self.body {b.show(cx,w,r)?;}
            }
        }
        Ok(())
    }

    /// Bring what is selected in the scrolled part into view.
    pub fn reveal(&mut self, cx: &Cx, w: &What) -> Result<()> {
        match self.body.as_mut().and_then(|b| Some((b.out.ring?.0, b))) {
            Some((r, b)) => b.show(cx, w, r),
            None => Ok(()),
        }
    }
    /// The independent rail never masks an actual content or chrome action.
    pub fn scrollbar_at(&self,x:f32,y:f32)->Option<f32> {
        if self.out.spots.iter().any(|s|s.r.contains(x,y)) {return None;}
        let b=self.body.as_ref()?;
        crate::scrollbar::grab(b.area,b.rail_width,b.total,b.scroll,x,y)
    }
    pub fn drag_scrollbar(&mut self,cx:&Cx,w:&What,y:f32,grip:f32)->Result<bool> {
        let Some(b)=self.body.as_mut().filter(|b|b.rail_width>0.0) else {return Ok(false);};
        let Some(to)=crate::scrollbar::offset(b.area,b.total,y,grip) else {return Ok(false);};
        b.go(cx,w,to,None)?;
        b.thumb.StopAnimation(h!("Opacity"))?;
        b.thumb.SetOpacity(1.0)?;
        Ok(true)
    }
    pub fn release_scrollbar(&self)->Result<()> {
        if let Some(b)=self.body.as_ref().filter(|b|b.rail_width>0.0 && b.limit()>0.0) {
            b.thumb.StopAnimation(h!("Opacity"))?;
            b.thumb.SetOpacity(0.45)?;
        }
        Ok(())
    }
    pub fn page_scroll(&mut self,cx:&Cx,w:&What,down:bool)->Result<bool> {
        let h=self.body.as_ref().map_or(0.0,|b|b.area.h);
        self.scroll(cx,w,h*if down {0.9}else{-0.9})
    }

    /// Scroll the current Settings body, retaining an actual visible
    /// non-text focus target for an existing keyboard-focused control.
    pub(crate) fn keyboard_page(&mut self,cx:&Cx,w:&What,key:PageKey,focus:Option<Place>)->Result<PageNavigation>{
        let old=focus.and_then(|p|self.place(p));
        if focus.is_some()&&old.is_none(){return Ok(PageNavigation::Unavailable);}
        let Some(b)=self.body.as_mut().filter(|b|b.limit()>0.0) else{return Ok(PageNavigation::Unavailable);};
        let at=page_offset(key,b.scroll,b.area.h,b.limit());
        let choose=|body:&Body,offset|old.and_then(|r|page_focus(key,offset,body.area,r,body.out.spots.iter().enumerate()
            .filter(|(_,s)|{let r=s.navigation_role(cx.st);r.focusable()&&r!=Role::Field&&cx.st.field_for_action(&s.act).is_none()})
            .map(|(i,s)|(Place::Body(i),s.r))));
        // No guessed positional target. Keep the existing view/focus when
        // the destination contains no compatible visible control.
        if focus.is_some()&&choose(b,at).is_none(){return Ok(PageNavigation::Unavailable);}
        let spring=cx.motion.follow().map(|s|Spring::new(s.omega,1.0));
        b.go(cx,w,at,spring)?;
        if focus.is_none(){return Ok(PageNavigation::Scrolled);}
        // Paint may replace body rows (e.g. a settings integration status
        // changes). Never carry a pre-scroll positional Place across it.
        Ok(choose(b,b.scroll).map_or(PageNavigation::ClearFocus,PageNavigation::Focus))
    }

    /// Both chrome and body must still be the same successfully composed
    /// page. Zero/overflow and replaced pages never lend a receipt.
    pub fn touch_stamp(&self,place:Place)->Option<(u64,u64)>{
        let body=match place{Place::Chrome(_)=>self.touch_render,Place::Body(_)=>self.body.as_ref()?.touch_render};
        (self.touch_render!=0&&body!=0).then_some((self.touch_render,body))
    }
    /// Only the list under the contact scrolls. A button or another column
    /// elsewhere in the popup cannot accidentally get the same gesture.
    pub fn touch_list(&self, x: f32, y: f32) -> bool {
        self.body.as_ref().is_some_and(|b| b.limit() > 0.0 && b.area.contains(x, y))
    }

    pub fn touch_scroll(&mut self, cx: &Cx, w: &What, by: f32) -> Result<bool> {
        let Some(body) = &mut self.body else { return Ok(false); };
        let start = body.scroll;
        body.go(cx, w, start + by, None)?;
        Ok(body.scroll != start)
    }

    pub fn touchpad_wheel(&mut self,cx:&Cx,w:&What,delta:i32)->Result<bool>{
        let Some(body)=&mut self.body else{return Ok(false);};
        body.go(cx,w,body.scroll-delta as f32/120.0*92.0,None)?;
        Ok(body.limit()>0.0)
    }

    /// Returns whether there was anything to scroll. The pointer may be anywhere on the page.
    pub fn scroll(&mut self, cx: &Cx, w: &What, by: f32) -> Result<bool> {
        let spring = cx.motion.follow().map(|s| Spring::new(s.omega, 1.0));
        match self.body.as_mut().filter(|b| b.limit() > 0.0) {
            Some(b) => b.go(cx, w, b.scroll + by, spring).map(|_| true),
            None => Ok(false),
        }
    }

    pub fn has_scroll_body(&self)->bool{self.body.is_some()}
    pub fn offset_y(&self)->f32{self.body.as_ref().map_or(0.,|b|b.scroll)}
pub fn restore_y(&mut self,cx:&Cx,w:&What,y:f32)->Result<()>{if let Some(b)=self.body.as_mut(){b.go(cx,w,y,None)?;}Ok(())}
    fn leave(&self, time: Duration) -> Result<()> {
        fade(&self.root, None, 0.0, time, Duration::ZERO)?;
        fade(&self.above, None, 0.0, time, Duration::ZERO)
    }
    fn remove(&self, glass: &Glass) {
        let _ = glass.content.Children().and_then(|c| c.Remove(&self.root));
        let _ = glass.above.Children().and_then(|c| c.Remove(&self.above));
    }
    fn tick(&mut self, now: Instant) -> Option<Instant> {
        // Touching the compositor without need would wake this thread again, forever.
        self.gone.retain(|(host, v, t)| {
            if now >= *t {
                let _ = host.Children().and_then(|c| c.Remove(v));
            }
            now < *t
        });
        self.gone.iter().map(|g| g.2).min()
    }
}

pub struct Surface {
    pub what: What,
    key: views::Key,
    /// The list under the chrome changed since anyone asked: places have new numbers.
    pub swapped: bool,
    pub glass: Glass,
    pub page: Page,
    old: Vec<(Page, Instant)>,
    /// Where it is or is heading, in units of the interface.
    pub rect: Rect,
}

fn apply_material(glass: &Glass, style: &GlassStyle, cx: &Cx, what: &What) -> Result<()> {
    let cfg = &cx.st.cfg;
    let custom = Color::parse(&cfg.look.outline_color);
    let mut style = style.clone();
    let island = matches!(what, What::Island(_));
    let mut pal = if island { cx.st.island_palette() } else { cx.st.pal };
    style.custom_outline = custom.is_some() || island || !cfg.look.outline || cfg.look.outline_opacity != 100;
    let (width, strength) = if island {
        (f32::from(cfg.bar.rim_width) * 0.1, f32::from(cfg.bar.rim_strength) / 100.0)
    } else if cfg.look.outline {
        let alpha = custom.map_or(pal.rim.a, |c| c.a);
        (f32::from(cfg.look.outline_width), alpha * f32::from(cfg.look.outline_opacity) / 100.0)
    } else {
        (0.0, 0.0)
    };
    let default = if pal.dark { Color::WHITE } else { Color::BLACK };
    pal.rim = custom.unwrap_or(default).alpha(strength);
    if island && cfg.bar.flat_bar {
        glass.bar_style(&style, &pal)?;
    } else {
        glass.style(&style, &pal)?;
    }
    glass.outline(width * cx.scale)
}
impl Surface {
    /// `anchor`: the point that stays while the glass grows.
    pub fn new(cx: &Cx, style: &GlassStyle, overlay: (f32, f32), what: &What, r: Rect, anchor: (f32, f32)) -> Result<Surface> {
        let glass = Glass::new(cx.gfx, overlay)?;
        if matches!(what, What::Menu(_)) {
            glass.over()?;
        }
        apply_material(&glass, style, cx, what)?;
        glass.set_anchor(anchor.0, anchor.1)?;
        let mut s = Surface { what: what.clone(), key: views::key(cx.st, what), swapped: false, page: Page::new(cx, &glass)?, glass, old: vec![], rect: r };
        s.glass.move_to(s.shape(cx, r), None)?;
        s.page.paint(cx, &s.glass, what, r, false)?;
        Ok(s)
    }
    fn shape(&self, cx: &Cx, r: Rect) -> Shape {
        Shape { rect: px(r, cx.scale), radius: views::radius(cx.st, &self.what, r.h) * cx.scale }
    }
    /// Show `what` at `r`. Paints only when `dirty` touches what is shown.
    pub fn update(&mut self, cx: &Cx, what: &What, r: Rect, dirty: u32, spring: Option<Spring>) -> Result<()> {
        let key = views::key(cx.st, what);
        let mut change = views::change(&self.key, &key);
        let other = self.what != *what;
        if change == views::Change::InPlace && other && !views::flows(&self.what, what) {
            change = views::Change::Page;
        }
        self.what = what.clone();
        let sized = (px(r, cx.scale).w, px(r, cx.scale).h) != (self.page.size.w, self.page.size.h);
        if change == views::Change::Content {
            // The chrome is painted again where it stands; only the list cross-fades.
            self.key = key;
            self.swapped = true;
            self.page.paint(cx, &self.glass, what, r, true)?;
        } else if change == views::Change::Page {
            self.key = key;
            let ring = self.page.ring.as_ref().and_then(|f| f.at());
            let mut next = Page::new(cx, &self.glass)?;
            // The selection frame crosses over from the old page.
            if let Some(at) = ring {
                let f = Frame::new(cx.gfx, (px(r, cx.scale).w, px(r, cx.scale).h), (2.0 * cx.scale).round(), cx.st.pal.accent)?;
                f.go(at, 12.0 * cx.scale, None, Duration::ZERO)?;
                next.root.Children()?.InsertAtTop(&f.visual)?;
                next.size = px(r, cx.scale);
                self.glass.pin(&next.root, next.size.w, next.size.h)?;
                self.glass.pin(&next.above, next.size.w, next.size.h)?;
                next.ring = Some(f);
            }
            next.paint(cx, &self.glass, what, r, false)?;
            let (out, into) = (cx.motion.content_out(), cx.motion.content_in());
            if !into.is_zero() {
                let (ax, ay) = self.glass.anchor();
                for v in [&next.root, &next.above] {
                    fade(v, Some(0.0), 1.0, into, out.mul_f32(0.5))?;
                    // It opens up together with the glass.
                    v.SetCenterPoint(Vector3 { X: next.size.w * ax, Y: next.size.h * ay, Z: 0.0 })?;
                    zoom(v, Some(0.95), 1.0, into * 3)?;
                }
            }
            let was = std::mem::replace(&mut self.page, next);
            was.leave(out)?;
            self.old.push((was, Instant::now() + out));
        } else if sized || other || dirty & views::live_topics(cx.st, what,cx.ctx.monitor) != 0 {
            let only_selection = matches!(what, What::Clips) && !sized && !other && dirty & views::live_topics(cx.st, what,cx.ctx.monitor) == views::topic::CLIP_SELECTION;
            self.page.paint_with_body(cx, &self.glass, what, r, !only_selection,false)?;
        }
        self.rect = r;
        self.glass.move_to(self.shape(cx, r), if !other && *what==What::Notebook{None}else{spring})
    }
    /// Colours or sizes changed: start over, without a transition.
    pub fn redo(&mut self, cx: &Cx, style: &GlassStyle) -> Result<()> {
        apply_material(&self.glass, style, cx, &self.what)?;
        for (p, _) in self.old.drain(..) {
            p.remove(&self.glass);
        }
        let mut next = Page::new(cx, &self.glass)?;
        next.paint(cx, &self.glass, &self.what, self.rect, false)?;
        if let (Some(b), Some(old)) = (&mut next.body, &self.page.body) {
            b.resume(cx, &self.what, old.scroll)?;
        }
        std::mem::replace(&mut self.page, next).remove(&self.glass);
        Ok(())
    }
    /// A point of the overlay as a point of the page, if it is on this glass.
    pub fn local(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        self.rect.contains(x, y).then_some((x - self.rect.x, y - self.rect.y))
    }
    pub fn tick(&mut self, now: Instant) -> Option<Instant> {
        let glass = &self.glass;
        self.old.retain(|(p, t)| {
            if now >= *t {
                p.remove(glass);
            }
            now < *t
        });
        let a = self.glass.tick(now).ok().flatten();
        let b = self.page.tick(now);
        self.old.iter().map(|o| o.1).chain(a).chain(b).min()
    }
}

#[cfg(test)]
mod hover_tests {
    use super::*;

    #[test]
    #[ignore = "Windows native offscreen compositor; synthetic focus/scroll only"]
    fn keyboard_settings_field_reveal_and_confirmation_keep_real_controls()->Result<()>{
        if crate::isolated_graphics_test(concat!(module_path!(), "::keyboard_settings_field_reveal_and_confirmation_keep_real_controls")) { return Ok(()); }
        use crate::state::{Menu,Page as SettingPage};
        use smooth_core::config::{Config,Lang};
        use smooth_platform::util::SystemLook;
        use windows::Win32::System::WinRT::*;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>() as u32,threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=Gfx::new()?;let lens=Lens::new(&gfx)?;
        for lang in [Lang::En,Lang::Ru,Lang::Pl]{
            smooth_core::i18n::set_language(lang);
            let mut st=State::new(Config::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:lang});
            st.apps=vec![smooth_platform::apps::App{id:"mock-app".into(),name:"Synthetic".into(),
                remove:smooth_core::removal::Remove::Package("Mock.Package".into()),..Default::default()}];
            let ctx=Ctx{apps:0,monitor:42,w:440.,h:380.};
            for scale in [1.0,1.5]{
                let cx=Cx{gfx:&gfx,st:&st,motion:Motion{reduced:true,..Default::default()},ctx,scale,lens:&lens};
                let style=GlassStyle::new(&gfx,smooth_compose::Backdrop::Solid,scale,1.0)?;
                let what=What::Settings(SettingPage::Feeds);
                let (w,h)=views::size(&st,&gfx.shared,ctx,&what);
                let mut s=Surface::new(&cx,&style,(ctx.w*scale,ctx.h*scale),&what,rect(0.,0.,w,h),(0.5,0.5))?;
                let all=s.page.order();let order=s.page.focus_order(&st);
                assert!(all.iter().any(|&p|matches!(s.page.spot(p).unwrap().act,Act::SettingsGrip)));
                assert!(order.iter().all(|&p|!matches!(s.page.spot(p).unwrap().act,Act::SettingsGrip)));
                let search=order.iter().position(|&p|matches!(s.page.spot(p).unwrap().act,Act::Field(Field::SettingsSearch))).unwrap();
                let prev=smooth_core::accessibility::step(order.len(),None,Some(search),true).unwrap();
                assert!(matches!(s.page.spot(order[prev]).unwrap().act,Act::Close));
                let field=order.iter().copied().find(|&p|matches!(s.page.spot(p).unwrap().act,Act::Field(Field::Github))).unwrap();
                assert!(matches!(field,Place::Body(_)));
                assert!(!s.page.in_view(s.page.place(field).unwrap()));
                s.page.reveal_place(&cx,&what,field)?;
                let r=s.page.place(field).unwrap();let area=s.page.body.as_ref().unwrap().area;
                assert!(s.page.offset_y()>0.&&r.y>=area.y-0.1&&r.bottom()<=area.bottom()+0.1);
                assert!(s.page.in_view(r));assert!(s.page.body.as_ref().unwrap().focus.is_none());
                let menu=What::Menu(Menu::Uninstall("mock-app".into()));
                let (mw,mh)=views::size(&st,&gfx.shared,ctx,&menu);
                let m=Surface::new(&cx,&style,(ctx.w*scale,ctx.h*scale),&menu,rect(0.,0.,mw,mh),(0.,0.))?;
                let actions:Vec<_>=m.page.focus_order(&st).into_iter().map(|p|&m.page.spot(p).unwrap().act).collect();
                assert!(matches!(actions.as_slice(),[Act::Uninstall(id),Act::CancelMenu] if id=="mock-app"));
            }
        }
        smooth_core::i18n::set_language(Lang::En);Ok(())
    }

    #[test]
    #[ignore = "requires Windows offscreen compositor; no desktop window or user input"]
    fn start_scrollbar_drags_real_page_without_overlapping_tile_actions() -> Result<()> {
        if crate::isolated_graphics_test(concat!(module_path!(), "::start_scrollbar_drags_real_page_without_overlapping_tile_actions")) { return Ok(()); }
        use smooth_core::config::{Config,Lang};
        use smooth_platform::util::SystemLook;
        use windows::Win32::System::WinRT::*;
        unsafe {RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe {CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>() as u32,threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=Gfx::new()?;
        let lens=Lens::new(&gfx)?;
        let mut cfg=Config::default(); cfg.bar.native_start_pins=false;cfg.bar.folders_enabled=false;cfg.bar.all_apps=false;
        cfg.bar.start_pins=Some((0..80).map(|i|format!("scroll-fixture-{i}")).collect());
        let mut st=State::new(cfg,SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
        st.apps=(0..80).map(|i|smooth_platform::apps::App{id:format!("scroll-fixture-{i}"),name:format!("Application {i}"),..Default::default()}).collect();
        let what=What::Start;
        let ctx=Ctx{apps:0,monitor:1,w:800.,h:500.};
        let (w,h)=views::start::size(&st,ctx);
        for scale in [1.0,1.5] {
            let cx=Cx{gfx:&gfx,st:&st,motion:Motion{reduced:true,..Default::default()},ctx,scale,lens:&lens};
            let style=GlassStyle::new(&gfx,smooth_compose::Backdrop::Solid,scale,1.0)?;
            let mut s=Surface::new(&cx,&style,(ctx.w*scale,ctx.h*scale),&what,rect(0.,0.,w,h),(0.5,0.5))?;
            let b=s.page.body.as_ref().expect("Start body");
            let (area,total,rail)=(b.area,b.total,b.rail_width);
            assert!(rail>=8.0 && b.limit()>0.0);
            assert!((b.thumb.Opacity()? - 0.45).abs()<0.01,"visible before wheel input");
            let thumb=crate::scrollbar::thumb(area.h,total,0.0).unwrap();
            let x=area.right()+rail/2.; let y=area.y+thumb.height/2.;
            let first=b.out.spots.iter().find(|sp|matches!(&sp.act,Act::Launch(id) if id=="scroll-fixture-0")).unwrap().r;
            assert!(s.page.hit(first.cx()+area.x,first.cy()+area.y).is_some());
            assert!(s.page.scrollbar_at(first.cx()+area.x,first.cy()+area.y).is_none());
            assert!(s.page.hit(x,y).is_none(),"rail does not overlap a launch or chrome action");
            let grip=s.page.scrollbar_at(x,y).expect("visible drag lane");
            assert!(s.page.drag_scrollbar(&cx,&what,area.bottom()+100.,grip)?);
            assert!((s.page.offset_y()-(total-area.h)).abs()<0.01);
            let b=s.page.body.as_ref().unwrap();
            let last=b.out.spots.iter().position(|sp|matches!(&sp.act,Act::Launch(id) if id=="scroll-fixture-79")).unwrap();
            let r=s.page.place(Place::Body(last)).unwrap();
            assert!(matches!(s.page.hit(r.cx(),r.cy()).and_then(|p|s.page.spot(p)).map(|sp|&sp.act),Some(Act::Launch(id)) if id=="scroll-fixture-79"));
            assert!(s.page.drag_scrollbar(&cx,&what,area.y-100.,grip)?);
            assert_eq!(s.page.offset_y(),0.0);
            s.page.release_scrollbar()?;
        }
        // All Apps is the separate browsing result list with a detail card.
        // Its rail belongs in the preexisting gap, not in either hit surface.
        st.browsing=true;
        st.results=crate::search::results(&st, "");
        assert_eq!(st.results.len(),80);
        let (w,h)=views::start::size(&st,ctx);
        let cx=Cx{gfx:&gfx,st:&st,motion:Motion{reduced:true,..Default::default()},ctx,scale:1.5,lens:&lens};
        let style=GlassStyle::new(&gfx,smooth_compose::Backdrop::Solid,1.5,1.0)?;
        let mut s=Surface::new(&cx,&style,(ctx.w*1.5,ctx.h*1.5),&what,rect(0.,0.,w,h),(0.5,0.5))?;
        let b=s.page.body.as_ref().unwrap();
        let (area,total,rail)=(b.area,b.total,b.rail_width);
        let t=crate::scrollbar::thumb(area.h,total,0.0).unwrap();
        let x=area.right()+rail/2.;let y=area.y+t.height/2.;
        assert!(s.page.hit(x,y).is_none(),"detail card and list do not own the rail");
        let grip=s.page.scrollbar_at(x,y).expect("All Apps scrollbar grip");
        assert!(s.page.drag_scrollbar(&cx,&what,area.bottom()+100.,grip)?);
        let b=s.page.body.as_ref().unwrap();
        let last=b.out.spots.iter().position(|sp|crate::search_identity::invocation(&sp.act).is_some_and(|a| a.is_primary() && a.index_hint() == 79)).unwrap();
        let r=s.page.place(Place::Body(last)).unwrap();
        assert!(matches!(s.page.hit(r.cx(),r.cy()).and_then(|p|s.page.spot(p)).map(|sp|&sp.act),Some(Act::Result(a)) if a.is_primary() && a.index_hint() == 79));
        assert!(s.page.page_scroll(&cx,&what,false)?);
        assert!(s.page.offset_y()<total-area.h);
        s.page.release_scrollbar()?;
        Ok(())
    }
    #[test]
    #[ignore = "Windows offscreen graphics; synthetic empty Stash and Todo only, no drag or user data"]
    fn explicit_empty_stash_has_a_drop_zone_but_todo_and_disabled_stash_do_not() -> Result<()> {
        if crate::isolated_graphics_test(concat!(module_path!(), "::explicit_empty_stash_has_a_drop_zone_but_todo_and_disabled_stash_do_not")) { return Ok(()); }
        use crate::state::Tab;
        use smooth_core::config::{Config,Lang};
        use smooth_platform::util::SystemLook;
        use windows::Win32::System::WinRT::*;
        unsafe {RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>() as u32,threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=Gfx::new()?;let lens=Lens::new(&gfx)?;
        let mut cfg=Config::default();cfg.home.stash=true;cfg.home.todo=true;
        let mut st=State::new(cfg,SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
        let ctx=Ctx{apps:0,monitor:1,w:1000.,h:800.};let what=What::Home;
        let style=GlassStyle::new(&gfx,smooth_compose::Backdrop::Solid,1.0,1.0)?;
        for (enabled,tab,want) in [(true,Tab::Stash,true),(true,Tab::Todo,false),(false,Tab::Stash,false)] {
            st.cfg.home.stash=enabled;st.tab=tab;
            let cx=Cx{gfx:&gfx,st:&st,motion:Motion{reduced:true,..Default::default()},ctx,scale:1.0,lens:&lens};
            let (w,h)=views::home::size(&st,ctx);
            let s=Surface::new(&cx,&style,(ctx.w,ctx.h),&what,rect(0.,0.,w,h),(0.5,0.5))?;
            assert_eq!(s.page.out.stash_drop.is_some(),want);
            if let Some(r)=s.page.out.stash_drop {
                assert!(r.w>0. && r.h>0. && r.y>0. && r.right()<=w && r.bottom()<=h);
                assert!(s.page.out.spots.iter().filter(|sp|matches!(sp.act,Act::Tab(_))).all(|sp|sp.r.bottom()<=r.y));
            }
        }
        Ok(())
    }
    #[test]
    fn themed_sprite_cache_keys_change_with_the_actual_colours() {
        let (blue, red) = (smooth_core::color::rgb(0x7aa2f7), smooth_core::color::rgb(0xcf183e));
        let dark = smooth_core::color::Palette::new(true, blue, 0.7);
        let light = smooth_core::color::Palette::new(false, blue, 0.7);
        let tinted = smooth_core::color::Palette::new(true, red, 0.7);
        assert_ne!(sprite_colors(&Drawn::Mark, &dark), sprite_colors(&Drawn::Mark, &light));
        assert_ne!(sprite_colors(&Drawn::Mark, &dark), sprite_colors(&Drawn::Mark, &tinted));
        assert_ne!(sprite_colors(&Drawn::Letter("A".into()), &dark), sprite_colors(&Drawn::Letter("A".into()), &light));
        assert_eq!(sprite_colors(&Drawn::Dot(blue), &dark), None);
        let icon = Drawn::Icon(smooth_compose::Bitmap::new(1, 1, vec![0; 4]), 1.0);
        assert_eq!(sprite_colors(&icon, &light), None);
        assert_eq!(sprite_colors(&icon, &dark), None);
    }
    #[test]
    fn clipboard_selection_only_changes_row_metadata_and_ring() {
        let row = |id, y| Spot {
            native_tray: None,
            r: rect(2.0, y, 100.0, 50.0), act: Act::Paste(id), alt: Act::None, label: id.to_string(),
            detail: String::new(), role: Role::Radio(false), glow: Some(14.0), value: 0.0,
            tip: None, drag: None, status: None, take: Some(id), pic: None,
        };
        let mut spots = [row(7, 0.0), row(11, 55.0)];
        assert_eq!(clip_selection(&mut spots, Some(7)), Some((spots[0].r, 14.0)));
        assert_eq!(clip_selection(&mut spots, Some(11)), Some((spots[1].r, 14.0)));
        assert_eq!(spots[0].role, Role::Radio(false));
        assert_eq!(spots[1].role, Role::Radio(true));
        assert!(matches!(spots[1].act, Act::Paste(11)));
        assert_eq!(spots[1].take, Some(11));
        spots[1].act = Act::StashCopy(11);
        spots[1].take = None;
        assert_eq!(clip_selection(&mut spots, Some(11)), Some((spots[1].r, 14.0)));
        assert_eq!(spots[1].role, Role::Radio(true));
        assert!(matches!(spots[1].act, Act::StashCopy(11)));
        assert_eq!(spots[1].take, None);
        let mut copy=row(11,60.0);
        copy.act=Act::StashCopy(11);copy.role=Role::Button;copy.take=None;
        copy.r=rect(80.0,60.0,30.0,30.0);
        let mut with_button=[spots[0].clone(),spots[1].clone(),copy];
        assert_eq!(clip_selection(&mut with_button,Some(11)),Some((with_button[1].r,14.0)));
        assert_eq!(with_button[2].role,Role::Button);
        assert!(with_button[2].take.is_none());
        assert_eq!(clip_selection(&mut with_button,Some(7)),Some((with_button[0].r,14.0)));
        assert_eq!(with_button[2].role,Role::Button);
    }
}
