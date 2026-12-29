//! Touch follows the existing hit-test and action paths. Only a touch gesture
//! scrolls by pixels or asks Windows for the on-screen keyboard.
use super::{App, Button, Field, Grab, Place, Slot, Tick};
use crate::{
    state::{Act, What},
    views::{self, topic},
    win::{self, Touch},
};
use smooth_core::finger::{self, Finger, Lift, Step, Under};
use smooth_platform::wins;
use std::time::{Duration, Instant};

pub(crate) const TOUCH_REST: Duration = Duration::from_secs(4);
const FRAME_MS: u64 = 16;

#[derive(Default)]
pub(crate) struct TouchState {
    contact: Option<Contact>,
    fling: Option<Fling>,
    pub recent: Option<((i32, i32), Instant)>,
    pub keyboard: Option<isize>,
}

impl TouchState {
    pub fn contact_active(&self) -> bool {
        self.contact.is_some()
    }
}

struct Contact {
    input: isize,
    epoch: u64,
    from: (i32, i32),
    finger: Finger,
    target: Option<Target>,
    /// What was pressed. A tap cannot activate a replacement row.
    button: Option<ButtonAt>,
    /// A hold is meaningful only where the existing UI has a context action.
    holds_menu: bool,
    felt: bool,
}

#[derive(Clone)]
struct Target {
    slot: Slot,
    what: What,
    key: views::Key,
}

#[derive(PartialEq)]
struct ButtonAt {
    place: Place,
    label: String,
    action: std::mem::Discriminant<Act>,
    field: Option<Field>,
    drag: Option<String>,
    search: Option<crate::search_identity::PressKey>,
}

struct Fling {
    input: isize,
    epoch: u64,
    target: Target,
    motion: Momentum,
}

struct Momentum {
    started: Instant,
    last: Instant,
    speed: f32,
}

impl Momentum {
    fn new(now: Instant, speed: f32) -> Self {
        Self { started: now, last: now, speed }
    }

    fn step(&mut self, now: Instant) -> Option<f32> {
        if self.speed.abs() < 24.0 || now.saturating_duration_since(self.started) >= Duration::from_millis(650) {
            return None;
        }
        let seconds = now.saturating_duration_since(self.last).as_secs_f32();
        // An obscured/paused window never catches up by jumping several rows.
        let decay = (-7.0 * seconds).exp();
        let delta = self.speed * (1.0 - (-7.0 * seconds.min(0.032)).exp()) / 7.0;
        self.last = now;
        self.speed *= decay;
        Some(delta)
    }
}

impl Target {
    fn current(&self, app: &App, n: usize) -> bool {
        app.screens[n].surface(self.slot).is_some_and(|s| s.what == self.what) && views::key(&app.st, &self.what) == self.key
    }
}

impl App {
    fn touch_button(&self, n: usize, slot: Slot, place: Place) -> Option<ButtonAt> {
        let (spot, _) = self.screens[n].spot(slot, place)?;
        Some(ButtonAt {
            place,
            label: spot.label.clone(),
            action: std::mem::discriminant(&spot.act),
            field: self.st.field_for_action(&spot.act),
            drag: spot.drag.clone(),
            search: crate::search_identity::pointer_key(&self.st, self.screens[n].m.id, slot, spot, self.search_menu_for(slot)),
        })
    }

    fn same_touch_target(&self, touch: &Contact, n: usize) -> bool {
        if touch.epoch != win::display_epoch() {
            return false;
        }
        let screen = &self.screens[n];
        let (x, y) = screen.point(touch.from.0, touch.from.1);
        match (touch.target.as_ref(), screen.hit(&self.st, x, y)) {
            (Some(target), Some((slot, place))) if slot == target.slot && target.current(self, n) => place.and_then(|p| self.touch_button(n, slot, p)) == touch.button,
            (None, None) => true,
            _ => false,
        }
    }

    pub(super) fn touch_input(&mut self, h: isize, kind: Touch, at: (i32, i32)) {
        if !self.visible || self.run.hands_off {
            return;
        }
        let Some(n) = self.index(h) else {
            return;
        };
        let now = Instant::now();
        let point = self.screens[n].point(at.0, at.1);
        let desktop = (self.screens[n].m.x + at.0, self.screens[n].m.y + at.1);
        if kind == Touch::Down {
            let stopping = self.touch.fling.as_ref().is_some_and(|f| {
                f.input == h && f.target.current(self, n) && self.screens[n].surface(f.target.slot).and_then(|s| s.local(point.0, point.1).map(|(x, y)| s.page.touch_list(x, y))).unwrap_or(false)
            });
            self.end_touch();
            if !matches!(self.grab, Grab::None) || win::captured() {
                return;
            }
            self.touch.recent = Some((desktop, now));
            self.last = desktop;
            self.at_the_edge(n);
            self.point(n, None);
            self.cancel(Tick::Unhover);
            let hit = self.screens[n].hit(&self.st, point.0, point.1);
            let target = hit.and_then(|(slot, _)| {
                let what = self.screens[n].surface(slot)?.what.clone();
                Some(Target { slot, key: views::key(&self.st, &what), what })
            });
            let button = hit.and_then(|(slot, place)| self.touch_button(n, slot, place?));
            let spot = hit.and_then(|(slot, place)| self.screens[n].spot(slot, place?));
            let under = if stopping {
                Under::Moving
            } else if spot.is_some_and(|(s, _)| matches!(s.act, Act::Slide(_))) {
                Under::Slider
            } else if hit.is_some_and(|(slot, _)| self.is_island(n, slot)) {
                Under::Bar
            } else {
                Under::Page
            };
            let holds_menu = !stopping
                && (spot.is_some_and(|(s, _)| !matches!(s.alt, Act::None))
                    || hit.is_some_and(|(slot, _)| self.is_island(n, slot))
                    || hit.is_none() && self.screens[n].edge_strip_at(&self.st, point.0, point.1));
            let mut contact = Contact { input: h, epoch: win::display_epoch(), from: at, finger: Finger::down(under, point, now), target, button, holds_menu, felt: false };
            if !stopping {
                self.touch_feel(n, &mut contact, Some(point));
            }
            if holds_menu {
                self.later(Tick::TouchHold, finger::HOLD.as_millis() as u64);
            }
            self.touch.contact = Some(contact);
            return;
        }
        let Some(mut contact) = self.touch.contact.take() else {
            return;
        };
        if contact.input != h {
            self.touch.contact = Some(contact);
            return;
        }
        if kind == Touch::Lost || contact.epoch != win::display_epoch() {
            self.stop_contact(contact);
            return;
        }
        self.touch.recent = Some((desktop, now));
        match kind {
            Touch::Move => {
                let step = contact.finger.moved(point, now);
                if !contact.finger.resting() {
                    self.cancel(Tick::TouchHold);
                    self.touch_feel(n, &mut contact, None);
                }
                match step {
                    Step::Nothing => (),
                    Step::Take if self.same_touch_target(&contact, n) => {
                        self.press(h, Button::Left, contact.from.0, contact.from.1, None);
                        self.moved(h, at.0, at.1);
                    }
                    Step::Take => contact.finger.spend(),
                    Step::Follow => self.moved(h, at.0, at.1),
                    Step::Scroll(delta) => {
                        if let Some(target) = &contact.target {
                            let from = self.screens[n].point(contact.from.0, contact.from.1);
                            if self.touch_can_scroll(n, target, from) {
                                self.touch_scroll(n, target, delta);
                            }
                        }
                    }
                }
                self.touch.contact = Some(contact);
            }
            Touch::Up => {
                self.cancel(Tick::TouchHold);
                self.touch_feel(n, &mut contact, None);
                match contact.finger.lift(now) {
                    Lift::Tap if contact.finger.inside_tap(point) && self.same_touch_target(&contact, n) => {
                        let field = contact.button.and_then(|b| b.field);
                        self.touch_click(h, Button::Left, contact.from);
                        if let Some(field) = field.filter(|f| !matches!(f, Field::CustomShortcut(_))) {
                            if self.st.field == Some(field) && wins::foreground() == h && (self.touch.keyboard == Some(h) || win::keyboard(h, true).is_ok()) {
                                self.touch.keyboard = Some(h);
                            }
                        }
                    }
                    Lift::Drop => self.release(h, Button::Left, at.0, at.1, None),
                    Lift::Push(speed) if !self.motion.reduced => {
                        if let Some(target) = contact.target.filter(|t| {
                            let from = self.screens[n].point(contact.from.0, contact.from.1);
                            self.touch_can_scroll(n, t, from)
                        }) {
                            self.touch.fling = Some(Fling { input: h, epoch: contact.epoch, target, motion: Momentum::new(now, speed) });
                            self.after(Tick::TouchFling, FRAME_MS);
                        }
                    }
                    _ => {}
                }
                self.touch_gone(n);
            }
            Touch::Down | Touch::Lost => {}
        }
    }

    pub(crate) fn touch_hold(&mut self) {
        let Some(mut contact) = self.touch.contact.take() else {
            return;
        };
        if let Some(n) = self.index(contact.input) {
            if contact.holds_menu && contact.finger.resting() && self.same_touch_target(&contact, n) {
                self.touch_feel(n, &mut contact, None);
                contact.finger.spend();
                self.touch_click(contact.input, Button::Right, contact.from);
                self.touch_gone(n);
            }
        }
        self.touch.contact = Some(contact);
    }

    pub(crate) fn touch_fling(&mut self) {
        let Some(mut fling) = self.touch.fling.take() else {
            return;
        };
        let Some(n) = self.index(fling.input) else {
            return;
        };
        if !self.visible || self.motion.reduced || !win::display_inputs_current() || fling.epoch != win::display_epoch() || !fling.target.current(self, n) {
            return;
        }
        if let Some(by) = fling.motion.step(Instant::now()) {
            if self.touch_scroll(n, &fling.target, by) {
                self.touch.fling = Some(fling);
                self.after(Tick::TouchFling, FRAME_MS);
            }
        }
    }

    fn touch_can_scroll(&self, n: usize, target: &Target, point: (f32, f32)) -> bool {
        target.current(self, n) && self.screens[n].surface(target.slot).is_some_and(|s| s.local(point.0, point.1).is_some_and(|(x, y)| s.page.touch_list(x, y)))
    }

    fn touch_scroll(&mut self, n: usize, target: &Target, delta: f32) -> bool {
        matches!(self.screens[n].with(&self.st, self.motion, target.slot, |cx, surface| { surface.page.touch_scroll(cx, &target.what, delta) }), Some(Ok(true)))
    }

    fn touch_click(&mut self, h: isize, button: Button, (x, y): (i32, i32)) {
        self.press(h, button, x, y, None);
        if !matches!(self.grab, Grab::None) {
            self.release(h, button, x, y, None);
        }
    }

    fn touch_feel(&mut self, n: usize, c: &mut Contact, point: Option<(f32, f32)>) {
        if c.felt == point.is_some() {
            return;
        }
        c.felt = point.is_some();
        if let (Some(t), Some(button)) = (&c.target, &c.button) {
            if t.current(self, n) {
                self.feel(n, t.slot, button.place, point);
            }
        }
    }

    fn touch_gone(&mut self, n: usize) {
        self.point(n, None);
        if self.soft {
            self.later(Tick::Unhover, TOUCH_REST.as_millis() as u64);
        }
    }

    fn stop_contact(&mut self, mut contact: Contact) {
        self.cancel(Tick::TouchHold);
        if let Some(n) = self.index(contact.input) {
            self.touch_feel(n, &mut contact, None);
            if contact.finger.dragging() {
                if win::captured() {
                    win::capture(None);
                }
                self.let_go();
            }
            self.touch_gone(n);
        }
    }

    pub(super) fn end_touch(&mut self) {
        if let Some(contact) = self.touch.contact.take() {
            self.stop_contact(contact);
        }
        self.touch.fling = None;
        self.cancel(Tick::TouchFling);
    }

    pub(crate) fn reset_touch(&mut self) {
        self.end_touch();
        self.close_touch_keyboard();
        self.touch.recent = None;
    }

    pub(super) fn keyboard_bounds(&mut self, h: isize, bounds: Option<(i32, i32, i32, i32)>) {
        if let Some(n) = self.index(h) {
            self.screens[n].touch_keyboard(bounds);
            self.dirty |= topic::VIEW;
        }
    }

    pub(super) fn close_touch_keyboard(&mut self) {
        if let Some(h) = self.touch.keyboard.take() {
            let _ = win::keyboard(h, false);
            self.keyboard_bounds(h, None);
        }
    }
}

#[test]
fn momentum_slows_and_does_not_make_up_for_pauses() {
    let now = Instant::now();
    for direction in [-1.0, 1.0] {
        let mut momentum = Momentum::new(now, 300.0 * direction);
        let first = momentum.step(now + Duration::from_millis(16)).unwrap() * direction;
        let second = momentum.step(now + Duration::from_millis(32)).unwrap() * direction;
        assert!(first > second && second > 0.0);
        let resumed = momentum.step(now + Duration::from_millis(400)).unwrap() * direction;
        assert!(resumed < first * 2.0);
        assert!(momentum.step(now + Duration::from_secs(1)).is_none());
    }
}
