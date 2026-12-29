//! Graphics cards: how busy they are and who works them, from how long each of their engines ran for each program.
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};

/// DXGI hardware signature. LUIDs identify adapters only within a Windows boot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Adapter(pub [u32; 4]);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Selection {
    #[default]
    Automatic,
    Card(Adapter),
}
pub fn automatic(selection: &Selection) -> bool {
    *selection == Selection::Automatic
}

/// A fixed choice must still identify precisely one card. Identical signatures
/// are ambiguous, including after a hardware change.
pub fn selected<T: Copy>(selection: Selection, auto: Option<T>, cards: impl Iterator<Item = (Adapter, T)>) -> Option<T> {
    let Selection::Card(key) = selection else { return auto };
    let mut matched = cards.filter_map(|(id, value)| (id == key).then_some(value));
    let first = matched.next()?;
    matched.next().is_none().then_some(first)
}

/// Which card stands for all of them: the busiest, but not a different one with every reading.
#[derive(Default)]
pub struct Choice {
    now: Option<u64>,
    usual: HashMap<u64, f32>,
}
impl Choice {
    /// `cards` with their loads; the first is what counts while nothing goes on.
    pub fn next(&mut self, cards: &[(u64, f32)]) -> Option<u64> {
        self.usual = cards.iter().map(|(id, v)| (*id, self.usual.get(id).map_or(*v, |was| was * 0.7 + v * 0.3))).collect();
        let usual = |id: u64| self.usual[&id];
        let best = cards.iter().map(|c| c.0).reduce(|a, b| if usual(b) > usual(a) { b } else { a })?;
        // One that sleeps gives way to any other that works. Asking for its temperature would wake it up.
        let stays = |now: &u64| self.usual.get(now).is_some_and(|v| usual(best) < if *v < 0.01 { 0.01 } else { v + 0.1 });
        self.now = Some(self.now.filter(stays).unwrap_or(best));
        self.now
    }
    /// Has it had nothing to do lately? Then it may be switched off.
    pub fn sleeps(&self, card: u64) -> bool {
        self.usual.get(&card).is_none_or(|v| *v < 0.01)
    }
}

/// How busy each card was lately. Another one can stand for all at any time, and it has its own past.
#[derive(Default)]
pub struct Past(HashMap<u64, VecDeque<f32>>);
impl Past {
    /// One more reading of all cards. Of each the last `n` are kept, and nothing of one that is gone.
    pub fn next(&mut self, cards: impl Iterator<Item = (u64, f32)>, n: usize) {
        let mut was = std::mem::take(&mut self.0);
        for (id, load) in cards {
            let mut loads = was.remove(&id).unwrap_or_default();
            loads.push_back(load);
            while loads.len() > n {
                loads.pop_front();
            }
            self.0.insert(id, loads);
        }
    }
    pub fn of(&self, card: u64) -> &VecDeque<f32> {
        static NONE: VecDeque<f32> = VecDeque::new();
        self.0.get(&card).unwrap_or(&NONE)
    }
}

#[test]
fn gpu_defaults_preserve_the_old_profile() {
    use crate::config::{Config, Island, PROFILE_FILE};
    let c = Config::parse("[bar]\norder=['cpu','clipboard','pill','apps','status']");
    assert_eq!(PROFILE_FILE, "config.toml");
    assert!(!c.bar.order.contains(&Island::Gpu));
    let text = toml::to_string(&c).unwrap();
    assert!(!text.contains("gpu"));
    let mut chosen = c;
    chosen.bar.gpu = Selection::Card(Adapter([1, 2, 3, 4]));
    chosen.bar.order.push(Island::Gpu);
    assert_eq!(Config::parse(&toml::to_string(&chosen).unwrap()).bar.gpu, chosen.bar.gpu);
}

#[test]
fn fixed_adapter_never_silently_switches() {
    let a = Adapter([1, 2, 3, 4]);
    let b = Adapter([4, 3, 2, 1]);
    assert_eq!(selected(Selection::Card(a), Some(2), [(b, 2), (a, 1)].into_iter()), Some(1));
    assert_eq!(selected(Selection::Card(a), Some(2), [(b, 2)].into_iter()), None);
    assert_eq!(selected(Selection::Card(a), Some(2), [(a, 2), (a, 1)].into_iter()), None);
    assert_eq!(selected(Selection::Automatic, Some(2), [(b, 2), (a, 1)].into_iter()), Some(2));
}
