//! Optional Windows desktop checks. These tests create composition objects off-screen.
use smooth_compose::{Backdrop, Gfx, Glass, GlassStyle, Shape};
use smooth_core::{
    color::{rgb, Palette},
    rect,
};
use windows::Win32::System::WinRT::*;

#[test]
#[ignore = "requires a Windows compositor and desktop graphics device"]
fn private_live_material() -> windows::core::Result<()> {
    unsafe {
        RoInitialize(RO_INIT_SINGLETHREADED)?;
    }
    let _queue =
        unsafe { CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })? };
    let gfx = Gfx::new()?;
    let glass = Glass::new(&gfx, (1920.0, 1080.0))?;
    let mut style = GlassStyle::new(&gfx, Backdrop::Live, 1.3, 1.0)?;
    style.liquid = true;
    style.blur = 10.4;
    style.opacity = 0.55;
    style.custom_outline = true;
    glass.style(&style, &Palette::new(true, rgb(0x7aa2f7), 0.48))?;
    glass.move_to(Shape { rect: rect(60.0, 900.0, 500.0, 46.0), radius: 23.0 }, None)?;
    glass.shine(Some((0.2, 0.7)))?;
    glass.shine(None)?;
    let mut light = Palette::new(false, rgb(0x7aa2f7), 0.48);
    light.solid = rgb(0xf0f2f8);
    glass.bar_style(&style, &light)?;
    glass.outline(1.8)?;
    // Exercise repeated theme and colour changes without touching the user's desktop.
    for i in 0..60 {
        use smooth_core::{config::{Appearance,Theme},color::Color};
        let a=Appearance::preset(i%6+1);
        let mut palette=Palette::new(a.look.theme==Theme::Dark,Color::parse(&a.look.accent).unwrap(),a.look.tint);
        palette.solid=Color::parse(&a.panel_color).unwrap();
        glass.bar_style(&style,&palette)?;
        glass.style(&style,&palette)?;
    }
    Ok(())
}
