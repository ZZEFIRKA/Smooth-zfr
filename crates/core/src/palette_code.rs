//! Portable, versioned appearance codes. Never serialize a profile or arbitrary text.
//! SZ1 remains colour-only; SZ2 adds the explicitly enumerated visual properties
//! from named themes, excluding the local font. Neither format includes names,
//! layout, device identities, paths, credentials, providers or account settings.
use crate::config::{Appearance, Config, Glass, MotionSpeed, MotionStyle, Theme};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteCode {
    pub theme: Theme,
    pub colours: [String; 6],
}

impl PaletteCode {
    pub fn capture(c: &Config) -> Self {
        let l = &c.look;
        Self { theme: l.theme, colours: [&l.accent, &c.bar.panel_color, &c.bar.background, &l.background, &l.shadow_color, &l.outline_color].map(Clone::clone) }
    }

    pub fn encode(&self) -> String { self.encode_version(false) }

    fn encode_version(&self, full: bool) -> String {
        let version = if full { "SZ2" } else { "SZ1" };
        let mode = match self.theme {
            Theme::Auto => 'A', Theme::Dark => 'D', Theme::Light => 'L',
        };
        let mut code = format!("{version}-{mode}");
        for (i, colour) in self.colours.iter().enumerate() {
            code.push('-');
            let hex = colour.trim().trim_start_matches('#');
            if full && i == 0 && colour == "windows" {
                code.push('W');
            } else if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                code.push_str(hex);
            } else {
                code.push('_');
            }
        }
        code
    }

    pub fn parse(raw: &str) -> Option<Self> {
        if raw.len() > 64 {
            return None;
        }
        let mut parts = raw.trim().split('-');
        if parts.next()? != "SZ1" {
            return None;
        }
        let theme = match parts.next()? {
            "A" => Theme::Auto,
            "D" => Theme::Dark,
            "L" => Theme::Light,
            _ => return None,
        };
        let mut colours = <[String; 6]>::default();
        for colour in &mut colours {
            let hex = parts.next()?;
            if hex == "_" {
                continue;
            }
            if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            *colour = format!("#{hex}");
        }
        parts.next().is_none().then_some(Self { theme, colours })
    }

    pub fn apply(self, c: &mut Config) {
        c.look.theme = self.theme;
        [c.look.accent, c.bar.panel_color, c.bar.background, c.look.background, c.look.shadow_color, c.look.outline_color] = self.colours;
    }
}

/// A fixed visual-only wire format. Do not serialize `Look` or `Appearance`
/// wholesale: those local types may gain fields which must not cross this boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
struct VisualStyle {
    material: Glass,
    tint_bits: u32,
    flags: u8,
    panel_blur: u8,
    panel_opacity: u8,
    shadow_opacity: u8,
    outline_opacity: u8,
    outline_width: u8,
    animation: MotionStyle,
    speed: MotionSpeed,
    bar_opacity: u8,
    bar_blur: u8,
    frost: u8,
    rim_width: u16,
    rim_strength: u16,
}

impl VisualStyle {
    const LIQUID: u8 = 1;
    const COMPACT: u8 = 2;
    const SHADOW: u8 = 4;
    const OUTLINE: u8 = 8;
    const MARQUEE: u8 = 16;
    const ALBUM: u8 = 32;
    const FLAT: u8 = 64;
    const FADE: u8 = 128;

    fn capture(c: &Config) -> Self {
        let l = &c.look;
        let b = &c.bar;
        let flag = |on, bit| if on { bit } else { 0 };
        Self {
            material: l.glass, tint_bits: l.tint.to_bits(),
            flags: flag(l.liquid, Self::LIQUID) | flag(l.compact, Self::COMPACT)
                | flag(l.shadow, Self::SHADOW) | flag(l.outline, Self::OUTLINE)
                | flag(l.marquee, Self::MARQUEE) | flag(l.album_colour, Self::ALBUM)
                | flag(b.flat_bar, Self::FLAT) | flag(b.background_fade, Self::FADE),
            panel_blur: l.blur, panel_opacity: l.opacity, shadow_opacity: l.shadow_opacity,
            outline_opacity: l.outline_opacity, outline_width: l.outline_width,
            animation: l.style, speed: l.speed, bar_opacity: b.background_opacity,
            bar_blur: b.background_blur, frost: b.background_frost,
            rim_width: b.rim_width, rim_strength: b.rim_strength,
        }
    }

    fn apply(&self, c: &mut Config) {
        let has = |bit| self.flags & bit != 0;
        let l = &mut c.look;
        l.glass = self.material;
        l.tint = f32::from_bits(self.tint_bits);
        l.liquid = has(Self::LIQUID);
        l.compact = has(Self::COMPACT);
        l.shadow = has(Self::SHADOW);
        l.outline = has(Self::OUTLINE);
        l.marquee = has(Self::MARQUEE);
        l.album_colour = has(Self::ALBUM);
        l.blur = self.panel_blur;
        l.opacity = self.panel_opacity;
        l.shadow_opacity = self.shadow_opacity;
        l.outline_opacity = self.outline_opacity;
        l.outline_width = self.outline_width;
        l.style = self.animation;
        l.speed = self.speed;
        let b = &mut c.bar;
        b.flat_bar = has(Self::FLAT);
        b.background_fade = has(Self::FADE);
        b.background_opacity = self.bar_opacity;
        b.background_blur = self.bar_blur;
        b.background_frost = self.frost;
        b.rim_width = self.rim_width;
        b.rim_strength = self.rim_strength;
    }

    fn encode(&self) -> String {
        let material = match self.material { Glass::Live => 'L', Glass::Wallpaper => 'W', Glass::Solid => 'S' };
        let animation = match self.animation { MotionStyle::Springy => 'S', MotionStyle::Calm => 'C', MotionStyle::Instant => 'I' };
        let speed = match self.speed { MotionSpeed::Normal => 'N', MotionSpeed::Relaxed => 'R', MotionSpeed::Snappy => 'S' };
        format!("{material}-{:08x}-{:02x}-{}-{}-{}-{}-{}-{animation}-{speed}-{}-{}-{}-{}-{}",
            self.tint_bits, self.flags, self.panel_blur, self.panel_opacity,
            self.shadow_opacity, self.outline_opacity, self.outline_width,
            self.bar_opacity, self.bar_blur, self.frost, self.rim_width, self.rim_strength)
    }

    fn parse<'a>(parts: &mut impl Iterator<Item=&'a str>) -> Option<Self> {
        fn hex(s: &str, len: usize) -> Option<u32> {
            (s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .then(|| u32::from_str_radix(s, 16).ok()).flatten()
        }
        fn number(s: &str, min: u16, max: u16) -> Option<u16> {
            if s.is_empty() || s.len() > 3 || !s.bytes().all(|b| b.is_ascii_digit()) { return None; }
            let n = s.parse().ok()?;
            (min..=max).contains(&n).then_some(n)
        }
        let material = match parts.next()? { "L" => Glass::Live, "W" => Glass::Wallpaper, "S" => Glass::Solid, _ => return None };
        let tint_bits = hex(parts.next()?, 8)?;
        if !(0.3..=0.95).contains(&f32::from_bits(tint_bits)) { return None; }
        let flags = hex(parts.next()?, 2)? as u8; // Eight explicitly allocated flags.
        let panel_blur = number(parts.next()?, 0, 30)? as u8;
        let panel_opacity = number(parts.next()?, 0, 100)? as u8;
        let shadow_opacity = number(parts.next()?, 0, 100)? as u8;
        let outline_opacity = number(parts.next()?, 0, 100)? as u8;
        let outline_width = number(parts.next()?, 1, 5)? as u8;
        let animation = match parts.next()? { "S" => MotionStyle::Springy, "C" => MotionStyle::Calm, "I" => MotionStyle::Instant, _ => return None };
        let speed = match parts.next()? { "N" => MotionSpeed::Normal, "R" => MotionSpeed::Relaxed, "S" => MotionSpeed::Snappy, _ => return None };
        let bar_opacity = number(parts.next()?, 0, 100)? as u8;
        let bar_blur = number(parts.next()?, 0, 30)? as u8;
        let frost = number(parts.next()?, 0, 100)? as u8;
        let rim_width = number(parts.next()?, 0, 40)?;
        let rim_strength = number(parts.next()?, 0, 100)?;
        Some(Self { material, tint_bits, flags, panel_blur, panel_opacity, shadow_opacity,
            outline_opacity, outline_width, animation, speed, bar_opacity, bar_blur, frost, rim_width, rim_strength })
    }
}

/// A parsed preview or a local undo snapshot. An undo of SZ1 cannot restore
/// unrelated effects, nor can any import/undo restore the local font or layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeShare {
    palette: PaletteCode,
    style: Option<VisualStyle>,
}

impl ThemeShare {
    pub fn capture(c: &Config, full: bool) -> Self {
        Self { palette: PaletteCode::capture(c), style: full.then(|| VisualStyle::capture(c)) }
    }

    pub fn full(&self) -> bool { self.style.is_some() }

    pub fn palette(&self) -> &PaletteCode { &self.palette }

    /// The preview is built from the same object that Apply will use, never
    /// from a separate parsing or conversion path or the source profile.
    pub fn preview(&self) -> Appearance {
        let mut c = Config::default();
        self.clone().apply(&mut c);
        Appearance::capture(&c)
    }

    pub fn encode(&self) -> String {
        let Some(style) = &self.style else { return self.palette.encode(); };
        // SZ1 retains its historical interpretation of system accent.
        format!("{}-{}", self.palette.encode_version(true), style.encode())
    }

    pub fn parse(raw: &str) -> Option<Self> {
        if raw.len() > 192 { return None; }
        let raw = raw.trim();
        if raw.starts_with("SZ1-") {
            return Some(Self { palette: PaletteCode::parse(raw)?, style: None });
        }
        let mut parts = raw.split('-');
        if parts.next()? != "SZ2" { return None; }
        let theme = match parts.next()? { "A" => Theme::Auto, "D" => Theme::Dark, "L" => Theme::Light, _ => return None };
        let mut colours = <[String; 6]>::default();
        for (i, colour) in colours.iter_mut().enumerate() {
            let hex = parts.next()?;
            if hex == "_" { continue; }
            if i == 0 && hex == "W" {
                *colour = "windows".to_owned();
            } else {
                if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
                *colour = format!("#{hex}");
            }
        }
        let style = VisualStyle::parse(&mut parts)?;
        if parts.next().is_some() { return None; }
        Some(Self { palette: PaletteCode { theme, colours }, style: Some(style) })
    }

    pub fn apply(self, c: &mut Config) {
        self.palette.apply(c);
        if let Some(style) = self.style { style.apply(c); }
    }

    /// Prepare a local reversible transaction without storing the imported
    /// draft text or unrelated settings. No-op application keeps old Undo.
    pub fn previous(&self, c: &Config) -> Option<Self> {
        let previous = Self::capture(c, self.full());
        (previous != *self).then_some(previous)
    }
}

/// A preview is an exact transaction on the current visual scope, not a
/// standing permission to overwrite a different appearance. Undo is the
/// inverse transaction, bound to the exact applied state and a fresh revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transfer {
    expected: ThemeShare,
    next: ThemeShare,
    revision: u64,
}
impl Transfer {
    pub fn new(c: &Config, next: ThemeShare, revision: u64) -> Self {
        Self { expected: ThemeShare::capture(c,next.full()), next, revision }
    }
    pub fn next(&self) -> &ThemeShare { &self.next }
    pub fn full(&self) -> bool { self.next.full() }
    pub fn current(&self, c: &Config, revision: u64) -> bool {
        revision != 0 && revision != u64::MAX && self.revision == revision
            && self.expected == ThemeShare::capture(c,self.full())
    }
    pub fn apply(&self, c: &mut Config, revision: u64) -> bool {
        if !self.current(c,revision) || self.expected == self.next { return false; }
        self.next.clone().apply(c);
        true
    }
    pub fn inverse(&self, c: &Config, new_revision: u64) -> Option<Self> {
        let actual=ThemeShare::capture(c,self.full());
        (actual==self.next && actual!=self.expected && new_revision!=0 && new_revision!=u64::MAX)
            .then(||Self { expected:actual, next:self.expected.clone(), revision:new_revision })
    }
}

/// Separate revisions preserve a legacy colour-only undo across non-colour
/// edits. Explicit workspace/display-profile switches retire both scopes.
#[derive(Clone, Debug)]
pub struct Revisions([u64;2]);
impl Default for Revisions { fn default() -> Self { Self([1,1]) } }
impl Revisions {
    pub fn get(&self, full: bool) -> u64 { self.0[full as usize] }
    fn retire(&mut self, full: bool) {
        let revision=&mut self.0[full as usize];
        *revision=revision.saturating_add(1);
    }
    pub fn retire_all(&mut self) { self.retire(false);self.retire(true); }
    pub fn changed(&mut self, old: &Config, new: &Config) {
        for full in [false,true] {
            if ThemeShare::capture(old,full)!=ThemeShare::capture(new,full) {
                self.retire(full);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Appearance;
    #[test]
    fn only_colours_and_mode_cross_the_boundary() {
        for preset in 0..=9 {
            let mut c = Config::default();
            Appearance::preset(preset).apply(&mut c);
            c.look.font = "private font".into();
            c.general.name = "private name".into();
            let palette = PaletteCode::capture(&c);
            let code = palette.encode();
            assert!(!code.contains("private"));
            let parsed = PaletteCode::parse(&code).unwrap();
            let mut other = Config::default();
            parsed.apply(&mut other);
            assert_eq!(PaletteCode::capture(&other).encode(), code);
            assert!(other.look.font.is_empty());
            assert_eq!(other.bar.pins, Config::default().bar.pins);
        }
    }
    #[test]
    fn invalid_or_trailing_data_is_rejected() {
        for bad in ["SZ1-D-_-_-_-_-_", "SZ1-Z-_-_-_-_-_-_", "SZ1-D-_-_-_-_-_-_-a", "SZ1-D-_-_-_-_-_-00000z", "SZ1-D-_-_-_-_-_-😀ab", &"x".repeat(4096)] {
            assert!(PaletteCode::parse(bad).is_none());
        }
    }
    #[test]
    fn sz2_all_named_visuals_roundtrip_frosted_and_flat_presets() {
        for preset in 0..=15 {
            let mut cfg = Config::default();
            Appearance::preset(preset).apply(&mut cfg);
            cfg.look.font = "local installed font".into();
            let source = ThemeShare::capture(&cfg, true);
            let wire = source.encode();
            assert!(wire.starts_with("SZ2-") && wire.len() <= 192);
            let imported = ThemeShare::parse(&wire).unwrap();
            assert!(imported.full());
            assert_eq!(imported, source);
            assert_eq!(imported.encode(), wire);
            let mut destination = Config::default();
            destination.look.font = "another local font".into();
            let preview = imported.preview();
            imported.apply(&mut destination);
            assert_eq!(destination.look.font, "another local font");
            destination.look.font.clear();
            cfg.look.font.clear();
            assert_eq!(Appearance::capture(&destination), Appearance::capture(&cfg));
            assert_eq!(preview, Appearance::capture(&destination));
        }
    }

    #[test]
    fn export_cannot_carry_local_profiles_and_import_leaves_them_untouched() {
        fn private_profile(marker: &str) -> Config {
            use crate::config::{BatteryPin, HeadsetControlApproval, Seat, TrayGroup};
            let mut c = Config::default();
            c.general.name = format!("{marker} person");
            c.look.font = format!("{marker} font");
            c.bar.avatar = format!("{marker}/picture.png");
            c.bar.pins = Some(vec![format!("{marker} application")]);
            c.bar.start_pins = Some(vec![format!("{marker} start")]);
            c.bar.icons.insert(format!("{marker} app"), format!("{marker}/icon.ico"));
            c.bar.tray_groups.push(TrayGroup { id: 8, icons: vec![format!("{marker} tray")] });
            c.bar.battery_pins.push(BatteryPin { name: marker.into(), id: Some(format!("{marker} accessory")) });
            c.bar.headsetcontrol = Some(HeadsetControlApproval { path: format!("{marker}/tool.exe"), sha256: marker.into() });
            c.search.project_folders.push(format!("{marker}/project"));
            c.feeds.github = format!("{marker} repository");
            c.feeds.calendars.push(format!("https://example.test/{marker}/secret.ics"));
            c.ai.sources.push(format!("{marker}/private.json"));
            c.ai.accounts.insert(format!("{marker} account"), Seat::Panel);
            c.alerts.muted.push(format!("{marker} sender"));
            c.saved_themes.insert(format!("{marker} named theme"), Appearance::capture(&c));
            c.save_workspace(format!("{marker} workspace"));
            c
        }
        let mut source = private_profile("SOURCE-PRIVATE");
        let mut destination = private_profile("DESTINATION-PRIVATE");
        let baseline = ThemeShare::capture(&destination, true);
        let before = destination.clone();
        let visual = Appearance::preset(13);
        visual.apply(&mut source);
        source.look.font = "SOURCE-PRIVATE font".into();
        source.look.accent = "windows".into();
        source.look.tint = 0.7351234;
        source.look.glass = Glass::Wallpaper;
        source.look.style = MotionStyle::Calm;
        source.look.speed = MotionSpeed::Snappy;
        source.look.marquee = false;
        source.look.album_colour = false;
        source.look.compact = false;
        source.look.outline = false;
        source.look.shadow = false;
        source.look.blur = 30;
        source.look.opacity = 0;
        source.look.shadow_opacity = 0;
        source.look.outline_opacity = 77;
        source.look.outline_width = 5;
        source.bar.rim_width = 40;
        source.bar.rim_strength = 100;
        let wire = ThemeShare::capture(&source, true).encode();
        let mut public_only = Config::default();
        ThemeShare::capture(&source, true).apply(&mut public_only);
        assert_eq!(wire, ThemeShare::capture(&public_only, true).encode());
        assert!(!wire.contains("PRIVATE"));
        // Even a raw invalid colour or a malformed saved theme field cannot
        // smuggle an arbitrary string through the exported code.
        source.bar.panel_color = "https://example.test/SOURCE-PRIVATE".into();
        assert!(!ThemeShare::capture(&source, true).encode().contains("PRIVATE"));
        let next = ThemeShare::parse(&wire).unwrap();
        let previous = next.previous(&destination).unwrap();
        assert_eq!(previous, baseline);
        next.clone().apply(&mut destination);
        assert_eq!(ThemeShare::capture(&destination, true), next);
        assert_eq!(destination.look.accent, "windows");
        assert_eq!(destination.look.font, before.look.font);
        assert!(next.previous(&destination).is_none());
        // Unrelated changes after an import are not rolled back.
        destination.general.name = "renamed afterwards".into();
        previous.apply(&mut destination);
        let mut expected = before;
        expected.general.name = "renamed afterwards".into();
        assert_eq!(destination, expected);
    }

    #[test]
    fn legacy_colour_import_and_undo_preserve_material_and_frost() {
        let mut c = Config::default();
        Appearance::preset(14).apply(&mut c);
        let before = c.clone();
        let wire = "SZ1-D-abcdef-_-_-_-_-_";
        let code = ThemeShare::parse(wire).unwrap();
        assert!(!code.full());
        assert_eq!(code.encode(), wire);
        let undo = code.previous(&c).unwrap();
        code.apply(&mut c);
        assert_eq!(c.bar.background_frost, before.bar.background_frost);
        assert_eq!(c.bar.background_blur, before.bar.background_blur);
        assert_eq!(c.bar.background_fade, before.bar.background_fade);
        c.bar.background_frost = 92;
        undo.apply(&mut c);
        let mut expected = before;
        expected.bar.background_frost = 92;
        assert_eq!(c, expected);
    }

    #[test]
    fn sz2_strict_ranges_version_count_and_non_visual_fields() {
        let code = ThemeShare::capture(&Config::default(), true).encode();
        let parts: Vec<_> = code.split('-').collect();
        assert_eq!(parts.len(), 23);
        for (index, bad) in [
            (0,"SZ3"), (1,"X"), (2,"C:/private"), (3,"W"), (7,"ffffff\\"),
            (8,"file://"), (9,"7fc00000"), (9,"00000000"), (9,"7f800000"), (10,"100"),
            (11,"31"), (12,"101"), (13,"-1"), (14,"101"), (15,"0"), (15,"6"),
            (16,"X"), (17,"X"), (18,"101"), (19,"31"), (20,"101"), (21,"41"), (22,"101"),
            (20,"+1"), (20,"０"), (20,"data:"),
        ] {
            let mut broken = parts.clone();
            broken[index] = bad;
            assert!(ThemeShare::parse(&broken.join("-")).is_none(), "{index} {bad}");
        }
        for malformed in [format!("{code}-unknown"), format!("{code}\nhttps://example.test"), parts[..22].join("-"), "x".repeat(193)] {
            assert!(ThemeShare::parse(&malformed).is_none());
        }
        assert!(ThemeShare::parse("SZ1-D-W-_-_-_-_-_").is_none());
    }

    #[test]
    fn exact_preview_and_inverse_reject_edits_workspace_and_aba() {
        let mut c=Config::default();
        let mut from=Config::default();Appearance::preset(13).apply(&mut from);
        let next=ThemeShare::capture(&from,true);
        let mut revisions=Revisions::default();
        let original=c.clone();
        let stale=Transfer::new(&c,next.clone(),revisions.get(true));
        c.look.accent="#ff0000".into();
        revisions.changed(&original,&c);
        assert!(!stale.apply(&mut c,revisions.get(true)));
        let changed=c.clone();c.look.accent.clear();revisions.changed(&changed,&c);
        assert!(!stale.current(&c,revisions.get(true)),"ABA retires preview");
        let preview=Transfer::new(&c,next,revisions.get(true));
        c.general.name="new unrelated name".into();
        revisions.changed(&original,&c);
        assert!(preview.current(&c,revisions.get(true)));
        let before=c.clone();
        assert!(preview.apply(&mut c,revisions.get(true)));
        revisions.changed(&before,&c);
        let undo=preview.inverse(&c,revisions.get(true)).unwrap();
        c.bar.pins=Some(vec!["keep".into()]);
        assert!(undo.current(&c,revisions.get(true)));
        let applied=c.clone();c.bar.background_frost=0;revisions.changed(&applied,&c);
        assert!(!undo.current(&c,revisions.get(true)),"new appearance invalidates undo");
        let changed=c.clone();c.bar.background_frost=applied.bar.background_frost;
        revisions.changed(&changed,&c);
        assert!(!undo.current(&c,revisions.get(true)),"ABA does not restore stale undo");
        let fresh=Transfer::new(&c,ThemeShare::capture(&original,true),revisions.get(true));
        revisions.retire_all(); // A workspace switch with identical visuals.
        assert!(!fresh.current(&c,revisions.get(true)));
        let fresh=Transfer::new(&c,ThemeShare::capture(&original,true),revisions.get(true));
        assert!(fresh.apply(&mut c,revisions.get(true)));
        assert_eq!(c.general.name,"new unrelated name");
        assert_eq!(c.bar.pins.as_deref().unwrap(),["keep"]);
    }

    #[test]
    fn legacy_scope_undo_survives_unrelated_effect_edit_but_not_colour_edit() {
        let mut c=Config::default();
        let mut revisions=Revisions::default();
        let next=ThemeShare::parse("SZ1-D-abcdef-_-_-_-_-_").unwrap();
        let previous=c.clone();let plan=Transfer::new(&c,next,revisions.get(false));
        assert!(plan.apply(&mut c,revisions.get(false)));
        revisions.changed(&previous,&c);
        let undo=plan.inverse(&c,revisions.get(false)).unwrap();
        let applied=c.clone();c.bar.background_frost=83;revisions.changed(&applied,&c);
        assert!(undo.current(&c,revisions.get(false)));
        let changed=c.clone();c.look.accent="#111111".into();revisions.changed(&changed,&c);
        assert!(!undo.current(&c,revisions.get(false)));
    }

}
