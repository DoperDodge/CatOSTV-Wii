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
        engine.own_the_hand(self.owner.is_none(), now);
        self.owner.get_or_insert(id);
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
        outs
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
        self.owner = Some(id);
        // The old hand goes before the new one comes.
        let mut outs = Vec::new();
        for mine in [false, true] {
            let part: Vec<(Id, Vec<Out>)> = self
                .remotes
                .iter_mut()
                .filter(|r| (r.id == id) == mine)
                .map(|r| (r.id, r.engine.own_the_hand(mine, now)))
                .collect();
            for (id, o) in part {
                outs.extend(self.shared(id, o));
            }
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
    use super::super::button::Button;
    use super::super::device::Node;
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
                    outs.extend(self.seat.with(*id, self.now, |e| {
                        let mut o = e.accel(sim.accel(), 0.0);
                        for (i, (x, y)) in dots.into_iter().enumerate() {
                            e.camera_axis(0x10 + 2 * i as u16, x);
                            e.camera_axis(0x11 + 2 * i as u16, y);
                        }
                        o.clear();
                        o
                    }));
                    let now = self.now;
                    outs.extend(self.seat.with(*id, now, |e| e.camera_frame(now)));
                }
            }
            outs
        }

        fn button(&mut self, id: Id, b: Button, down: bool) -> Outs {
            self.now += 0.05;
            let now = self.now;
            self.seat.with(id, now, |e| e.button(b, down, now))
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
}
