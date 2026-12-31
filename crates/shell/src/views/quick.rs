//! Quick settings: what the status island grows into.
use super::bar::{battery_glyph, net_glyph, percent, volume_glyph};
use super::device_battery::{self, Row as BatteryRow};
use crate::state::*;
use crate::ui::*;
use smooth_core::i18n::tr;
use smooth_core::{rect, Rect};
use smooth_platform::audio::EndpointKind;
use smooth_platform::power::Mode;
use std::rc::Rc;

const W: f32 = 384.0;
const PAD: f32 = 16.0;
const TRAY_COLS: usize = 8;

pub fn tray(st: &State) -> Vec<usize> {
    let mut v: Vec<_> = st.tray.iter().enumerate().filter(|(_, i)| (!i.hidden || st.cfg.bar.show_hidden_tray) && !i.of_windows()).map(|(i, _)| i).collect();
    if !st.cfg.bar.tray_order.is_empty() {
        v.sort_by_cached_key(|i| {
            st.tray_keys.get(*i).map_or(usize::MAX, |key| st.tray_keys.order_index(&st.cfg.bar, key))
        });
    }
    v
}
fn device(tip:&str)->Option<(bool,u8)> {
    let (before,_)=tip.rsplit_once('%')?;
    let level=before.trim_end().rsplit(|c:char|!c.is_ascii_digit()).next()?.parse::<u8>().ok()?;
    if level>100 {return None;}
    let model=before.to_lowercase();
    let mouse=["mouse","мыш","mysz","g pro x","g703","g502","viper","deathadder"].iter().any(|s|model.contains(s));
    Some((mouse,level))
}

pub fn wireless_headset(st:&State)->Option<(usize,u8)> {
    if !st.cfg.bar.wireless_icons {return None;}
    st.tray_paths.iter().enumerate().find_map(|(n,path)|{
        if !path.to_ascii_lowercase().ends_with(r"\wirelessbattery.exe"){return None;}
        let key=st.tray_keys.get(n)?;
        if st.tray_keys.group_of(&st.cfg.bar,key).is_some(){return None;}
        let tip=&st.tray.get(n)?.tip;
        let (mouse,level)=device(tip)?;
        let name=tip.to_lowercase();
        (!mouse && ["headphone","headset","науш","гарнитур","buds","airpods","wh-","wf-","arctis","cloud","barracuda","blackshark","słuchaw"].iter().any(|k|name.contains(k))).then_some((n,level))
    })
}

pub fn tray_art(ui:&Ui,n:usize,q:Rect) {
    let st=ui.st;
    let t=&st.tray[n];
    let path=st.tray_paths.get(n).map(String::as_str).unwrap_or("");
    let wireless=std::path::Path::new(path).file_name().is_some_and(|f|f.eq_ignore_ascii_case("WirelessBattery.exe"));
    if wireless && st.cfg.bar.wireless_icons {
        if let Some((mouse,level))=device(&t.tip) {
            let (x,y)=(q.cx(),q.cy()-2.);
            if mouse {
                ui.p.stroke(rect(x-6.,y-9.,12.,18.),6.,1.6,ui.c.text);
                ui.p.fill(rect(x-1.,y-6.,2.,5.),1.,ui.c.text);
            } else {
                ui.p.icon(g::HEADPHONES,rect(x-11.,y-11.,22.,22.),18.,ui.c.text);
            }
            let color=match level {0..=15=>ui.c.bad,16..=30=>ui.c.warn,_=>ui.c.good};
            ui.p.fill(rect(x-10.,y+12.,20.,2.5),1.25,ui.c.track);
            ui.p.fill(rect(x-10.,y+12.,level as f32/5.,2.5),1.25,color);
            return;
        }
    }
    let r=q.center(23.,23.);
    if !path.is_empty() && (t.image.is_none() || (st.cfg.bar.sharp_tray && !wireless && t.image.as_ref().is_some_and(|p|p.w<24))) {
        if let Some(b)=st.icon(path) {ui.p.image_fit(&b,r,1.);return;}
    }
    if t.image.is_none(){ui.p.icon(g::APPS,r,17.,ui.c.dim);}
    else {ui.picture(&IconRef::File(format!("tray:{n}")),r);}
}

#[cfg(test)]
mod device_tests {
    #[test]
    fn battery_tips_use_percentage_after_model_numbers(){
        assert_eq!(super::device("Headset 720\n80%"),Some((false,80)));
        assert_eq!(super::device("Wireless Gaming Mouse\n12%"),Some((true,12)));
        assert_eq!(super::device("Unknown"),None);
    }
}
fn brightness(st: &State, ctx: Ctx) -> Option<&smooth_platform::power::Screen> {
    smooth_platform::power::screen_for_monitor(&st.screens,ctx.monitor)
}

const GROUP_BRIGHTNESS_HEIGHT:f32=86.0;
fn group_brightness_names(target:&crate::brightness_group::Target)->Option<String>{
    // Use the already observed GDI display labels, not a new monitor query.
    // Refuse to hide any affected member behind an ambiguous/truncated list.
    let names=target.names()?.into_iter().map(|name|{
        let short=name.strip_prefix(r"\\.\").unwrap_or(name);
        (!short.is_empty()&&short.len()<=16&&short.chars().all(|c|c.is_ascii_alphanumeric()||c=='-'||c=='_')).then_some(short)
    }).collect::<Option<Vec<_>>>()?.join(" · ");
    (names.chars().count()<=44).then_some(names)
}
fn main_height(st:&State,ctx:Ctx)->f32{
    let sliders=(!st.cfg.bar.split_controls) as u8 as f32+brightness(st,ctx).is_some() as u8 as f32;
    PAD*2.0+62.0+12.0+sliders*48.0+2.0*66.0+8.0+12.0+36.0
}
fn group_brightness_height(st:&State,ctx:Ctx,pane:Option<Rect>)->f32{
    // Measurement may already have reserved a smaller actual viewport (e.g.
    // floating panel bounds or a docked touch keyboard). Drawing must not
    // infer the omitted extra row back from the larger raw monitor context.
    let (w,h)=pane.map_or((ctx.w-24.0,ctx.h-24.0),|r|(r.w.min(ctx.w-24.0),r.h.min(ctx.h-24.0)));
    if !st.cfg.general.group_brightness||!w.is_finite()||!h.is_finite()||w<W-0.1{return 0.0;}
    let extra=if st.group_brightness_target(ctx.monitor).is_some_and(|t|group_brightness_names(&t).is_some()){GROUP_BRIGHTNESS_HEIGHT}
        else if st.brightness_group.feedback().is_some(){24.0}else{0.0};
    if main_height(st,ctx)+extra<=h+0.1{extra}else{0.0}
}
pub fn size(st: &State, ctx: Ctx, q: Quick) -> (f32, f32) {
    let h = match q {
        Quick::Main => main_height(st,ctx)+group_brightness_height(st,ctx,None),
        Quick::Tray => PAD * 2.0 + 28.0 + tray(st).len().div_ceil(TRAY_COLS).max(1) as f32 * 42.0,
        Quick::Wifi | Quick::Bluetooth => 440.0,
        Quick::Sound => (PAD*2.+136.+sound_rows(st)).min(620.),
        Quick::Power => PAD * 2.0 + 48.0 + if st.battery.is_some() { 76.0 } else { 0.0 } + if st.power_choices_ready && st.mode.is_some() { 28.0 + 40.0 + 12.0 } else { 0.0 } + 28.0 + if st.power_choices_ready { st.plans.len() as f32 * 42.0 } else {0.0} + 44.0,
    };
    (W, h.min(ctx.h - 24.0))
}

pub fn draw(ui: &mut Ui, q: Quick) {
    let a = ui.p.area().inset(PAD, PAD);
    match q {
        Quick::Tray => draw_tray(ui, a),
        Quick::Main => main(ui, a),
        Quick::Wifi => wifi(ui, a),
        Quick::Bluetooth => bluetooth(ui, a),
        Quick::Sound => {
            let mut a = a;
            head(ui, &mut a, tr("Sound"), None);
            let st = ui.st;
            let mut foot = a.cut_bottom(88.);
            for (label, glyph, muted, value, act, slide) in
                [(tr("Microphone"), g::MIC, st.sound.mic_muted, st.sound.mic, Act::MuteMic, Slide::Mic), (tr("Volume"), volume_glyph(st), st.sound.muted, st.sound.volume, Act::Mute, Slide::Volume)]
            {
                let mut row = foot.cut_top(44.);
                let icon=row.cut_left(36.);
                ui.icon_button(icon, glyph, label, act);
                if muted && glyph==g::MIC {
                    ui.p.segment((icon.cx()-7.,icon.cy()+7.),(icon.cx()+7.,icon.cy()-7.),2.,ui.c.bad);
                }
                ui.right(&if muted { tr("Muted").into() } else { percent(value) }, row.cut_right(54.), 11.5, 500, ui.c.dim);
                let b = row.center(row.w - 12., 5.);
                ui.p.fill(b, 2.5, ui.c.track);
                ui.p.fill(rect(b.x, b.y, b.w * value, b.h), 2.5, if muted { ui.c.dim } else { ui.c.accent });
                ui.p.circle(b.x + b.w * value, b.cy(), 6., if muted { ui.c.dim } else { ui.c.accent });
                let s = ui.spot(row.center(row.w, 26.), label, 0., Act::Slide(slide));
                s.role = Role::Slider;
                s.value = value;
                s.glow = None;
            }
            ui.out.body=Some((a,sound_rows(st)));
        }
        Quick::Power => power(ui, a),
    }
}

const ENDPOINT_HEADER: f32 = 38.0;
const ENDPOINT_OPTION: f32 = 40.0;

fn visible_endpoints(st: &State, kind: EndpointKind) -> impl Iterator<Item=&smooth_platform::audio::Device> {
    st.sound.endpoints(kind).iter().filter(move |d|st.sound.endpoint(kind,&d.id).is_some())
}
fn sound_rows(st: &State) -> f32 {
    let s = &st.sound;
    let endpoints = 2.0 * ENDPOINT_HEADER + st.sound_endpoint_menu
        .map_or(0, |kind| visible_endpoints(st,kind).count()) as f32 * ENDPOINT_OPTION;
    let apps = s.sessions.len().max(1) as f32 * 56.0;
    let routing = if st.app_audio_routing() {
        let rows = s.sessions.iter().filter(|app| st.sound_session(&app.exe).is_some()).count();
        let options = st.app_output_menu.as_deref().and_then(|exe|st.sound_session(exe)).map_or(0, |app| {
            visible_endpoints(st,EndpointKind::Output).filter(|d| app.output.as_ref() != Some(&d.id)).count()
        });
        rows as f32 * 37.0 + options as f32 * 38.0 + 24.0
    } else {
        0.0
    };
    62.0 + 56.0 + endpoints + 44.0 + apps + routing
}

/// Keep both Windows defaults compact until the user expressly opens one
/// selector. The displayed value is the actual current endpoint by ID.
fn endpoint_dropdown(ui: &mut Ui, a: &mut Rect, label: &str, kind: EndpointKind) {
    let st = ui.st;
    let c = ui.c;
    let selected_id = st.sound.selected_endpoint(kind);
    let selected = st.sound.endpoint(kind,selected_id).map(|d|d.name.as_str())
        .filter(|name| !name.is_empty()).unwrap_or(tr("Unavailable device"));
    let expanded = st.sound_endpoint_menu == Some(kind);
    let available = visible_endpoints(st,kind).next().is_some();
    let incomplete = st.sound.endpoints_incomplete(kind);
    ui.text(label,a.cut_top(28.0).inset(4.0,0.0),12.5,600,c.dim);
    let row = a.cut_top(ENDPOINT_HEADER).inset(0.0,2.0);
    ui.p.fill(row,9.0,c.card);
    let mut inner = row.inset(12.0,0.0);
    ui.p.icon(if expanded { '\u{E70E}' } else { g::DOWN },inner.cut_right(20.0),11.0,c.dim);
    inner.cut_right(4.0);
    ui.text(selected,inner,13.0,500,if available&&!incomplete{c.text}else{c.dim});
    if available {
        let spot=ui.spot(row,&format!("{label}: {selected}"),9.0,st.sound_edit(SoundChoice::EndpointMenu(kind,!expanded)));
        spot.role=Role::Toggle(expanded);
        spot.tip=Some(selected.into());
    }
    if expanded {
        for d in visible_endpoints(st,kind) {
            let option=a.cut_top(ENDPOINT_OPTION).inset(8.0,1.0);
            if incomplete {
                ui.p.fill(option,12.0,c.card);
                let mut row=option.inset(14.0,0.0);
                ui.p.icon(g::LOCK,row.cut_right(20.0),11.0,c.dim);
                ui.text(&d.name,row,13.0,400,c.dim);
                let label=ui.spot(option,&d.name,0.0,Act::None);
                label.role=Role::Label;
                label.glow=None;
                label.detail=tr("Not available").into();
            }else{
                choice(ui,option,&d.name,d.id==selected_id,st.sound_edit(SoundChoice::Endpoint(kind,d.id.clone())));
            }
        }
    }
}
#[cfg(test)]
fn synthetic_mixer() -> State {
    use smooth_platform::audio::{Device,Session};
    let mut st=State::new(smooth_core::config::Config::default(),smooth_platform::util::SystemLook{
        dark:true,transparency:false,animations:false,h24:true,language:smooth_core::config::Lang::En,
    });
    let device=|id:&str|Device{id:id.into(),name:"Duplicate friendly name".into(),headphones:false};
    st.sound.devices=vec![device("out-one"),device("out-two")];
    st.sound.inputs=vec![device("mic-one"),device("mic-two")];
    st.sound.device="out-two".into();st.sound.input="mic-two".into();st.sound.routing=true;
    st.sound.sessions=vec![Session{exe:"fixture.exe".into(),volume:0.5,muted:false,playing:true,output:Some("out-two".into())}];
    st
}
#[test]
fn compact_mixer_height_depends_on_expanded_options_not_installed_devices(){
    let mut st=synthetic_mixer();
    let closed=sound_rows(&st);
    st.sound.devices.extend((0..20).map(|i|smooth_platform::audio::Device{id:format!("out-{i}"),name:"Another endpoint".into(),headphones:false}));
    assert_eq!(sound_rows(&st),closed);
    st.sound_endpoint_menu=Some(EndpointKind::Output);
    assert_eq!(sound_rows(&st),closed+22.0*ENDPOINT_OPTION);
    st.sound_endpoint_menu=None;
    st.cfg.general.show_app_audio_routing=true;
    assert_eq!(sound_rows(&st),closed+37.0+24.0);
    st.cfg.general.show_app_audio_routing=false;
    assert_eq!(sound_rows(&st),closed);
    assert_eq!(st.sound.sessions[0].output.as_deref(),Some("out-two"));
}
#[test]
#[ignore = "requires isolated Windows offscreen rendering; synthetic device readings only"]
fn quick_slider_values_are_visual_only_and_preserve_every_native_target() -> windows::core::Result<()> {
    if crate::isolated_graphics_test(concat!(module_path!(), "::quick_slider_values_are_visual_only_and_preserve_every_native_target")) { return Ok(()); }
    use smooth_core::config::Lang;
    use smooth_platform::power::{Screen, Target};
    use windows::Win32::System::WinRT::*;
    unsafe { RoInitialize(RO_INIT_SINGLETHREADED)?; }
    let _queue = unsafe { CreateDispatcherQueueController(DispatcherQueueOptions {
        dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT,
        apartmentType: DQTAT_COM_STA
    })? };
    let gfx = smooth_compose::Gfx::new()?;
    for language in [Lang::En, Lang::Ru, Lang::Pl] {
        smooth_core::i18n::set_language(language);
        let mut st = synthetic_mixer();
        let ctx = Ctx { apps: 0, monitor: 1, w: 940.0, h: 620.0 };
        // Prove the disabled text helper changes no pixel of the old slider.
        assert!(!st.cfg.general.quick_slider_percent);
        let old = gfx.offscreen(256, 64, 1.0, |p| {
            let mut ui = Ui::new(p, &st, ctx);
            ui.slider(rect(4.0, 4.0, 248.0, 38.0), 0.6, Some(g::SUN), tr("Brightness"), Slide::Brightness(Target { monitor: 1, ticket: 100 }));
        })?;
        let still_old = gfx.offscreen(256, 64, 1.0, |p| {
            let mut ui = Ui::new(p, &st, ctx);
            let line = rect(4.0, 4.0, 248.0, 38.0);
            ui.slider(line, 0.6, Some(g::SUN), tr("Brightness"), Slide::Brightness(Target { monitor: 1, ticket: 100 }));
            slider_value(&mut ui, line, 0.6, false);
        })?;
        assert_eq!(old, still_old);
        // Both existing rows, a muted row, and a screen with no brightness
        // target or combined volume. No synthetic source is sent to Windows.
        for (split, monitor, muted, bright, volume) in [
            (false, 1, false, 0.25, 0.65),
            (false, 2, true, 1.0, 0.9),
            (true, 1, false, 0.0, 0.5),
            (true, 3, false, 0.33, 0.2),
        ] {
            st.cfg.bar.split_controls = split;
            st.sound.muted = muted;
            st.sound.volume = volume;
            st.screens = vec![Screen { monitor: 1, ticket: 100, level: bright }, Screen { monitor: 2, ticket: 200, level: bright }];
            let ctx = Ctx { monitor, ..ctx };
            let mut before = Vec::new();
            let mut after = Vec::new();
            let snapshot = |ui: &Ui| ui.out.spots.iter().map(|s| (s.r, s.label.clone(), s.role, s.value,
                match &s.act { Act::Slide(slide) => Some(slide.clone()), _ => None })).collect::<Vec<_>>();
            st.cfg.general.quick_slider_percent = false;
            let (w, h) = size(&st, ctx, Quick::Main);
            let scale = 1.5;
            let (px, py) = ((w * scale).ceil() as u32, (h * scale).ceil() as u32);
            let old = gfx.offscreen(px, py, scale, |p| {
                let mut ui = Ui::new(p, &st, ctx);
                draw(&mut ui, Quick::Main);
                before = snapshot(&ui);
            })?;
            st.cfg.general.quick_slider_percent = true;
            assert_eq!(size(&st, ctx, Quick::Main), (w, h));
            let new = gfx.offscreen(px, py, scale, |p| {
                let mut ui = Ui::new(p, &st, ctx);
                draw(&mut ui, Quick::Main);
                after = snapshot(&ui);
            })?;
            assert_eq!(before, after, "values must not add or move hit targets");
            let slides: Vec<_> = after.iter().filter_map(|(r, _, role, value, slide)| slide.as_ref().map(|s| (r, role, value, s))).collect();
            assert_eq!(slides.len(), usize::from(monitor != 3) + usize::from(!split));
            for (_, role, value, slide) in &slides {
                assert_eq!(**role, Role::Slider);
                match slide {
                    Slide::Brightness(target) => {
                        assert_eq!(*target, Target { monitor, ticket: monitor as u64 * 100 });
                        assert_eq!(**value, bright);
                    }
                    Slide::Volume => assert_eq!(**value, if muted { 0.0 } else { volume }),
                    _ => panic!("a new kind of slider was introduced"),
                }
            }
            if slides.is_empty() {
                assert_eq!(old, new);
            } else {
                assert_ne!(old, new, "a visible label was expected");
                for (i, (a, b)) in old.chunks_exact(4).zip(new.chunks_exact(4)).enumerate().filter(|(_, (a, b))| a != b) {
                    let _ = (a, b);
                    let x = (i % px as usize) as f32 / scale;
                    let y = (i / px as usize) as f32 / scale;
                    assert!(slides.iter().any(|(r, _, _, _)| x >= r.x - 1.0 && x <= r.right() + 1.0
                        && y >= r.y - 1.0 && y <= r.bottom() + 1.0), "pixel changed outside the existing sliders");
                }
            }
        }
        // Separate Sound panel always had numeric controls; this option is
        // not an instruction to redraw or replace that mixer.
        st.cfg.general.quick_slider_percent = false;
        let (w, h) = size(&st, ctx, Quick::Sound);
        let sound_before = gfx.offscreen(w as u32, h as u32, 1.0, |p| draw(&mut Ui::new(p, &st, ctx), Quick::Sound))?;
        st.cfg.general.quick_slider_percent = true;
        let sound_after = gfx.offscreen(w as u32, h as u32, 1.0, |p| draw(&mut Ui::new(p, &st, ctx), Quick::Sound))?;
        assert_eq!(sound_before, sound_after);
        st.cfg.general.quick_slider_percent = false;
        gfx.offscreen(308, 1480, 1.0, |p| {
            let mut ui = Ui::new(p, &st, ctx);
            crate::views::settings::body(&mut ui, Page::General);
            let s = ui.out.spots.iter().find(|s| s.label == tr("Show slider percentages")).expect("localized option");
            assert_eq!(s.role, Role::Toggle(false));
            assert!(s.r.x >= 0.0 && s.r.right() <= 308.0);
            let Act::Set(set) = &s.act else { panic!("no setting action") };
            let mut cfg = st.cfg.clone();
            set(&mut cfg);
            let mut expected = st.cfg.clone();
            expected.general.quick_slider_percent = true;
            assert_eq!(cfg, expected);
        })?;
    }
    smooth_core::i18n::set_language(Lang::En);
    Ok(())
}

#[test]
#[ignore = "requires isolated Windows offscreen rendering; synthetic audio state only"]
fn compact_mixer_actual_spots_show_only_current_requested_dropdown()->windows::core::Result<()>{
    use windows::Win32::System::WinRT::*;
    unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
    let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{
        dwSize:size_of::<DispatcherQueueOptions>() as u32,threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA,
    })?};
    let gfx=smooth_compose::Gfx::new()?;
    let mut st=synthetic_mixer();
    let ctx=Ctx{apps:1,monitor:1,w:1400.,h:900.};
    for (open,routing) in [(None,false),(Some(EndpointKind::Output),false),(Some(EndpointKind::Input),false),(None,true)]{
        st.retire_sound_controls();st.sound_endpoint_menu=open;st.cfg.general.show_app_audio_routing=routing;
        gfx.offscreen(352,sound_rows(&st).ceil() as u32,1.0,|p|{
            let mut ui=Ui::new(p,&st,ctx);body(&mut ui,Quick::Sound);
            let choices:Vec<_>=ui.out.spots.iter().filter_map(|s|match &s.act{Act::SoundControl(e)=>Some(e),_=>None}).collect();
            assert_eq!(choices.iter().filter(|e|matches!(&e.choice,SoundChoice::EndpointMenu(..))).count(),2);
            let expected=open.map_or(0,|_|2);
            assert_eq!(choices.iter().filter(|e|matches!(&e.choice,SoundChoice::Endpoint(..))).count(),expected);
            assert!(choices.iter().all(|e|st.sound_control_current(e)));
            assert_eq!(choices.iter().any(|e|matches!(&e.choice,SoundChoice::AppMenu(..)|SoundChoice::AppRoute(..))),routing);
            assert!(ui.out.spots.iter().any(|s|matches!(&s.act,Act::Slide(Slide::App(exe)) if exe=="fixture.exe")));
        })?;
    }
    for kind in [EndpointKind::Output,EndpointKind::Input]{
        let mut st=synthetic_mixer();
        st.cfg.general.show_app_audio_routing=true;
        st.sound_endpoint_menu=Some(kind);
        let id=st.sound.selected_endpoint(kind).to_owned();
        let Act::SoundControl(saved)=st.sound_edit(SoundChoice::Endpoint(kind,id.clone()))else{unreachable!()};
        assert!(st.sound_control_current(&saved));
        let mut incoming=st.sound.clone();
        match kind{
            EndpointKind::Output=>incoming.incomplete_outputs=true,
            EndpointKind::Input=>incoming.incomplete_inputs=true,
        }
        assert!(st.sound_controls_changed(&incoming));
        st.sound=incoming;
        assert!(st.sound.endpoint(kind,&id).is_some(),"keep the proven name");
        assert!(!st.sound_control_current(&saved),"never invoke from partial inventory");
        assert_eq!(st.app_audio_routing(),kind==EndpointKind::Input);
        gfx.offscreen(352,sound_rows(&st).ceil() as u32,1.0,|p|{
            let mut ui=Ui::new(p,&st,ctx);body(&mut ui,Quick::Sound);
            assert!(ui.out.spots.iter().any(|s|matches!(&s.act,Act::SoundControl(e)
                if matches!(&e.choice,SoundChoice::EndpointMenu(k,false) if *k==kind))));
            assert!(!ui.out.spots.iter().any(|s|matches!(&s.act,Act::SoundControl(e)
                if matches!(&e.choice,SoundChoice::Endpoint(..)))));
            assert_eq!(ui.out.spots.iter().filter(|s|s.role==Role::Label &&
                matches!(s.act,Act::None)&&s.label=="Duplicate friendly name"&&s.detail==tr("Not available")).count(),2);
        })?;
    }
    Ok(())
}

fn head(ui: &mut Ui, a: &mut Rect, title: &str, switch: Option<(bool, Act)>) {
    head_to(ui, a, title, Quick::Main, switch.map(|(on, act)| (title, on, act)));
}

fn header_space(ui: &mut Ui, a: &mut Rect, back: Quick) -> Rect {
    let mut h = a.cut_top(36.0);
    a.cut_top(12.0);
    ui.icon_button(h.cut_left(34.0).center(32.0, 32.0), g::BACK, tr("Back"), Act::Open(What::Quick(back)));
    h.cut_left(8.0);
    h
}

fn head_to(ui: &mut Ui, a: &mut Rect, title: &str, back: Quick, switch: Option<(&str, bool, Act)>) {
    let mut h = header_space(ui, a, back);
    if let Some((label, on, act)) = switch {
        ui.toggle(h.cut_right(46.0), on, label, act);
    }
    ui.text(title, h, 15.0, 600, ui.c.text);
}

/// A wide tile: the left part switches, the arrow leads further.
#[allow(clippy::too_many_arguments)]
fn wide(ui: &mut Ui, r: Rect, glyph: char, title: &str, sub: &str, on: bool, act: Act, more: Option<Act>) {
    let c = ui.c;
    ui.p.fill(r, 17.0, if on { c.accent.alpha(0.24) } else { c.card });
    let s = ui.spot(r, &format!("{title}: {sub}"), 17.0, act);
    s.role = Role::Toggle(on);
    let mut a = r.inset(11.0, 0.0);
    let i = a.cut_left(36.0).center(36.0, 36.0);
    ui.p.circle(i.cx(), i.cy(), 18.0, if on { c.accent } else { c.track });
    ui.p.icon(glyph, i, 16.0, if on { c.on_accent } else { c.text });
    a.cut_left(10.0);
    if let Some(m) = more {
        let b = a.cut_right(22.0);
        ui.p.icon(g::RIGHT, b, 11.0, c.dim);
        ui.spot(rect(b.x - 6.0, r.y, r.right() - b.x + 6.0, r.h), &format!("{title}: {}", tr("more")), 17.0, m);
    }
    ui.text(title, rect(a.x, a.cy() - 18.0, a.w, 18.0), 13.0, 600, c.text);
    ui.text(sub, rect(a.x, a.cy() + 1.0, a.w, 16.0), 11.5, 400, c.dim);
}

fn small(ui: &mut Ui, r: Rect, glyph: char, label: &str, on: Option<bool>, act: Act) {
    let c = ui.c;
    let lit = on == Some(true);
    ui.p.fill(r, 15.0, if lit { c.accent } else { c.card });
    ui.p.icon(glyph, rect(r.x, r.y + 9.0, r.w, 24.0), 17.0, if lit { c.on_accent } else { c.text });
    ui.center(label, rect(r.x + 3.0, r.bottom() - 25.0, r.w - 6.0, 16.0), 10.8, 400, if lit { c.on_accent } else { c.dim });
    let s = ui.spot(r, label, 15.0, act);
    if let Some(v) = on {
        s.role = Role::Toggle(v);
    }
}

pub fn mode_name(m: Mode) -> &'static str {
    match m {
        Mode::Efficiency => tr("Efficiency"),
        Mode::Balanced => tr("Balanced"),
        Mode::Performance => tr("Performance"),
    }
}

/// Draw the optional text inside the original slider without changing its
/// range, hit target or layout. Match the accent/track split of Ui::slider.
fn slider_value(ui: &mut Ui, r: Rect, value: f32, muted: bool) {
    if !ui.st.cfg.general.quick_slider_percent || !value.is_finite()
        || !(0.0..=1.0).contains(&value) || r.w <= r.h + 14.0 || r.h <= 0.0 {
        return;
    }
    let text = if muted { tr("Muted").into() } else { percent(value) };
    // A very small panel must keep the original glyph unobstructed. The
    // slider's accessibility value remains available regardless of display.
    if ui.p.measure(&text, 12.5, 600) > r.w - r.h - 14.0 { return; }
    let mut rest = r;
    let full = rest.cut_left(r.h + (r.w - r.h) * value);
    let c = ui.c;
    for (part, ink) in [(full, c.on_accent), (rest, c.text)] {
        if part.w <= 0.0 { continue; }
        ui.p.clip(part);
        ui.right(&text, r.inset(14.0, 0.0), 12.5, 600, ink);
        ui.p.unclip();
    }
}

#[test]
#[ignore = "requires isolated Windows offscreen rendering; synthetic layout only"]
fn quick_tile_order_moves_only_existing_tile_slots_and_retains_sound_and_network_actions() -> windows::core::Result<()> {
    if crate::isolated_graphics_test(concat!(module_path!(), "::quick_tile_order_moves_only_existing_tile_slots_and_retains_sound_and_network_actions")) { return Ok(()); }
    use smooth_core::quick_tile_order::{Tile, DEFAULT};
    use smooth_platform::power::Screen;
    use windows::Win32::System::WinRT::*;
    unsafe { RoInitialize(RO_INIT_SINGLETHREADED)?; }
    let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{
        dwSize:size_of::<DispatcherQueueOptions>() as u32,threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA,
    })?};
    let gfx=smooth_compose::Gfx::new()?;
    let mut st=synthetic_mixer();
    st.screens=vec![Screen{monitor:1,ticket:42,level:0.6}];
    st.cfg.bar.split_controls=false;
    let ctx=Ctx{apps:1,monitor:1,w:1000.,h:760.};
    let (w,h)=size(&st,ctx,Quick::Main);
    let sound=size(&st,ctx,Quick::Sound);
    let paint=|st:&State, q, (w,h):(f32,f32)| {
        let mut rows=Vec::new();
        let pixels=gfx.offscreen(w.ceil() as u32,h.ceil() as u32,1.0,|p|{
            let mut ui=Ui::new(p,st,ctx);
            draw(&mut ui,q);
            rows=ui.out.spots.iter().map(|s|(s.r,s.label.clone(),s.act.clone())).collect();
        })?;
        Ok::<_,windows::core::Error>((pixels,rows))
    };
    let (_,old)=paint(&st,Quick::Main,(w,h))?;
    let (sound_before,_)=paint(&st,Quick::Sound,sound)?;
    assert!(st.cfg.general.quick_tile_order.move_tile(DEFAULT,Tile::Quiet,true));
    assert_eq!(size(&st,ctx,Quick::Main),(w,h));
    let (_,changed)=paint(&st,Quick::Main,(w,h))?;
    let (sound_after,_)=paint(&st,Quick::Sound,sound)?;
    assert_eq!(sound_before,sound_after);
    let position=|rows:&[(Rect,String,Act)],label:&str|rows.iter().find(|r|r.1==label).map(|r|r.0);
    let old_quiet=position(&old,tr("Quiet")).expect("stock Quiet");
    let old_focus=position(&old,tr("Focus")).expect("stock Focus");
    assert_eq!(position(&changed,tr("Quiet")),Some(old_focus));
    assert_eq!(position(&changed,tr("Focus")),Some(old_quiet));
    let quiet=changed.iter().find(|r|r.1==tr("Quiet")).unwrap();
    let Act::Set(edit)=&quiet.2 else { panic!("Quiet action changed") };
    let mut cfg=st.cfg.clone();
    edit(&mut cfg);
    let mut expected=st.cfg.clone();expected.alerts.do_not_disturb^=true;
    assert_eq!(cfg,expected);
    assert!(changed.iter().any(|r|r.1==tr("Focus")&&matches!(&r.2,Act::Focus)));
    for label in [tr("Brightness"),tr("Volume"),tr("Volume mixer"),tr("Screenshot"),tr("Colour picker")]{
        assert_eq!(position(&old,label),position(&changed,label),"{label}");
    }
    let controls=|rows:&[(Rect,String,Act)]|rows.iter().filter_map(|r|match &r.2{
        Act::Slide(s)=>Some((r.0,s.clone())),_=>None,
    }).collect::<Vec<_>>();
    assert_eq!(controls(&old),controls(&changed));
    Ok(())
}

fn small_tile(st: &State, dark: bool, tile: smooth_core::quick_tile_order::Tile) -> (char, &'static str, Option<bool>, Act) {
    use smooth_core::quick_tile_order::Tile::*;
    match tile {
        Quiet => (g::BELL, tr("Quiet"), Some(st.cfg.alerts.do_not_disturb), Act::Set(Rc::new(|c| c.alerts.do_not_disturb ^= true))),
        Focus => {
            let focus = st.timer.as_ref().is_some_and(|t| t.focus);
            (g::FOCUS, tr("Focus"), Some(focus), if focus { Act::TimerStop } else { Act::Focus })
        }
        Theme => (g::BRUSH, if dark { tr("Dark") } else { tr("Light") }, Some(dark),
            Act::Set(Rc::new(move |c| c.look.theme = if dark { smooth_core::config::Theme::Light } else { smooth_core::config::Theme::Dark }))),
        Screenshot => (g::PICTURE, tr("Screenshot"), None, Act::Url("ms-screenclip:".into())),
        ColourPicker => (g::PICKER, tr("Colour picker"), None, Act::ColorPicker),
        NightLight => (g::NIGHT, tr("Night light"), None, Act::Url("ms-settings:nightlight".into())),
        Cast => (g::CAST, tr("Cast"), None, Act::Url("ms-settings-connectabledevices:devicediscovery".into())),
        Accessibility => (g::ACCESS, tr("Accessibility"), None, Act::Url("ms-settings:easeofaccess".into())),
    }
}

#[test]
#[ignore="requires isolated Windows offscreen rendering; synthetic brightness readings only"]
fn group_brightness_keeps_individual_control_and_explicit_current_apply()->windows::core::Result<()> {
    if crate::isolated_graphics_test(concat!(module_path!(),"::group_brightness_keeps_individual_control_and_explicit_current_apply")){return Ok(());}
    use smooth_core::config::Lang;
    use smooth_platform::power::{Screen,Target};
    use windows::Win32::System::WinRT::*;
    unsafe{RoInitialize(RO_INIT_SINGLETHREADED)?;}
    let _queue=unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:size_of::<DispatcherQueueOptions>() as u32,threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA})?};
    let gfx=smooth_compose::Gfx::new()?;
    for language in [Lang::En,Lang::Ru,Lang::Pl]{
        smooth_core::i18n::set_language(language);
        let mut st=synthetic_mixer();let ctx=Ctx{apps:0,monitor:1,w:940.0,h:700.0};
        st.display_profiles.replace(vec![(1,r"\\.\DISPLAY1".into()),(2,r"\\.\DISPLAY2".into()),(3,r"\\.\DISPLAY3".into())]);
        st.brightness_epoch=5;
        st.brightness_measured=vec![Screen{monitor:1,ticket:10,level:0.25},Screen{monitor:2,ticket:20,level:0.8}];
        st.screens=st.brightness_measured.clone();st.screens[0].level=0.95; // only the old individual held preview
        let before=size(&st,ctx,Quick::Main);assert_eq!(group_brightness_height(&st,ctx,None),0.0);
        let map=|ui:&Ui|ui.out.spots.iter().map(|s|(s.r,s.label.clone(),s.role,s.value,
            match &s.act{Act::Slide(slide)=>Some(slide.clone()),_=>None})).collect::<Vec<_>>();
        let mut legacy=Vec::new();
        gfx.offscreen(before.0 as u32,before.1 as u32,1.0,|p|{let mut ui=Ui::new(p,&st,ctx);draw(&mut ui,Quick::Main);legacy=map(&ui);})?;
        st.cfg.general.group_brightness=true;
        // This is the same large raw monitor Ctx, but an actually measured
        // smaller popup. The omitted group cannot clip the old tiles/foot.
        assert_eq!(group_brightness_height(&st,ctx,Some(rect(0.,0.,before.0,before.1))),0.0);
        gfx.offscreen(before.0 as u32,before.1 as u32,1.0,|p|{
            let mut ui=Ui::new(p,&st,ctx);draw(&mut ui,Quick::Main);
            assert_eq!(legacy,map(&ui));assert!(!ui.out.spots.iter().any(|s|matches!(&s.act,Act::Slide(Slide::BrightnessGroup(_))|Act::ApplyBrightnessGroup(_))));
        })?;
        let target=st.group_brightness_target(1).unwrap();assert_eq!(target.group.len(),2);assert_eq!(target.visible_count(),3);
        let names=group_brightness_names(&target).unwrap();assert_eq!(names,"DISPLAY1 · DISPLAY2");
        assert_eq!(size(&st,ctx,Quick::Main),(before.0,before.1+GROUP_BRIGHTNESS_HEIGHT));
        let narrow=Ctx{w:300.0,..ctx};let short=Ctx{h:before.1+24.0,..ctx};
        assert_eq!(group_brightness_height(&st,narrow,None),0.0);assert_eq!(group_brightness_height(&st,short,None),0.0);
        let (w,h)=size(&st,ctx,Quick::Main);let mut key=None;
        gfx.offscreen(w as u32,h as u32,1.0,|p|{
            let mut ui=Ui::new(p,&st,ctx);draw(&mut ui,Quick::Main);
            let local=ui.out.spots.iter().find(|s|matches!(&s.act,Act::Slide(Slide::Brightness(_)))).unwrap();
            assert!(matches!(&local.act,Act::Slide(Slide::Brightness(t)) if *t==(Target{monitor:1,ticket:10})));assert_eq!(local.value,0.95);
            let group=ui.out.spots.iter().find(|s|matches!(&s.act,Act::Slide(Slide::BrightnessGroup(t)) if t==&target)).unwrap();
            assert!(group.detail.contains(&format!("{}–{}",percent(0.25),percent(0.8))));assert!(group.detail.contains("DISPLAY1 · DISPLAY2"));
            assert!(!ui.out.spots.iter().any(|s|matches!(&s.act,Act::ApplyBrightnessGroup(_))));
            key=crate::search_identity::activation_key(&group.act,None);
        })?;
        assert!(st.brightness_group.preview(&target,&target,0.6));
        let apply=st.brightness_group.draft(&target).unwrap().clone();
        gfx.offscreen((w*1.5) as u32,(h*1.5) as u32,1.5,|p|{
            let mut ui=Ui::new(p,&st,ctx);draw(&mut ui,Quick::Main);
            let button=ui.out.spots.iter().find(|s|matches!(&s.act,Act::ApplyBrightnessGroup(a) if a==&apply)).unwrap();
            assert!(crate::ui::action_available(&st,&button.act));assert_eq!(button.role,Role::Button);
        })?;
        assert_eq!(st.brightness_measured[0].level,0.25);
        st.brightness_group.retire_view();let later=st.group_brightness_target(1).unwrap();
        assert_ne!(key,crate::search_identity::activation_key(&Act::Slide(Slide::BrightnessGroup(later)),None));
        assert!(!crate::ui::action_available(&st,&Act::ApplyBrightnessGroup(apply)));
        st.display_profiles.replace(vec![(1,r"\\.\DISPLAY1".into()),(3,r"\\.\DISPLAY3".into())]);
        assert!(st.group_brightness_target(1).is_none());assert_eq!(group_brightness_height(&st,ctx,None),0.0);
    }
    Ok(())
}

/// Additional draft-only row. The thumb represents a proposed value, never a
/// fabricated common measurement; the true current measured range is separate.
fn group_brightness(ui:&mut Ui,a:&mut Rect){
    use crate::brightness_group::Feedback;
    let st=ui.st;let h=group_brightness_height(st,ui.ctx,Some(ui.p.area()));if h==0.0{return;}
    let mut area=a.cut_top(h);
    let feedback=st.brightness_group.feedback();
    let status=match feedback{
        Some(Feedback::Pending)=>tr("Applying group brightness…").to_owned(),
        Some(Feedback::Done{reached,readback,total})=>format!("{}: {reached}/{total} · {readback}/{total}",tr("Reached / read back")),
        Some(Feedback::Interrupted)=>tr("Group brightness not fully verified").to_owned(),
        None=>tr("Choose a target, then Apply").to_owned(),
    };
    let target=st.group_brightness_target(ui.ctx.monitor);
    if let Some((target,names))=target.and_then(|target|group_brightness_names(&target).map(|names|(target,names))){
        let Some((lo,hi))=target.group.range(st.brightness_epoch,&st.brightness_measured)else{return;};
        if ui.p.measure(&names,11.0,400)>area.w{
            ui.text(tr("Group brightness not fully verified"),area.cut_top(18.0),11.0,400,ui.c.dim);return;
        }
        let range=if percent(lo)==percent(hi){percent(lo)}else{format!("{}–{}",percent(lo),percent(hi))};
        let title=format!("{} · {}/{} · {range}",tr("Supported displays"),target.group.len(),target.visible_count());
        let top=area.cut_top(18.0);ui.text(&title,top,12.0,500,ui.c.dim);
        ui.spot(top,&title,0.0,Act::None).role=Role::Label;
        let members=area.cut_top(14.0);ui.text(&names,members,11.0,400,ui.c.dim);
        ui.spot(members,&names,0.0,Act::None).role=Role::Label;
        let mut line=area.cut_top(32.0);
        let button=line.cut_right(82.0);line.cut_right(6.0);
        let draft=st.brightness_group.draft(&target).cloned();
        let value=draft.as_ref().map_or((lo+hi)/2.0,|d|f32::from(d.percent)/100.0);
        let read=line.cut_right(42.0);ui.right(&percent(value),read,12.0,600,ui.c.text);
        ui.slider(line,value,Some(g::SUN),tr("Set group brightness"),Slide::BrightnessGroup(target));
        if let Some(spot)=ui.out.spots.last_mut(){spot.detail=format!("{title} · {names}");}
        let enabled=draft.is_some()&&feedback!=Some(Feedback::Pending);
        let act=draft.filter(|_|enabled).map_or(Act::None,Act::ApplyBrightnessGroup);
        let spot=ui.button(button,None,tr("Apply"),if enabled{Kind::Primary}else{Kind::Quiet},act);
        spot.detail=tr("Apply group brightness").into();if !enabled{spot.role=Role::Label;}
    }
    let bottom=area.cut_top(18.0);ui.text(&status,bottom,11.0,400,ui.c.dim);
    ui.spot(bottom,&status,0.0,Act::None).role=Role::Label;
}

fn main(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let n = &st.net;
    let row = a.cut_top(62.0).columns(2, 8.0);
    let name = if n.name.is_empty() { tr("Not connected") } else { &n.name };
    match n.wifi {
        Some(on) if n.wireless || n.name.is_empty() => {
            wide(ui, row[0], if on { net_glyph(st) } else { g::WIFI[0] }, "Wi-Fi", if on { name } else { tr("Off") }, on, Act::Wifi(!on), Some(Act::Open(What::Quick(Quick::Wifi))))
        }
        w => wide(
            ui,
            row[0],
            net_glyph(st),
            tr("Network"),
            name,
            n.online,
            if w.is_some() { Act::Open(What::Quick(Quick::Wifi)) } else { Act::Url("ms-settings:network".into()) },
            w.map(|_| Act::Open(What::Quick(Quick::Wifi))),
        ),
    }
wide(ui,row[1],if st.sound.devices.iter().any(|d|d.id==st.sound.device && d.headphones){g::HEADPHONES}else{g::SPEAKER},tr("Sound"),tr("Mixer & wireless devices"),false,Act::Open(What::Quick(Quick::Sound)),None);
    a.cut_top(12.0);
    if let Some(s) = brightness(st, ui.ctx) {
        let line = a.cut_top(38.0);
        ui.slider(line, s.level, Some(g::SUN), tr("Brightness"), Slide::Brightness(s.target()));
        slider_value(ui, line, s.level, false);
        a.cut_top(10.0);
    }
    group_brightness(ui,&mut a);
    if !st.cfg.bar.split_controls {
        let mut line = a.cut_top(38.0);
        let next = line.cut_right(36.0).center(32.0, 32.0);
        line.cut_right(5.0);
        let value = if st.sound.muted { 0.0 } else { st.sound.volume };
        ui.slider(line, value, Some(volume_glyph(st)), tr("Volume"), Slide::Volume);
        slider_value(ui, line, value, st.sound.muted);
        ui.icon_button(next, g::RIGHT, tr("Volume mixer"), Act::Open(What::Quick(Quick::Sound)));
        a.cut_top(10.0);
    }

    for row in st.cfg.general.quick_tile_order.effective().chunks(4) {
        for (&tile, r) in row.iter().zip(a.cut_top(66.0).columns(4, 8.0)) {
            let (glyph, name, on, act) = small_tile(st, c.dark, tile);
            small(ui, r, glyph, name, on, act);
        }
        a.cut_top(8.0);
    }
    a.cut_top(4.0);
    let mut foot = a.cut_top(36.0);
    ui.icon_button(foot.cut_right(36.0), g::SETTINGS, tr("Settings"), Act::Open(What::Settings(Page::General)));
    ui.icon_button(foot.cut_right(36.0), g::LOCK, tr("Lock"), Act::Session(Session::Lock));
    if let Some(b) = &st.battery {
        ui.p.icon(battery_glyph(b), foot.cut_left(24.0), 18.0, c.text);
        foot.cut_left(6.0);
        let left = b.minutes.map(|m| format!(" · {}", smooth_core::date::span(m as i64 * 60))).unwrap_or_default();
        ui.text(&format!("{}%{left}", b.percent), foot, 12.5, 400, c.dim);
    } else if let Some(m) = st.in_use.microphone.first() {
        ui.p.icon(g::MIC, foot.cut_left(20.0), 14.0, c.warn);
        foot.cut_left(6.0);
        ui.text(&format!("{} {}", st.app_name(m), tr("is listening")), foot, 12.5, 400, c.dim);
    }
}

fn wifi(ui: &mut Ui, mut a: Rect) {
    let st = ui.st;
    let on = st.net.wifi.unwrap_or(false);
    head(ui, &mut a, "Wi-Fi", st.net.wifi.map(|on| (on, Act::Wifi(!on))));
    let mut foot = a.cut_bottom(36.0);
    if on && !st.net.blocked {
        let refresh=foot.cut_right(36.0);
        foot.cut_right(6.0);
        ui.icon_button(refresh,g::RESTART,tr("Refresh"),Act::ScanWifi);
    }
    ui.button(foot, None, tr("Network settings"), Kind::Normal, Act::Url("ms-settings:network-wifi".into()));
    a.cut_bottom(10.0);
    if !on {
        ui.empty(a, g::WIFI[0], tr("Wi-Fi is off"), "");
    } else if st.net.blocked {
        ui.empty(rect(a.x, a.y, a.w, a.h - 40.0), g::PLACE, tr("Windows hides the network list"), tr("Allow location access for desktop apps"));
        ui.button(rect(a.cx() - 90.0, a.bottom() - 110.0, 180.0, 34.0), None, tr("Open settings"), Kind::Normal, Act::Url("ms-settings:privacy-location".into()));
    } else if st.net.networks.is_empty() || st.net.wifi_adapter.is_none() {
        use smooth_platform::net::WifiScan;
        let message=match st.net.wifi_scan {
            WifiScan::Fresh=>tr("No Wi-Fi networks found"),WifiScan::Cached=>tr("No cached Wi-Fi networks"),WifiScan::Failed=>tr("Could not refresh Wi-Fi networks"),_=>tr("Looking for networks…"),
        };
        ui.empty(a,g::WIFI[4],message, "");
    } else {
        use smooth_platform::net::WifiScan;
        let note=match st.net.wifi_scan {WifiScan::Scanning=>Some(tr("Refreshing Wi-Fi…")),WifiScan::Cached=>Some(tr("Showing cached network list")),_=>None};
        if let Some(note)=note {ui.text(note,a.cut_top(24.0).inset(12.0,0.0),11.5,400,ui.c.dim);}
        let ask=st.wifi_ask.as_ref().is_some_and(|prompt|prompt.matches(&st.net)) as u8 as f32*46.0;
        ui.out.body=Some((a,st.net.networks.len() as f32*48.0+ask));
    }
}

const DEVICE_ROW: f32 = 48.0;
const DEVICE_HEADING: f32 = 25.0;
const DEVICE_NOTE: f32 = 32.0;
const DEVICE_GAP: f32 = 8.0;

fn bluetooth(ui: &mut Ui, mut a: Rect) {
    let st = ui.st;
    head_to(ui, &mut a, tr("Wireless devices"), Quick::Sound, None);
    let mut foot = a.cut_bottom(36.0);
    let device = foot.cut_left((foot.w - 6.0) / 2.0);
    foot.cut_left(6.0);
    ui.button(device, None, tr("Device settings"), Kind::Normal, Act::Url("ms-settings:bluetooth".into()));
    ui.button(foot, None, tr("Battery sources"), Kind::Normal, Act::HeadsetControlSettings);
    a.cut_bottom(10.0);
    ui.text(tr("Pin devices to show their reported batteries on the bar."), a.cut_top(20.0).inset(2.0, 0.0), 11.0, 400, ui.c.dim);
    let (receiver, bluetooth) = device_battery::rows(st);
    let group = |count: usize| if count == 0 { DEVICE_NOTE } else { count as f32 * DEVICE_ROW };
    ui.out.body = Some((a, 2.0 * DEVICE_HEADING + DEVICE_GAP + group(receiver.len()) + group(bluetooth.len())));
}

fn radio_row(ui: &mut Ui, mut r: Rect, d: BatteryRow<'_>, peers: &[BatteryRow<'_>]) {
    let toggle = device_battery::pin_action(ui.st, d);
    let charge = device_battery::observed_charge(ui.st,d);
    let c = ui.c;
    let logo = r.cut_left(20.0);
    if d.radio() {
        device_battery::icon(ui, logo, d.kind(), if charge.is_some() { c.text } else { c.dim });
    } else {
        let connected = matches!(d, BatteryRow::Bluetooth(b) if b.connected);
        ui.p.icon(g::BLUETOOTH, logo, 15.0, if connected { c.accent } else { c.dim });
    }
    r.cut_left(12.0);
    if let Some((selected,act))=toggle{
        let label=if selected{tr("Unpin")}else{tr("Pin")};
        let width=ui.p.shared().measure(label,13.0,500,None).0.ceil().max(53.0)+18.0;
        ui.button(r.cut_right(width+2.0).center(width,29.0),None,label,Kind::Normal,act).detail=format!("{label} {}: {}",tr("battery"),device_battery::observed_detail(ui.st,d));
        r.cut_right(8.0);
    }
    if let Some(charge) = charge {
        ui.right(&charge.text(), r.cut_right(48.0), 12.5, 600, if d.radio() { device_battery::color(ui, charge) } else { c.dim });
        r.cut_right(8.0);
    }
    let mut same: Vec<_> = peers.iter().filter(|other| other.name().eq_ignore_ascii_case(d.name())).map(|d| d.id()).collect();
    same.sort_unstable();
    let name = if same.len() > 1 {
        format!("{} · {} {}", d.name(), tr("Device"), same.iter().position(|other| *other == d.id()).unwrap_or(0) + 1)
    } else {
        d.name().to_owned()
    };
    ui.text(&name, rect(r.x, r.y + 4.0, r.w, 20.0), 13.0, 600, c.text);
    ui.text(device_battery::observed_status(ui.st,d),rect(r.x,r.y+22.0,r.w,16.0),11.5,400,c.dim);
}

fn wireless_device_rows(ui: &mut Ui, mut a: Rect) {
    let (receiver, bluetooth) = device_battery::rows(ui.st);
    let c = ui.c;
    let receiver_status = if ui.st.radio_devices.is_none() { tr("Checking USB devices…") } else { tr("No supported wireless USB devices found") };
    let bluetooth_status = match ui.st.net.bluetooth {
        None => tr("Bluetooth unavailable"),
        Some(false) => tr("Bluetooth is off"),
        Some(true) if !ui.st.net.devices.is_empty() => tr("Listed with wireless USB devices"),
        Some(true) => tr("No paired devices"),
    };
    for (i, (heading, rows, empty)) in [(tr("Wireless USB devices"), receiver, receiver_status), ("Bluetooth", bluetooth, bluetooth_status)].into_iter().enumerate() {
        let mut h = a.cut_top(DEVICE_HEADING).inset(4.0, 0.0);
        if let Some(on) = ui.st.net.bluetooth.filter(|_| i == 1) {
            ui.toggle(h.cut_right(46.0), on, "Bluetooth", Act::Bluetooth(!on));
        }
        ui.text(heading, h, 12.5, 600, c.dim);
        if rows.is_empty() {
            ui.text(empty, a.cut_top(DEVICE_NOTE).inset(12.0, 0.0), 12.0, 400, c.dim);
        } else {
            for d in &rows {
                radio_row(ui, a.cut_top(DEVICE_ROW).inset(12.0, 2.0), *d, &rows);
            }
        }
        a.cut_top(DEVICE_GAP);
    }
}

const SAVER_STATUS_GAP: f32 = 12.0;

fn saver_status_rect(h: Rect, title: (f32, f32), status: (f32, f32)) -> Option<Rect> {
    let (title_w, title_h) = title;
    let (status_w, status_h) = status;
    let status_width = status_w.ceil() + 2.0;
    if ![h.x, h.y, h.right(), h.bottom()].into_iter().all(f32::is_finite)
        || ![title_w, title_h, status_w, status_h].into_iter().all(|v| v.is_finite() && v > 0.0)
        || h.w < title_w.ceil() + 2.0 + SAVER_STATUS_GAP + status_width
        || h.h < title_h.max(status_h).ceil() + 2.0
    {
        return None;
    }
    Some(rect(h.right() - status_width, h.y, status_width, h.h))
}

fn power_head(ui: &mut Ui, a: &mut Rect) -> Option<(Rect, &'static str)> {
    let mut h = header_space(ui, a, Quick::Main);
    let title = tr("Power");
    // Use the existing Windows power sample. Unknown is not equivalent to off;
    // a passive reading must never add a control or surviving stale state.
    let readout = ui.st.power_saver.filter(|_| ui.st.cfg.general.quick_power_saver_status)
        .and_then(|active| {
            let status = if active { tr("Battery saver on") } else { tr("Battery saver off") };
            let measure = |text, size, weight| ui.p.shared().measure(text, size, weight, None);
            let r = saver_status_rect(h, measure(title, 15.0, 600), measure(status, 12.0, 500))?;
            h.w = r.x - h.x - SAVER_STATUS_GAP;
            ui.right(status, r, 12.0, 500, if active { ui.c.text } else { ui.c.dim });
            Some((r, status))
        });
    ui.text(title, h, 15.0, 600, ui.c.text);
    readout
}

#[test]
fn saver_status_needs_room_for_the_complete_title_and_readout() {
    let h = rect(40.0, 16.0, 138.0, 36.0);
    let title = (31.7, 17.0);
    let status = (89.5, 15.0);
    assert_eq!(saver_status_rect(h, title, status), Some(rect(86.0, 16.0, 92.0, 36.0)));
    assert!(saver_status_rect(rect(h.x, h.y, 137.9, h.h), title, status).is_none());
    assert!(saver_status_rect(rect(h.x, h.y, h.w, 18.0), title, status).is_none());
    assert!(saver_status_rect(h, title, (f32::NAN, 15.0)).is_none());
    assert!(saver_status_rect(h, (0.0, 0.0), status).is_none());
}

#[test]
#[ignore = "requires isolated Windows offscreen rendering; synthetic power flags only"]
fn quick_power_saver_status_is_passive_and_preserves_every_control() -> windows::core::Result<()> {
    if crate::isolated_graphics_test(concat!(module_path!(), "::quick_power_saver_status_is_passive_and_preserves_every_control")) { return Ok(()); }
    use smooth_core::config::Lang;
    use windows::Win32::System::WinRT::*;
    unsafe { RoInitialize(RO_INIT_SINGLETHREADED)?; }
    let _queue = unsafe { CreateDispatcherQueueController(DispatcherQueueOptions {
        dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT,
        apartmentType: DQTAT_COM_STA
    })? };
    let gfx = smooth_compose::Gfx::new()?;
    for (language, scale) in [(Lang::En, 1.0), (Lang::Ru, 1.25), (Lang::Pl, 1.5)] {
        smooth_core::i18n::set_language(language);
        let mut st = synthetic_mixer();
        let ctx = Ctx { apps: 0, monitor: 1, w: 940.0, h: 620.0 };
        let (w, h) = size(&st, ctx, Quick::Power);
        let paint = |st: &State, width: f32| -> windows::core::Result<_> {
            let mut labels = Vec::new();
            let mut controls = Vec::new();
            let image = gfx.offscreen((width * scale).ceil() as u32, (h * scale).ceil() as u32, scale, |p| {
                let mut ui = Ui::new(p, st, ctx);
                draw(&mut ui, Quick::Power);
                for (i, s) in ui.out.spots.into_iter().enumerate() {
                    if s.role == Role::Label {
                        assert!(!s.role.focusable() && !action_available(st, &s.act));
                        assert!(!action_available(st, &s.alt) && s.glow.is_none());
                        labels.push((s.r, s.label));
                    } else {
                        controls.push((i, s.r, s.label, s.role, std::mem::discriminant(&s.act)));
                    }
                }
            })?;
            Ok((image, labels, controls))
        };
        // A missing battery reading must not be used to manufacture saver
        // state. This desktop fixture has only synthetic system flags.
        assert!(st.battery.is_none());
        let old = paint(&st, w)?;
        let narrow = paint(&st, 124.0)?;
        assert!(old.1.is_empty());
        st.power_saver = Some(true);
        assert_eq!(paint(&st, w)?, old);
        st.cfg.general.quick_power_saver_status = true;
        assert_eq!(size(&st, ctx, Quick::Power), (w, h));
        for (flag, label) in [(true, tr("Battery saver on")), (false, tr("Battery saver off"))] {
            st.power_saver = Some(flag);
            let (image, labels, controls) = paint(&st, w)?;
            assert_eq!(controls, old.2);
            assert_ne!(image, old.0);
            assert_eq!(labels.len(), 1);
            let (r, actual) = &labels[0];
            assert_eq!(actual, label);
            assert!(r.x >= PAD + 42.0 && r.y >= PAD && r.bottom() <= PAD + 36.0);
            let px = (w * scale).ceil() as usize;
            for (i, _) in image.chunks_exact(4).zip(old.0.chunks_exact(4)).enumerate().filter(|(_, (a, b))| a != b) {
                let x = (i % px) as f32 / scale;
                let y = (i / px) as f32 / scale;
                assert!(x >= r.x - 1.0 && x <= r.right() + 1.0 && y >= r.y - 1.0 && y <= r.bottom() + 1.0);
            }
            assert_eq!(paint(&st, 124.0)?, narrow);
        }
        st.power_saver = None;
        assert_eq!(paint(&st, w)?, old);
    }
    Ok(())
}

fn power(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let readout = power_head(ui, &mut a);
    if let Some(b) = &st.battery {
        let mut r = a.cut_top(64.0);
        a.cut_top(12.0);
        ui.card(r);
        r = r.inset(16.0, 0.0);
        let ring = r.cut_left(44.0);
        let col = if b.percent <= 15 && !b.plugged { c.bad } else { c.good };
        ui.p.ring(ring.cx(), ring.cy(), 18.0, 4.5, b.percent as f32 / 100.0, col, c.track);
        r.cut_left(12.0);
        ui.text(&format!("{}%", b.percent), rect(r.x, r.cy() - 21.0, r.w, 22.0), 17.0, 600, c.text);
        let sub = if b.charging {
            tr("Charging").to_string()
        } else if b.plugged {
            tr("Plugged in").to_string()
        } else {
            b.minutes.map_or(tr("On battery").to_string(), |m| format!("{} {}", smooth_core::date::span(m as i64 * 60), tr("left")))
        };
        ui.text(&sub, rect(r.x, r.cy() + 2.0, r.w, 18.0), 12.5, 400, c.dim);
    }
    if let Some(m) = st.mode.filter(|_| st.power_choices_ready) {
        ui.text(tr("Mode"), a.cut_top(28.0).inset(4.0, 0.0), 12.5, 600, c.dim);
        let items: Vec<_> = [Mode::Efficiency, Mode::Balanced, Mode::Performance].into_iter().map(|x| (mode_name(x).to_string(), x == m, Act::Mode(x))).collect();
        ui.segments(a.cut_top(40.0), &items);
        a.cut_top(12.0);
    }
    ui.text(tr("Plan"), a.cut_top(28.0).inset(4.0, 0.0), 12.5, 600, c.dim);
    for p in st.plans.iter().filter(|_|st.power_choices_ready) {
        let r = a.cut_top(42.0).inset(0.0, 2.0);
        choice(ui, r, &p.name, p.active, Act::Plan(p.id));
    }
    a.cut_top(8.0);
    let mut foot = a.cut_top(36.0);
    ui.icon_button(foot.cut_right(38.0), g::POWER, tr("Power menu"), Act::Open(What::Menu(Menu::Power)));
    foot.cut_right(8.0);
    ui.button(foot, None, tr("Power settings"), Kind::Normal, Act::Url("ms-settings:powersleep".into()));
    if let Some((r, status)) = readout {
        // Keep every existing action at its old spot/UIA index when the
        // sampled status appears, changes or disappears.
        let label = ui.spot(r, status, 0.0, Act::None);
        label.role = Role::Label;
        label.glow = None;
    }
}

fn choice(ui: &mut Ui, r: Rect, label: &str, on: bool, act: Act) {
    let c = ui.c;
    ui.p.fill(r, 12.0, if on { c.accent.alpha(0.22) } else { c.card });
    let mut a = r.inset(14.0, 0.0);
    if on {
        ui.p.icon(g::CHECK, a.cut_right(20.0), 13.0, c.accent);
    }
    ui.text(label, a, 13.0, if on { 600 } else { 400 }, c.text);
    ui.spot(r, label, 12.0, act).role = Role::Radio(on);
}

pub fn body(ui: &mut Ui, q: Quick) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    match q {
        Quick::Wifi => {
            let Some(ticket)=st.net.wifi_adapter else{return;};
            for w in &st.net.networks {
                let r = a.cut_top(48.0).inset(0.0, 2.0);
                let ask = w.secure && (!w.known || st.net.failed.as_deref() == Some(w.ssid.as_str()));
                ui.spot(r, &w.ssid, 12.0, if w.connected { Act::Disconnect(ticket,w.ssid.clone()) } else { Act::Connect(ticket,w.ssid.clone(),ask) }).role = Role::Radio(w.connected);
                let mut r = r.inset(12.0, 0.0);
                ui.p.icon(g::WIFI[(w.signal as usize / 25).clamp(1, 4)], r.cut_left(20.0), 16.0, if w.connected { c.accent } else { c.text });
                r.cut_left(12.0);
                if w.secure {
                    ui.p.icon(g::LOCK, r.cut_right(18.0), 11.0, c.faint);
                }
                if w.connected {
                    ui.text(&w.ssid, rect(r.x, r.y + 4.0, r.w, 20.0), 13.0, 600, c.text);
                    ui.text(tr("Connected"), rect(r.x, r.y + 22.0, r.w, 16.0), 11.5, 400, c.dim);
                } else if st.net.failed.as_deref() == Some(&w.ssid) {
                    ui.text(&w.ssid, rect(r.x, r.y + 4.0, r.w, 20.0), 13.0, 400, c.text);
                    ui.text(tr("Could not connect"), rect(r.x, r.y + 22.0, r.w, 16.0), 11.5, 400, c.warn);
                } else {
                    ui.text(&w.ssid, r, 13.0, 400, c.text);
                }
                if let Some(prompt)=st.wifi_ask.as_ref().filter(|p|p.ssid==w.ssid&&p.adapter==ticket&&!w.connected&&p.matches(&st.net)) {
                    let mut f = a.cut_top(46.0).inset(0.0, 4.0);
                    ui.button(f.cut_right(90.0), None, tr("Connect"), Kind::Primary, Act::WifiPasswordSubmit(prompt.clone()));
                    f.cut_right(8.0);
                    ui.field(f, Field::WifiPassword, tr("Password"), Some(g::KEY), 13.0);
                }
            }
        }
        Quick::Bluetooth => wireless_device_rows(ui, a),
        Quick::Sound => {
let n=&st.net;
    let bt = n.bluetooth.unwrap_or(false);
    let sub = match n.devices.iter().find(|d| d.connected) {
        _ if n.bluetooth.is_none() => tr("Not available"),
        _ if !bt => tr("Off"),
        Some(d) => &d.name,
        None => tr("On"),
    };
    let devices = Act::Open(What::Quick(Quick::Bluetooth));
    let toggle = n.bluetooth.map_or_else(|| devices.clone(), |on| Act::Bluetooth(!on));
    wide(ui, a.cut_top(54.0), g::BLUETOOTH, tr("Wireless devices"), sub, bt, toggle, Some(devices));

            a.cut_top(8.0);
            endpoint_dropdown(ui,&mut a,tr("Audio output"),EndpointKind::Output);
            endpoint_dropdown(ui,&mut a,tr("Microphone"),EndpointKind::Input);
            a.cut_top(12.0);
            ui.text(tr("Apps"), a.cut_top(28.0).inset(4.0, 0.0), 12.5, 600, c.dim);
            a.cut_top(4.0);
            if st.app_audio_routing() {
                ui.text(tr("Some apps switch when playback restarts."), a.cut_top(24.0).inset(4.0, 0.0), 11.0, 400, c.faint);
            }
            if st.sound.sessions.is_empty() {
                ui.text(tr("Nothing is playing"), a.cut_top(40.0).inset(4.0, 0.0), 13.0, 400, c.faint);
            }
            for s in &st.sound.sessions {
                let mut r = a.cut_top(56.0).inset(4.0, 2.0);
                let name = if s.exe.is_empty() { tr("System sounds").to_string() } else { st.app_name(&s.exe) };
                let i = r.cut_left(32.0).center(30.0, 30.0);
                if s.exe.is_empty() {
                    ui.p.icon(g::SPEAKER, i, 18.0, c.dim);
                } else {
                    ui.picture(&IconRef::App(s.exe.clone()), i);
                }
                ui.spot(i, &format!("{} {name}", if s.muted { tr("Unmute") } else { tr("Mute") }), 9.0, Act::MuteApp(s.exe.clone(), !s.muted)).role = Role::Toggle(s.muted);
                r.cut_left(10.0);
                let mute=r.cut_right(42.).center(40.,36.);
                let label=format!("{} {name}",if s.muted{tr("Unmute")}else{tr("Mute")});
                ui.source_mute(mute,&label,&s.exe,s.muted);
                r.cut_right(8.);
                let mut top = r.cut_top(24.0);
                ui.right(&if s.muted { tr("Muted").to_string() } else { percent(s.volume) }, top.cut_right(64.0), 11.5, 400, c.dim);
                ui.text(&name, top, 12.5, 600, c.text);
                let line = r.cut_top(18.0);
                let v=s.volume;
                let fill=if s.muted{c.dim}else{c.accent};
                let b = rect(line.x, line.cy() - 3.0, line.w, 6.0);
                ui.p.fill(b, 3.0, c.track);
                ui.p.fill(rect(b.x, b.y, (b.w * v).max(6.0), 6.0), 3.0, fill);
                ui.p.circle(b.x + 6.0 + (b.w - 12.0) * v, b.cy(), 7.0, fill.mix(c.text, 0.35));
                let slider = ui.spot(line, &name, 0.0, Act::Slide(Slide::App(s.exe.clone())));
                slider.role = Role::Slider;
                slider.glow = None;
                slider.value = v;
                if st.app_audio_routing() && st.sound_session(&s.exe).is_some() {
                    let expanded = st.app_output_menu.as_ref() == Some(&s.exe);
                    let mut route = a.cut_top(37.0).inset(4.0, 3.0);
                    route.cut_left(44.0);
                    if s.output.is_some() {
                        let reset = route.cut_right(32.0);
                        ui.icon_button(reset.center(27.0, 27.0), g::CLOSE, tr("Use Windows default output"), st.sound_edit(SoundChoice::AppRoute(s.exe.clone(), None)));
                        route.cut_right(4.0);
                    }
                    let label = match &s.output {
                        Some(id) => st.sound.endpoint(EndpointKind::Output,id).map_or(tr("Unavailable device"), |d| d.name.as_str()),
                        None => tr("Windows default"),
                    };
                    ui.p.fill(route, 8.0, c.card);
                    let mut inner = route.inset(9.0, 0.0);
                    ui.p.icon(if expanded { '\u{E70E}' } else { g::DOWN }, inner.cut_right(20.0), 11.0, c.dim);
                    ui.text(label, inner, 11.5, 500, c.text);
                    ui.spot(route, &format!("{name} · {}: {label}", tr("Audio output")), 8.0, st.sound_edit(SoundChoice::AppMenu(s.exe.clone(),!expanded))).tip = Some(label.into());
                    if expanded {
                        for d in visible_endpoints(st,EndpointKind::Output).filter(|d| s.output.as_ref() != Some(&d.id)) {
                            let mut option = a.cut_top(38.0).inset(4.0, 1.0);
                            option.cut_left(44.0);
                            choice(ui, option, &d.name, false, st.sound_edit(SoundChoice::AppRoute(s.exe.clone(), Some(d.id.clone()))));
                        }
                    }
                }
            }
        }
        _ => {}
    }
}
fn draw_tray(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let icons = tray(st);
    let mut head=a.cut_top(28.);
    ui.icon_button(head.cut_right(30.).center(26.,26.),'\u{E72C}',tr("Refresh tray icons"),Act::RefreshTray).tip=Some(tr("Refresh tray icons").into());
    ui.text(tr("Tray"),head.inset(4.,0.),12.5,600,c.dim);
    if icons.is_empty() {
        ui.center(tr("No background apps"), a, 13., 400, c.dim);
    } else {
        for row in icons.chunks(TRAY_COLS) {
            for (i, r) in row.iter().zip(a.cut_top(42.0).columns(TRAY_COLS, 0.0)) {
                let t = &st.tray[*i];
                let q = r.center(38.0, 38.0);
                let tip = if t.tip.is_empty() { tr("App in the background").to_string() } else { t.tip.replace(['\r', '\n'], " ") };
                let s = ui.spot(q, &tip, 11.0, Act::Tray(*i));
                s.drag = st.tray_keys.get(*i).cloned();
                s.alt = Act::TrayMenu(*i);
                s.tip = Some(tip);
                tray_art(ui,*i,q);
            }
        }
        a.cut_top(8.0);
    }
}
/// Look up current icons in saved display order, without retaining a stale tray index.
pub fn tray_group(st: &State, id: u16) -> Vec<usize> {
    let mut seen = std::collections::HashSet::new();
    st.cfg.bar
        .tray_group(id)
        .into_iter()
        .flat_map(|g| &g.icons)
        .filter_map(|saved| {
            let key = st.tray_keys.resolve(saved);
            let n = st.tray_keys.index(key)?;
            let i = st.tray.get(n)?;
            (st.tray_keys.group_of(&st.cfg.bar, key) == Some(id) && (!i.hidden || st.cfg.bar.show_hidden_tray) && !i.of_windows() && seen.insert(n)).then_some(n)
        })
        .collect()
}
