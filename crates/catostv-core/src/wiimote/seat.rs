//! All connected Wii Remotes together.
//!
//! Every remote has its own [`Engine`] and its own buttons. They share one
//! screen, one keyboard and one pointer, so this is where it is decided
//! whose hand is shown, and where a key two of them hold is only let go of
//! when both have.

use super::action::PadButton;
use super::config::Config;
use super::engine::{Capture, Engine, MouseButton, Out, Screen};
use crate::uinput::Front;
use std::collections::HashMap;

/// A connected remote, 1 to [`MAX`]: also its player light and controller.
pub type Id = u8;

/// The remote has four player lights.
pub const MAX: Id = 4;

/// The remote that shows the hand keeps it this long after it lost the bar.
const KEEP_SECS: f64 = 1.0;

/// Something that is down for as long as anyone holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Shared {
    Key(u16),
    Mouse(MouseButton),
    /// Every remote has its own game controller.
    Pad(Id, PadButton),
}

struct Remote {
    id: Id,
    engine: Engine,
    /// When it last saw the bar.
    saw_bar: f64,
}

pub struct Seat {
    config: Config,
    screen: Screen,
    capture: Capture,
    remotes: Vec<Remote>,
    owner: Option<Id>,
    /// Where a hand that is gone left the pointer. CatosTV hides it there; an
    /// app would show it.
    left: Option<(f64, f64)>,
    /// How many buttons hold it, on all remotes.
    down: HashMap<Shared, u8>,
}

/// What to do, and for which remote (rumble, controller).
pub type Outs = Vec<(Id, Out)>;

impl Seat {
    pub fn new(config: Config, screen: Screen) -> Self {
        Self {
            config,
            screen,
            capture: Capture::Off,
            remotes: Vec::new(),
            owner: None,
            left: None,
            down: HashMap::new(),
        }
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn is_empty(&self) -> bool {
        self.remotes.is_empty()
    }

    pub fn ids(&self) -> Vec<Id> {
        self.remotes.iter().map(|r| r.id).collect()
    }

    pub fn engine(&self, id: Id) -> Option<&Engine> {
        self.remotes.iter().find(|r| r.id == id).map(|r| &r.engine)
    }

    pub fn owner(&self) -> Option<Id> {
        self.owner
    }

    /// A remote connected. It gets the first free number; `None` when there
    /// are [`MAX`] already.
    pub fn connect(&mut self, now: f64) -> Option<Id> {
        let id = (1..=MAX).find(|n| self.remotes.iter().all(|r| r.id != *n))?;
        let mut engine = Engine::new(self.config.clone(), self.screen.clone(), now);
        engine.capture(self.capture, now);
        if self.owner.is_none() {
            self.owner = Some(id);
            engine.take_the_hand(self.left.take(), now);
        } else {
            engine.give_the_hand(now);
        }
        self.remotes.push(Remote {
            id,
            engine,
            saw_bar: f64::NEG_INFINITY,
        });
        Some(id)
    }

    /// A remote is gone: everything it held is let go of.
    pub fn disconnect(&mut self, id: Id, now: f64) -> Outs {
        let Some(i) = self.remotes.iter().position(|r| r.id == id) else {
            return Vec::new();
        };
        let mut gone = self.remotes.remove(i);
        let outs = gone.engine.disconnect(now);
        let mut outs = self.shared(id, outs);
        if self.owner == Some(id) {
            self.owner = None;
            self.left = gone.engine.leave_pointer();
            outs.extend(self.choose(now));
        }
        outs
    }

    /// Input for one remote.
    pub fn with(&mut self, id: Id, now: f64, input: impl FnOnce(&mut Engine) -> Vec<Out>) -> Outs {
        let Some(r) = self.remotes.iter_mut().find(|r| r.id == id) else {
            return Vec::new();
        };
        let outs = input(&mut r.engine);
        if r.engine.sees_bar() {
            r.saw_bar = now;
        }
        let mut outs = self.shared(id, outs);
        outs.extend(self.choose(now));
        outs
    }

    fn all(&mut self, mut f: impl FnMut(&mut Engine) -> Vec<Out>) -> Outs {
        let outs: Vec<(Id, Vec<Out>)> = self
            .remotes
            .iter_mut()
            .map(|r| (r.id, f(&mut r.engine)))
            .collect();
        outs.into_iter()
            .flat_map(|(id, o)| self.shared(id, o))
            .collect()
    }

    pub fn configure(&mut self, config: Config, now: f64) -> Outs {
        if self.config == config {
            return Vec::new();
        }
        self.config = config.clone();
        self.all(|e| e.configure(&config, now))
    }

    /// Back to the profiles the settings say ([`Engine::unpick`]).
    pub fn unpick(&mut self, now: f64) -> Outs {
        self.all(|e| e.unpick(now))
    }

    /// The shell started again and knows nothing of the hand.
    pub fn show_again(&mut self) -> Outs {
        self.all(|e| e.show_again())
    }

    pub fn screen(&mut self, screen: Screen, now: f64) -> Outs {
        if self.screen == screen {
            return Vec::new();
        }
        self.screen = screen.clone();
        // Settings is not in front any more: nobody is listening.
        let mut outs = match screen.front {
            Front::Shell => Vec::new(),
            _ => self.capture(Capture::Off, now),
        };
        outs.extend(self.all(|e| e.screen(&screen, now)));
        if self.remotes.is_empty() && screen.front != Front::Shell && self.left.take().is_some() {
            outs.push((1, Out::Park));
        }
        outs
    }

    /// A hand that is gone left the pointer on CatosTV's own screen: the next
    /// app must not show it.
    pub fn left_pointer(&self) -> bool {
        self.left.is_some()
    }

    pub fn current_screen(&self) -> &Screen {
        &self.screen
    }

    pub fn capture(&mut self, capture: Capture, now: f64) -> Outs {
        if self.capture == capture {
            return Vec::new();
        }
        self.capture = capture;
        self.all(|e| e.capture(capture, now))
    }

    pub fn current_capture(&self) -> Capture {
        self.capture
    }

    pub fn tick(&mut self, now: f64) -> Outs {
        for r in &mut self.remotes {
            if r.engine.sees_bar() {
                r.saw_bar = now;
            }
        }
        let mut outs = self.all(|e| e.tick(now));
        outs.extend(self.choose(now));
        outs
    }

    pub fn next_deadline(&self) -> Option<f64> {
        self.remotes
            .iter()
            .filter_map(|r| r.engine.next_deadline())
            .min_by(f64::total_cmp)
    }

    /// Whose hand is on the screen: the remote whose button was pressed
    /// last, of those that see the bar. Pointing with a second remote takes
    /// over only when the first one points elsewhere.
    fn choose(&mut self, now: f64) -> Outs {
        let sees = |r: &Remote| now - r.saw_bar < KEEP_SECS;
        let owner = self.remotes.iter().find(|r| Some(r.id) == self.owner);
        let best = self.remotes.iter().max_by(|a, b| {
            let key = |r: &Remote| (sees(r), r.engine.pressed_at(), Some(r.id) == self.owner);
            let (a, b) = (key(a), key(b));
            a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2))
        });
        let Some(best) = best else {
            self.owner = None;
            return Vec::new();
        };
        let keep = owner.is_some_and(|o| {
            o.id == best.id
                || sees(o) == sees(best) && o.engine.pressed_at() >= best.engine.pressed_at()
        });
        if keep {
            return Vec::new();
        }
        let id = best.id;
        let old = self.owner.replace(id);
        // The old hand goes before the new one comes.
        let mut outs = Vec::new();
        if let Some(r) = self.remotes.iter_mut().find(|r| Some(r.id) == old) {
            let (id, o) = (r.id, r.engine.give_the_hand(now));
            self.left = r.engine.leave_pointer();
            outs = self.shared(id, o);
        }
        if let Some(r) = self.remotes.iter_mut().find(|r| r.id == id) {
            let o = r.engine.take_the_hand(self.left.take(), now);
            outs.extend(self.shared(id, o));
        }
        outs
    }

    /// Keys and mouse buttons belong to everyone: down with the first, up
    /// with the last.
    fn shared(&mut self, id: Id, outs: Vec<Out>) -> Outs {
        outs.into_iter()
            .filter(|o| {
                let (what, pressed) = match o {
                    Out::Key { code, down } => (Shared::Key(*code), *down),
                    Out::Mouse { button, down } => (Shared::Mouse(*button), *down),
                    Out::Pad { button, down } => (Shared::Pad(id, *button), *down),
                    _ => return true,
                };
                let n = self.down.entry(what).or_insert(0);
                if pressed {
                    *n = n.saturating_add(1);
                    *n == 1
                } else {
                    let was = *n;
                    *n = n.saturating_sub(1);
                    was == 1
                }
            })
            .map(|o| (id, o))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::action::Action;
    use super::super::bindings::Trigger;
    use super::super::button::Button;
    use super::super::device::Node;
    use super::super::engine::WAY_HOME_SECS;
    use super::super::profile::Builtin;
    use super::super::sim::{Remote as Sim, Room};
    use super::*;
    use crate::cursor::KEY_ENTER;
    use crate::ipc::ShellCommand;

    struct Rig {
        seat: Seat,
        room: Room,
        now: f64,
    }

    fn android() -> Screen {
        Screen {
            front: Front::Android,
            ..Screen::default()
        }
    }

    impl Rig {
        fn new(screen: Screen) -> Self {
            Self {
                seat: Seat::new(Config::default(), screen),
                room: Room::default(),
                now: 1.0,
            }
        }

        /// Both remotes report for a while.
        fn run(&mut self, remotes: &[(Id, &Sim)], secs: f64) -> Outs {
            let mut outs = Vec::new();
            for _ in 0..(secs / 0.01).round() as usize {
                self.now += 0.01;
                for (id, sim) in remotes {
                    let dots = sim.dots(&self.room);
                    let now = self.now;
                    outs.extend(self.seat.with(*id, now, |e| {
                        e.accel(sim.accel(), 0.0);
                        let before = *e.tracker().camera();
                        for (i, (x, y)) in dots.into_iter().enumerate() {
                            e.camera_axis(0x10 + 2 * i as u16, x);
                            e.camera_axis(0x11 + 2 * i as u16, y);
                        }
                        // The kernel only tells what has changed.
                        if *e.tracker().camera() != before {
                            return e.camera_frame(now);
                        }
                        match e.next_deadline() {
                            Some(t) if t <= now => e.tick(now),
                            _ => Vec::new(),
                        }
                    }));
                }
            }
            outs
        }

        fn button(&mut self, id: Id, b: Button, down: bool) -> Outs {
            self.now += 0.05;
            let now = self.now;
            self.seat.with(id, now, |e| e.button(b, down, now))
        }

        /// Only time passes.
        fn wait(&mut self, secs: f64) -> Outs {
            let end = self.now + secs;
            let mut outs = Vec::new();
            while let Some(t) = self.seat.next_deadline().filter(|t| *t <= end) {
                self.now = t.max(self.now + 0.001);
                outs.extend(self.seat.tick(self.now));
            }
            self.now = self.now.max(end);
            outs
        }
    }

    #[test]
    fn four_remotes_get_the_first_free_number() {
        let mut rig = Rig::new(Screen::default());
        let ids: Vec<_> = (0..5).map(|_| rig.seat.connect(1.0)).collect();
        assert_eq!(ids, [Some(1), Some(2), Some(3), Some(4), None]);
        rig.seat.disconnect(2, 2.0);
        assert_eq!(rig.seat.connect(3.0), Some(2));
        assert_eq!(rig.seat.disconnect(9, 3.0), vec![]);
    }

    #[test]
    fn a_key_two_remotes_hold_stays_down_until_both_let_go() {
        let mut rig = Rig::new(android());
        rig.seat.connect(1.0);
        rig.seat.connect(1.0);
        let key = |down| {
            vec![Out::Key {
                code: KEY_ENTER,
                down,
            }]
        };
        let did = |outs: Outs| outs.into_iter().map(|(_, o)| o).collect::<Vec<_>>();
        assert_eq!(did(rig.button(1, Button::A, true)), key(true));
        assert_eq!(did(rig.button(2, Button::A, true)), vec![]);
        assert_eq!(did(rig.button(1, Button::A, false)), vec![]);
        assert_eq!(did(rig.button(2, Button::A, false)), key(false));
        // One of them runs out of battery while it is held.
        assert_eq!(did(rig.button(2, Button::A, true)), key(true));
        assert_eq!(did(rig.button(1, Button::A, true)), vec![]);
        assert_eq!(did(rig.seat.disconnect(2, 9.0)), vec![]);
        assert_eq!(did(rig.seat.disconnect(1, 9.0)), key(false));
        assert!(rig.seat.is_empty());
        assert_eq!(rig.seat.next_deadline(), None);
    }

    #[test]
    fn every_remote_is_its_own_game_controller() {
        let mut rig = Rig::new(Screen {
            front: Front::App,
            app: Some("game".into()),
            ..Screen::default()
        });
        rig.seat.configure(
            Config {
                profile: Builtin::Game.id().into(),
                ..Config::default()
            },
            1.0,
        );
        rig.seat.connect(1.0);
        rig.seat.connect(1.0);
        assert_eq!(rig.button(1, Button::Two, true).len(), 1);
        assert_eq!(rig.button(2, Button::Two, true).len(), 1);
        assert_eq!(rig.button(1, Button::Two, false).len(), 1);
    }

    #[test]
    fn there_is_one_hand_and_the_last_button_decides_whose() {
        let mut rig = Rig::new(Screen::default());
        rig.seat.connect(1.0);
        rig.seat.connect(1.0);
        let (mut a, mut b) = (Sim::default(), Sim::default());
        a.aim_at(&rig.room, 0.3, 0.5);
        b.aim_at(&rig.room, 0.7, 0.5);
        let movers = |outs: &Outs| {
            let mut ids: Vec<Id> = outs
                .iter()
                .filter(|(_, o)| matches!(o, Out::Move { .. }))
                .map(|(id, _)| *id)
                .collect();
            ids.dedup();
            ids
        };
        let outs = rig.run(&[(1, &a), (2, &b)], 0.5);
        assert_eq!(movers(&outs), [1]);
        // Its A would press what the first one has selected: it only brings
        // the hand. Then it presses.
        let shell = |outs: &Outs| {
            outs.iter()
                .filter(|(_, o)| matches!(o, Out::Shell(_) | Out::Mouse { .. }))
                .count()
        };
        let mut outs = rig.button(2, Button::A, true);
        assert!(outs.contains(&(2, Out::Rumble(40))));
        assert_eq!(movers(&outs), [2], "at once, without moving");
        outs.extend(rig.button(2, Button::A, false));
        outs.extend(rig.run(&[(1, &a), (2, &b)], 0.5));
        assert_eq!(movers(&outs), [2], "a press takes the hand over");
        assert_eq!(shell(&outs), 0, "{outs:?}");
        let mut outs = rig.button(2, Button::A, true);
        outs.extend(rig.button(2, Button::A, false));
        assert_eq!(shell(&outs), 2, "a click: {outs:?}");
        assert_eq!(rig.seat.owner(), Some(2));
        assert!(rig.seat.engine(1).unwrap().hand().is_none());
        assert!(rig.seat.engine(1).unwrap().camera_wanted(rig.now));
        // The second is put down facing the sofa: the first one goes on.
        b.yaw = 3.0;
        a.aim_at(&rig.room, 0.4, 0.5);
        rig.run(&[(1, &a), (2, &b)], 2.0);
        assert_eq!(rig.seat.owner(), Some(1));
        assert!(rig.seat.engine(1).unwrap().hand().is_some());
        // And when that one is switched off, nobody has it.
        rig.seat.disconnect(1, rig.now);
        assert_eq!(rig.seat.owner(), Some(2));
    }

    #[test]
    fn a_remote_that_was_moved_has_its_hand_ready() {
        let mut rig = Rig::new(Screen::default());
        rig.seat.connect(1.0);
        rig.seat.connect(1.0);
        let (mut a, mut b) = (Sim::default(), Sim::default());
        a.aim_at(&rig.room, 0.3, 0.5);
        b.aim_at(&rig.room, 0.7, 0.5);
        rig.run(&[(1, &a), (2, &b)], 0.5);
        // The first one's hand rests, and the second takes over.
        rig.run(&[(1, &a), (2, &b)], 8.0);
        assert!(rig.seat.engine(1).unwrap().hand().is_none());
        rig.button(2, Button::Minus, true);
        rig.button(2, Button::Minus, false);
        assert_eq!(rig.seat.owner(), Some(2));
        // Then the first one is taken up again. Its volume button brings its
        // hand along.
        a.aim_at(&rig.room, 0.4, 0.4);
        rig.run(&[(1, &a), (2, &b)], 0.5);
        assert!(rig.seat.engine(1).unwrap().hand().is_none());
        rig.button(1, Button::Minus, true);
        assert_eq!(rig.seat.owner(), Some(1));
        assert!(rig.seat.engine(1).unwrap().hand().is_some());
        assert!(rig.seat.engine(2).unwrap().hand().is_none());
        // Its A does so even if it was not moved since.
        rig.button(1, Button::Minus, false);
        rig.run(&[(1, &a), (2, &b)], 8.0);
        rig.button(2, Button::Minus, true);
        rig.button(2, Button::Minus, false);
        rig.button(1, Button::A, true);
        assert!(rig.seat.engine(1).unwrap().hand().is_some());
    }

    #[test]
    fn a_remote_that_looks_at_a_lamp_does_not_point() {
        let mut rig = Rig::new(Screen::default());
        rig.seat.connect(1.0);
        rig.seat.connect(1.0);
        let (mut a, mut b) = (Sim::default(), Sim::default());
        a.aim_at(&rig.room, 0.5, 0.5);
        b.yaw = 0.8;
        rig.room.others = vec![[2.6, 0.0, 0.0]];
        rig.run(&[(1, &a), (2, &b)], 0.5);
        assert_eq!(rig.seat.engine(2).unwrap().tracker().signal().0, 1);
        let mut outs = rig.button(2, Button::A, true);
        outs.extend(rig.button(2, Button::A, false));
        assert_eq!(outs, [(2, Out::Shell(ShellCommand::NavOk))]);
        rig.run(&[(1, &a), (2, &b)], 0.2);
        assert_eq!(rig.seat.owner(), Some(1), "its hand stays");
    }

    #[test]
    fn an_app_opens_under_the_hand_that_points() {
        let mut rig = Rig::new(Screen::default());
        rig.seat.connect(1.0);
        rig.seat.connect(1.0);
        let (mut a, mut b) = (Sim::default(), Sim::default());
        a.aim_at(&rig.room, 0.3, 0.5);
        b.aim_at(&rig.room, 0.7, 0.5);
        rig.run(&[(1, &a), (2, &b)], 0.5);
        rig.button(2, Button::Minus, true);
        rig.button(2, Button::Minus, false);
        rig.run(&[(1, &a), (2, &b)], 0.2);
        assert_eq!(rig.seat.owner(), Some(2));
        let app = Screen {
            front: Front::App,
            app: Some("firefox".into()),
            mouse: true,
            ..Screen::default()
        };
        let now = rig.now;
        let mut outs = rig.seat.screen(app, now);
        outs.extend(rig.run(&[(1, &a), (2, &b)], 0.2));
        assert!(!outs.iter().any(|(_, o)| *o == Out::Park), "{outs:?}");
        assert!(rig.seat.engine(2).unwrap().hand().is_some());
    }

    fn in_app(app: &str, mouse: bool) -> Screen {
        Screen {
            front: Front::App,
            app: Some(app.into()),
            mouse,
            ..Screen::default()
        }
    }

    /// Where the pointer lies after all of this, unless it is out of sight.
    fn pointer(outs: &Outs, was: Option<(f64, f64)>) -> Option<(f64, f64)> {
        outs.iter().fold(was, |at, (_, o)| match o {
            Out::Move { x, y } => Some((*x, *y)),
            Out::Park => None,
            _ => at,
        })
    }

    /// CatosTV draws the hand itself and leaves the pointer where it is. An
    /// app would show it there, whoever opened it.
    #[test]
    fn the_pointer_is_put_away_whoever_moved_it() {
        type Then = fn(&mut Rig, &Sim, &Sim) -> Outs;
        let mut cases: Vec<(&str, Then)> = Vec::new();
        cases.push(("the same remote", |rig, _, _| {
            let mut outs = rig.button(1, Button::Down, true);
            outs.extend(rig.button(1, Button::Down, false));
            outs
        }));
        cases.push(("another one", |rig, a, b| {
            let mut outs = rig.run(&[(1, a), (2, b)], 2.0);
            outs.extend(rig.button(2, Button::Down, true));
            outs.extend(rig.button(2, Button::Down, false));
            outs.extend(rig.run(&[(1, a), (2, b)], 0.2));
            assert_eq!(rig.seat.owner(), Some(2));
            outs
        }));
        cases.push(("another one, and the first is gone", |rig, _, _| {
            let now = rig.now;
            rig.seat.disconnect(1, now)
        }));
        cases.push(("the same one, connected again", |rig, _, _| {
            let now = rig.now;
            let mut outs = rig.seat.disconnect(2, now);
            outs.extend(rig.seat.disconnect(1, now));
            assert!(rig.seat.is_empty());
            assert_eq!(rig.seat.connect(now), Some(1));
            outs
        }));
        cases.push(("none: a keyboard opens it", |rig, _, _| {
            let now = rig.now;
            let mut outs = rig.seat.disconnect(2, now);
            outs.extend(rig.seat.disconnect(1, now));
            // It isn't an app yet.
            let other = Screen {
                aspect: 1.0,
                ..Screen::default()
            };
            assert_eq!(rig.seat.screen(other, now), vec![]);
            outs
        }));
        for (who, then) in cases {
            let mut rig = Rig::new(Screen::default());
            rig.seat.connect(1.0);
            rig.seat.connect(1.0);
            let (mut a, mut b) = (Sim::default(), Sim::default());
            a.aim_at(&rig.room, 0.3, 0.5);
            b.yaw = 1.2;
            let mut at = pointer(&rig.run(&[(1, &a), (2, &b)], 0.5), None);
            assert!(at.is_some_and(|(x, _)| (x - 0.3).abs() < 0.05), "{at:?}");
            // It is put down, and its hand goes.
            a.yaw = 1.5;
            at = pointer(&rig.run(&[(1, &a), (2, &b)], 1.0), at);
            assert!(at.is_some(), "CatosTV hides it: {who}");
            at = pointer(&then(&mut rig, &a, &b), at);
            let now = rig.now;
            at = pointer(&rig.seat.screen(in_app("vlc", false), now), at);
            assert_eq!(at, None, "{who}");
            // Once is enough: a mouse may move it from now on.
            let now = rig.now;
            let mut outs = rig.seat.screen(Screen::default(), now);
            for id in rig.seat.ids() {
                outs.extend(rig.button(id, Button::Down, true));
                outs.extend(rig.button(id, Button::Down, false));
            }
            outs.extend(rig.seat.screen(in_app("vlc", false), now));
            assert!(
                !outs.iter().any(|(_, o)| *o == Out::Park),
                "{who}: {outs:?}"
            );
        }
    }

    #[test]
    fn the_second_remote_gets_a_pointer_in_mouse_mode_too() {
        let mut rig = Rig::new(Screen::default());
        rig.room.off = true;
        rig.seat.connect(1.0);
        rig.seat.connect(1.0);
        // Both were used with the D-pad in CatosTV.
        for id in [2, 1] {
            rig.button(id, Button::Down, true);
            rig.button(id, Button::Down, false);
        }
        assert_eq!(rig.seat.owner(), Some(1));
        let now = rig.now;
        rig.seat.screen(in_app("firefox", true), now);
        for id in [1, 2] {
            // The first press makes it the one with the pointer.
            let mut outs = Vec::new();
            for _ in 0..2 {
                outs.extend(rig.button(id, Button::A, true));
                outs.extend(rig.button(id, Button::A, false));
            }
            assert_eq!(rig.seat.owner(), Some(id));
            assert!(rig.seat.engine(id).unwrap().hand().is_some(), "{outs:?}");
        }
    }

    #[test]
    fn listening_ends_when_settings_is_left() {
        let mut rig = Rig::new(Screen::default());
        rig.seat.connect(1.0);
        rig.seat.capture(Capture::Buttons, 1.0);
        rig.seat.screen(android(), 2.0);
        assert_eq!(rig.seat.current_capture(), Capture::Off);
        assert_eq!(rig.button(1, Button::A, true).len(), 1);
        // One that connects meanwhile listens too.
        let mut rig = Rig::new(Screen::default());
        rig.seat.capture(Capture::Buttons, 1.0);
        let id = rig.seat.connect(1.0).unwrap();
        let now = 2.0;
        assert_eq!(
            rig.seat
                .with(id, now, |e| e.key(Node::Core, 304, true, now)),
            vec![(
                1,
                Out::Shell(crate::ipc::ShellCommand::WiiButton(Button::A, true))
            )]
        );
    }

    /// Evenings with two remotes, three apps with profiles of their own, and
    /// a button that goes through the profiles.
    #[test]
    fn whatever_two_remotes_do() {
        const D_PAD: [Button; 4] = [Button::Up, Button::Down, Button::Left, Button::Right];
        const REST: [Button; 7] = [
            Button::Home,
            Button::B,
            Button::One,
            Button::Minus,
            Button::A,
            Button::Two,
            Button::Plus,
        ];
        for evening in 1..=400u32 {
            let mut seed = evening.wrapping_mul(2_654_435_769);
            let mut any = move |n: usize| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 8) as usize % n
            };
            let mut c = Config::default();
            for (app, b) in [
                ("firefox", Builtin::Pointer),
                ("moonlight", Builtin::Game),
                ("retroarch", Builtin::HandsOff),
            ] {
                c.apps.insert(app.into(), b.id().into());
            }
            let b = REST[any(4)];
            let next = match any(4) {
                0 | 1 => Trigger::press(&[b]),
                2 => Trigger::hold(&[b]),
                _ => Trigger::press(&[b, D_PAD[any(4)]]),
            };
            c.profile = Builtin::ALL[any(4)].id().into();
            let first = c.profile.clone();
            (c.get_mut(&first).unwrap()).assign(next, Action::NextProfile, true);

            let mut rig = Rig::new(Screen::default());
            rig.seat = Seat::new(c, Screen::default());
            let mut sims = [Sim::default(), Sim::default()];
            sims.iter_mut().for_each(|s| s.yaw = 1.2);
            let mut held: [Vec<Button>; 2] = Default::default();
            let (mut all, mut at) = (Vec::new(), None);
            let mut story = vec![format!("{first}, {} = next", next.encode())];
            for _ in 0..any(40) + 5 {
                let (r, now) = (any(2), rig.now);
                let id = r as Id + 1;
                let here = rig.seat.engine(id).is_some();
                let mut opened = false;
                let outs = match any(16) {
                    0 | 1 => {
                        let screen = match any(7) {
                            0 | 1 => Screen::default(),
                            2 => in_app("vlc", any(2) == 0),
                            3 => in_app("firefox", false),
                            4 => in_app("moonlight", false),
                            5 => in_app("retroarch", false),
                            _ => android(),
                        };
                        story.push(format!("{:?} {:?}", screen.front, screen.app));
                        opened = screen.front != Front::Shell;
                        rig.seat.screen(screen, now)
                    }
                    2 => {
                        rig.room.off = any(3) == 0;
                        rig.room.covered = any(4).checked_sub(2);
                        let covered = rig.room.covered;
                        story.push(format!("bar {}, covered {covered:?}", !rig.room.off));
                        Vec::new()
                    }
                    3 => {
                        story.push("time".into());
                        rig.wait([0.2, 2.0, 70.0][any(3)])
                    }
                    4 => {
                        story.push("back to the default".into());
                        rig.seat.unpick(now)
                    }
                    _ if !here => {
                        let id = rig.seat.connect(now).unwrap();
                        story.push(format!("{id} is there"));
                        held[id as usize - 1].clear();
                        Vec::new()
                    }
                    5 => {
                        story.push(format!("{id} is gone"));
                        rig.seat.disconnect(id, now)
                    }
                    6 => {
                        story.push(format!("{id} is silent"));
                        rig.seat.with(id, now, |e| e.fell_silent(now))
                    }
                    7 | 8 => {
                        if any(3) == 0 {
                            sims[r].yaw = 1.2;
                        } else {
                            let at = |n: usize| n as f64 / 10.0;
                            sims[r].aim_at(&rig.room, at(any(11)), at(any(11)));
                        }
                        story.push(format!("{id} is moved"));
                        let [a, b] = &sims;
                        rig.run(&[(1, a), (2, b)], [0.05, 0.3][any(2)])
                    }
                    n => {
                        let b = match n {
                            9..=11 => D_PAD[any(4)],
                            _ => REST[any(7)],
                        };
                        let down = !held[r].contains(&b);
                        story.push(format!("{id} {b:?} {down}"));
                        match down {
                            true => held[r].push(b),
                            false => held[r].retain(|h| *h != b),
                        }
                        rig.button(id, b, down)
                    }
                };
                at = pointer(&outs, at);
                all.extend(outs);
                let hand = |id| rig.seat.engine(id).is_some_and(|e| e.hand().is_some());
                assert!(
                    !opened || at.is_none() || hand(1) || hand(2),
                    "the pointer lies on the picture: {story:?}"
                );
            }

            // Everything is let go of.
            for (id, buttons) in [1, 2].into_iter().zip(held) {
                for b in buttons {
                    all.extend(rig.button(id, b, false));
                }
            }
            all.extend(rig.wait(1.0));
            let mut down = std::collections::BTreeMap::new();
            for (id, o) in &all {
                match o {
                    Out::Key { code, down: d } => down.insert(format!("key {code}"), *d),
                    Out::Mouse { button, down: d } => down.insert(format!("{button:?}"), *d),
                    Out::Pad { button, down: d } => down.insert(format!("{id} {button:?}"), *d),
                    Out::PadAxis { axis, value } => {
                        down.insert(format!("{id} {axis:?}"), *value != 0.0)
                    }
                    _ => None,
                };
            }
            down.retain(|_, d| *d);
            assert!(down.is_empty(), "{down:?} stays down: {story:?}");
            let holds = |id| rig.seat.engine(id).is_some_and(|e| e.holds());
            assert!(!holds(1) && !holds(2), "{story:?}");

            // Home leads home, pressed or held, with each remote.
            if rig.seat.current_screen().front == Front::Shell {
                continue;
            }
            for id in rig.seat.ids() {
                let mut outs = Vec::new();
                for secs in [0.1, WAY_HOME_SECS + 0.5] {
                    outs.extend(rig.button(id, Button::Home, true));
                    outs.extend(rig.wait(secs));
                    outs.extend(rig.button(id, Button::Home, false));
                    outs.extend(rig.wait(1.0));
                }
                assert!(
                    outs.iter().any(|(_, o)| *o == Out::Home),
                    "no way home with {id}: {story:?}"
                );
            }
        }
    }
}
