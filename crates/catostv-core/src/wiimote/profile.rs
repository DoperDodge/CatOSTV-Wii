//! Button profiles: what every control does, in one named set.
//!
//! Five come with CatosTV. They can be changed (and put back), copied, and
//! picked for one app only. Their names are English source strings; names
//! the user types are shown as they are.

use super::action::{Action, PadButton};
use super::bindings::{Binding, Trigger};
use super::button::Button;
use super::device::Extension;

/// The profiles that come with CatosTV, in the order they are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Builtin {
    /// What CatosTV's other remotes do, plus the hand.
    Standard,
    /// For watching: no hand, media keys on 1 and 2.
    Tv,
    /// A mouse: click, right click, scroll by hand.
    Pointer,
    /// A game controller, held sideways or with a Nunchuk.
    Game,
    /// Leaves the remote to an app that reads it itself (Dolphin).
    HandsOff,
}

impl Builtin {
    pub const ALL: [Builtin; 5] = [
        Self::Standard,
        Self::Tv,
        Self::Pointer,
        Self::Game,
        Self::HandsOff,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Tv => "tv",
            Self::Pointer => "pointer",
            Self::Game => "game",
            Self::HandsOff => "hands-off",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "CatosTV",
            Self::Tv => "TV navigation",
            Self::Pointer => "Pointer and mouse",
            Self::Game => "Game controller",
            Self::HandsOff => "Hands off",
        }
    }

    /// One line for the list.
    pub fn blurb(self) -> &'static str {
        match self {
            Self::Standard => "Point, or use the D-pad",
            Self::Tv => "D-pad and media buttons, no hand",
            Self::Pointer => "Click, right click, scroll by hand",
            Self::Game => "Held sideways, or with a Nunchuk",
            Self::HandsOff => "For games that read the remote themselves",
        }
    }

    /// The profile as it leaves the factory.
    pub fn profile(self) -> Profile {
        use Button::*;
        let press = |b: Button, a: Action| Binding {
            trigger: Trigger::press(&[b]),
            action: a,
        };
        let hold = |b: Button, a: Action| Binding {
            trigger: Trigger::hold(&[b]),
            action: a,
        };
        let pad = |b: Button, p: PadButton| press(b, Action::Pad(p));
        // Home and the Control Center are the same everywhere.
        let system = || {
            vec![
                press(Home, Action::Home),
                hold(Home, Action::Quick),
                press(ClassicHome, Action::Home),
                hold(ClassicHome, Action::Quick),
            ]
        };
        let arrows = || {
            vec![
                press(Up, Action::Up),
                press(Down, Action::Down),
                press(Left, Action::Left),
                press(Right, Action::Right),
                press(ClassicUp, Action::Up),
                press(ClassicDown, Action::Down),
                press(ClassicLeft, Action::Left),
                press(ClassicRight, Action::Right),
            ]
        };
        let volume = || {
            vec![
                press(Plus, Action::VolumeUp),
                press(Minus, Action::VolumeDown),
                press(ClassicPlus, Action::VolumeUp),
                press(ClassicMinus, Action::VolumeDown),
            ]
        };
        let classic_media = || {
            vec![
                press(ClassicA, Action::Select),
                press(ClassicB, Action::Back),
                press(ClassicX, Action::Options),
                press(ClassicY, Action::PlayPause),
                press(ClassicL, Action::Rewind),
                press(ClassicR, Action::Forward),
                press(ClassicZl, Action::Previous),
                press(ClassicZr, Action::Next),
            ]
        };
        let (hand, stick, sideways, sets) = match self {
            Self::Standard => (
                Hand::Auto,
                StickUse::Navigate,
                false,
                vec![
                    arrows(),
                    vec![
                        press(A, Action::Select),
                        press(B, Action::Back),
                        press(One, Action::Options),
                        press(Two, Action::PlayPause),
                    ],
                    volume(),
                    system(),
                    classic_media(),
                ],
            ),
            Self::Tv => (
                Hand::Never,
                StickUse::Navigate,
                false,
                vec![
                    arrows(),
                    vec![
                        press(A, Action::Select),
                        press(B, Action::Back),
                        press(One, Action::Rewind),
                        press(Two, Action::Forward),
                        Binding {
                            trigger: Trigger::press(&[One, Two]),
                            action: Action::PlayPause,
                        },
                        Binding {
                            trigger: Trigger::press(&[Plus, Minus]),
                            action: Action::Mute,
                        },
                    ],
                    volume(),
                    system(),
                    classic_media(),
                ],
            ),
            Self::Pointer => (
                Hand::Always,
                StickUse::Scroll,
                false,
                vec![
                    vec![
                        press(A, Action::Click),
                        press(B, Action::Grab),
                        press(One, Action::Key(crate::uinput::KEY_BACK)),
                        press(Two, Action::RightClick),
                        press(Up, Action::ScrollUp),
                        press(Down, Action::ScrollDown),
                        press(Left, Action::Left),
                        press(Right, Action::Right),
                        press(Z, Action::MiddleClick),
                        press(C, Action::Recenter),
                    ],
                    volume(),
                    system(),
                    vec![
                        press(ClassicA, Action::Click),
                        press(ClassicB, Action::Back),
                        press(ClassicX, Action::RightClick),
                        press(ClassicY, Action::MiddleClick),
                        press(ClassicUp, Action::ScrollUp),
                        press(ClassicDown, Action::ScrollDown),
                        press(ClassicLeft, Action::Left),
                        press(ClassicRight, Action::Right),
                    ],
                ],
            ),
            Self::Game => (
                Hand::Never,
                StickUse::Pad,
                true,
                vec![
                    vec![
                        pad(Up, PadButton::Up),
                        pad(Down, PadButton::Down),
                        pad(Left, PadButton::Left),
                        pad(Right, PadButton::Right),
                        pad(Two, PadButton::A),
                        pad(One, PadButton::X),
                        pad(A, PadButton::B),
                        pad(B, PadButton::Y),
                        pad(Plus, PadButton::Menu),
                        pad(Minus, PadButton::View),
                        pad(C, PadButton::Lb),
                        pad(Z, PadButton::Lt),
                        // By position, like every PC game expects it.
                        pad(ClassicB, PadButton::A),
                        pad(ClassicA, PadButton::B),
                        pad(ClassicY, PadButton::X),
                        pad(ClassicX, PadButton::Y),
                        pad(ClassicL, PadButton::Lb),
                        pad(ClassicR, PadButton::Rb),
                        pad(ClassicZl, PadButton::Lt),
                        pad(ClassicZr, PadButton::Rt),
                        pad(ClassicPlus, PadButton::Menu),
                        pad(ClassicMinus, PadButton::View),
                        pad(ClassicUp, PadButton::Up),
                        pad(ClassicDown, PadButton::Down),
                        pad(ClassicLeft, PadButton::Left),
                        pad(ClassicRight, PadButton::Right),
                    ],
                    system(),
                ],
            ),
            Self::HandsOff => (Hand::Never, StickUse::Off, false, vec![]),
        };
        let mut bindings: Vec<Binding> = sets.into_iter().flatten().collect();
        if self == Self::Standard || self == Self::Tv {
            // The other hand can do the basics on its own.
            bindings.push(press(Z, Action::Select));
            bindings.push(press(C, Action::Back));
        }
        Profile {
            id: self.id().into(),
            name: self.label().into(),
            base: self,
            hand,
            stick,
            sideways,
            bindings,
        }
    }
}

/// When the hand is on the screen.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Hand {
    /// In CatosTV, and in apps while the mouse pointer is on for them
    /// (Control Center → Mouse), like every other pointer.
    #[default]
    Auto,
    /// In every app too.
    Always,
    Never,
}

impl Hand {
    pub const ALL: [Hand; 3] = [Self::Auto, Self::Always, Self::Never];

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Always => "always",
            Self::Never => "never",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Automatic",
            Self::Always => "Always",
            Self::Never => "Never",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|h| h.name() == s)
    }
}

/// What the Nunchuk's stick (or the Classic Controller's left one) does.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum StickUse {
    Off,
    /// Like the D-pad.
    #[default]
    Navigate,
    Scroll,
    /// Moves the hand (no sensor bar needed).
    Pointer,
    /// The game controller's left stick.
    Pad,
}

impl StickUse {
    pub const ALL: [StickUse; 5] = [
        Self::Navigate,
        Self::Scroll,
        Self::Pointer,
        Self::Pad,
        Self::Off,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Navigate => "navigate",
            Self::Scroll => "scroll",
            Self::Pointer => "pointer",
            Self::Pad => "controller",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Navigate => "Navigate",
            Self::Scroll => "Scroll",
            Self::Pointer => "Move the hand",
            Self::Pad => "Controller stick",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|u| u.name() == s)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    /// A [`Builtin::id`], or `user-N`.
    pub id: String,
    pub name: String,
    /// What "reset" puts back.
    pub base: Builtin,
    pub hand: Hand,
    pub stick: StickUse,
    /// The remote lies across both hands: its D-pad is turned a quarter, so
    /// up is up. With a Nunchuk plugged in it is held upright again.
    pub sideways: bool,
    pub bindings: Vec<Binding>,
}

/// Something to tell the user before a control is changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Conflict {
    /// The control already does something else, which it would stop doing.
    Taken(Action),
    /// Other controls already do this.
    Duplicate(Vec<Trigger>),
    /// Nothing would lead Home any more (holding the Home button still does).
    NoWayHome,
}

impl Profile {
    pub fn builtin(&self) -> Option<Builtin> {
        Builtin::from_id(&self.id)
    }

    /// Changed from what "reset" would give.
    pub fn is_changed(&self) -> bool {
        let f = self.base.profile();
        self.hand != f.hand
            || self.stick != f.stick
            || self.sideways != f.sideways
            || self.bindings != f.bindings
    }

    /// Back to the profile it started as; the name stays.
    pub fn reset(&mut self) {
        *self = Self {
            id: std::mem::take(&mut self.id),
            name: std::mem::take(&mut self.name),
            ..self.base.profile()
        };
    }

    pub fn action_of(&self, t: Trigger) -> Option<&Action> {
        self.bindings
            .iter()
            .find(|b| b.trigger == t)
            .map(|b| &b.action)
    }

    /// The button does something, alone or with others.
    pub fn uses(&self, b: Button) -> bool {
        self.bindings.iter().any(|x| x.trigger.buttons.contains(b))
    }

    /// Nothing it does, alone or with others, needs the hand.
    pub fn needs_no_hand(&self, b: Button) -> bool {
        let mut does = (self.bindings.iter()).filter(|x| x.trigger.buttons.contains(b));
        does.all(|x| x.action.needs_no_hand())
    }

    /// Everything on the same controller that does this.
    pub fn triggers_of(&self, a: &Action, like: Trigger) -> Vec<Trigger> {
        self.bindings
            .iter()
            .filter(|b| b.action == *a && b.trigger.buttons.part() == like.buttons.part())
            .map(|b| b.trigger)
            .collect()
    }

    /// The D-pad is turned: the remote is held sideways, and it can't be with
    /// a Nunchuk in the other hand.
    pub fn turned(&self, extension: Extension) -> bool {
        self.sideways && extension != Extension::Nunchuk
    }

    /// It makes the remote a game controller.
    pub fn is_pad(&self) -> bool {
        self.stick == StickUse::Pad
            || self
                .bindings
                .iter()
                .any(|b| matches!(b.action, Action::Pad(_)))
    }

    /// A control of the remote itself does this, with nothing plugged in.
    pub fn has(&self, a: &Action) -> bool {
        self.bindings.iter().any(|b| {
            b.action == *a
                && b.trigger.buttons.part() == Some(super::button::Part::Remote)
                && !b.trigger.buttons.contains(Button::C)
                && !b.trigger.buttons.contains(Button::Z)
        })
    }

    pub fn reaches_home(&self) -> bool {
        self.has(&Action::Home)
    }

    /// What leads on to the next profile.
    pub fn switches(&self) -> impl Iterator<Item = Trigger> {
        self.bindings
            .iter()
            .filter(|b| b.action == Action::NextProfile)
            .map(|b| b.trigger)
    }

    /// What giving `t` the action `a` would run into; empty when nothing.
    pub fn conflicts(&self, t: Trigger, a: &Action) -> Vec<Conflict> {
        let mut found = Vec::new();
        if let Some(old) = self.action_of(t).filter(|old| *old != a) {
            found.push(Conflict::Taken(old.clone()));
        }
        if a.exclusive() {
            let others: Vec<Trigger> = self
                .triggers_of(a, t)
                .into_iter()
                .filter(|o| *o != t)
                .collect();
            if !others.is_empty() {
                found.push(Conflict::Duplicate(others));
            }
        }
        if self.reaches_home() && self.base != Builtin::HandsOff {
            let mut after = self.clone();
            after.assign(t, a.clone(), true);
            if !after.reaches_home() {
                found.push(Conflict::NoWayHome);
            }
        }
        found
    }

    /// Give `t` the action `a`. Without `keep_others`, other controls on the
    /// same controller stop doing it.
    pub fn assign(&mut self, t: Trigger, a: Action, keep_others: bool) {
        if !keep_others && a.exclusive() {
            let part = t.buttons.part();
            self.bindings
                .retain(|b| b.trigger == t || b.action != a || b.trigger.buttons.part() != part);
        }
        match self.bindings.iter_mut().find(|b| b.trigger == t) {
            Some(b) => b.action = a,
            None => self.bindings.push(Binding {
                trigger: t,
                action: a,
            }),
        }
    }

    /// The control does nothing from now on.
    pub fn clear(&mut self, t: Trigger) {
        self.bindings.retain(|b| b.trigger != t);
    }
}

/// Every profile that comes with CatosTV, as shipped.
pub fn builtins() -> Vec<Profile> {
    Builtin::ALL.into_iter().map(Builtin::profile).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use Button::{A, B, Home, One, Two};

    #[test]
    fn the_shipped_profiles_are_sound() {
        for p in builtins() {
            // No control is given two jobs.
            for (i, b) in p.bindings.iter().enumerate() {
                assert!(
                    !p.bindings[..i].iter().any(|x| x.trigger == b.trigger),
                    "{}: {} twice",
                    p.id,
                    b.trigger.encode()
                );
                assert!(b.trigger.buttons.part().is_some());
            }
            assert!(!p.is_changed(), "{}", p.id);
            if p.base != Builtin::HandsOff {
                assert!(p.reaches_home(), "{} has no way Home", p.id);
                assert_eq!(
                    p.action_of(Trigger::hold(&[Home])),
                    Some(&Action::Quick),
                    "{}",
                    p.id
                );
            }
        }
    }

    #[test]
    fn the_factory_profile_matches_catostv_remotes() {
        let p = Builtin::Standard.profile();
        for (b, a) in [
            (Button::Up, Action::Up),
            (Button::Down, Action::Down),
            (Button::Left, Action::Left),
            (Button::Right, Action::Right),
            (A, Action::Select),
            (B, Action::Back),
            (Home, Action::Home),
        ] {
            assert_eq!(p.action_of(Trigger::press(&[b])), Some(&a));
        }
        assert_eq!(p.hand, Hand::Auto);
    }

    #[test]
    fn conflicts_are_named_before_saving() {
        let p = Builtin::Standard.profile();
        // 1 opens options; giving it Back means it stops, and B has Back.
        assert_eq!(
            p.conflicts(Trigger::press(&[One]), &Action::Back),
            vec![
                Conflict::Taken(Action::Options),
                Conflict::Duplicate(vec![Trigger::press(&[B]), Trigger::press(&[Button::C])]),
            ]
        );
        // A free chord with a key: nothing in the way.
        assert_eq!(
            p.conflicts(Trigger::press(&[A, B]), &Action::Key(57)),
            vec![]
        );
        // The same thing again is no conflict.
        assert_eq!(p.conflicts(Trigger::press(&[A]), &Action::Select).len(), 1);
        // The Classic Controller has its own OK: not a duplicate.
        let on_classic = p.conflicts(Trigger::press(&[Button::ClassicY]), &Action::Select);
        assert_eq!(
            on_classic,
            vec![
                Conflict::Taken(Action::PlayPause),
                Conflict::Duplicate(vec![Trigger::press(&[Button::ClassicA])]),
            ]
        );
    }

    #[test]
    fn losing_the_way_home_is_a_conflict() {
        let p = Builtin::Standard.profile();
        assert_eq!(
            p.conflicts(Trigger::press(&[Home]), &Action::Mute),
            vec![Conflict::Taken(Action::Home), Conflict::NoWayHome]
        );
        // With a second way Home it is not.
        let mut p = p;
        p.assign(Trigger::press(&[One, Two]), Action::Home, true);
        assert_eq!(
            p.conflicts(Trigger::press(&[Home]), &Action::Mute),
            vec![Conflict::Taken(Action::Home)]
        );
    }

    #[test]
    fn assign_moves_or_keeps_both() {
        let mut p = Builtin::Standard.profile();
        p.assign(Trigger::press(&[One]), Action::Select, true);
        assert_eq!(
            p.triggers_of(&Action::Select, Trigger::press(&[A])).len(),
            3,
            "1, A and Z"
        );
        p.assign(Trigger::press(&[One]), Action::Select, false);
        assert_eq!(
            p.triggers_of(&Action::Select, Trigger::press(&[A])),
            vec![Trigger::press(&[One])]
        );
        // The Classic Controller kept its own.
        assert_eq!(
            p.action_of(Trigger::press(&[Button::ClassicA])),
            Some(&Action::Select)
        );
        p.clear(Trigger::press(&[One]));
        assert_eq!(p.action_of(Trigger::press(&[One])), None);
        assert!(p.is_changed());
        p.reset();
        assert_eq!(p, Builtin::Standard.profile());
    }

    #[test]
    fn a_button_needs_the_hand_if_anything_it_does_needs_it() {
        let mut p = Builtin::Standard.profile();
        assert!(p.needs_no_hand(B) && p.needs_no_hand(Button::Plus));
        assert!(!p.needs_no_hand(A) && !p.needs_no_hand(One));
        p.assign(Trigger::hold(&[B]), Action::RightClick, true);
        assert!(!p.needs_no_hand(B));
        p.assign(Trigger::press(&[A, Button::Plus]), Action::Grab, true);
        assert!(!p.needs_no_hand(Button::Plus));
        // This one does nothing any more.
        p.clear(Trigger::press(&[One]));
        assert!(p.needs_no_hand(One));
    }

    #[test]
    fn reset_keeps_the_users_name() {
        let mut p = Profile {
            id: "user-1".into(),
            name: "Sofa".into(),
            ..Builtin::Tv.profile()
        };
        p.bindings.clear();
        p.reset();
        assert_eq!((p.id.as_str(), p.name.as_str()), ("user-1", "Sofa"));
        assert_eq!(p.bindings, Builtin::Tv.profile().bindings);
    }

    #[test]
    fn words_round_trip() {
        for h in Hand::ALL {
            assert_eq!(Hand::parse(h.name()), Some(h));
        }
        for u in StickUse::ALL {
            assert_eq!(StickUse::parse(u.name()), Some(u));
        }
        for b in Builtin::ALL {
            assert_eq!(Builtin::from_id(b.id()), Some(b));
        }
    }
}
