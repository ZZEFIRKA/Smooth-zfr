//! One geometry model for the Spotify popover's paint and wheel hit regions.
//! Keep the familiar wide footer; on narrow displays give volume/progress
//! their own usable rows instead of allocating a percentage of zero space.
use crate::Rect;
#[cfg(test)]
use crate::rect;

const WIDE_W: f32 = 728.0;
const WIDE_H: f32 = 460.0;
const ROW: f32 = 39.0;
const MIN_ROW: f32 = 22.0;

fn compact(w: f32) -> bool { w < 580.0 }
fn usual_min(w: f32) -> f32 {
    // Padding, header, gaps, footer, queue controls, and one full track.
    24.0 + 34.0 + 16.0 + (if compact(w) { 92.0 } else { 66.0 }) + 72.0 + ROW
}

/// The input height has already excluded the taskbar strip. Use the old
/// preferred size unless its extra reservation leaves a track unreachable.
pub fn size(available_w: f32, available_h: f32) -> (f32,f32) {
    let w=WIDE_W.min((available_w-24.0).max(1.0));
    // At the most constrained size use the overlay's actual 16-DIP
    // safe margin rather than spending another 8 DIP on blank reservation.
    let reserve=if available_h-24.0<188.0{16.0}else{24.0};
    let h=WIDE_H.min(available_h-84.0).max(usual_min(w)).min((available_h-reserve).max(1.0));
    (w,h)
}

#[derive(Clone, Copy, Debug)]
pub struct Column {
    pub area: Rect,
    pub head: Rect,
    pub tabs: [Rect;2],
    pub status: Rect,
    pub rows: Rect,
    pub row_height: f32,
}
impl Column {
    pub fn capacity(&self) -> usize {
        if self.row_height>=MIN_ROW {(self.rows.h/self.row_height).floor() as usize} else {0}
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Player {
    pub header: Rect,
    pub content_w: f32,
    pub columns: [Column;3],
    pub footer: Footer,
}
#[derive(Clone, Copy, Debug)]
pub struct Footer {
    pub track: Rect,
    pub keys: Rect,
    pub progress: Rect,
    pub volume: Rect,
    pub compact: bool,
}
#[derive(Clone, Copy, Debug)]
pub struct Volume {
    pub icon: Rect,
    pub name: Rect,
    pub percent: Rect,
    pub slider: Rect,
}

impl Player {
    pub fn new(panel: Rect) -> Self {
        let narrow=compact(panel.w);
        let short=panel.h+0.01<usual_min(panel.w);
        let ultra=panel.h<188.0;
        let pad=if ultra{4.0}else if short{8.0}else{12.0};
        let gap=if ultra{2.0}else if short{4.0}else{8.0};
        let mut body=panel.inset(pad,pad);
        let header=body.cut_top(if ultra{26.0}else if short{30.0}else{34.0});
        let foot=body.cut_bottom(if ultra{60.0}else{match (narrow,short) {(true,false)=>92.0,(false,true)=>60.0,_=>66.0}});
        body.cut_bottom(gap);body.cut_top(gap);
        let content_w=body.w;
        let mut mid=body;
        let left=mid.cut_left((body.w*0.27-5.0).max(0.0));
        let right=mid.cut_right((body.w*0.32-5.0).max(0.0));
        mid=mid.inset(2.0,0.0);
        let columns=[Self::column(left,false,short,ultra),Self::column(mid,false,short,ultra),Self::column(right,true,short,ultra)];
        let footer=Footer::new(foot,narrow,short,ultra);
        Self {header,content_w,columns,footer}
    }
    fn column(area:Rect,queue:bool,short:bool,ultra:bool)->Column {
        let mut rows=area.inset(6.0,0.0);
        let head=rows.cut_top(if ultra{22.0}else if short{28.0}else{38.0}).inset(6.0,0.0);
        let (tabs,status)=if queue{
            let mut tab=head;
            // On a narrow tall player, stack full-width queue/history
            // targets. Short players use two bounded side-by-side targets.
            let tabs=if tab.w<141.0 && !short {
                let first=tab.cut_top(tab.h/2.0);[first,tab]
            }else{
                let first=tab.cut_left(if tab.w>=173.0 {58.0} else {tab.w*0.40});
                [first,tab.cut_left(115.0)]
            };
            (tabs,rows.cut_top(if ultra{12.0}else if short{18.0}else{34.0}).inset(6.0,0.0))
        }else{([Rect::default();2],Rect::default())};
        let row_height=rows.h.min(if short {32.0} else {ROW});
        Column{area,head,tabs,status,rows,row_height}
    }
    /// Wheel over a list, not a transport/volume/search target or the gap.
    pub fn column_at(&self,x:f32,y:f32)->Option<usize> {
        self.columns.iter().position(|c| c.capacity()>0 && c.area.contains(x,y))
    }
}

impl Footer {
    fn new(mut foot:Rect,compact:bool,short:bool,ultra:bool)->Self {
        if !compact {
            let w=foot.w;
            let track=foot.cut_left(w*0.30);
            let volume=foot.cut_right(w*0.23);
            let key_row=foot.cut_top(if short{32.0}else{40.0});
            let keys=key_row.center(key_row.w.min(195.0),key_row.h);
            return Self{track,keys,progress:foot,volume,compact};
        }
        let mut top=foot.cut_top(if ultra{30.0}else if short{32.0}else{36.0});
        // Five controls stay distinct instead of protruding into like/volume.
        let keys=top.cut_right((top.w*0.54).min(195.0));
        let track=top;
        let (progress,volume)=if short{
            // Conserve height on a landscape monitor with high DPI.
            let width=foot.w;
            let volume=foot.cut_right(width*0.52);
            (foot,volume)
        }else{
            let volume=foot.cut_bottom(38.0);
            (foot,volume)
        };
        Self{track,keys,progress,volume,compact}
    }

    pub fn track_parts(&self)->(Rect,Rect,Rect) {
        let mut track=self.track;
        let art_size:f32=if self.compact {30.0}else{46.0};
        let art_cell=track.cut_left(if self.compact{36.0}else{54.0});
        let art=art_cell.center(art_size.min(art_cell.w),art_size.min(art_cell.h));
        let like_cell=track.cut_right(if self.compact{30.0}else{34.0});
        let like=like_cell.center(34.0f32.min(like_cell.w),36.0f32.min(like_cell.h));
        let title=track.center(track.w,38.0f32.min(track.h));
        (art,title,like)
    }
    pub fn key_cells(&self)->[Rect;5] {
        let mut keys=self.keys;let w=keys.w/5.0;
        std::array::from_fn(|_|keys.cut_left(w))
    }
    pub fn progress_parts(&self)->(Rect,Rect,Rect) {
        let mut bar=self.progress;
        // Same wide time labels; reserve a positive seek track in dense mode.
        let time=41.0f32.min(bar.w*0.25);
        let now=bar.cut_left(time);let end=bar.cut_right(time);
        (now,bar,end)
    }
    pub fn volume_parts(&self,windows:bool)->Volume {
        let mut bar=self.volume;
        bar.cut_left(if self.compact{4.0}else{14.0});
        if windows{
            let icon=bar.cut_left(28.0);
            let dense=bar.h<=32.0;
            let mut name=bar.cut_top(if dense{16.0}else{18.0});
            let percent=name.cut_right(34.0);
            let slider=bar.inset(5.0,if dense{1.0}else if self.compact{2.0}else{3.0});
            Volume{icon,name,percent,slider}
        }else{
            let cell=bar.cut_left(32.0);
            let icon=cell.center(30.0f32.min(cell.w),30.0f32.min(cell.h));
            let percent=bar.cut_right(35.0);
            // The old 23-DIP vertical inset is only appropriate to a 66-DIP
            // high footer. A compact row keeps a full mouse-sized slider.
            let dy=if self.compact{((bar.h-24.0)/2.0).max(0.0)}else{23.0};
            let slider=bar.inset(if self.compact{5.0}else{7.0},dy);
            Volume{icon,name:Rect::default(),percent,slider}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn within(r:Rect,b:Rect)->bool{
        r.x>=b.x-0.01&&r.y>=b.y-0.01&&r.right()<=b.right()+0.01&&r.bottom()<=b.bottom()+0.01
    }
    fn separate(a:Rect,b:Rect)->bool{
        a.right()<=b.x+0.01||b.right()<=a.x+0.01||a.bottom()<=b.y+0.01||b.bottom()<=a.y+0.01
    }
    #[test]
    fn legacy_portrait_volume_has_no_hit_and_compact_controls_are_reachable(){
        for (px_w,px_h,dpi,scale) in [(1080.0,1920.0,2.0,1.25),(768.0,1366.0,2.0,1.0),(900.0,1440.0,2.0,1.0)] {
            let(w,h)=size(px_w/(dpi*scale),px_h/(dpi*scale)-56.0);
            let inner=w-24.0;
            let mut legacy=rect(0.0,0.0,inner*0.23,66.0);
            legacy.cut_left(14.0);legacy.cut_left(32.0);legacy.cut_right(35.0);
            assert_eq!(legacy.inset(7.0,23.0).w,0.0);
            assert!(inner*0.47<195.0);
            let panel=rect(0.0,0.0,w,h);let p=Player::new(panel);
            assert!(p.footer.compact);
            assert_footer(panel,p);
        }
    }
    fn assert_footer(panel:Rect,p:Player){
        let footer=p.footer;
        let (art,title,like)=footer.track_parts();
        let keys=footer.key_cells();
        let (now,seek,end)=footer.progress_parts();
        let controls=[art,title,like,keys[0],keys[1],keys[2],keys[3],keys[4],now,seek,end];
        for r in controls{assert!(r.w>0.0&&r.h>0.0&&within(r,panel),"{r:?} {panel:?}");}
        for (i,a) in controls.iter().enumerate(){for b in controls.iter().skip(i+1){assert!(separate(*a,*b),"{a:?} {b:?}");}}
        for windows in [false,true]{
            let v=footer.volume_parts(windows);
            assert!(v.slider.w>=30.0&&v.slider.h>=12.0,"{v:?} {panel:?} {windows}");
            for r in [v.icon,v.percent,v.slider] {
                assert!(within(r,panel)&&r.w>0.0&&r.h>0.0);
                for a in controls{assert!(separate(a,r),"{a:?} {r:?}");}
            }
            assert!(separate(v.icon,v.slider)&&separate(v.percent,v.slider));
            if windows{assert!(v.name.w>0.0&&v.name.h>0.0&&separate(v.name,v.slider));}
        }
    }
    #[test]
    fn fractional_dpi_and_short_landscape_keep_queue_and_footer_reachable(){
        for (pw,ph,dpi,scale,strip) in [(1920.,1080.,1.25,1.,56.),(1366.,768.,1.5,1.,56.),(1366.,768.,2.,1.,56.),
            (1280.,720.,2.,1.,56.),(1366.,768.,1.75,1.25,56.),(1366.,768.,2.,1.4,56.),
            (1280.,720.,2.,1.4,56.),(1280.,720.,2.,1.4,87.),(1080.,1920.,2.,1.25,56.)] {
            let(w,h)=size(pw/(dpi*scale),ph/(dpi*scale)-strip);
            let panel=rect(0.,0.,w,h);let p=Player::new(panel);
            assert_footer(panel,p);
            let queue=p.columns[2];
            assert!(queue.capacity()>=1,"{panel:?} {queue:?}");
            assert!(queue.row_height*queue.capacity() as f32<=queue.rows.h+0.01);
            assert!(queue.tabs.iter().all(|r|r.w>0.0&&r.h>0.0&&within(*r,queue.head)));
            assert!(separate(queue.tabs[0],queue.tabs[1]));
            assert!(separate(queue.head,queue.status)&&separate(queue.status,queue.rows));
            for (i,col) in p.columns.into_iter().enumerate(){
                assert!(within(col.area,panel));
                assert_eq!(p.column_at(col.rows.cx(),col.rows.cy()),Some(i));
            }
            assert_eq!(p.column_at(p.footer.volume.cx(),p.footer.volume.cy()),None);
        }
    }
    #[test]
    fn wide_layout_retains_original_positions_and_capacity(){
        let(w,h)=size(1200.0,800.0);assert_eq!((w,h),(728.0,460.0));
        let panel=rect(0.0,0.0,w,h);let p=Player::new(panel);
        assert_eq!(p.header,rect(12.0,12.0,704.0,34.0));
        let mut bottom=rect(12.0,382.0,704.0,66.0);
        assert_eq!(p.footer.track,bottom.cut_left(704.0*0.30));
        assert_eq!(p.footer.volume,bottom.cut_right(704.0*0.23));
        assert_eq!(p.footer.keys,bottom.cut_top(40.0).center(195.0,40.0));
        assert_eq!(p.footer.progress,bottom);
        assert_eq!([p.columns[0].capacity(),p.columns[1].capacity(),p.columns[2].capacity()],[7,7,6]);
        assert_footer(panel,p);
    }
}
