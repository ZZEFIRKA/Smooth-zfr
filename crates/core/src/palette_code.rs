//! Short portable colour codes. Do not serialize a profile or arbitrary text.
use crate::config::{Config, Theme};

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

    pub fn encode(&self) -> String {
        let mut code = String::from(match self.theme {
            Theme::Auto => "SZ1-A",
            Theme::Dark => "SZ1-D",
            Theme::Light => "SZ1-L",
        });
        for colour in &self.colours {
            code.push('-');
            let hex = colour.trim().trim_start_matches('#');
            if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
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
}
