//! Ordering of the existing eight Quick tiles. No dynamic actions or hardware.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[repr(u8)]
pub enum Tile {
    Quiet,
    Focus,
    Theme,
    Screenshot,
    ColourPicker,
    NightLight,
    Cast,
    Accessibility,
}

pub const DEFAULT: [Tile; 8] = [
    Tile::Quiet, Tile::Focus, Tile::Theme, Tile::Screenshot,
    Tile::ColourPicker, Tile::NightLight, Tile::Cast, Tile::Accessibility,
];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Order(Vec<Tile>);

impl Order {
    fn validated(&self) -> Option<[Tile; 8]> {
        let items: [Tile; 8] = self.0.as_slice().try_into().ok()?;
        let mut seen = [false; 8];
        for tile in items {
            if std::mem::replace(&mut seen[tile as usize], true) { return None; }
        }
        Some(items)
    }

    pub fn effective(&self) -> [Tile; 8] { self.validated().unwrap_or(DEFAULT) }
    pub fn is_default(&self) -> bool { self.effective() == DEFAULT }

    pub fn move_tile(&mut self, rendered: [Tile; 8], tile: Tile, later: bool) -> bool {
        let mut order = self.effective();
        if order != rendered { return false; }
        let Some(index) = order.iter().position(|t| *t == tile) else { return false; };
        let next = if later { index.checked_add(1).filter(|n| *n < order.len()) } else { index.checked_sub(1) };
        let Some(next) = next else { return false; };
        order.swap(index, next);
        self.0 = if order == DEFAULT { vec![] } else { order.to_vec() };
        true
    }

    pub fn reset(&mut self, rendered: [Tile; 8]) {
        if self.effective() == rendered { self.0.clear(); }
    }

    /// The stable reader cannot use this new local preference, but can keep
    /// the untouched profile backup. Accept only default or an exact order.
    pub(crate) fn valid_roll_back_value(value: toml::Value) -> bool {
        value.try_into::<Self>().is_ok_and(|order| order.0.is_empty() || order.validated().is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_existing_quick_tile_order_rejects_stale_or_invalid_moves() {
        let mut order = Order::default();
        assert_eq!(order.effective(), DEFAULT);
        assert!(order.is_default());
        assert!(!order.move_tile(DEFAULT, Tile::Quiet, false));
        assert!(order.move_tile(DEFAULT, Tile::Quiet, true));
        let changed = order.effective();
        assert_eq!(changed[..2], [Tile::Focus, Tile::Quiet]);
        assert!(!order.move_tile(DEFAULT, Tile::Quiet, true));
        order.reset(DEFAULT);
        assert_eq!(order.effective(), changed);
        assert!(order.move_tile(changed, Tile::Quiet, false));
        assert!(order.0.is_empty());
        assert_eq!(Order(vec![Tile::Quiet;8]).effective(), DEFAULT);
        assert_eq!(Order(vec![Tile::Cast, Tile::Quiet]).effective(), DEFAULT);
        use toml::Value::{Array, String as Text};
        assert!(Order::valid_roll_back_value(Array(vec![])));
        assert!(!Order::valid_roll_back_value(Array(vec![Text("quiet".into());8])));
        let affected=Order(DEFAULT.to_vec());
        assert!(Order::valid_roll_back_value(toml::Value::try_from(affected).unwrap()));

    }
}
