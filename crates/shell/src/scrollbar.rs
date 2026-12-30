//! Geometry shared by the painted scroll mark and the pointer's drag lane.
use smooth_core::{Rect,rect};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Thumb {
    pub top: f32,
    pub height: f32,
    travel: f32,
    limit: f32,
}
/// Use only the already existing page margin; do not shrink content or steal
/// even the outermost pixel of an application tile or another setting.
pub(crate) fn rail_width(area: Rect, page_w: f32) -> f32 {
    let room = page_w - area.right();
    if room.is_finite() && room >= 4.0 {
        room.min(10.0)
    } else {
        0.0
    }
}
/// Chrome may occupy the page to the right of a body (e.g. a details card).
/// Refuse the whole lane if an actual chrome action would overlap it.
pub(crate) fn safe_rail_width(area: Rect, page_w: f32, chrome: impl IntoIterator<Item = Rect>) -> f32 {
    let edge = chrome.into_iter().filter(|r| r.y < area.bottom() && r.bottom() > area.y && r.right() > area.right()).map(|r| r.x.max(area.right())).fold(page_w, f32::min);
    rail_width(area, edge)
}
pub(crate) fn thumb(view: f32, total: f32, scroll: f32) -> Option<Thumb> {
    thumb_for(view,view,total,scroll)
}
fn thumb_for(height:f32,view:f32,total:f32,scroll:f32)->Option<Thumb>{
    if !height.is_finite()||height<=0.||!view.is_finite() || !total.is_finite() || !scroll.is_finite() || view <= 0.0 || total <= view {
        return None;
    }
    let size = (view / total * height).max(24.0_f32.min(height * 0.7)).min(height);
    let travel = height - size;
    let limit = total - view;
    if travel <= 0.0 {
        return None;
    }
    Some(Thumb { top: travel * (scroll.clamp(0.0, limit) / limit), height:size, travel, limit })
}
/// The exact independent track painted and hit-tested in page-local DIPs.
/// Its scroll units may be DIPs (Body) or whole rows (Music).
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct Rail{pub track:Rect,view:f32,total:f32}
impl Rail{
    pub(crate) fn new(track:Rect,view:f32,total:f32)->Option<Self>{
        if ![track.x,track.y,track.w,track.h].into_iter().all(f32::is_finite)||track.w<4.0{return None;}
        thumb_for(track.h,view,total,0.0)?;
        Some(Self{track,view,total})
    }
    pub(crate) fn body(area:Rect,width:f32,total:f32)->Option<Self>{
        Self::new(rect(area.right(),area.y,width,area.h),area.h,total)
    }
    pub(crate) fn thumb(self,scroll:f32)->Option<Thumb>{thumb_for(self.track.h,self.view,self.total,scroll)}
    pub(crate) fn mark(self,scroll:f32,width:f32)->Option<Rect>{
        let t=self.thumb(scroll)?;let w=width.min(self.track.w-1.).max(1.);
        Some(rect(self.track.cx()-w/2.,self.track.y+t.top,w,t.height))
    }
    pub(crate) fn grip(self,x:f32,y:f32,scroll:f32)->Option<f32>{
        if !self.track.contains(x,y){return None;}
        let t=self.thumb(scroll)?;let y=y-self.track.y-t.top;
        Some(if (0.0..=t.height).contains(&y){y/t.height}else{0.5})
    }
    pub(crate) fn offset(self,y:f32,grip:f32)->Option<f32>{
        if !y.is_finite()||!grip.is_finite(){return None;}
        let t=self.thumb(0.)?;let top=(y-self.track.y-t.height*grip.clamp(0.,1.)).clamp(0.,t.travel);
        Some(top/t.travel*t.limit)
    }
}
/// Spotify renders three independently clipped row lists instead of Body.
/// Reuse its exact original unused six-DIP margin and whole-row capacity.
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct MusicRail{pub rail:Rail,pub col:usize,pub total:usize,pub cap:usize}
impl MusicRail{
    pub(crate) fn new(col:usize,column:smooth_core::player_layout::Column,total:usize)->Option<Self>{
        let cap=column.capacity();if col>=3||cap==0||total<=cap||column.rows.w<=0.{return None;}
        let width=(column.area.right()-column.rows.right()).min(10.);
        let track=rect(column.rows.right().max(column.area.right()-10.),column.rows.y,width,cap as f32*column.row_height);
        Some(Self{rail:Rail::new(track,cap as f32,total as f32)?,col,total,cap})
    }
    pub(crate) fn offset(self,y:f32,grip:f32)->Option<usize>{
        Some((self.rail.offset(y,grip)?.round()as usize).min(self.total-self.cap))
    }
}
/// Click a thumb anywhere along it without a jump. A click in the independent
/// track jumps so its thumb is centered at the pointer, then allows dragging.
#[cfg(test)]
pub(crate) fn grab(area: Rect, rail: f32, total: f32, scroll: f32, x: f32, y: f32) -> Option<f32> {
    Rail::body(area,rail,total)?.grip(x,y,scroll)
}
#[cfg(test)]
pub(crate) fn offset(area: Rect, total: f32, y: f32, grip: f32) -> Option<f32> {
    Rail::body(area,4.,total)?.offset(y,grip)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 0.01, "{a} versus {b}");
    }
    #[test]
    fn reachable_lane_is_outside_content_and_not_footer_or_another_control() {
        let a = rect(10., 20., 300., 100.);
        let r = rail_width(a, 330.);
        assert_eq!(r, 10.0);
        assert_eq!(safe_rail_width(a,330.,[rect(a.right()+4.,a.y,15.,30.)]),4.0);
        assert_eq!(safe_rail_width(a,330.,[rect(a.right()+3.,a.y,15.,30.)]),0.0);
        assert_eq!(safe_rail_width(a, 330., [rect(a.right() + 14., a.y, 15., 30.), rect(a.right() + 2., a.bottom(), 8., 10.)]), 10.0);
        let t = thumb(a.h, 1000., 450.).unwrap();
        let y = a.y + t.top + t.height / 2.;
        let grip = grab(a, r, 1000., 450., a.right() + 4., y).unwrap();
        near(grip, 0.5);
        near(offset(a, 1000., y, grip).unwrap(), 450.0);
        assert_eq!(grab(a, r, 1000., 450., a.right() - 0.1, y), None, "do not consume last app tile");
        assert_eq!(grab(a, r, 1000., 450., a.right() + 4., a.bottom() + 1.), None, "don't intercept footer");
        assert_eq!(grab(a, r, 100., 0., a.right() + 4., y), None, "no overflow, no scrollbar hit");
        assert_eq!(rail_width(a,a.right()+5.),5.0,"small real gutter is still usable");
        assert_eq!(rail_width(a,a.right()+3.),0.0,"no independent gutter: preserve controls");
    }
    #[test]
    fn drag_preserves_grip_and_reaches_both_exact_endpoints() {
        let a = rect(0., 20., 200., 100.);
        let t = thumb(a.h, 1000., 450.).unwrap();
        let y = a.y + t.top + t.height * 0.2;
        let grip = grab(a, 10., 1000., 450., a.right() + 5., y).unwrap();
        near(grip, 0.2);
        near(offset(a, 1000., y, grip).unwrap(), 450.);
        assert_eq!(offset(a, 1000., -100., grip), Some(0.));
        assert_eq!(offset(a, 1000., 10000., grip), Some(900.));
        let jump = grab(a, 10., 1000., 0., a.right() + 5., a.bottom() - 1.).unwrap();
        assert_eq!(jump, 0.5);
        assert_eq!(offset(a, 1000., a.bottom() - 1., jump), Some(900.));
        assert_eq!(offset(a, 1000., f32::NAN, 0.5), None);
    }
    #[test]
    fn spotify_three_safe_rails_keep_legacy_rows_and_distinct_exact_endpoints(){
        for (w,h) in [(728.,460.),(510.,330.),(304.,218.),(400.,172.)]{
            let p=smooth_core::player_layout::Player::new(rect(0.,0.,w,h));
            for (i,c) in p.columns.into_iter().enumerate(){
                let cap=c.capacity();if cap==0{continue;}
                let r=MusicRail::new(i,c,cap+113).unwrap();
                assert!(r.rail.track.x>=c.rows.right()-0.001&&r.rail.track.right()<=c.area.right()+0.001);
                assert!(r.rail.track.y>=c.rows.y&&r.rail.track.bottom()<=c.rows.bottom()+0.001);
                assert!(MusicRail::new(i,c,cap).is_none());
                let mark=r.rail.mark(17.,2.).unwrap();
                assert!(r.rail.track.contains(mark.cx(),mark.cy()));
                let grip=r.rail.grip(mark.cx(),mark.cy(),17.).unwrap();
                near(grip,0.5);assert_eq!(r.offset(mark.cy(),grip),Some(17));
                assert_eq!(r.offset(-100.,grip),Some(0));assert_eq!(r.offset(1e4,grip),Some(113));
                assert!(r.rail.grip(c.rows.cx(),mark.cy(),17.).is_none());
                let jump=r.rail.grip(mark.cx(),r.rail.track.bottom()-0.1,0.).unwrap();
                assert_eq!(r.offset(r.rail.track.bottom()-0.1,jump),Some(113));
                for other in p.columns.iter().enumerate().filter(|(j,_)|*j!=i).map(|(_,c)|c){
                    assert!(!other.area.contains(mark.cx(),mark.cy()));
                }
            }
        }
    }
    #[test]
    fn tiny_or_non_overflow_views_never_produce_negative_or_nan_thumb() {
        assert!(thumb(100., 100., 0.).is_none());
        assert!(thumb(f32::NAN, 100., 0.).is_none());
        let t = thumb(8., 100., 0.).unwrap();
        assert!(t.height > 0. && t.height < 8. && t.travel > 0.);
        near(offset(rect(0., 0., 30., 8.), 100., 100., 0.5).unwrap(), 92.);
    }
}
