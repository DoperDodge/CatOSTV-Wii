//! All connected Wii Remotes together.
//!
//! Every remote has its own [`Engine`], its own buttons and its own hand on
//! the screen. They share one keyboard and the system's one pointer, so this
//! is where it is decided which hand leads (the pointer follows it, and what
//! is under it is highlighted), and where a key two of them hold is only let
//! go of when both have.

use super::action::PadButton;
use super::config::Config;
use super::engine::{Capture, Engine, MouseButton, Out, Request, Screen};
use crate::ipc::ShellCommand;
use crate::uinput::Front;
use std::collections::HashMap;

/// A connected remote, 1 to [`MAX`]: also its player light and controller.
pub type Id = u8;

/// The remote has four player lights.
pub const MAX: Id = 4;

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
}

pub struct Seat {
    config: Config,
    screen: Screen,
    capture: Capture,
    remotes: Vec<Remote>,
    /// Whose hand leads ([`Self::choose`]).
    owner: Option<Id>,
    /// Where a hand that is gone left the pointer. CatosTV hides it there; an
    /// app would show it.
    left: Option<(f64, f64)>,
    /// A hand is on the screen, as CatosTV's own pages know it.
    told: bool,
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
            told: false,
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
            engine.take_the_lead(self.left.take(), now);
        } else {
            engine.give_the_lead();
        }
        self.remotes.push(Remote { id, engine });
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
            let next = self.remotes.iter().max_by(|a, b| {
                let sees = |r: &Remote| r.engine.sees_bar();
                let used = |r: &Remote| r.engine.used_at();
                (sees(a).cmp(&sees(b))).then(used(a).total_cmp(&used(b)))
            });
            if let Some(id) = next.map(|r| r.id) {
                outs.extend(self.hand_to(id, now));
            }
        }
        self.told(outs)
    }

    /// Input for one remote.
    pub fn with(&mut self, id: Id, now: f64, input: impl FnOnce(&mut Engine) -> Vec<Out>) -> Outs {
        let Some(r) = self.remotes.iter_mut().find(|r| r.id == id) else {
            return Vec::new();
        };
        let outs = input(&mut r.engine);
        let mut outs = self.shared(id, outs);
        outs.extend(self.choose(now));
        self.told(outs)
    }

    /// CatosTV's pages hear of the hand before it moves the pointer, and that
    /// it is gone after that: their own arrow would show in between.
    fn told(&mut self, mut outs: Outs) -> Outs {
        let here = self.remotes.iter().any(|r| r.engine.hand().is_some());
        if std::mem::replace(&mut self.told, here) != here {
            let at = if here { 0 } else { outs.len() };
            outs.insert(at, (0, Out::Shell(ShellCommand::WiiHand(here))));
        }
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
        let outs = self.all(|e| e.configure(&config, now));
        self.told(outs)
    }

    /// Back to the profiles the settings say ([`Engine::unpick`]).
    pub fn unpick(&mut self, now: f64) -> Outs {
        let outs = self.all(|e| e.unpick(now));
        self.told(outs)
    }

    /// Somebody who was told of the hands started again and knows nothing.
    pub fn show_again(&mut self) -> Outs {
        self.told = false;
        let outs = self.all(|e| e.show_again());
        self.told(outs)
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
        self.told(outs)
    }

    /// A hand that is gone left the pointer on CatosTV's own screen: the next
    /// app must not show it.
    pub fn left_pointer(&self) -> bool {
        self.left.is_some()
    }

    /// Somebody moves the pointer with a mouse. The next app has no reason to
    /// put it away.
    pub fn mouse_moves(&mut self) {
        self.left = None;
        for r in &mut self.remotes {
            r.engine.mouse_moves();
        }
    }

    pub fn current_screen(&self) -> &Screen {
        &self.screen
    }

    pub fn capture(&mut self, capture: Capture, now: f64) -> Outs {
        if self.capture == capture {
            return Vec::new();
        }
        self.capture = capture;
        let outs = self.all(|e| e.capture(capture, now));
        self.told(outs)
    }

    pub fn current_capture(&self) -> Capture {
        self.capture
    }

    pub fn tick(&mut self, now: f64) -> Outs {
        let mut outs = self.all(|e| e.tick(now));
        outs.extend(self.choose(now));
        self.told(outs)
    }

    pub fn next_deadline(&self) -> Option<f64> {
        self.remotes
            .iter()
            .filter_map(|r| r.engine.next_deadline())
            .min_by(f64::total_cmp)
    }

    /// Which hand leads: that of the remote it was last asked for with. One
    /// that lies there asks for nothing, whatever it sees. From somebody who
    /// points with another remote it takes a press to get the lead (not of the
    /// volume or the like), and one that sees the bar if theirs does.
    fn choose(&mut self, now: f64) -> Outs {
        let mut outs = Vec::new();
        for i in 0..self.remotes.len() {
            let r = &mut self.remotes[i];
            let (id, request, sees) = (r.id, r.engine.request(), r.engine.sees_bar());
            let Some(request) = request else {
                continue;
            };
            if request == Request::Arrows {
                // Somebody chooses with the D-pad. The others' hands would
                // take that back with the next tremor.
                let others = self.remotes.iter_mut().filter(|r| r.id != id);
                let aside: Vec<(Id, Vec<Out>)> =
                    others.map(|r| (r.id, r.engine.step_aside())).collect();
                for (id, o) in aside {
                    outs.extend(self.shared(id, o));
                }
            }
            if self.owner == Some(id) {
                continue;
            }
            let owner = self.remotes.iter().find(|r| Some(r.id) == self.owner);
            match owner.filter(|o| o.engine.is_pointing(now)) {
                Some(o) if request == Request::Use || !sees && o.engine.sees_bar() => {}
                _ => outs.extend(self.hand_to(id, now)),
            }
        }
        outs
    }

    fn hand_to(&mut self, id: Id, now: f64) -> Outs {
        let old = self.owner.replace(id);
        let mut outs = Vec::new();
        if let Some(r) = self.remotes.iter_mut().find(|r| Some(r.id) == old) {
            let (id, o) = (r.id, r.engine.give_the_lead());
            self.left = r.engine.leave_pointer();
            outs = self.shared(id, o);
        }
        if let Some(r) = self.remotes.iter_mut().find(|r| r.id == id) {
            let o = r.engine.take_the_lead(self.left.take(), now);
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
    use super::super::device::{Extension, Node};
    use super::super::engine::WAY_HOME_SECS;
    use super::super::profile::{Builtin, StickUse};
    use super::super::sim::{Remote as Sim, Room, Somebody};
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
                        e.accel(sim.accel(), now);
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

    /// Whose hands are on the screen.
    fn hands(rig: &Rig) -> Vec<Id> {
        let ids = rig.seat.ids().into_iter();
        ids.filter(|id| rig.seat.engine(*id).unwrap().hand().is_some())
            .collect()
    }

    /// Who moved the pointer.
    fn movers(outs: &Outs) -> Vec<Id> {
        let mut ids: Vec<Id> = outs
            .iter()
            .filter(|(_, o)| matches!(o, Out::Move { .. }))
            .map(|(id, _)| *id)
            .collect();
        ids.dedup();
        ids
    }

    /// What was done but for the movements of hands.
    fn did(outs: &Outs) -> Vec<Out> {
        (outs.iter().map(|(_, o)| o.clone()))
            .filter(|o| !matches!(o, Out::Move { .. } | Out::Hand(_)))
            .collect()
    }

    const CLICK: [Out; 2] = [
        Out::Mouse {
            button: MouseButton::Left,
            down: true,
        },
        Out::Mouse {
            button: MouseButton::Left,
            down: false,
        },
    ];

    #[test]
    fn every_remote_has_its_hand_and_the_last_button_decides_which_leads() {
        let mut rig = Rig::new(Screen::default());
        rig.seat.connect(1.0);
        rig.seat.connect(1.0);
        let (mut a, mut b) = (Sim::default(), Sim::default());
        a.aim_at(&rig.room, 0.3, 0.5);
        b.aim_at(&rig.room, 0.7, 0.5);
        let outs = rig.run(&[(1, &a), (2, &b)], 0.5);
        assert_eq!(hands(&rig), [1, 2]);
        assert_eq!(movers(&outs), [1], "there is one pointer");
        // The second one's A presses what its own hand points at.
        let mut outs = rig.button(2, Button::A, true);
        assert_eq!(movers(&outs), [2], "at once, without moving");
        outs.extend(rig.button(2, Button::A, false));
        assert_eq!(did(&outs), CLICK);
        let at = pointer(&outs, None).unwrap();
        assert!((at.0 - 0.7).hypot(at.1 - 0.5) < 0.03, "{at:?}");
        assert_eq!(rig.seat.owner(), Some(2));
        assert_eq!(hands(&rig), [1, 2]);
        a.aim_at(&rig.room, 0.35, 0.5);
        let outs = rig.run(&[(1, &a), (2, &b)], 0.5);
        assert!(!movers(&outs).contains(&1), "{outs:?}");
        // The second is put down facing the sofa: the first one goes on.
        b.yaw = 3.0;
        rig.run(&[(1, &a), (2, &b)], 1.5);
        a.aim_at(&rig.room, 0.4, 0.5);
        rig.run(&[(1, &a), (2, &b)], 0.5);
        assert_eq!(rig.seat.owner(), Some(1));
        assert_eq!(hands(&rig), [1]);
        // And when that one is switched off, nobody has it.
        rig.seat.disconnect(1, rig.now);
        assert_eq!(rig.seat.owner(), Some(2));
    }

    /// CatosTV's own pages are told of the first hand before the pointer comes,
    /// and of the last one after it has stopped.
    #[test]
    fn catostv_hears_whether_there_is_a_hand() {
        let mut rig = Rig::new(Screen::default());
        rig.seat.connect(1.0);
        rig.seat.connect(1.0);
        let (mut a, mut b) = (Sim::default(), Sim::default());
        let told = |outs: &Outs| {
            let outs = outs.iter().enumerate();
            outs.filter_map(|(i, (_, o))| match o {
                Out::Shell(ShellCommand::WiiHand(here)) => Some((i, *here)),
                _ => None,
            })
            .collect::<Vec<_>>()
        };
        (a.yaw, b.yaw) = (1.2, 1.2);
        assert_eq!(told(&rig.run(&[(1, &a), (2, &b)], 0.5)), []);
        a.aim_at(&rig.room, 0.3, 0.5);
        assert_eq!(told(&rig.run(&[(1, &a), (2, &b)], 0.5)), [(0, true)]);
        b.aim_at(&rig.room, 0.7, 0.5);
        assert_eq!(told(&rig.run(&[(1, &a), (2, &b)], 0.5)), []);
        a.yaw = 1.2;
        assert_eq!(told(&rig.run(&[(1, &a), (2, &b)], 1.5)), []);
        // It started again and has to be told.
        assert_eq!(told(&rig.seat.show_again()), [(0, true)]);
        let now = rig.now;
        let outs = rig.seat.disconnect(2, now);
        assert_eq!(told(&outs), [(outs.len() - 1, false)]);
        assert_eq!(told(&rig.seat.show_again()), []);
    }

    /// Two people tap in an app, and neither disturbs the other.
    #[test]
    fn every_hand_has_its_own_finger() {
        for screen in [in_app("vlc", false), in_app("firefox", true), android()] {
            let (mut rig, sims) = two(screen);
            let both = [(1, &sims[0]), (2, &sims[1])];
            rig.run(&both, 0.5);
            assert_eq!(hands(&rig), [1, 2]);
            let mut outs = rig.button(1, Button::A, true);
            outs.extend(rig.button(2, Button::A, true));
            outs.extend(rig.run(&both, 0.3));
            outs.extend(rig.button(1, Button::A, false));
            outs.extend(rig.button(2, Button::A, false));
            let mut fingers = outs.iter().filter_map(|(id, o)| match o {
                Out::Finger(at) => Some((*id, *at)),
                _ => None,
            });
            for (id, x) in [(1, 0.3), (2, 0.7)] {
                let (who, at) = fingers.next().unwrap();
                let at = at.expect("down");
                assert!(who == id && (at.0 - x).hypot(at.1 - 0.5) < 0.03, "{at:?}");
            }
            assert_eq!(fingers.collect::<Vec<_>>(), [(1, None), (2, None)]);
            assert!(!outs.iter().any(|(_, o)| matches!(o, Out::Mouse { .. })));
            if rig.seat.current_screen().front == Front::Android {
                assert_eq!(moves(&outs), 0);
                continue;
            }
            // There is one right mouse button: the pointer comes along.
            for (id, x) in [(1, 0.3), (2, 0.7)] {
                let mut outs = rig.button(id, Button::One, true);
                outs.extend(rig.button(id, Button::One, false));
                let first = outs.iter().find(|(_, o)| !matches!(o, Out::Hand(_)));
                let at = pointer(&outs, None).unwrap();
                assert!((at.0 - x).abs() < 0.03, "{at:?}");
                assert!(matches!(first, Some((_, Out::Move { .. }))), "{outs:?}");
            }
        }
    }

    /// Somebody's arrows put the other one's hand aside, and it lets go.
    #[test]
    fn what_a_hand_let_go_of_can_be_pressed_again() {
        let (mut rig, mut sims) = two(in_app("vlc", false));
        rig.run(&[(1, &sims[0]), (2, &sims[1])], 0.5);
        let right = |down| Out::Mouse {
            button: MouseButton::Right,
            down,
        };
        assert!(did(&rig.button(1, Button::One, true)).contains(&right(true)));
        assert!(did(&rig.button(2, Button::Down, true)).contains(&right(false)));
        rig.button(2, Button::Down, false);
        rig.button(1, Button::One, false);
        for (s, x) in sims.iter_mut().zip([0.5, 0.9]) {
            s.aim_at(&rig.room, x, 0.3);
        }
        rig.run(&[(1, &sims[0]), (2, &sims[1])], 0.5);
        for id in [1, 2] {
            let mut outs = rig.button(id, Button::One, true);
            outs.extend(rig.button(id, Button::One, false));
            let clicks = did(&outs);
            assert!(clicks.ends_with(&[right(true), right(false)]), "{clicks:?}");
        }
    }

    /// Everybody drags what their own hand holds, whoever leads.
    #[test]
    fn two_hands_hold_two_things() {
        let (mut rig, mut sims) = two(in_app("firefox", true));
        rig.run(&[(1, &sims[0]), (2, &sims[1])], 0.5);
        rig.button(1, Button::A, true);
        rig.button(2, Button::A, true);
        let mut outs = points_to(&mut rig, &mut sims, 0, 0.3, 0.2);
        outs.extend(points_to(&mut rig, &mut sims, 1, 0.7, 0.8));
        for (id, y) in [(1, 0.2), (2, 0.8)] {
            let last = outs.iter().rev().find_map(|(who, o)| match o {
                Out::Finger(Some(at)) if *who == id => Some(*at),
                _ => None,
            });
            assert!(last.is_some_and(|at| (at.1 - y).abs() < 0.06), "{last:?}");
        }
        rig.button(1, Button::A, false);
        rig.button(2, Button::A, false);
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
        // Both hands rest, and the second one leads.
        rig.run(&[(1, &a), (2, &b)], 8.0);
        assert_eq!(hands(&rig), []);
        rig.button(2, Button::One, true);
        rig.button(2, Button::One, false);
        assert_eq!(rig.seat.owner(), Some(2));
        // Then the first one is taken up again. A button brings the lead
        // along.
        a.aim_at(&rig.room, 0.4, 0.4);
        rig.run(&[(1, &a), (2, &b)], 0.5);
        assert!(hands(&rig).contains(&1));
        rig.button(1, Button::One, true);
        rig.button(1, Button::One, false);
        assert_eq!(rig.seat.owner(), Some(1));
        // Its A presses where its hand went to rest, not what the other one
        // has selected.
        rig.run(&[(1, &a), (2, &b)], 8.0);
        rig.button(2, Button::One, true);
        rig.button(2, Button::One, false);
        assert!(!hands(&rig).contains(&1));
        let mut outs = rig.button(1, Button::A, true);
        outs.extend(rig.button(1, Button::A, false));
        assert!(hands(&rig).contains(&1));
        assert_eq!(did(&outs), CLICK);
        let at = pointer(&outs, None).unwrap();
        assert!((at.0 - 0.4).hypot(at.1 - 0.4) < 0.03, "{at:?}");
    }

    /// Two remotes, side by side.
    fn two(screen: Screen) -> (Rig, [Sim; 2]) {
        let mut rig = Rig::new(screen);
        rig.seat.connect(1.0);
        rig.seat.connect(1.0);
        let mut sims = [Sim::default(), Sim::default()];
        for (i, s) in sims.iter_mut().enumerate() {
            s.seed.set(i as u32);
            s.at[0] = [-0.7, 0.7][i];
            s.aim_at(&rig.room, [0.3, 0.7][i], 0.5);
        }
        (rig, sims)
    }

    /// Somebody this broad walks past, so far away from the TV.
    fn walks_past(rig: &mut Rig, sims: &[Sim; 2], broad: f64, speed: f64, away: f64) -> Outs {
        let both = [(1, &sims[0]), (2, &sims[1])];
        let mut outs = Vec::new();
        for s in Somebody::walks_past(broad, speed, away) {
            rig.room.somebody = Some(s);
            outs.extend(rig.run(&both, 0.01));
        }
        rig.room.somebody = None;
        outs.extend(rig.run(&both, 0.5));
        outs
    }

    fn moves(outs: &Outs) -> usize {
        (outs.iter())
            .filter(|(_, o)| matches!(o, Out::Move { .. }))
            .count()
    }

    #[test]
    fn nobody_walks_a_hand_onto_the_screen_with_two_remotes_on_the_table() {
        for screen in [Screen::default(), in_app("vlc", true)] {
            for flicker in [0, 40] {
                let (mut rig, mut sims) = two(screen.clone());
                sims.iter_mut().for_each(|s| s.flicker = flicker);
                rig.run(&[(1, &sims[0]), (2, &sims[1])], 10.0);
                let outs = rig.run(&[(1, &sims[0]), (2, &sims[1])], 60.0);
                assert_eq!(moves(&outs), 0, "{flicker}");
                // The one with the hand loses sight of the bar first, or last,
                // for a moment or for a while.
                for away in [0.0, 1.0, 2.0] {
                    for speed in [0.15, 0.5, 1.5] {
                        for (broad, speed) in [(0.5, speed), (0.5, -speed), (0.1, speed)] {
                            let outs = walks_past(&mut rig, &sims, broad, speed, away);
                            assert_eq!(moves(&outs), 0, "{broad} {speed} {away} {flicker}");
                            assert_eq!(rig.seat.owner(), Some(1));
                        }
                    }
                }
            }
        }
    }

    /// Its hand trembles, as everybody's does.
    fn trembles(rig: &mut Rig, sims: &mut [Sim; 2], who: &[usize], secs: f64) -> Outs {
        let was = [0, 1].map(|r| (sims[r].yaw, sims[r].pitch));
        let mut outs = Vec::new();
        for i in 0..(secs / 0.01).round() as usize {
            let t = i as f64 * 0.01;
            for &r in who {
                // They breathe, too.
                sims[r].yaw = was[r].0 + 0.002 * (47.0 * t).sin();
                sims[r].pitch = was[r].1 + 0.008 * (1.6 * t + r as f64).sin();
            }
            outs.extend(rig.run(&[(1, &sims[0]), (2, &sims[1])], 0.01));
        }
        for (s, was) in sims.iter_mut().zip(was) {
            (s.yaw, s.pitch) = was;
        }
        outs
    }

    /// From where it points now to there, in a third of a second.
    fn points_to(rig: &mut Rig, sims: &mut [Sim; 2], r: usize, x: f64, y: f64) -> Outs {
        let (yaw, pitch) = (sims[r].yaw, sims[r].pitch);
        sims[r].aim_at(&rig.room, x, y);
        let to = (sims[r].yaw - yaw, sims[r].pitch - pitch);
        let mut outs = Vec::new();
        for i in 1..=33 {
            let k = f64::from(i) / 33.0;
            (sims[r].yaw, sims[r].pitch) = (yaw + k * to.0, pitch + k * to.1);
            outs.extend(rig.run(&[(1, &sims[0]), (2, &sims[1])], 0.01));
        }
        outs
    }

    #[test]
    fn a_remote_that_is_taken_up_has_the_hand_at_once() {
        for screen in [Screen::default(), in_app("vlc", true)] {
            let (mut rig, mut sims) = two(screen);
            points_to(&mut rig, &mut sims, 0, 0.4, 0.4);
            for (r, x) in [(1, 0.5), (0, 0.3), (1, 0.7)] {
                rig.run(&[(1, &sims[0]), (2, &sims[1])], 4.0);
                assert_ne!(rig.seat.owner(), Some(r as Id + 1));
                points_to(&mut rig, &mut sims, r, x, 0.6);
                points_to(&mut rig, &mut sims, r, x, 0.5);
                assert_eq!(rig.seat.owner(), Some(r as Id + 1), "without a press");
                let hand = rig.seat.engine(r as Id + 1).unwrap().hand().unwrap();
                assert!((hand.x - x).hypot(hand.y - 0.5) < 0.08, "{hand:?}");
            }
        }
    }

    #[test]
    fn whoever_points_keeps_the_lead_until_another_button_is_pressed() {
        let (mut rig, mut sims) = two(Screen::default());
        points_to(&mut rig, &mut sims, 0, 0.4, 0.4);
        for i in 0..20 {
            let at = f64::from(i % 5) / 10.0;
            points_to(&mut rig, &mut sims, 1, 0.3 + at, 0.7 - at);
            trembles(&mut rig, &mut sims, &[0, 1], 0.5);
            assert_eq!(rig.seat.owner(), Some(1), "{i}");
        }
        assert!(rig.seat.engine(1).unwrap().hand().is_some());
        rig.button(2, Button::One, true);
        rig.button(2, Button::One, false);
        assert_eq!(rig.seat.owner(), Some(2));
        assert!(rig.seat.engine(2).unwrap().hand().is_some());
        // The second one is put down: what the other hand points at is
        // highlighted again.
        trembles(&mut rig, &mut sims, &[0], 2.0);
        assert_eq!(rig.seat.owner(), Some(2));
        trembles(&mut rig, &mut sims, &[0], 2.0);
        assert_eq!(rig.seat.owner(), Some(1));
    }

    /// The volume on the one that lies on the table, while somebody points with
    /// the other.
    #[test]
    fn a_button_that_needs_no_hand_leaves_it_to_whoever_points() {
        for screen in [Screen::default(), in_app("firefox", true)] {
            for flicker in [0, 40, 200] {
                let (mut rig, mut sims) = two(screen.clone());
                sims[1].flicker = flicker;
                rig.run(&[(1, &sims[0]), (2, &sims[1])], 5.0);
                points_to(&mut rig, &mut sims, 0, 0.4, 0.4);
                for b in [Button::Plus, Button::B, Button::Two] {
                    rig.button(2, b, true);
                    for _ in 0..40 {
                        trembles(&mut rig, &mut sims, &[0], 0.05);
                        assert_eq!(rig.seat.owner(), Some(1), "{b:?} {flicker}");
                        assert!(rig.seat.engine(1).unwrap().hand().is_some());
                    }
                    rig.button(2, b, false);
                    assert_eq!(rig.seat.owner(), Some(1), "let go of {b:?}");
                }
                // This one is for the hand.
                rig.button(2, Button::A, true);
                assert_eq!(rig.seat.owner(), Some(2), "{flicker}");
                assert!(rig.seat.engine(2).unwrap().hand().is_some());
            }
        }
    }

    #[test]
    fn letting_go_of_a_button_asks_for_nothing() {
        let (mut rig, mut sims) = two(Screen::default());
        rig.run(&[(1, &sims[0]), (2, &sims[1])], 5.0);
        points_to(&mut rig, &mut sims, 0, 0.4, 0.4);
        rig.button(2, Button::Plus, true);
        // By then nobody points any more.
        rig.run(&[(1, &sims[0]), (2, &sims[1])], 4.0);
        assert_eq!(rig.seat.owner(), Some(1));
        rig.button(2, Button::Plus, false);
        assert_eq!(rig.seat.owner(), Some(1));
        // Pressed now, it takes the hand over.
        rig.button(2, Button::Plus, true);
        assert_eq!(rig.seat.owner(), Some(2));
    }

    /// Nobody has touched it since one end of the bar was covered.
    #[test]
    fn ok_on_a_remote_that_saw_the_bar_late_brings_its_hand() {
        for covered in [0, 1] {
            for screen in [Screen::default(), in_app("firefox", true)] {
                let (mut rig, sims) = two(screen);
                rig.room.covered = Some(covered);
                rig.run(&[(1, &sims[0]), (2, &sims[1])], 5.0);
                rig.room.covered = None;
                let outs = rig.run(&[(1, &sims[0]), (2, &sims[1])], 10.0);
                assert_eq!(moves(&outs), 0, "by itself");
                let outs = rig.button(2, Button::A, true);
                assert!(did(&outs).contains(&Out::Rumble(40)), "{outs:?}");
                rig.run(&[(1, &sims[0]), (2, &sims[1])], 0.3);
                assert_eq!(rig.seat.owner(), Some(2));
                let hand = rig.seat.engine(2).unwrap().hand().expect("a hand");
                assert!((hand.x - 0.7).hypot(hand.y - 0.5) < 0.03, "{hand:?}");
            }
        }
    }

    #[test]
    fn whoever_waits_has_the_hand_once_the_other_remote_is_put_down() {
        for screen in [Screen::default(), in_app("vlc", true)] {
            let (mut rig, mut sims) = two(screen);
            points_to(&mut rig, &mut sims, 0, 0.4, 0.4);
            for x in [0.6, 0.3] {
                points_to(&mut rig, &mut sims, 1, x, 0.5);
                trembles(&mut rig, &mut sims, &[0, 1], 0.5);
                assert_eq!(rig.seat.owner(), Some(1));
            }
            rig.run(&[(1, &sims[0]), (2, &sims[1])], 4.0);
            assert_eq!(rig.seat.owner(), Some(1));
            points_to(&mut rig, &mut sims, 1, 0.7, 0.5);
            assert_eq!(rig.seat.owner(), Some(2));
            assert!(rig.seat.engine(2).unwrap().hand().is_some());
        }
    }

    #[test]
    fn nobody_takes_the_hand_from_somebody_who_is_using_it() {
        // They hold a button, and their hand still.
        let (mut rig, mut sims) = two(Screen::default());
        points_to(&mut rig, &mut sims, 0, 0.4, 0.4);
        rig.button(1, Button::A, true);
        rig.run(&[(1, &sims[0]), (2, &sims[1])], 4.0);
        points_to(&mut rig, &mut sims, 1, 0.5, 0.6);
        assert_eq!(rig.seat.owner(), Some(1));
        rig.button(1, Button::A, false);
        rig.run(&[(1, &sims[0]), (2, &sims[1])], 4.0);
        points_to(&mut rig, &mut sims, 1, 0.4, 0.5);
        assert_eq!(rig.seat.owner(), Some(2));

        // They have just pointed past the edge of the screen.
        let (mut rig, mut sims) = two(Screen::default());
        points_to(&mut rig, &mut sims, 0, 0.4, 0.4);
        let yaw = std::mem::replace(&mut sims[0].yaw, 1.2);
        rig.run(&[(1, &sims[0]), (2, &sims[1])], 0.4);
        assert!(rig.seat.engine(1).unwrap().hand().is_none());
        points_to(&mut rig, &mut sims, 1, 0.5, 0.6);
        assert_eq!(rig.seat.owner(), Some(1));
        sims[0].yaw = yaw;
        rig.run(&[(1, &sims[0]), (2, &sims[1])], 0.2);
        assert!(rig.seat.engine(1).unwrap().hand().is_some());

        // They move it with a stick, without a bar.
        let mut config = Config::default();
        config.get_mut("standard").unwrap().stick = StickUse::Pointer;
        let (mut rig, mut sims) = two(in_app("firefox", true));
        let now = rig.now;
        rig.seat.configure(config, now);
        rig.seat
            .with(1, now, |e| e.extension(Extension::Nunchuk, now));
        sims[0].yaw = 1.2;
        rig.run(&[(1, &sims[0]), (2, &sims[1])], 5.0);
        for (i, x) in [30, -30].into_iter().enumerate() {
            let now = rig.now;
            for (code, v) in [(0x10, x), (0x11, 0)] {
                rig.seat
                    .with(1, now, |e| e.axis(Node::Nunchuk, code, v, now));
            }
            rig.run(&[(1, &sims[0]), (2, &sims[1])], 1.0);
            assert!(rig.seat.engine(1).unwrap().hand().is_some());
            points_to(&mut rig, &mut sims, 1, 0.7, [0.3, 0.7][i]);
            assert_eq!(rig.seat.owner(), Some(1));
        }
        let now = rig.now;
        rig.seat
            .with(1, now, |e| e.axis(Node::Nunchuk, 0x10, 0, now));
        rig.run(&[(1, &sims[0]), (2, &sims[1])], 4.0);
        points_to(&mut rig, &mut sims, 1, 0.4, 0.5);
        assert_eq!(rig.seat.owner(), Some(2));
    }

    #[test]
    fn after_the_d_pad_nobodys_hand_takes_the_selection() {
        // That of a remote without the hand: it has it now, and shows it when
        // it is moved on purpose.
        let (mut rig, mut sims) = two(Screen::default());
        points_to(&mut rig, &mut sims, 0, 0.4, 0.4);
        rig.button(2, Button::Down, true);
        rig.button(2, Button::Down, false);
        assert_eq!(rig.seat.owner(), Some(2));
        let outs = trembles(&mut rig, &mut sims, &[0, 1], 2.0);
        assert_eq!(moves(&outs), 0);
        points_to(&mut rig, &mut sims, 1, 0.4, 0.4);
        assert!(rig.seat.engine(2).unwrap().hand().is_some());

        // The remote that had the hand last is gone.
        for own in [true, false] {
            let (mut rig, mut sims) = two(Screen::default());
            points_to(&mut rig, &mut sims, 0, 0.4, 0.4);
            if !own {
                sims[1].yaw = 1.2;
                rig.run(&[(1, &sims[0]), (2, &sims[1])], 0.5);
            }
            let id = if own { 1 } else { 2 };
            rig.button(id, Button::Down, true);
            rig.button(id, Button::Down, false);
            assert_eq!(rig.seat.owner(), Some(1), "{own}");
            rig.run(&[(1, &sims[0]), (2, &sims[1])], 4.0);
            rig.button(2, Button::Minus, true);
            rig.button(2, Button::Minus, false);
            assert_eq!(rig.seat.owner(), Some(2), "{own}");
            let now = rig.now;
            rig.seat.disconnect(2, now);
            let outs = trembles(&mut rig, &mut sims, &[0], 2.0);
            assert_eq!(moves(&outs), 0, "{own}");
            points_to(&mut rig, &mut sims, 0, 0.7, 0.6);
            assert!(rig.seat.engine(1).unwrap().hand().is_some(), "{own}");
        }
    }

    #[test]
    fn a_remote_that_is_gone_leaves_the_hand_to_the_one_that_needs_it() {
        // Who sees the bar, whose button is pressed last, and who has the hand
        // then: the one that points, or the one in use.
        for (sees, last, next) in [
            ([true, false], 2, 1),
            ([false, true], 1, 2),
            ([false, false], 1, 1),
            ([false, false], 2, 2),
        ] {
            let (mut rig, mut sims) = two(Screen::default());
            for (sim, sees) in sims.iter_mut().zip(sees) {
                sim.yaw = if sees { sim.yaw } else { 1.2 };
            }
            rig.seat.connect(rig.now);
            let mut third = Sim::default();
            for x in [0.3, 0.5, 0.7] {
                third.aim_at(&rig.room, x, 0.5);
                rig.run(&[(1, &sims[0]), (2, &sims[1]), (3, &third)], 0.3);
                rig.button(3, Button::One, true);
                rig.button(3, Button::One, false);
            }
            for id in [3 - last, last] {
                if !sees[usize::from(id) - 1] {
                    rig.button(id, Button::One, true);
                    rig.button(id, Button::One, false);
                }
                assert_eq!(rig.seat.owner(), Some(3));
                rig.run(&[(3, &third)], 0.1);
            }
            let now = rig.now;
            rig.seat.disconnect(3, now);
            assert_eq!(rig.seat.owner(), Some(next), "{sees:?} {last}");
        }
    }

    #[test]
    fn a_second_button_does_not_interrupt_the_first() {
        let (mut rig, mut sims) = two(in_app("firefox", true));
        points_to(&mut rig, &mut sims, 0, 0.4, 0.4);
        let down = did(&rig.button(1, Button::A, true));
        assert!(matches!(down[..], [Out::Finger(Some(_))]), "{down:?}");
        rig.button(1, Button::Plus, true);
        let outs = rig.button(1, Button::Plus, false);
        assert!(!did(&outs).contains(&Out::Finger(None)), "{outs:?}");
        assert_eq!(did(&rig.button(1, Button::A, false)), [Out::Finger(None)]);
    }

    #[test]
    fn a_mouse_next_to_a_hand_that_rests_is_left_alone() {
        let (mut rig, mut sims) = two(in_app("firefox", true));
        points_to(&mut rig, &mut sims, 0, 0.4, 0.4);
        sims[0].flicker = 40;
        rig.run(&[(1, &sims[0]), (2, &sims[1])], 5.0);
        assert!(rig.seat.engine(1).unwrap().hand().is_some());
        rig.seat.mouse_moves();
        let outs = rig.run(&[(1, &sims[0]), (2, &sims[1])], 5.0);
        assert_eq!(moves(&outs), 0);
    }

    #[test]
    fn a_remote_that_is_moved_is_in_use_without_the_hand() {
        let (mut rig, mut sims) = two(Screen::default());
        for i in 0..8 {
            rig.now += 60.0;
            trembles(&mut rig, &mut sims, &[0], 1.0);
            points_to(&mut rig, &mut sims, 0, 0.4, 0.4 + f64::from(i % 2) / 5.0);
            points_to(&mut rig, &mut sims, 1, 0.4, 0.4 + f64::from(i % 2) / 5.0);
            trembles(&mut rig, &mut sims, &[0, 1], 0.5);
            assert_eq!(rig.seat.owner(), Some(1), "{i}");
            assert!(rig.seat.engine(2).unwrap().camera_wanted(rig.now), "{i}");
        }
    }

    #[test]
    fn the_d_pad_of_a_remote_that_sees_no_bar_works_next_to_a_hand() {
        let (mut rig, mut sims) = two(Screen::default());
        sims[1].yaw = 1.2;
        points_to(&mut rig, &mut sims, 0, 0.4, 0.4);
        trembles(&mut rig, &mut sims, &[0], 1.0);
        assert!(rig.seat.engine(1).unwrap().hand().is_some());
        // Whoever holds the first one would take the selection back with the
        // next tremor.
        let mut outs = rig.button(2, Button::Down, true);
        outs.extend(rig.button(2, Button::Down, false));
        outs.extend(trembles(&mut rig, &mut sims, &[0], 2.0));
        assert_eq!(moves(&outs), 0);
        assert!(rig.seat.engine(1).unwrap().hand().is_none());
        let mut outs = rig.button(2, Button::A, true);
        outs.extend(rig.button(2, Button::A, false));
        assert_eq!(outs, [(2, Out::Shell(ShellCommand::NavOk))]);
        points_to(&mut rig, &mut sims, 0, 0.6, 0.6);
        assert!(rig.seat.engine(1).unwrap().hand().is_some());

        // On a website its arrows move its own hand, as they would without
        // anybody else there.
        let now = rig.now;
        rig.seat.screen(in_app("firefox", true), now);
        points_to(&mut rig, &mut sims, 0, 0.4, 0.4);
        rig.button(2, Button::Down, true);
        trembles(&mut rig, &mut sims, &[0], 0.3);
        rig.button(2, Button::Down, false);
        assert_eq!(hands(&rig), [1, 2]);
        assert_eq!(rig.seat.owner(), Some(1), "who points at the bar");
        let hand = rig.seat.engine(2).unwrap().hand().unwrap();
        assert!(hand.x == 0.5 && hand.y > 0.5, "{hand:?}");
        // Elsewhere they are arrow keys, and nobody's hand is in the way.
        let now = rig.now;
        rig.seat.screen(in_app("vlc", false), now);
        points_to(&mut rig, &mut sims, 0, 0.6, 0.4);
        assert_eq!(hands(&rig), [1]);
        let mut outs = rig.button(2, Button::Down, true);
        outs.extend(rig.button(2, Button::Down, false));
        let keys = did(&outs).into_iter();
        assert_eq!(keys.filter(|o| matches!(o, Out::Key { .. })).count(), 2);
        assert_eq!(hands(&rig), []);
    }

    /// Whatever goes on in front of them; then somebody takes one of them.
    #[test]
    fn whatever_happens_in_front_of_two_remotes_that_lie_there() {
        for evening in 1..=60u32 {
            let mut seed = evening.wrapping_mul(2_654_435_769);
            let mut any = move |n: usize| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 8) as usize % n
            };
            let screen = [Screen::default(), in_app("vlc", true)][any(2)].clone();
            let (mut rig, mut sims) = two(screen);
            rig.room.wide = [0.0, 0.02, 0.035][any(3)];
            for s in &mut sims {
                (s.noise, s.flicker) = [(0, 0), (0, 40), (1, 40), (0, 200)][any(4)];
                s.roll = [0.0, 0.2, -0.3, 1.4][any(4)];
                let at = |n: usize| 0.2 + 0.1 * n as f64;
                s.aim_at(&rig.room, at(any(7)), at(any(7)));
            }
            let owner = any(2) as Id + 1;
            let mut story = vec![format!("{:?}, {owner}", rig.seat.current_screen().front)];
            rig.run(&[(1, &sims[0]), (2, &sims[1])], 0.5);
            rig.button(owner, Button::One, true);
            rig.button(owner, Button::One, false);
            rig.run(&[(1, &sims[0]), (2, &sims[1])], 10.0);
            assert_eq!(rig.seat.owner(), Some(owner), "{evening}");
            for _ in 0..10 {
                let mut outs = match any(8) {
                    0 => {
                        rig.room.off = !rig.room.off;
                        Vec::new()
                    }
                    1 | 2 => {
                        rig.room.off = false;
                        rig.room.covered = any(3).checked_sub(1);
                        Vec::new()
                    }
                    3 if rig.room.others.is_empty() => {
                        let x = [-0.5, -0.2, 0.3, 0.5][any(4)];
                        rig.room.others.push([x, [-0.1, 0.2, 0.4][any(3)], 0.0]);
                        Vec::new()
                    }
                    3 => {
                        rig.room.others.clear();
                        Vec::new()
                    }
                    _ => {
                        let broad = [0.1, 0.19, 0.5, 2.0][any(4)];
                        let speed = [0.15, 0.5, 1.0, 2.0][any(4)] * [1.0, -1.0][any(2)];
                        let away = [0.0, 0.5, 1.0, 2.0][any(4)];
                        story.push(format!("{broad} m at {speed} m/s, {away} m away"));
                        walks_past(&mut rig, &sims, broad, speed, away)
                    }
                };
                let secs = [0.02, 0.1, 0.3, 1.0, 2.0, 6.0][any(6)];
                outs.extend(rig.run(&[(1, &sims[0]), (2, &sims[1])], secs));
                let (off, covered) = (rig.room.off, rig.room.covered);
                let lamps = &rig.room.others;
                story.push(format!("off {off}, covered {covered:?}, {lamps:?}"));
                assert_eq!(moves(&outs), 0, "{evening}: {story:#?}");
                assert_eq!(rig.seat.owner(), Some(owner), "{evening}: {story:#?}");
            }
            // It gets the hand, whichever it is.
            (rig.room.off, rig.room.covered) = (false, None);
            rig.room.others.clear();
            rig.run(&[(1, &sims[0]), (2, &sims[1])], [0.02, 0.5, 5.0][any(3)]);
            let (r, x, y) = (any(2), 0.2 + 0.1 * any(7) as f64, 0.2 + 0.1 * any(7) as f64);
            for i in 0..=30 {
                let k = 0.2 * (1.0 - f64::from(i) / 30.0);
                sims[r].aim_at(&rig.room, x + k, y + k);
                rig.run(&[(1, &sims[0]), (2, &sims[1])], 0.01);
            }
            rig.run(&[(1, &sims[0]), (2, &sims[1])], 0.5);
            assert_eq!(rig.seat.owner(), Some(r as Id + 1), "{evening}: {story:#?}");
            let hand = rig.seat.engine(r as Id + 1).unwrap().hand();
            let there = hand.is_some_and(|p| (p.x - x).hypot(p.y - y) < 0.08);
            assert!(there, "{evening}: {x} {y} {hand:?} {story:#?}");
        }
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
        // It may be one end of the bar, so that it has a hand. But it doesn't
        // get the lead from one that sees both.
        rig.button(2, Button::A, true);
        rig.button(2, Button::A, false);
        rig.run(&[(1, &a), (2, &b)], 0.2);
        assert_eq!(rig.seat.owner(), Some(1));
        // Whoever uses its D-pad chooses with that, and A is OK.
        rig.button(2, Button::Down, true);
        rig.button(2, Button::Down, false);
        let mut outs = rig.button(2, Button::A, true);
        outs.extend(rig.button(2, Button::A, false));
        assert_eq!(outs, [(2, Out::Shell(ShellCommand::NavOk))]);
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
        rig.button(2, Button::One, true);
        rig.button(2, Button::One, false);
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
    fn a_mouse_keeps_the_pointer_when_an_app_opens() {
        let parks = |outs: &Outs| outs.iter().any(|(_, o)| *o == Out::Park);
        for gone in [false, true] {
            let mut rig = Rig::new(Screen::default());
            rig.seat.connect(1.0);
            let mut a = Sim::default();
            a.aim_at(&rig.room, 0.3, 0.5);
            rig.run(&[(1, &a)], 0.5);
            // Two at a time: the hand has it still.
            rig.seat.mouse_moves();
            a.yaw = 1.5;
            rig.run(&[(1, &a)], 1.0);
            let now = rig.now;
            assert!(parks(&rig.seat.screen(in_app("vlc", false), now)));
            rig.seat.screen(Screen::default(), now);
            // The remote is put away, and somebody takes the mouse.
            a.aim_at(&rig.room, 0.4, 0.5);
            rig.run(&[(1, &a)], 0.5);
            a.yaw = 1.5;
            rig.run(&[(1, &a)], 1.0);
            if gone {
                rig.seat.disconnect(1, rig.now);
                assert!(rig.seat.left_pointer());
            }
            rig.seat.mouse_moves();
            assert!(!rig.seat.left_pointer());
            let now = rig.now;
            let mut outs = rig.seat.screen(in_app("vlc", false), now);
            outs.extend(rig.run(&[(1, &a)], 1.0));
            assert!(!parks(&outs), "gone: {gone}, {outs:?}");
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
                    Out::Finger(at) => down.insert(format!("finger {id}"), at.is_some()),
                    Out::Lost => down.insert(format!("finger {id}"), false),
                    Out::Drag { .. } => down.insert(format!("page {id}"), true),
                    Out::DragEnd => down.insert(format!("page {id}"), false),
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
            let counted = rig.seat.down.iter().find(|(_, n)| **n > 0);
            assert_eq!(counted, None, "nobody holds it: {story:?}");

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
