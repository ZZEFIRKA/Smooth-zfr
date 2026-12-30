//! One explicit, open-only Apps-strip shortcut. A composed button alone is
//! not authority to launch a shell item: the same complete native row must
//! still be visible and topmost when the call is about to be made.
use crate::{acts::At, app::App, overlay::Slot, state::{Act,What}, views::bar::SLOT, win};
use smooth_core::{config::Island,hibernate::full_row,Rect};
use smooth_platform::{apps,elevated_input,util};
use windows::Win32::Foundation::POINT;

fn bounds(r:Rect)->[f32;4]{[r.x,r.y,r.w,r.h]}

/// Start with the actual base layout, including overflow and real spacing.
/// Only extend the Apps rectangle into a whole unused trailing slot, never
/// alter a position, hide another island or feed back into app admission.
pub(crate) fn append_space(places:&mut [(Island,Rect)],w:f32,h:f32,vertical:bool,gap:f32){
    let screen=[0.,0.,w,h];
    if !gap.is_finite()||gap<0.||places.iter().any(|(_,r)|!full_row(screen,bounds(*r))){return;}
    let mut apps=places.iter().enumerate().filter(|(_,p)|p.0==Island::Apps);
    let Some((index,&(_,old)))=apps.next() else{return;};
    if apps.next().is_some(){return;}
    let mut next=old;
    if vertical{next.h+=SLOT;}else{next.w+=SLOT;}
    let end=|r:Rect|if vertical{r.bottom()}else{r.right()};
    let start=|r:Rect|if vertical{r.y}else{r.x};
    let limit=if vertical{h}else{w};
    if !full_row(screen,bounds(next))||end(next)>limit-crate::layout::MARGIN{return;}
    // Conservatively respect spacing to all existing members on the bar's
    // long axis, even if an atypical row has differing cross-axis dimensions.
    if places.iter().enumerate().any(|(i,(_,r))|i!=index&&
        start(*r)<end(next)+gap&&end(*r)>start(old)-gap){return;}
    places[index].1=next;
}

fn topmost_row(screen:[f32;4],r:Rect,scale:f32,mut exact:impl FnMut(f32,f32)->bool)->bool{
    if !full_row(screen,bounds(r))||!scale.is_finite()||scale<=0.{return false;}
    // One physical pixel inside the positive row; sample all four corners
    // and center rather than accepting a partially exposed strip.
    let inset=(1./scale).min(r.w/4.).min(r.h/4.);
    [(r.cx(),r.cy()),(r.x+inset,r.y+inset),(r.right()-inset,r.y+inset),
        (r.x+inset,r.bottom()-inset),(r.right()-inset,r.bottom()-inset)]
        .into_iter().all(|(x,y)|exact(x,y))
}

impl App{
    fn recycle_bin_source(&self,at:At)->bool{
        let slot=Slot::Bar(Island::Apps);
        if !self.st.cfg.bar.recycle_bin||at.slot!=slot||!self.local_anchor_inputs_current()
            ||self.shown.menu.is_some()||self.shown.held.is_some(){return false;}
        let Some(screen)=self.screen(at.monitor)else{return false;};
        let queued=||win::hibernate_invalidation_pending(screen.input,screen.show,|_,_|true);
        let visible=||screen.input!=screen.show&&crate::hibernate::native_visible(screen.input)
            &&crate::hibernate::native_visible(screen.show);
        if queued()||screen.touch_workspace_blocked()||!screen.local_anchor_surface_current(&self.st,Island::Apps)
            ||!visible(){return false;}
        let Some(surface)=screen.surface(slot).filter(|s|s.what==What::Island(Island::Apps))else{return false;};
        let mut rows=surface.page.order().into_iter().filter_map(|place|{
            let (spot,row)=screen.spot(slot,place)?;
            matches!(&spot.act,Act::OpenRecycleBin).then_some((place,row))
        });
        let Some((place,row))=rows.next()else{return false;};
        if rows.next().is_some()||row!=at.from||!surface.page.whole_row_visible(place,surface.rect){return false;}
        let topmost=topmost_row([0.,0.,screen.ctx.w,screen.ctx.h],row,screen.scale,|x,y|{
            let pixel=POINT{x:screen.m.x.saturating_add((x*screen.scale).round() as i32),
                y:screen.m.y.saturating_add((y*screen.scale).round() as i32)};
            screen.hit(&self.st,x,y)==Some((slot,Some(place)))
                &&util::monitor_at(pixel.x,pixel.y)==screen.m.id&&win::pointer_over(screen.input,pixel)
        });
        topmost&&visible()&&!queued()&&self.local_anchor_inputs_current()
    }

    pub(crate) fn open_recycle_bin(&self,at:At){
        let current=||self.recycle_bin_source(at);
        if current()&&elevated_input::medium_process(){let _=apps::open_recycle_bin(current);}
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use smooth_core::rect;

    #[test]
    fn recycle_bin_uses_only_spare_trailing_room_without_displacing_a_widget(){
        for vertical in [false,true]{
            let make=|along,cross,len,depth|if vertical{rect(cross,along,depth,len)}else{rect(along,cross,len,depth)};
            let initial=[(Island::Apps,make(10.,10.,100.,46.)),(Island::Pill,make(165.,10.,90.,46.))];
            let mut shown=initial;
            append_space(&mut shown,300.,300.,vertical,8.);
            assert_eq!(shown,[(Island::Apps,make(10.,10.,142.,46.)),initial[1]]);
            let crowded=[initial[0],(Island::Pill,make(158.,10.,90.,46.))];
            let mut unchanged=crowded;
            append_space(&mut unchanged,300.,300.,vertical,8.);
            assert_eq!(unchanged,crowded);
            let mut absent=[initial[1]];
            append_space(&mut absent,300.,300.,vertical,8.);
            assert_eq!(absent,[initial[1]]);
            let mut boundary=[initial[0]];
            append_space(&mut boundary,150.,150.,vertical,8.);
            assert_eq!(boundary,[initial[0]]);
        }
    }

    #[test]
    #[ignore="Windows synthetic offscreen taskbar drawing; no native Shell execution"]
    fn recycle_bin_offscreen_keeps_exact_existing_hits()->windows::core::Result<()>{
        if crate::isolated_graphics_test(concat!(module_path!(),"::recycle_bin_offscreen_keeps_exact_existing_hits")){return Ok(());}
        use crate::{layout, state::State, ui::{Ctx,Role,Ui}, views::bar};
        use smooth_core::{config::{Lang,Mount},tasks::Task};
        use smooth_platform::util::SystemLook;
        use windows::Win32::System::WinRT::*;
        unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
        let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>()as u32,
            threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
        let gfx=smooth_compose::Gfx::new()?;
        let mut st=State::new(Default::default(),SystemLook{dark:true,transparency:true,animations:false,h24:true,language:Lang::En});
        st.cfg.bar.order=vec![Island::Apps];
        st.tasks=vec![Task{id:"fixture-app".into(),windows:vec![],pinned:true}];
        for (mount,compact) in [(Mount::Shared,false),(Mount::Left,true)]{
            st.cfg.bar.mount=mount;st.cfg.look.compact=compact;
            let mut ctx=Ctx{monitor:1,apps:0,w:1920.,h:1080.};
            if let Some(plan)=layout::next_side_layout(&st,&gfx.shared,ctx){st.side_layouts.insert(ctx.monitor,plan);}
            assert_eq!(layout::vertical(&st,ctx),mount==Mount::Left);
            let places=layout::islands(&st,&gfx.shared,&mut ctx,None);
            let area=places.iter().find(|p|p.0==Island::Apps).unwrap().1;
            let mut room=places;
            append_space(&mut room,ctx.w,ctx.h,mount==Mount::Left,8.);
            let expanded=room.iter().find(|p|p.0==Island::Apps).unwrap().1;
            assert_ne!(area,expanded);
            for scale in [1.0f32,1.25,2.0]{
                let mut baseline=Vec::new();
                for (enabled,rect,visible) in [(false,area,false),(true,area,false),(true,expanded,true),(false,expanded,false)]{
                    st.cfg.bar.recycle_bin=enabled;
                    gfx.offscreen((rect.w*scale).ceil()as u32,(rect.h*scale).ceil()as u32,scale,|p|{
                        let mut ui=Ui::new(p,&st,ctx);bar::draw(&mut ui,Island::Apps);
                        let mut existing=Vec::new();let mut opens=Vec::new();
                        for spot in &ui.out.spots{
                            if matches!(&spot.act,Act::OpenRecycleBin){opens.push(spot);}
                            else{existing.push((spot.label.clone(),spot.r));}
                        }
                        assert_eq!(opens.len(),usize::from(visible));
                        if let Some(spot)=opens.first(){assert!(spot.drag.is_none()&&spot.take.is_none()&&matches!(&spot.alt,Act::None));
                            assert_eq!(spot.navigation_role(&st),Role::Button);}
                        if baseline.is_empty(){baseline=existing;}else{assert_eq!(baseline,existing);}
                    })?;
                }
                assert_eq!(baseline.len(),2,"exact pre-existing Start and app hits");
            }
        }
        Ok(())
    }

    #[test]
    fn recycle_bin_rejects_clipped_covered_and_wrong_slot_rows(){
        let row=rect(10.,20.,36.,32.);
        let area=[0.,0.,100.,100.];
        for scale in [1.,1.25,2.]{
            let mut samples=Vec::new();
            assert!(topmost_row(area,row,scale,|x,y|{samples.push((x,y));true}));
            assert_eq!(samples.len(),5);
            for missed in &samples{assert!(!topmost_row(area,row,scale,|x,y|(x,y)!=*missed));}
            assert!(!topmost_row([0.,0.,45.,100.],row,scale,|_,_|true));
        }
        assert!(!topmost_row(area,row,f32::NAN,|_,_|true));
    }
}
