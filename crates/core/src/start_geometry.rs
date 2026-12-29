//! Opt-in Start size/placement on the requesting monitor. Legacy dimensions
//! and its entire scrollable body remain the default and the safe fallback.
use crate::{rect,Rect};
use serde::{Deserialize,Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all="kebab-case")]
pub enum StartSize { #[default] Normal, Small, Large }
impl StartSize { pub fn is_default(&self)->bool{*self==Self::Normal} }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all="kebab-case")]
pub enum StartAt { #[default] Legacy, Pill, Middle, Button }
impl StartAt { pub fn is_default(&self)->bool{*self==Self::Legacy} }

pub const PAD:f32=18.0;
pub const TILE:f32=84.0;
const CELL:f32=76.0;
const NORMAL_WIDTH:f32=692.0;
const MARGIN:f32=8.0;

pub fn pin_columns(mode:StartSize,inner_width:f32)->usize{
    ((inner_width/CELL).floor() as usize).clamp(1, if mode==StartSize::Large{10}else{8})
}
pub fn recent_columns(inner_width:f32)->usize { if inner_width<400.0{1}else{2} }
fn height(mode:StartSize,width:f32,pin_count:usize,recent_count:usize,pending:bool,rows:usize)->f32{
    let inner=(width-2.0*PAD).max(1.0);
    let pins=pin_count.div_ceil(pin_columns(mode,inner)).clamp(1,rows) as f32;
    let recent_rows=recent_count.div_ceil(recent_columns(inner)) as f32;
    let list=30.0+pins*TILE+if recent_rows>0.0{34.0+recent_rows*48.0}else{0.0};
    PAD+48.0+12.0+list+10.0+40.0+PAD+if pending{22.0}else{0.0}
}
/// The passed viewport already excludes any reserved taskbar band. Only
/// choose a new shape when its complete requested chrome and initial rows
/// fit; fallback does not alter the saved preference or content inventory.
/// The body renderer still computes all pins/files/apps and its scroll limit.
pub fn rest_size(mode:StartSize,viewport:(f32,f32),pins:usize,recent:usize,pending:bool)->(f32,f32){
    let room=(viewport.0-24.0,viewport.1-24.0);
    let width=NORMAL_WIDTH.min(room.0);
    let legacy=(width,height(StartSize::Normal,width,pins,recent,pending,5).min(room.1));
    let (width,rows)=match mode {
        StartSize::Normal=>return legacy,
        // Four spare logical pixels keep column counts stable across rounded
        // physical widths at fractional/custom scaling (5 and 10 tiles).
        StartSize::Small=>(420.0,2),
        StartSize::Large=>(800.0,7),
    };
    let h=height(mode,width,pins,recent,pending,rows);
    if ![room.0,room.1,h].into_iter().all(|v|v.is_finite()&&v>0.0)||width>room.0||h>room.1{legacy}else{(width,h)}
}

/// The pure upright geometry also supports a future admitted side dock.
/// Its runtime caller must supply the *effective* side and measured depth,
/// not a requested orientation that failed admission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockSide { Top, Bottom, Left, Right }
fn valid(v:f32)->bool{v.is_finite()&&v>0.0}
/// None means use the exact legacy placement. A button or pill must be an
/// actual live local anchor; absent/hidden or off-screen anchors are not guessed.
pub fn placement(mode:StartAt,view:(f32,f32),size:(f32,f32),side:DockSide,band:f32,anchor:Option<Rect>)->Option<Rect>{
    if mode==StartAt::Legacy||![view.0,view.1,size.0,size.1,band].into_iter().all(valid){return None;}
    let (w,h) = view;
    let (left,top,right,bottom)=match side {
        DockSide::Top=>(MARGIN,band+10.0,w-MARGIN,h-MARGIN),
        DockSide::Bottom=>(MARGIN,MARGIN,w-MARGIN,h-band-10.0),
        DockSide::Left=>(band+10.0,MARGIN,w-MARGIN,h-MARGIN),
        DockSide::Right=>(MARGIN,MARGIN,w-band-10.0,h-MARGIN),
    };
    if ![left,top,right,bottom].into_iter().all(f32::is_finite)||right-left<size.0||bottom-top<size.1{return None;}
    let (x,y)=match mode {
        StartAt::Middle=>((w-size.0)/2.0,(h-size.1)/2.0-12.0),
        StartAt::Pill|StartAt::Button=>{
            let a=anchor?;
            if ![a.x,a.y,a.w,a.h].into_iter().all(f32::is_finite)||!valid(a.w)||!valid(a.h)||a.x<0.0||a.y<0.0||a.right()>w||a.bottom()>h{return None;}
            // Refuse a stale rectangle elsewhere on the desktop, even if it
            // is numerically on the same display. Only an edge-owned anchor
            // can locate the corresponding near-bar popup.
            let touches_band=match side{DockSide::Top=>a.y<band,DockSide::Bottom=>a.bottom()>h-band,
                DockSide::Left=>a.x<band,DockSide::Right=>a.right()>w-band};
            if !touches_band{return None;}
            match side {
                DockSide::Top=>(a.cx()-size.0/2.0,top),DockSide::Bottom=>(a.cx()-size.0/2.0,bottom-size.1),
                DockSide::Left=>(left,a.cy()-size.1/2.0),DockSide::Right=>(right-size.0,a.cy()-size.1/2.0),
            }
        }
        StartAt::Legacy=>return None,
    };
    Some(rect(x.round().clamp(left,(right-size.0).max(left)),y.round().clamp(top,(bottom-size.1).max(top)),size.0,size.1))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn legacy(view:(f32,f32),pin_count:usize,recent_count:usize,pending:bool)->(f32,f32){
        let pending=if pending{22.0}else{0.0};
        let width=692.0_f32.min(view.0-24.0);
        let inner=(width-2.0*18.0).max(1.0);
        let pins=pin_count.div_ceil(((inner/76.0).floor() as usize).clamp(1,8)).clamp(1,5) as f32;
        let recent_rows=recent_count.div_ceil(if inner<400.0{1}else{2}) as f32;
        let list=30.0+pins*84.0+if recent_rows>0.0{34.0+recent_rows*48.0}else{0.0};
        (width,(18.0+48.0+12.0+list+10.0+40.0+18.0+pending).min(view.1-24.0))
    }
    #[test]
    fn legacy_and_failed_new_shapes_are_exact_old_dimensions(){
        for (w,h) in [(3440.0,1440.0),(1920.0,1080.0),(1440.0,900.0),(960.0,570.0),(440.0,460.0),(320.0,330.0)] {
            for k in [0.8,1.0,1.25,1.5,1.75,2.0] {for pins in [0,1,16,30,85] {for recent in [0,1,3,6] {for pending in [false,true] {
                let view=(w/k,h/k-54.0);let old=legacy(view,pins,recent,pending);
                assert_eq!(rest_size(StartSize::Normal,view,pins,recent,pending),old);
                for mode in [StartSize::Small,StartSize::Large] {
                    let got=rest_size(mode,view,pins,recent,pending);
                    if got==old{continue;}
                    assert!(got.0<=view.0-24.0&&got.1<=view.1-24.0);
                    assert_eq!(got.0,if mode==StartSize::Small{420.0}else{800.0});
                }
            }}}}
        }
    }
    #[test]
    fn new_shapes_use_actual_width_and_leave_every_row_in_existing_scroll_model(){
        let view=(1600.,1200.);
        let small=rest_size(StartSize::Small,view,60,6,true);let large=rest_size(StartSize::Large,view,60,6,true);
        assert_eq!((small.0,large.0),(420.,800.));assert!(large.1>small.1);
        assert_eq!(pin_columns(StartSize::Small,small.0-2.*PAD),5);
        assert_eq!(pin_columns(StartSize::Large,large.0-2.*PAD),10);
        let fallback=rest_size(StartSize::Large,(660.,500.),60,6,true);
        assert_eq!(fallback,legacy((660.,500.),60,6,true));
        assert_eq!(pin_columns(StartSize::Large,fallback.0-2.*PAD),pin_columns(StartSize::Normal,fallback.0-2.*PAD));
        // Body count is authoritative, irrespective of how much is initially shown.
        for (mode,size) in [(StartSize::Small,small),(StartSize::Large,large)]{
            let cols=pin_columns(mode,size.0-2.*PAD);
            let body_rows:Vec<_>=(0..60).collect::<Vec<_>>().chunks(cols).map(|row|row.to_vec()).collect();
            assert_eq!(body_rows.into_iter().flatten().collect::<Vec<_>>(),(0..60).collect::<Vec<_>>());
        }
    }
    #[test]
    fn only_a_feasible_exact_local_anchor_or_middle_gets_new_placement(){
        for side in [DockSide::Bottom,DockSide::Top,DockSide::Left,DockSide::Right]{
            let view=(1200.,900.);let band=if matches!(side,DockSide::Left|DockSide::Right){240.}else{52.};
            let a=match side{DockSide::Bottom=>rect(60.,853.,36.,32.),DockSide::Top=>rect(60.,8.,36.,32.),
                DockSide::Left=>rect(8.,60.,36.,32.),DockSide::Right=>rect(1155.,60.,36.,32.)};
            for mode in [StartAt::Pill,StartAt::Button,StartAt::Middle]{
                let r=placement(mode,view,(600.,500.),side,band,Some(a)).unwrap();
                assert!(r.x>=MARGIN&&r.y>=MARGIN&&r.right()<=view.0-MARGIN&&r.bottom()<=view.1-MARGIN);
                match side{DockSide::Top=>assert!(r.y>=band+10.),DockSide::Bottom=>assert!(r.bottom()<=view.1-band-10.),
                    DockSide::Left=>assert!(r.x>=band+10.),DockSide::Right=>assert!(r.right()<=view.0-band-10.)}
                assert!(placement(mode,view,(1200.,900.),side,band,Some(a)).is_none());
            }
            assert!(placement(StartAt::Button,view,(500.,400.),side,band,None).is_none());
            assert!(placement(StartAt::Pill,view,(500.,400.),side,band,Some(rect(-1.,500.,36.,32.))).is_none());
            assert!(placement(StartAt::Pill,view,(500.,400.),side,band,Some(rect(500.,500.,36.,32.))).is_none());
            assert!(placement(StartAt::Legacy,view,(500.,400.),side,band,Some(a)).is_none());
        }
    }
}
