//! From buttons going down and up to actions starting and ending.
//!
//! A [`Trigger`] is one button or a chord, pressed or held. The [`Matcher`]
//! keeps what is down and says when an action begins and ends, so a held
//! arrow is a held arrow for the app and nothing is ever left pressed.
//!
//! * A button bound once acts the moment it goes down.
//! * One that also does something when held acts when it is let go before
//!   [`HOLD_SECS`]; after that the held action begins.
//! * One that is part of a chord waits [`CHORD_SECS`] for the others.
//! * When a chord is complete, whatever its buttons were doing ends first.

use super::action::Action;
use super::button::{Button, ButtonSet};

/// Held this long is a long press (the same as OK on every other remote,
/// `crate::input`).
pub const HOLD_SECS: f64 = 0.6;
/// How long a button that belongs to a chord waits for the rest of it.
pub const CHORD_SECS: f64 = 0.08;

/// What sets off an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Trigger {
    pub buttons: ButtonSet,
    /// Held for [`HOLD_SECS`] instead of pressed.
    pub hold: bool,
}

impl Trigger {
    pub fn press(buttons: &[Button]) -> Self {
        Self {
            buttons: ButtonSet::of(buttons),
            hold: false,
        }
    }

    pub fn hold(buttons: &[Button]) -> Self {
        Self {
            buttons: ButtonSet::of(buttons),
            hold: true,
        }
    }

    /// The same with other buttons.
    pub fn map(self, f: impl Fn(Button) -> Button) -> Self {
        Self {
            buttons: self.buttons.map(f),
            ..self
        }
    }

    /// `a`, `a+b`, `hold:home`.
    pub fn encode(self) -> String {
        let b = self.buttons.encode();
        if self.hold { format!("hold:{b}") } else { b }
    }

    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        let (hold, names) = match s.strip_prefix("hold:") {
            Some(rest) => (true, rest),
            None => (false, s),
        };
        let buttons = ButtonSet::parse(names)?;
        // Nobody has both controllers in their hands.
        buttons.part()?;
        (buttons.len() <= 3).then_some(Self { buttons, hold })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub trigger: Trigger,
    pub action: Action,
}

/// An action begins or ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edge {
    Down(Action),
    Up(Action),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wait {
    /// For the other buttons of a chord.
    Chord,
    /// To see whether this becomes a long press.
    Hold,
}

#[derive(Debug, Clone, PartialEq)]
struct Pending {
    buttons: ButtonSet,
    since: f64,
    wait: Wait,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Active {
    buttons: ButtonSet,
    action: Action,
}

/// Turns buttons into actions for one set of bindings.
#[derive(Debug, Default, Clone)]
pub struct Matcher {
    bindings: Vec<Binding>,
    down: ButtonSet,
    pending: Vec<Pending>,
    active: Vec<Active>,
}

impl Matcher {
    pub fn new(bindings: Vec<Binding>) -> Self {
        Self {
            bindings,
            ..Self::default()
        }
    }

    /// The buttons that are down now.
    pub fn down(&self) -> ButtonSet {
        self.down
    }

    fn bound(&self, buttons: ButtonSet, hold: bool) -> Option<Action> {
        self.bindings
            .iter()
            .find(|b| b.trigger.buttons == buttons && b.trigger.hold == hold)
            .map(|b| b.action.clone())
    }

    /// The largest complete chord this button finishes.
    fn chord(&self, last: Button) -> Option<ButtonSet> {
        self.bindings
            .iter()
            .map(|b| b.trigger.buttons)
            .filter(|s| s.len() > 1 && s.contains(last) && self.down.contains_all(*s))
            .max_by_key(|s| s.len())
    }

    fn in_a_chord(&self, b: Button) -> bool {
        self.bindings
            .iter()
            .any(|x| x.trigger.buttons.len() > 1 && x.trigger.buttons.contains(b))
    }

    /// Begin what these buttons do, pressed at `since`.
    fn start(&mut self, buttons: ButtonSet, since: f64, out: &mut Vec<Edge>) {
        if self.bound(buttons, true).is_some() {
            self.pending.push(Pending {
                buttons,
                since,
                wait: Wait::Hold,
            });
        } else if let Some(action) = self.bound(buttons, false) {
            out.push(Edge::Down(action.clone()));
            self.active.push(Active { buttons, action });
        }
    }

    /// A button went down or came up at `now` (seconds).
    pub fn on_button(&mut self, b: Button, down: bool, now: f64) -> Vec<Edge> {
        // Anything that was due first happens first.
        let mut out = self.tick(now);
        if down == self.down.contains(b) {
            return out; // a repeat, or a release after everything was let go
        }
        if down {
            self.down.insert(b);
            if let Some(chord) = self.chord(b) {
                self.pending.retain(|p| !p.buttons.overlaps(chord));
                self.end(|a| a.buttons.overlaps(chord), &mut out);
                self.start(chord, now, &mut out);
            } else if self.in_a_chord(b) {
                self.pending.push(Pending {
                    buttons: b.into(),
                    since: now,
                    wait: Wait::Chord,
                });
            } else {
                self.start(b.into(), now, &mut out);
            }
            return out;
        }
        self.down.remove(b);
        // Let go before it was decided: a short press.
        let (done, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pending)
            .into_iter()
            .partition(|p| p.buttons.contains(b));
        self.pending = rest;
        for p in done {
            if let Some(action) = self.bound(p.buttons, false) {
                out.push(Edge::Down(action.clone()));
                out.push(Edge::Up(action));
            }
        }
        self.end(|a| a.buttons.contains(b), &mut out);
        out
    }

    fn end(&mut self, which: impl Fn(&Active) -> bool, out: &mut Vec<Edge>) {
        let (ended, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.active)
            .into_iter()
            .partition(|a| which(a));
        self.active = rest;
        out.extend(ended.into_iter().map(|a| Edge::Up(a.action)));
    }

    /// Time passes: chords that did not happen, long presses that did.
    pub fn tick(&mut self, now: f64) -> Vec<Edge> {
        let mut out = Vec::new();
        while let Some(i) = self
            .pending
            .iter()
            .position(|p| now + 1e-9 >= p.since + p.wait.secs())
        {
            let p = self.pending.remove(i);
            match p.wait {
                Wait::Chord => self.start(p.buttons, p.since, &mut out),
                Wait::Hold => {
                    if let Some(action) = self.bound(p.buttons, true) {
                        out.push(Edge::Down(action.clone()));
                        self.active.push(Active {
                            buttons: p.buttons,
                            action,
                        });
                    }
                }
            }
        }
        out
    }

    /// When [`Self::tick`] has something to do next.
    pub fn next_deadline(&self) -> Option<f64> {
        self.pending
            .iter()
            .map(|p| p.since + p.wait.secs())
            .min_by(f64::total_cmp)
    }

    /// End everything and forget what is down: the remote is gone, another
    /// app is in front, or the buttons mean something else from now on.
    pub fn release_all(&mut self) -> Vec<Edge> {
        self.pending.clear();
        self.down = ButtonSet::EMPTY;
        let mut out = Vec::new();
        self.end(|_| true, &mut out);
        out
    }
}

impl Wait {
    fn secs(self) -> f64 {
        match self {
            Self::Chord => CHORD_SECS,
            Self::Hold => HOLD_SECS,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Button::{A, B, Home, One, Up};
    use Edge::{Down, Up as Rel};

    fn bind(trigger: Trigger, action: Action) -> Binding {
        Binding { trigger, action }
    }

    fn matcher() -> Matcher {
        Matcher::new(vec![
            bind(Trigger::press(&[Up]), Action::Up),
            bind(Trigger::press(&[Home]), Action::Home),
            bind(Trigger::hold(&[Home]), Action::Quick),
            bind(Trigger::press(&[A]), Action::Select),
            bind(Trigger::press(&[B]), Action::Back),
            bind(Trigger::press(&[A, B]), Action::Recenter),
        ])
    }

    #[test]
    fn a_plain_button_acts_at_once_and_lasts_as_long_as_it_is_held() {
        let mut m = matcher();
        assert_eq!(m.on_button(Up, true, 1.0), vec![Down(Action::Up)]);
        // The kernel repeats keys on some devices: nothing new.
        assert_eq!(m.on_button(Up, true, 1.3), vec![]);
        assert_eq!(m.tick(5.0), vec![]);
        assert_eq!(m.on_button(Up, false, 6.0), vec![Rel(Action::Up)]);
        assert_eq!(m.on_button(Up, false, 6.1), vec![]);
    }

    #[test]
    fn short_and_long_press_are_told_apart() {
        let mut m = matcher();
        assert_eq!(m.on_button(Home, true, 0.0), vec![]);
        assert_eq!(m.next_deadline(), Some(HOLD_SECS));
        assert_eq!(
            m.on_button(Home, false, 0.3),
            vec![Down(Action::Home), Rel(Action::Home)]
        );
        assert_eq!(m.next_deadline(), None);

        assert_eq!(m.on_button(Home, true, 1.0), vec![]);
        assert_eq!(m.tick(1.59), vec![]);
        assert_eq!(m.tick(1.6), vec![Down(Action::Quick)]);
        assert_eq!(m.on_button(Home, false, 2.0), vec![Rel(Action::Quick)]);
    }

    #[test]
    fn a_late_loop_still_sees_the_long_press() {
        // The release is read long after the press, with no tick between.
        let mut m = matcher();
        m.on_button(Home, true, 0.0);
        assert_eq!(
            m.on_button(Home, false, 0.9),
            vec![Down(Action::Quick), Rel(Action::Quick)]
        );
    }

    #[test]
    fn a_chord_acts_instead_of_its_buttons() {
        let mut m = matcher();
        assert_eq!(m.on_button(A, true, 0.0), vec![]);
        assert_eq!(m.on_button(B, true, 0.05), vec![Down(Action::Recenter)]);
        assert_eq!(m.on_button(B, false, 0.5), vec![Rel(Action::Recenter)]);
        // A is still down: it must not turn into OK now.
        assert_eq!(m.tick(2.0), vec![]);
        assert_eq!(m.on_button(A, false, 2.0), vec![]);
    }

    #[test]
    fn a_chord_button_on_its_own_waits_a_moment() {
        let mut m = matcher();
        assert_eq!(m.on_button(A, true, 0.0), vec![]);
        assert_eq!(m.next_deadline(), Some(CHORD_SECS));
        assert_eq!(m.tick(0.08), vec![Down(Action::Select)]);
        assert_eq!(m.on_button(A, false, 0.4), vec![Rel(Action::Select)]);
        // Tapped quicker than that: still a press.
        m.on_button(A, true, 1.0);
        assert_eq!(
            m.on_button(A, false, 1.03),
            vec![Down(Action::Select), Rel(Action::Select)]
        );
    }

    #[test]
    fn a_chord_ends_what_its_buttons_were_doing() {
        let mut m = matcher();
        m.on_button(B, true, 0.0);
        assert_eq!(m.tick(0.1), vec![Down(Action::Back)]);
        assert_eq!(
            m.on_button(A, true, 0.5),
            vec![Rel(Action::Back), Down(Action::Recenter)]
        );
        assert_eq!(m.on_button(A, false, 0.6), vec![Rel(Action::Recenter)]);
    }

    #[test]
    fn the_longest_chord_wins() {
        let mut m = Matcher::new(vec![
            bind(Trigger::press(&[A, B]), Action::Recenter),
            bind(Trigger::press(&[A, B, One]), Action::NextProfile),
        ]);
        m.on_button(A, true, 0.0);
        assert_eq!(m.on_button(B, true, 0.0), vec![Down(Action::Recenter)]);
        assert_eq!(
            m.on_button(One, true, 0.02),
            vec![Rel(Action::Recenter), Down(Action::NextProfile)]
        );
    }

    #[test]
    fn a_held_chord() {
        let mut m = Matcher::new(vec![
            bind(Trigger::press(&[A, B]), Action::Recenter),
            bind(Trigger::hold(&[A, B]), Action::NextProfile),
        ]);
        m.on_button(A, true, 0.0);
        assert_eq!(m.on_button(B, true, 0.0), vec![]);
        assert_eq!(m.tick(0.7), vec![Down(Action::NextProfile)]);
        assert_eq!(m.on_button(A, false, 0.8), vec![Rel(Action::NextProfile)]);
        assert_eq!(m.on_button(B, false, 0.8), vec![]);
    }

    #[test]
    fn release_all_ends_everything_and_ignores_the_real_release() {
        let mut m = matcher();
        m.on_button(Up, true, 0.0);
        m.on_button(Home, true, 0.0);
        assert_eq!(m.release_all(), vec![Rel(Action::Up)]);
        assert_eq!(m.next_deadline(), None);
        assert_eq!(m.on_button(Up, false, 0.2), vec![]);
        assert_eq!(m.on_button(Home, false, 0.2), vec![]);
    }

    #[test]
    fn every_down_has_its_up() {
        // Mash all the buttons in every order: what began must end.
        let mut m = matcher();
        let buttons = [Up, Home, A, B, One];
        let mut seed = 7u32;
        let mut now = 0.0;
        let mut open: Vec<Action> = Vec::new();
        let mut see = |edges: Vec<Edge>| {
            for e in edges {
                match e {
                    Down(a) => {
                        assert!(!open.contains(&a), "{a:?} began twice");
                        open.push(a);
                    }
                    Rel(a) => {
                        let i = open.iter().position(|x| *x == a);
                        open.remove(i.unwrap_or_else(|| panic!("{a:?} ended twice")));
                    }
                }
            }
            open.len()
        };
        for _ in 0..5000 {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            now += f64::from(seed >> 16 & 0xff) / 1000.0;
            let b = buttons[(seed >> 24) as usize % buttons.len()];
            let down = !m.down().contains(b);
            see(m.on_button(b, down, now));
        }
        for b in buttons {
            see(m.on_button(b, false, now + 1.0));
        }
        assert_eq!(see(vec![]), 0);
    }

    #[test]
    fn triggers_round_trip() {
        for t in [
            Trigger::press(&[A]),
            Trigger::hold(&[Home]),
            Trigger::press(&[A, B, One]),
        ] {
            assert_eq!(Trigger::parse(&t.encode()), Some(t));
        }
        assert_eq!(Trigger::hold(&[Home]).encode(), "hold:home");
        for s in ["", "hold:", "a+b+1+2", "a+classic-a", "nope"] {
            assert_eq!(Trigger::parse(s), None, "{s:?}");
        }
    }
}
