//! Where the islands of one screen go.
use crate::state::State;
use crate::ui::Ctx;
use crate::views::bar;
use smooth_compose::painter::Shared;
use smooth_core::config::{Edge, Island};
use smooth_core::layout::{anchored_row, fit_apps, grow, Item, Placed};
use smooth_core::{rect, Rect};
use std::cmp::Ordering;

#[path = "layout_popover.rs"]
mod popover_geometry;

pub const MARGIN: f32 = 8.0;
use smooth_core::vertical_geometry::{Frame,Side,BandPlan,Measured,admit_band};
#[derive(Clone,Debug,PartialEq)]
pub(crate) struct SideLayout{
    wanted:Side,revision:u64,w:f32,h:f32,
    plan:Option<BandPlan>,apps:usize,
}
impl SideLayout{
    pub(crate) fn surface_key(&self)->Option<(Side,u32)>{self.plan.as_ref().map(|p|(self.wanted,p.depth.to_bits()))}
}
pub(crate) fn wanted_side(st:&State,monitor:isize)->Side {
    use smooth_core::config::Mount;
    match st.panels(monitor).map(|p|p.mount).filter(|m|*m!=Mount::Shared).unwrap_or(st.cfg.bar.mount){
        Mount::Left=>Side::Left,Mount::Right=>Side::Right,
        _ if st.cfg.bar.edge==Edge::Top=>Side::Top,_=>Side::Bottom
    }
}
fn horizontal(st:&State)->Side{if st.cfg.bar.edge==Edge::Top{Side::Top}else{Side::Bottom}}
pub fn side(st:&State,monitor:isize)->Side {
    let wanted=wanted_side(st,monitor);
    if wanted.vertical(){st.side_layouts.get(&monitor).filter(|p|p.wanted==wanted&&p.plan.is_some()).map_or(horizontal(st),|p|p.wanted)}else{wanted}
}
pub(crate) fn side_fallback(st:&State,monitor:isize)->bool{
    let wanted=wanted_side(st,monitor);
    wanted.vertical()&&st.side_layouts.get(&monitor).is_some_and(|p|p.wanted==wanted&&p.plan.is_none())
}
pub fn vertical(st:&State,ctx:Ctx)->bool {side(st,ctx.monitor).vertical()}
pub fn depth(st:&State,ctx:Ctx)->f32{
    if vertical(st,ctx){st.side_layouts.get(&ctx.monitor).and_then(|p|p.plan.as_ref()).map_or_else(||strip(st),|p|p.depth)}else{strip(st)}
}
fn frame(st:&State,ctx:Ctx)->Option<Frame>{Frame::new(side(st,ctx.monitor),ctx.w,ctx.h)}
/// Reuse one admitted, all-or-none upright layout as the source for painting,
/// reveal and physical reservation. No side layout is inferred from a failed
/// placement. Fallback is sticky until a deliberate settings/topology edit
/// so an oversized transient notification cannot flip the bar back and forth.
pub(crate) fn next_side_layout(st:&State,sh:&Shared,mut ctx:Ctx)->Option<SideLayout>{
    let wanted=wanted_side(st,ctx.monitor);if !wanted.vertical(){return None;}
    let same=st.side_layouts.get(&ctx.monitor).filter(|p|p.wanted==wanted&&p.revision==st.side_layout_revision&&p.w==ctx.w&&p.h==ctx.h);
    if let Some(old)=same.filter(|p|p.plan.is_none()){return Some(old.clone());}
    let old_depth=same.and_then(|p|p.plan.as_ref()).map_or(0.,|p|p.depth);
    let mut result=SideLayout{wanted,revision:st.side_layout_revision,w:ctx.w,h:ctx.h,plan:None,apps:0};
    let Some(frame)=Frame::new(wanted,ctx.w,ctx.h)else{return Some(result);};
    if st.display_profiles.pending(){return None;}
    let profile=st.panels(ctx.monitor);
    let mut measured=Vec::new();let mut app_index=None;
    for &i in st.cfg.bar.order.iter().filter(|i|profile.is_none_or(|p|p.shows(**i))){
        if i==Island::Apps{app_index=Some(measured.len());continue;}
        let (w,h)=bar::size_for(st,sh,ctx,i,true);
        if (w==0.||h==0.)&&matches!(i,Island::TrayGroup(_)|Island::Status){continue;}
        if ![w,h].into_iter().all(|v|v.is_finite()&&v>0.){return Some(result);}
        measured.push(Measured{id:i,len:h,depth:w,resting_depth:w});
    }
    let spacing=f32::from(st.cfg.bar.panel_gap);let edge_offset=f32::from(st.cfg.bar.edge_offset);
    if let Some(at)=app_index{
        let count=st.tasks_on(ctx.monitor).len();
        if count>0||!st.hide_start(ctx.monitor){
            let other: f32=measured.iter().map(|p|p.len+spacing).sum();
            let room=ctx.h-2.*MARGIN-other;
            if !room.is_finite()||room<=0.{return Some(result);}
            // Bound the loop by actual monitor slots, then measure the real
            // strip (Start + explicit native overflow + Discord extras).
            let limit=count.min((room/bar::SLOT).floor().max(0.) as usize);
            let mut found=None;
            for shown in (0..=limit).rev(){
                ctx.apps=shown;
                let (w,h)=bar::size_for(st,sh,ctx,Island::Apps,true);
                if [w,h].into_iter().all(|v|v.is_finite()&&v>0.)&&h<=room{
                    found=Some((shown,Measured{id:Island::Apps,len:h,depth:w,resting_depth:w}));break;
                }
            }
            let Some((shown,apps))=found else{return Some(result);};
            result.apps=shown;measured.insert(at,apps);
        }
    }
    result.plan=admit_band(frame,&measured,edge_offset,spacing,MARGIN,old_depth,|i|st.display_profiles.island_anchor(&st.cfg.bar,ctx.monitor,i));
    Some(result)
}
fn beside(st:&State,ctx:Ctx,from:Rect,s:(f32,f32),gap:f32)->Option<Rect>{
    let edge=side(st,ctx.monitor);
    if !edge.vertical(){return None;}
    // Every admitted island and grip is inside this proved band; do not
    // vary the pane's room with the particular source or preview width.
    let inset=depth(st,ctx)+gap;
    frame(st,ctx)?.popover(inset,MARGIN,from.cy(),s)
}
/// The strip kept free for the bar.
pub fn strip(st: &State) -> f32 {
    bar::pill_rest(st) + 5.0 + f32::from(st.cfg.bar.edge_offset)
}

/// Places in units of the interface, on a screen of `w`×`h` such units. Fills in `ctx.apps`.
/// `grown`: an island that has turned into a panel of that size; the others make room for it.
pub fn islands(st: &State, sh: &Shared, ctx: &mut Ctx, grown: Option<(Island, (f32, f32))>) -> Vec<(Island, Rect)> {
    if let Some((apps,plan))=st.side_layouts.get(&ctx.monitor).filter(|p|p.wanted==side(st,ctx.monitor))
        .and_then(|p|p.plan.as_ref().map(|plan|(p.apps,plan))) {
        ctx.apps=apps;return plan.places.clone();
    }
    // Unadmitted requested sides deliberately use the exact legacy row.
    let measure=|ctx:Ctx,i:Island|bar::size_for(st,sh,ctx,i,false).0;
    let spacing = f32::from(st.cfg.bar.panel_gap);
    let order = &st.cfg.bar.order;
    let profile=st.panels(ctx.monitor);
    let mid = order.iter().position(|i| *i == Island::Pill).unwrap_or(0);
    let mut items: Vec<_> = order
        .iter()
        .filter(|i|profile.is_none_or(|p|p.shows(**i)))
        .map(|i| Item { kind: *i, w: if *i == Island::Apps { 0.0 } else { measure(*ctx,*i) } })
        .filter(|i| !matches!(i.kind, Island::TrayGroup(_) | Island::Status) || i.w > 0.0)
        .collect();
    // The apps take what the others leave.
    let tasks = if items.iter().any(|i| i.kind == Island::Apps) { st.tasks_on(ctx.monitor) } else { Vec::new() };
    let n = tasks.len();
    let hide_start=st.hide_start(ctx.monitor);
    if n==0 && hide_start {items.retain(|i|i.kind!=Island::Apps);}
    ctx.apps=0;
    let mut room = 0.0;
    while items.iter().any(|i| i.kind == Island::Apps) {
        let others: f32 = items.iter().filter(|i| i.kind != Island::Apps).map(|i| i.w + spacing).sum();
        let pad=10.0+if hide_start {0.0}else{bar::SLOT};
        let least=10.0+bar::SLOT;
        room=ctx.w-MARGIN*2.0-others;
        ctx.apps = fit_apps(n, bar::SLOT, pad, room);
        if ctx.apps >= n.min(4) && room >= least {
            break;
        }
        // Too tight: apps matter more than the widgets, and those furthest from the pill go first.
        let far = |i: &Item<Island>| order.iter().position(|o| *o == i.kind).unwrap_or(mid).abs_diff(mid);
        let Some(out) = items.iter().filter(|i| !i.kind.fixed()).max_by_key(|i| far(i)).map(|i| i.kind) else { break };
        items.retain(|i| i.kind != out);
    }
    if let Some(apps) = items.iter_mut().find(|i| i.kind == Island::Apps) {
        // Grow into spare room only. Inline Voice must not make the row
        // wider than its budget or push the hovered app itself into More.
        // Keep the normal task count and widget-removal decisions unchanged.
        let expanded = bar::inline_app_voice(st, *ctx).map(|voice|
            bar::horizontal_apps_width(st, sh, *ctx, &tasks, Some(voice)));
        apps.w = expanded.filter(|width| *width <= room)
            .unwrap_or_else(|| bar::horizontal_apps_width(st, sh, *ctx, &tasks, None));
    }
    let mut placed = anchored_row(&items, ctx.w, spacing, MARGIN, |i|st.display_profiles.island_anchor(&st.cfg.bar,ctx.monitor,i));
    if let Some((i, s)) = grown {
        // A panel stays over its island, and one from the side opens away from the pill.
        let at = order.iter().position(|o| *o == i).unwrap_or(mid);
        let hold = match profile.filter(|p|!p.compact).and_then(|p|p.anchor_override(i)) {
            Some(smooth_core::config::IslandAnchor::Left)=>0.0,
            Some(smooth_core::config::IslandAnchor::Center)=>0.5,
            Some(smooth_core::config::IslandAnchor::Right)=>1.0,
            None=>match at.cmp(&mid){Ordering::Less=>1.0,Ordering::Equal=>0.5,Ordering::Greater=>0.0},
        };
        placed = grow(&placed, i, s.0, hold, ctx.w, spacing, MARGIN);
    }
    let bottom = st.cfg.bar.edge == Edge::Bottom;
    let gap = f32::from(st.cfg.bar.edge_offset);
    let line = if bottom { ctx.h - gap - bar::pill_rest(st) / 2.0 } else { gap + bar::pill_rest(st) / 2.0 };
    let place = |p: Placed<Island>| {
        let rest = if p.kind == Island::Pill { bar::pill_rest(st) } else { bar::height(st) };
        let h = match grown {
            Some((i, s)) if i == p.kind => s.1,
            _ if p.kind == Island::Pill => bar::size(st, sh, *ctx, Island::Pill).1,
            _ => bar::height(st),
        };
        // Panels grow away from the edge.
        (p.kind, rect(p.x, if bottom { line + rest / 2.0 - h } else { line - rest / 2.0 }, p.w, h))
    };
    placed.into_iter().map(place).collect()
}

/// Content-side clearance for a bar-owned floating panel. The normal row
/// keeps the fork's existing 16-DIP total safety margin. An expanded pill or
/// a larger configured gap can require more room than the work-area strip.
fn popover_bounds(st: &State, ctx: Ctx) -> Rect {
    let edge = f32::from(st.cfg.bar.edge_offset);
    let visual_gap: f32 = if st.cfg.bar.magnify { 13.0 } else { 10.0 };
    let gap = visual_gap.max(f32::from(st.cfg.bar.panel_gap));
    let inward = (strip(st) + MARGIN).max(edge + bar::pill_height(st) + gap);
    popover_geometry::bounds(ctx.w, ctx.h, inward, st.cfg.bar.edge == Edge::Bottom, MARGIN)
}

/// Existing view measurement expects to receive the panel room before its
/// safety margins are subtracted. Use the same envelope as actual placement.
pub fn popover_room(st: &State, ctx: Ctx) -> Ctx {
    if vertical(st,ctx){return Ctx{w:(ctx.w-depth(st,ctx)-20.).max(17.),..ctx}}
    let room = popover_bounds(st, ctx);
    Ctx { h: (room.h + 2.0 * MARGIN).min(ctx.h), ..ctx }
}

/// Keep the whole row clear on both edges, including when a toast makes the
/// pill taller. The anchor chooses the x-position, never a conflicting y.
pub fn popover(st: &State, ctx: Ctx, from: Rect, size: (f32, f32)) -> Rect {
    if let Some(r)=beside(st,ctx,from,size,10.){return r;}
    popover_geometry::place(popover_bounds(st, ctx), from.cx(), size, st.cfg.bar.edge == Edge::Bottom)
}

/// The strip under and between the islands; not an input target when the bar hides.
pub fn edge_strip(st: &State, ctx: Ctx) -> Rect {
    if vertical(st,ctx){if let Some(r)=frame(st,ctx).and_then(|f|f.strip(depth(st,ctx))){return r}}
    let h = strip(st).min(ctx.h);
    rect(0.0, if st.cfg.bar.edge == Edge::Bottom { ctx.h - h } else { 0.0 }, ctx.w, h)
}

/// A thin, invisible Show Desktop button at the outer end of the actual
/// taskbar strip. It fits inside the layout's margin, clear of the tray.
pub fn desktop_corner(st: &State, ctx: Ctx) -> Rect {
    if vertical(st,ctx){if let Some(r)=frame(st,ctx).and_then(|f|f.desktop_corner(depth(st,ctx))){return r}}
    let strip = edge_strip(st, ctx);
    let w = 6.0_f32.min(strip.w);
    rect(strip.right() - w, strip.y, w, strip.h)
}

/// The content-side edge of each panel is an easy-to-hit grip outside its buttons.
pub fn grip(st:&State,ctx:Ctx,r:Rect)->Rect {
    let edge=side(st,ctx.monitor);
    if edge.vertical(){rect(if edge.far(){r.x-8.}else{r.right()},r.y,8.,r.h)}else{island_grip(st,r)}
}
pub fn island_grip(st: &State, r: Rect) -> Rect {
    let h = 8.0;
    let y = if st.cfg.bar.edge == Edge::Bottom { r.y - h } else { r.bottom() };
    rect(r.x, y, r.w, h)
}

pub fn anchor_at(x: f32, width: f32) -> smooth_core::config::IslandAnchor {
    use smooth_core::config::IslandAnchor;
    let zone = (width * 0.19).min(176.0);
    if x < zone {
        IslandAnchor::Left
    } else if x > width - zone {
        IslandAnchor::Right
    } else {
        IslandAnchor::Center
    }
}

/// Start is visually independent of the icon that invoked it.
pub fn start(st: &State, ctx: Ctx, s: (f32, f32)) -> Rect {
    if vertical(st,ctx){if let Some(r)=frame(st,ctx).and_then(|f|f.popover(depth(st,ctx)+8.,MARGIN,ctx.h/2.,s)){return r}}
    let x = ((ctx.w - s.0) / 2.0).round().max(MARGIN);
    let y = (ctx.h - strip(st) - 10.0 - s.1).max(MARGIN);
    rect(x, y, s.0, s.1)
}

pub(crate) fn start_side(st:&State,ctx:Ctx)->smooth_core::start_geometry::DockSide{
    use smooth_core::start_geometry::DockSide;
    match side(st,ctx.monitor){
        Side::Top=>DockSide::Top,Side::Bottom=>DockSide::Bottom,Side::Left=>DockSide::Left,Side::Right=>DockSide::Right,
    }
}
pub(crate) fn start_anchor_depth(side:smooth_core::start_geometry::DockSide,ctx:Ctx,r:Rect)->Option<f32>{
    if ![r.x,r.y,r.w,r.h].into_iter().all(f32::is_finite)||r.w<=0.||r.h<=0.{return None;}
    use smooth_core::start_geometry::DockSide;
    Some(match side{
        DockSide::Top=>r.bottom(),DockSide::Bottom=>ctx.h-r.y,
        DockSide::Left=>r.right(),DockSide::Right=>ctx.w-r.x,
    })
}
/// Opt-in Start placement; preserve the exact old geometry if the current
/// composed same-monitor origin or whole viewport cannot admit it.
/// When combining the separate side-dock preview, pass its admitted axis
/// and depth here rather than the requested edge/preference.
pub fn start_at(st:&State,ctx:Ctx,s:(f32,f32),side:smooth_core::start_geometry::DockSide,band:f32,anchor:Option<Rect>)->Rect{
    if st.cfg.search.start_at.is_default(){return start(st,ctx,s);}
    smooth_core::start_geometry::placement(st.cfg.search.start_at,(ctx.w,ctx.h),s,side,band,anchor)
        .unwrap_or_else(||start(st,ctx,s))
}

/// A panel of size `s` that floats next to `from`, away from the edge.
pub fn above(st: &State, ctx: Ctx, from: Rect, s: (f32, f32), gap: f32) -> Rect {
    let x = (from.cx() - s.0 / 2.0).clamp(MARGIN, (ctx.w - s.0 - MARGIN).max(MARGIN));
    if let Some(r)=beside(st,ctx,from,s,gap){return r;}
    let inset = 3.0 + f32::from(st.cfg.bar.edge_offset) + bar::pill_rest(st);
    let y = if st.cfg.bar.edge == Edge::Bottom { from.y.min(ctx.h - inset) - gap - s.1 } else { from.bottom().max(inset) + gap };
    rect(x, y.clamp(MARGIN, (ctx.h - s.1 - MARGIN).max(MARGIN)), s.0, s.1)
}
/// A menu at a point: beside the pointer, or next to the bar, never off the screen.
pub fn at(st: &State, ctx: Ctx, x: f32, y: f32, s: (f32, f32)) -> Rect {
    let bottom = st.cfg.bar.edge == Edge::Bottom;
    if vertical(st,ctx){
        if edge_strip(st,ctx).contains(x,y){return popover(st,ctx,rect(x,y,0.,0.),s);}
        let side=side(st,ctx.monitor);
        let (left,right)=if side.far(){(MARGIN,ctx.w-depth(st,ctx)-MARGIN)}else{(depth(st,ctx)+MARGIN,ctx.w-MARGIN)};
        let w=s.0.min((right-left).max(0.));let h=s.1.min((ctx.h-2.*MARGIN).max(0.));
        let x=if x+w>right{x-w}else{x};let y=if y+h>ctx.h-MARGIN{y-h}else{y};
        return rect(x.clamp(left,(right-w).max(left)),y.clamp(MARGIN,(ctx.h-h-MARGIN).max(MARGIN)),w,h);
    }
    if if bottom { y > ctx.h - strip(st) } else { y < strip(st) } {
        return above(st, ctx, rect(x, if bottom { ctx.h - strip(st) } else { strip(st) }, 0.0, 0.0), s, 4.0);
    }
    let top = if y + s.1 > ctx.h - if bottom { strip(st) } else { MARGIN } { y - s.1 } else { y };
    let top = if bottom { top.min(ctx.h - strip(st) - s.1) } else { top.max(strip(st)) };
    rect(x.clamp(MARGIN, (ctx.w - s.0 - MARGIN).max(MARGIN)), top.clamp(MARGIN, (ctx.h - s.1 - MARGIN).max(MARGIN)), s.0, s.1)
}
pub fn middle(ctx: Ctx, s: (f32, f32)) -> Rect {
    rect(((ctx.w - s.0) / 2.0).round(), ((ctx.h - s.1) / 2.0 - 12.0).max(MARGIN).round(), s.0, s.1)
}

/// Keep the title bar reachable after dragging and on monitors of different sizes.
pub fn settings(ctx: Ctx, size: (f32, f32), at: Option<(isize, f32, f32)>) -> Rect {
    let Some((_, x, y)) = at.filter(|(m, _, _)| *m == ctx.monitor) else { return middle(ctx, size) };
    rect(
        (ctx.w * x - size.0 / 2.0).round().clamp(MARGIN, (ctx.w - size.0 - MARGIN).max(MARGIN)),
        (ctx.h * y - size.1 / 2.0).round().clamp(MARGIN, (ctx.h - size.1 - MARGIN).max(MARGIN)),
        size.0,
        size.1,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use smooth_compose::Gfx;
    fn screen(w: f32, h: f32) -> (Ctx, State) {
        let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En };
        (Ctx { apps: 0, monitor: 0, w, h }, State::new(Default::default(), look))
    }
    fn shared() -> Shared {
        Gfx::fonts().unwrap()
    }
    #[test]
    fn moved_settings_are_clamped_to_their_monitor() {
        let (ctx, _) = screen(1100.0, 700.0);
        let size = (880.0, 600.0);
        let p = settings(ctx, size, Some((0, 1.0, 1.0)));
        assert_eq!(p.right(), ctx.w - MARGIN);
        assert_eq!(p.bottom(), ctx.h - MARGIN);
        assert_eq!(settings(ctx, size, Some((123, 1.0, 1.0))), middle(ctx, size));
    }
    #[test]
    fn resumed_settings_remap_and_clamp_at_fractional_display_scales() {
        use smooth_core::settings_display::{self,Display,Session,Saved};
        use crate::{state::{Page,Field,What},views};
        let (_,st)=screen(1920.,1080.);
        let sh=shared();
        let saved=Session{page:Page::Feeds,placement:Saved{display:Display{id:2,name:"DISPLAY2".into(),primary:false},
            anchor:Some((0.95,0.92)),scroll:518.0},field:Some(Field::Github),had_keyboard:true,previous_foreground:33,previous_pid:7};
        for (scale,physical_w,physical_h) in [(1.25,1920.,1080.),(1.5,1600.,900.),(1.75,1440.,900.),(2.0,1366.,768.)]{
            let display=Display{id:7,name:"DISPLAY2".into(),primary:false};
            let ready=settings_display::finish(&saved,&[display],33,7,false,true).unwrap();
            let ctx=Ctx{apps:0,monitor:ready.placement.monitor,w:physical_w/scale,h:physical_h/scale};
            let size=views::size(&st,&sh,ctx,&What::Settings(ready.page));
            let at=ready.placement.anchor.map(|(x,y)|(ready.placement.monitor,x,y));
            let r=settings(ctx,size,at);
            assert!(r.x>=MARGIN-0.01 && r.y>=MARGIN-0.01);
            assert!(r.right()<=ctx.w-MARGIN+0.01 && r.bottom()<=ctx.h-MARGIN+0.01);
            assert_eq!(ready.placement.scroll,518.0);
            assert_eq!(ready.field,Some(Field::Github));
            assert_eq!(ready.page,Page::Feeds);
        }
        let ready=settings_display::finish(&saved,&[Display{id:1,name:"DISPLAY1".into(),primary:true}],99,9,false,true).unwrap();
        let ctx=Ctx{apps:0,monitor:1,w:800.,h:480.};
        let size=views::size(&st,&sh,ctx,&What::Settings(ready.page));
        assert_eq!(ready.placement.anchor,None);
        assert_eq!(settings(ctx,size,None),middle(ctx,size));
        assert_eq!(ready.field,None);
        assert_eq!(ready.placement.scroll,518.0);
    }
    #[test]
    fn compact_display_mirrors_start_and_pins_unless_explicitly_hidden() {
        let sh=shared();
        let (mut ctx,mut st)=screen(1920.,1080.);
        st.main=1;ctx.monitor=2;
        st.display_profiles.replace(vec![(1,"primary".into()),(2,"secondary".into())]);
        st.cfg.bar.displays.insert("secondary".into(),smooth_core::config::DisplayPanels::apps_and_time());
        st.tasks.push(smooth_core::tasks::Task{id:"fixture-pin".into(),pinned:true,windows:vec![]});
        let mirrored=islands(&st,&sh,&mut ctx,None);
        assert_eq!(mirrored.len(),2);
        assert_eq!(mirrored.iter().find(|p|p.0==Island::Apps).unwrap().1.w,bar::SLOT*2.0+10.0);
        assert_eq!(ctx.apps,1);
        let p=st.cfg.bar.displays.get_mut("secondary").unwrap();p.hide_start=true;
        let no_start=islands(&st,&sh,&mut ctx,None);
        assert_eq!(no_start.iter().find(|p|p.0==Island::Apps).unwrap().1.w,bar::SLOT+10.0);
        st.cfg.bar.displays.get_mut("secondary").unwrap().local_apps=true;
        let compact=islands(&st,&sh,&mut ctx,None);
        assert_eq!(compact.len(),1);assert_eq!(compact[0].0,Island::Status);assert_eq!(ctx.apps,0);
        st.cfg.bar.displays.insert("secondary".into(),smooth_core::config::DisplayPanels{hidden:vec![Island::Apps,Island::Pill], ..Default::default()});
        let custom=islands(&st,&sh,&mut ctx,None);
        assert!(custom.iter().all(|(i,_)|!matches!(i,Island::Apps|Island::Pill)));assert_eq!(ctx.apps,0);
        ctx.monitor=1;
        assert!(islands(&st,&sh,&mut ctx,None).iter().any(|(i,_)|*i==Island::Apps));
    }
    fn inline_voice_fixture() -> (Ctx, State, usize, f32) {
        use crate::discord::Voice;
        use smooth_core::tasks::Task;
        let n = 12;
        let room = (n + 1) as f32 * bar::SLOT + 10.0;
        let (ctx, mut st) = screen(2.0 * MARGIN + room, 520.0);
        st.cfg.bar.order = vec![Island::Apps];
        st.cfg.bar.discord_mode = 1;
        st.cfg.bar.discord_mic = true;
        st.cfg.bar.discord_ears = true;
        st.cfg.bar.discord_voice_grouped = true;
        st.tasks = (0..n).map(|i| Task {
            id: format!("fixture-{i}"),
            pinned: false,
            windows: vec![100 + i as isize],
        }).collect();
        st.discord = Some(Voice { hwnd: 100, pid: 40, muted: Some(false),
            deaf: Some(false), call: false, instance: None });
        st.discord_hover = Some(2);
        (ctx, st, n, room)
    }
    #[test]
    fn horizontal_app_strip_fits_inline_discord_without_clipping_start_or_more() {
        let sh = shared();
        let (mut ctx, mut st, n, room) = inline_voice_fixture();
        ctx.monitor = 1;
        let baseline = islands(&st, &sh, &mut ctx, None);
        assert_eq!(ctx.apps, n);
        assert_eq!(baseline.len(), 1);
        assert_eq!((baseline[0].0, baseline[0].1.x, baseline[0].1.w), (Island::Apps, MARGIN, room));

        ctx.monitor = 2;
        for at in [0, n - 1] {
            st.discord.as_mut().unwrap().hwnd = 100 + at as isize;
            // The old layout estimates 'n' slots correctly but measures
            // the complete strip at 60 DIP beyond that monitor's room.
            assert_eq!(bar::size_for(&st, &sh, ctx, Island::Apps, false).0, room + 60.0);
            assert_eq!(islands(&st, &sh, &mut ctx, None), baseline);
            assert_eq!(ctx.apps, n);
            assert_eq!(islands(&st, &sh, &mut ctx, None), baseline, "stable hover layout");
        }
        ctx.w += 60.0;
        let r = islands(&st, &sh, &mut ctx, None)[0].1;
        assert_eq!(ctx.apps, n);
        assert_eq!(r.w, room + 60.0);
        assert_eq!((r.x, r.right()), (MARGIN, ctx.w - MARGIN));
        ctx.w -= 60.0;
        st.discord_hover = None;
        assert_eq!(islands(&st, &sh, &mut ctx, None), baseline);
        assert_eq!(ctx.apps, n);
    }
    #[test]
    #[ignore = "Windows native offscreen app bar; synthetic task list and Discord observations"]
    fn horizontal_app_strip_actual_inline_voice_hit_map_stays_on_screen() -> windows::core::Result<()> {
        if crate::isolated_graphics_test(concat!(module_path!(), "::horizontal_app_strip_actual_inline_voice_hit_map_stays_on_screen")) {
            return Ok(());
        }
        use crate::{state::{Act, What}, ui::Ui};
        use std::mem::size_of;
        use windows::Win32::System::WinRT::*;
        unsafe { RoInitialize(RO_INIT_SINGLETHREADED)?; }
        let _queue = unsafe { CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA,
        })? };
        let gfx = Gfx::new()?;
        for (monitor, scale, spare, hovered, extra_task, shown, voices, more) in [
            (1, 1.0_f32, 0.0, 0, false, 12, 0, 0),
            (2, 1.5, 0.0, 0, false, 12, 0, 0),
            (2, 2.0, 0.0, 11, false, 12, 0, 0),
            (2, 1.5, 0.0, 10, true, 11, 0, 1),
            (2, 2.0, 60.0, 11, false, 12, 2, 0),
        ] {
            let (mut ctx, mut st, _, _) = inline_voice_fixture();
            ctx.monitor = monitor;
            ctx.w += spare;
            st.discord.as_mut().unwrap().hwnd = 100 + hovered;
            if extra_task {
                st.tasks.push(smooth_core::tasks::Task {
                    id: "fixture-more".into(), windows: vec![112], pinned: false,
                });
            }
            let r = islands(&st, &gfx.shared, &mut ctx, None)[0].1;
            gfx.offscreen((r.w * scale).ceil() as u32, (r.h * scale).ceil() as u32, scale, |p| {
                let mut ui = Ui::new(p, &st, ctx);
                bar::draw(&mut ui, Island::Apps);
                let spots = &ui.out.spots;
                let start = spots.iter().filter(|s| matches!(s.act, Act::Toggle(What::Start))).count();
                let voice_spots = spots.iter().filter(|s| matches!(s.act, Act::Discord(..))).count();
                let more_spots = spots.iter().filter(|s| matches!(s.act, Act::Toggle(What::Widget(Island::Apps)))).count();
                let apps = spots.iter().filter_map(|s| match &s.act { Act::App(id) => Some(id), _ => None });
                assert!(apps.eq(st.tasks[..ctx.apps].iter().map(|t| &t.id)));
                assert_eq!((start, voice_spots, more_spots, ctx.apps), (1, voices, more, shown));
                assert!(spots.iter().all(|s| s.r.x >= 0.0 && s.r.right() <= r.w
                    && r.x + s.r.x >= MARGIN && r.x + s.r.right() <= ctx.w - MARGIN));
                assert!(spots.windows(2).all(|pair| pair[0].r.right() <= pair[1].r.x));
            })?;
        }
        Ok(())
    }
    #[test]
    fn private_popovers_leave_toggle_targets_exposed() {
        use crate::{overlay::grows_from, state::What, views};
        let sh = shared();
        for edge in [Edge::Top, Edge::Bottom] {
            for (w, h) in [(1050.0, 590.0), (1920.0, 1080.0)] {
                let (mut ctx, mut st) = screen(w, h);
                st.cfg.bar.edge = edge;
                let original = islands(&st, &sh, &mut ctx, None);
                for what in [What::Music, What::Calendar, What::Start, What::Clips, What::Quick(crate::state::Quick::Main)] {
                    assert_eq!(grows_from(&st, &what), None);
                    let mut available = ctx;
                    available.h -= strip(&st);
                    let size = views::size(&st, &sh, available, &what);
                    let from = original.iter().find(|v| v.0 == Island::Pill).unwrap().1;
                    let r = above(&st, ctx, from, size, 10.0);
                    for (_, b) in &original {
                        assert!(r.bottom() <= b.y || r.y >= b.bottom(), "{what:?} {r:?} {b:?}");
                    }
                }
            }
        }
    }
    #[test]
    fn floating_panel_uses_the_same_safe_room_for_measurement_and_placement() {
        for (w, h) in [(1920.0, 1080.0), (457.14, 257.14), (540.0, 960.0)] {
            let (ctx, mut st) = screen(w, h);
            st.cfg.bar.edge_offset = 36;
            st.cfg.bar.panel_gap = 8;
            let source = rect(w - 18.0, 0.0, 20.0, 32.0);
            for edge in [Edge::Top, Edge::Bottom] {
                st.cfg.bar.edge = edge;
                let measured = popover_room(&st, ctx);
                assert!((measured.h - (ctx.h - strip(&st))).abs() < 0.01);
                let r = popover(&st, ctx, source, (w, h));
                assert!(r.x >= MARGIN - 0.01 && r.right() <= w - MARGIN + 0.01);
                assert!(r.y >= MARGIN - 0.01 && r.bottom() <= h - MARGIN + 0.01);
                assert!((r.h - (measured.h - 2.0 * MARGIN)).abs() < 0.01);
                if edge == Edge::Top {
                    assert!(r.y >= strip(&st) + MARGIN - 0.01);
                } else {
                    assert!(r.bottom() <= h - strip(&st) - MARGIN + 0.01);
                }
            }
        }
    }
    #[test]
    fn neighbours_make_room_for_an_open_panel() {
        let sh = shared();
        for (w, h) in [(1920.0, 1080.0), (2560.0, 1440.0), (1366.0, 768.0), (1080.0, 1920.0)] {
            for grown in [None, Some((Island::Pill, (456.0, 700.0))), Some((Island::Status, (384.0, 500.0)))] {
                let (mut ctx, st) = screen(w, h);
                let v = islands(&st, &sh, &mut ctx, grown);
                assert!(v.iter().any(|i| i.0 == Island::Pill));
                if let Some((i, s)) = grown {
                    let r = v.iter().find(|x| x.0 == i).unwrap().1;
                    assert_eq!((r.w, r.h), s);
                }
                for (i, r) in &v {
                    assert!(r.x >= 0.0 && r.right() <= w && r.y >= 0.0 && r.bottom() <= h, "{i:?} {r:?} on {w}x{h}");
                }
            }
        }
    }
    #[test]
    fn default_status_is_docked_and_does_not_move_the_centre() {
        let sh=shared();
        let (mut ctx,st)=screen(3440.,1440.);
        let row=islands(&st,&sh,&mut ctx,None);
        let status=row.iter().find(|i|i.0==Island::Status).unwrap().1;
        assert_eq!(status.right(),ctx.w-MARGIN);
        let centre:Vec<_>=row.iter().filter(|i|i.0!=Island::Status).collect();
        assert!(((centre.first().unwrap().1.x+centre.last().unwrap().1.right())/2.-ctx.w/2.).abs()<1.);
    }
    #[test]
    fn a_full_bar_gives_up_widgets_before_apps() {
        let sh = shared();
        let mut st = screen(0.0, 0.0).1;
        st.cfg.bar.order = Island::ALL.to_vec();
        st.cfg.bar.positions.clear(); // This fixture exercises the centred row.
        for w in [1920.0, 1366.0, 1080.0, 800.0] {
            let mut ctx = screen(w, 900.0).0;
            let v = islands(&st, &sh, &mut ctx, None);
            for must in [Island::Pill, Island::Status, Island::Apps] {
                assert!(v.iter().any(|i| i.0 == must), "{must:?} on {w}");
            }
            let (first, last) = (v[0].1, v[v.len() - 1].1);
            assert!(first.x >= MARGIN && (first.x - (w - last.right())).abs() <= 1.0, "{first:?} {last:?} on {w}");
        }
    }
    #[test]
    fn start_and_desktop_corner_follow_the_screen_not_the_bar_button() {
        let (ctx, mut st) = screen(1366.0, 768.0);
        let r = start(&st, ctx, (506.0, 550.0));
        assert_eq!(r.cx(), 683.0);
        assert_eq!(r.bottom(), 768.0 - strip(&st) - 10.0);
        let corner = desktop_corner(&st, ctx);
        assert!(corner.contains(1365.0, 767.0));
        assert!(!corner.contains(0.0, 767.0));
        assert_eq!(corner.y, edge_strip(&st, ctx).y);
        assert_eq!(corner.h, strip(&st));
        assert!(corner.x > ctx.w - MARGIN);
        assert!(!corner.contains(ctx.w - MARGIN, ctx.h - 1.0));
        assert!(edge_strip(&st, ctx).contains(0.0, 767.0));
        let bar = rect(20.0, 700.0, 400.0, 46.0);
        assert_eq!(island_grip(&st, bar).bottom(), bar.y);
        st.cfg.bar.edge = Edge::Top;
        assert_eq!(start(&st, ctx, (506.0, 550.0)), r);
        assert!(!edge_strip(&st, ctx).contains(0.0, 767.0));
        let corner = desktop_corner(&st, ctx);
        assert!(corner.contains(1365.0, 0.0));
        assert!(!corner.contains(1365.0, 767.0));
        assert_eq!(corner.h, strip(&st));
        assert_eq!(island_grip(&st, bar).y, bar.bottom());
        use smooth_core::config::IslandAnchor::*;
        assert_eq!([0.0, 350.0, 1000.0].map(|x| anchor_at(x, 1024.0)), [Left, Center, Right]);
    }
    #[test]
    fn combined_start_anchors_follow_the_admitted_side_and_fit_a_shorter_viewport(){
        use smooth_core::{config::Mount,start_geometry::{DockSide,StartAt}};
        let (ctx,mut st)=screen(940.,860.);
        st.cfg.search.start_at=StartAt::Pill;
        for (mount,side,axis,anchor) in [
            (Mount::Left,Side::Left,DockSide::Left,rect(10.,106.,250.,50.)),
            (Mount::Right,Side::Right,DockSide::Right,rect(680.,106.,250.,50.)),
        ]{
            st.cfg.bar.mount=mount;
            st.side_layouts.insert(ctx.monitor,SideLayout{wanted:side,revision:1,w:ctx.w,h:ctx.h,
                plan:Some(BandPlan{depth:320.,places:vec![]}),apps:0});
            let actual=start_side(&st,ctx);assert_eq!(actual,axis);
            let band=depth(&st,ctx).max(start_anchor_depth(actual,ctx,anchor).unwrap());
            assert_eq!(band,320.);
            let placed=start_at(&st,ctx,(550.,380.),actual,band,Some(anchor));
            assert_ne!(placed,start(&st,ctx,(550.,380.)));
            if axis==DockSide::Left {assert!(placed.x>=330.);}else{assert!(placed.right()<=610.);}
            let short=Ctx{h:420.,..ctx};
            let fallback=start_at(&st,short,(550.,350.),actual,0.,None);
            assert_eq!(fallback,start(&st,short,(550.,350.)));
            assert!(fallback.y>=0.&&fallback.bottom()<=short.h);
        }
        st.side_layouts.clear();
        assert_eq!(start_side(&st,ctx),DockSide::Bottom,"unadmitted Right stays at the original edge");
    }
    #[test]
    fn panels_and_menus_stay_on_the_screen() {
        let (ctx, st) = screen(1366.0, 768.0);
        for x in [0.0, 700.0, 1366.0] {
            let r = above(&st, ctx, rect(x, 720.0, 40.0, 40.0), (400.0, 600.0), 10.0);
            assert!(r.x >= MARGIN && r.right() <= ctx.w - MARGIN && r.y >= MARGIN && r.bottom() < 720.0);
            let r = at(&st, ctx, x, 767.0, (200.0, 300.0));
            assert!(r.x >= MARGIN && r.right() <= ctx.w - MARGIN && r.bottom() <= ctx.h);
        }
    }
}

#[cfg(test)]
mod independent_desktop_corner_qa {
    use super::*;
    use crate::surface::px;

    #[test]
    fn corner_at_all_dpis_owns_only_actual_taskbar_edge_and_keeps_margin() {
        let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: smooth_core::config::Lang::En };
        let mut state=State::new(Default::default(), look);
        for (w,h) in [(640,480),(1920,1080),(3440,1440),(800,600)] {
            for k in [0.8_f32,1.0,1.25,1.5,1.75,2.0] {
                let c=Ctx{ monitor:42,apps:0,w:w as f32/k,h:h as f32/k };
                for offset in [0,3,12] {
                    state.cfg.bar.edge_offset=offset;
                    for edge in [Edge::Top,Edge::Bottom] {
                        state.cfg.bar.edge=edge;
                        let r=desktop_corner(&state,c);
                        let pixel=px(r,k);
                        let strip=px(edge_strip(&state,c),k);
                        assert_eq!(pixel.right(),w as f32);
                        assert_eq!(pixel.y,strip.y);
                        assert_eq!(pixel.h,strip.h);
                        assert!(pixel.w>= (6.0*k).floor() && pixel.w<= (6.0*k).ceil());
                        assert!(pixel.contains(w as f32-1.0,strip.cy().floor()));
                        assert!(!pixel.contains(pixel.x-1.0,strip.cy().floor()));
                        assert!(!pixel.contains(w as f32-1.0,if edge==Edge::Bottom{0.0}else{h as f32-1.0}));
                        assert!(pixel.x>=px(rect(c.w-MARGIN,0.0,MARGIN,c.h),k).x);
                    }
                }
            }
        }
    }
}
