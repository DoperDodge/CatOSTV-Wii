//! The remote's buttons and sticks, the same for every generation and
//! extension: the kernel's key codes and stick ranges end here.

use super::device::Node;

/// Every button CatosTV knows, extensions included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum Button {
    Up,
    Down,
    Left,
    Right,
    A,
    B,
    One,
    Two,
    Plus,
    Minus,
    Home,
    // Nunchuk
    C,
    Z,
    // Classic Controller
    ClassicUp,
    ClassicDown,
    ClassicLeft,
    ClassicRight,
    ClassicA,
    ClassicB,
    ClassicX,
    ClassicY,
    ClassicL,
    ClassicR,
    ClassicZl,
    ClassicZr,
    ClassicPlus,
    ClassicMinus,
    ClassicHome,
}

/// Which device a button is on. A remote and a Classic Controller may both
/// have, say, OK without that being a conflict: they are held separately.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// The remote and the Nunchuk (one in each hand).
    Remote,
    Classic,
}

impl Button {
    pub const ALL: [Button; 28] = [
        Self::Up,
        Self::Down,
        Self::Left,
        Self::Right,
        Self::A,
        Self::B,
        Self::One,
        Self::Two,
        Self::Plus,
        Self::Minus,
        Self::Home,
        Self::C,
        Self::Z,
        Self::ClassicUp,
        Self::ClassicDown,
        Self::ClassicLeft,
        Self::ClassicRight,
        Self::ClassicA,
        Self::ClassicB,
        Self::ClassicX,
        Self::ClassicY,
        Self::ClassicL,
        Self::ClassicR,
        Self::ClassicZl,
        Self::ClassicZr,
        Self::ClassicPlus,
        Self::ClassicMinus,
        Self::ClassicHome,
    ];

    /// The button behind an evdev key code of this part of the remote.
    /// (Plus and Minus are `KEY_NEXT` and `KEY_PREVIOUS` to the driver.)
    pub fn from_key(node: Node, code: u16) -> Option<Self> {
        const KEY_UP: u16 = 103;
        const KEY_LEFT: u16 = 105;
        const KEY_RIGHT: u16 = 106;
        const KEY_DOWN: u16 = 108;
        const KEY_NEXT: u16 = 0x197;
        const KEY_PREVIOUS: u16 = 0x19c;
        const BTN_1: u16 = 0x101;
        const BTN_2: u16 = 0x102;
        const BTN_A: u16 = 0x130;
        const BTN_B: u16 = 0x131;
        const BTN_C: u16 = 0x132;
        const BTN_X: u16 = 0x133;
        const BTN_Y: u16 = 0x134;
        const BTN_Z: u16 = 0x135;
        const BTN_TL: u16 = 0x136;
        const BTN_TR: u16 = 0x137;
        const BTN_TL2: u16 = 0x138;
        const BTN_TR2: u16 = 0x139;
        const BTN_MODE: u16 = 0x13c;
        Some(match (node, code) {
            (Node::Core, KEY_UP) => Self::Up,
            (Node::Core, KEY_DOWN) => Self::Down,
            (Node::Core, KEY_LEFT) => Self::Left,
            (Node::Core, KEY_RIGHT) => Self::Right,
            (Node::Core, BTN_A) => Self::A,
            (Node::Core, BTN_B) => Self::B,
            (Node::Core, BTN_1) => Self::One,
            (Node::Core, BTN_2) => Self::Two,
            (Node::Core, KEY_NEXT) => Self::Plus,
            (Node::Core, KEY_PREVIOUS) => Self::Minus,
            (Node::Core, BTN_MODE) => Self::Home,
            (Node::Nunchuk, BTN_C) => Self::C,
            (Node::Nunchuk, BTN_Z) => Self::Z,
            (Node::Classic, KEY_UP) => Self::ClassicUp,
            (Node::Classic, KEY_DOWN) => Self::ClassicDown,
            (Node::Classic, KEY_LEFT) => Self::ClassicLeft,
            (Node::Classic, KEY_RIGHT) => Self::ClassicRight,
            (Node::Classic, BTN_A) => Self::ClassicA,
            (Node::Classic, BTN_B) => Self::ClassicB,
            (Node::Classic, BTN_X) => Self::ClassicX,
            (Node::Classic, BTN_Y) => Self::ClassicY,
            (Node::Classic, BTN_TL) => Self::ClassicL,
            (Node::Classic, BTN_TR) => Self::ClassicR,
            (Node::Classic, BTN_TL2) => Self::ClassicZl,
            (Node::Classic, BTN_TR2) => Self::ClassicZr,
            (Node::Classic, KEY_NEXT) => Self::ClassicPlus,
            (Node::Classic, KEY_PREVIOUS) => Self::ClassicMinus,
            (Node::Classic, BTN_MODE) => Self::ClassicHome,
            _ => return None,
        })
    }

    /// The evdev key code of a button (the reverse of [`Self::from_key`]),
    /// for reading which buttons are down when a remote is opened.
    pub fn key(self) -> (Node, u16) {
        for node in [Node::Core, Node::Nunchuk, Node::Classic] {
            for code in (103..=108).chain(0x101..=0x102).chain(0x130..=0x13c) {
                if Self::from_key(node, code) == Some(self) {
                    return (node, code);
                }
            }
            for code in [0x197, 0x19c] {
                if Self::from_key(node, code) == Some(self) {
                    return (node, code);
                }
            }
        }
        unreachable!("every button comes from a key")
    }

    /// The D-pad of a remote held sideways, the camera to the left: up is up
    /// again.
    pub fn sideways(self) -> Self {
        match self {
            Self::Right => Self::Up,
            Self::Up => Self::Left,
            Self::Left => Self::Down,
            Self::Down => Self::Right,
            other => other,
        }
    }

    /// The other way round: what to press on a remote held sideways for this
    /// direction.
    pub fn upright(self) -> Self {
        Button::ALL
            .into_iter()
            .find(|b| b.sideways() == self)
            .unwrap_or(self)
    }

    /// Name in the configuration file.
    pub fn name(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Down => "down",
            Self::Left => "left",
            Self::Right => "right",
            Self::A => "a",
            Self::B => "b",
            Self::One => "1",
            Self::Two => "2",
            Self::Plus => "plus",
            Self::Minus => "minus",
            Self::Home => "home",
            Self::C => "c",
            Self::Z => "z",
            Self::ClassicUp => "classic-up",
            Self::ClassicDown => "classic-down",
            Self::ClassicLeft => "classic-left",
            Self::ClassicRight => "classic-right",
            Self::ClassicA => "classic-a",
            Self::ClassicB => "classic-b",
            Self::ClassicX => "classic-x",
            Self::ClassicY => "classic-y",
            Self::ClassicL => "classic-l",
            Self::ClassicR => "classic-r",
            Self::ClassicZl => "classic-zl",
            Self::ClassicZr => "classic-zr",
            Self::ClassicPlus => "classic-plus",
            Self::ClassicMinus => "classic-minus",
            Self::ClassicHome => "classic-home",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.name() == s)
    }

    /// What is printed on the button (or where it is), for the screen.
    pub fn label(self) -> &'static str {
        match self {
            Self::Up | Self::ClassicUp => "Up",
            Self::Down | Self::ClassicDown => "Down",
            Self::Left | Self::ClassicLeft => "Left",
            Self::Right | Self::ClassicRight => "Right",
            Self::A | Self::ClassicA => "A",
            Self::B | Self::ClassicB => "B",
            Self::One => "1",
            Self::Two => "2",
            Self::Plus | Self::ClassicPlus => "+",
            Self::Minus | Self::ClassicMinus => "-",
            Self::Home | Self::ClassicHome => "Home",
            Self::C => "C",
            Self::Z => "Z",
            Self::ClassicX => "X",
            Self::ClassicY => "Y",
            Self::ClassicL => "L",
            Self::ClassicR => "R",
            Self::ClassicZl => "ZL",
            Self::ClassicZr => "ZR",
        }
    }

    pub fn part(self) -> Part {
        if self >= Self::ClassicUp {
            Part::Classic
        } else {
            Part::Remote
        }
    }

    const fn bit(self) -> u32 {
        1 << self as u8
    }
}

/// Some buttons, held or named together.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ButtonSet(u32);

impl ButtonSet {
    pub const EMPTY: Self = Self(0);

    pub fn of(buttons: &[Button]) -> Self {
        Self(buttons.iter().fold(0, |s, b| s | b.bit()))
    }

    pub fn insert(&mut self, b: Button) {
        self.0 |= b.bit();
    }

    pub fn remove(&mut self, b: Button) {
        self.0 &= !b.bit();
    }

    pub fn contains(self, b: Button) -> bool {
        self.0 & b.bit() != 0
    }

    pub fn contains_all(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn overlaps(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub fn len(self) -> usize {
        self.0.count_ones() as usize
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn iter(self) -> impl Iterator<Item = Button> {
        Button::ALL.into_iter().filter(move |b| self.contains(*b))
    }

    pub fn map(self, f: impl Fn(Button) -> Button) -> Self {
        let mut set = Self::EMPTY;
        self.iter().for_each(|b| set.insert(f(b)));
        set
    }

    /// `a+b`, for the configuration file and the status file.
    pub fn encode(self) -> String {
        self.iter().map(Button::name).collect::<Vec<_>>().join("+")
    }

    pub fn parse(s: &str) -> Option<Self> {
        let mut set = Self::EMPTY;
        for name in s.split('+') {
            set.insert(Button::parse(name.trim())?);
        }
        Some(set)
    }

    /// The part of the controller the buttons are on; `None` when they are
    /// spread over both (nobody holds both at once) or there are none.
    pub fn part(self) -> Option<Part> {
        let first = self.iter().next()?.part();
        self.iter().all(|b| b.part() == first).then_some(first)
    }
}

impl From<Button> for ButtonSet {
    fn from(b: Button) -> Self {
        Self(b.bit())
    }
}

/// An analog stick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stick {
    Nunchuk,
    ClassicLeft,
    ClassicRight,
}

/// An analog axis of an extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    X(Stick),
    Y(Stick),
    /// Classic Controller shoulder buttons, how far they are pressed.
    TriggerL,
    TriggerR,
}

impl Axis {
    /// The axis behind an evdev `ABS_HAT*` code of this extension.
    pub fn from_code(node: Node, code: u16) -> Option<Self> {
        Some(match (node, code) {
            (Node::Nunchuk, 0x10) => Self::X(Stick::Nunchuk),
            (Node::Nunchuk, 0x11) => Self::Y(Stick::Nunchuk),
            (Node::Classic, 0x12) => Self::X(Stick::ClassicLeft),
            (Node::Classic, 0x13) => Self::Y(Stick::ClassicLeft),
            (Node::Classic, 0x14) => Self::X(Stick::ClassicRight),
            (Node::Classic, 0x15) => Self::Y(Stick::ClassicRight),
            (Node::Classic, 0x16) => Self::TriggerR,
            (Node::Classic, 0x17) => Self::TriggerL,
            _ => return None,
        })
    }
}

/// Where a stick is: right and **down** are positive (like the screen and
/// every other controller; the kernel reports up as positive), each -1..=1.
///
/// The sticks have no calibration in the driver: they rest a little off
/// centre and stop well before their declared range. The first position is
/// taken as the centre when it is close to it, and the range grows with the
/// furthest position seen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StickState {
    raw: [f64; 2],
    centre: [Option<f64>; 2],
    reach: f64,
}

impl StickState {
    pub fn new(stick: Stick) -> Self {
        Self {
            raw: [0.0; 2],
            centre: [None; 2],
            reach: match stick {
                Stick::Nunchuk => 85.0,
                Stick::ClassicLeft | Stick::ClassicRight => 22.0,
            },
        }
    }

    /// A new raw position on one axis (`y` = the vertical one).
    pub fn set(&mut self, y: bool, raw: i32) {
        let i = usize::from(y);
        let raw = f64::from(raw);
        let centre = *self.centre[i].get_or_insert(if raw.abs() < self.reach * 0.25 {
            raw
        } else {
            0.0
        });
        self.raw[i] = raw - centre;
        self.reach = self.reach.max(self.raw[i].abs());
    }

    /// Position with `dead` (0..1 of the way) left out and the rest scaled
    /// back to the full range, so slow movements stay possible right at the
    /// edge of the dead zone.
    pub fn value(&self, dead: f64) -> (f64, f64) {
        let (x, y) = (self.raw[0] / self.reach, -self.raw[1] / self.reach);
        let len = x.hypot(y);
        let dead = dead.clamp(0.0, 0.9);
        if len <= dead || len == 0.0 {
            return (0.0, 0.0);
        }
        let scaled = ((len - dead) / (1.0 - dead)).min(1.0);
        (x / len * scaled, y / len * scaled)
    }
}

/// A Classic Controller shoulder button's travel (0..=62 to the driver),
/// 0..=1. The original controller's rest around 8 to 10 of 62.
pub fn trigger_value(raw: i32) -> f64 {
    ((f64::from(raw) - 12.0) / 44.0).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_button_has_one_key_and_one_name() {
        for b in Button::ALL {
            let (node, code) = b.key();
            assert_eq!(Button::from_key(node, code), Some(b), "{b:?}");
            assert_eq!(Button::parse(b.name()), Some(b), "{b:?}");
            assert_eq!(
                Button::ALL.iter().filter(|o| o.name() == b.name()).count(),
                1
            );
        }
        assert_eq!(Button::parse("nope"), None);
    }

    #[test]
    fn the_same_key_means_different_buttons_on_different_parts() {
        assert_eq!(Button::from_key(Node::Core, 0x130), Some(Button::A));
        assert_eq!(
            Button::from_key(Node::Classic, 0x130),
            Some(Button::ClassicA)
        );
        assert_eq!(Button::from_key(Node::Nunchuk, 0x130), None);
        assert_eq!(Button::from_key(Node::Ir, 0x130), None);
        // Not a remote button at all.
        assert_eq!(Button::from_key(Node::Core, 30), None);
    }

    #[test]
    fn sets() {
        let mut s = ButtonSet::of(&[Button::B, Button::A]);
        assert_eq!(s.encode(), "a+b");
        assert_eq!(ButtonSet::parse("b + a"), Some(s));
        assert_eq!(ButtonSet::parse("a+nope"), None);
        assert_eq!(ButtonSet::parse(""), None);
        assert_eq!(s.len(), 2);
        assert!(s.contains_all(Button::A.into()));
        s.remove(Button::A);
        assert!(!s.contains(Button::A) && s.contains(Button::B));
        assert_eq!(s.part(), Some(Part::Remote));
        s.insert(Button::ClassicA);
        assert_eq!(s.part(), None);
        assert_eq!(ButtonSet::EMPTY.part(), None);
    }

    #[test]
    fn sticks_centre_themselves_and_reach_the_edge() {
        let mut s = StickState::new(Stick::Nunchuk);
        // Rests at (4, -3), as real ones do.
        s.set(false, 4);
        s.set(true, -3);
        assert_eq!(s.value(0.0), (0.0, 0.0));
        // Pushed right as far as this stick goes (short of the full range).
        s.set(false, 89);
        let (x, y) = s.value(0.0);
        assert!((x - 1.0).abs() < 0.01 && y == 0.0, "{x} {y}");
        // Up is negative, like on the screen.
        s.set(false, 4);
        s.set(true, 82);
        let (_, y) = s.value(0.0);
        assert!(y < -0.99, "{y}");
        // A stick that travels further than expected still ends at 1.
        s.set(true, 120);
        assert!((s.value(0.0).1 + 1.0).abs() < 0.01);
    }

    #[test]
    fn a_stick_held_over_at_the_start_is_not_taken_for_the_centre() {
        let mut s = StickState::new(Stick::Nunchuk);
        s.set(false, 90);
        s.set(true, 0);
        assert!(s.value(0.15).0 > 0.95);
    }

    #[test]
    fn dead_zone_has_no_step_at_its_edge() {
        let mut s = StickState::new(Stick::ClassicLeft);
        s.set(false, 0);
        s.set(true, 0);
        s.set(false, 3); // 3 / 22 = 0.136
        assert_eq!(s.value(0.2), (0.0, 0.0));
        s.set(false, 5); // 0.227, just outside
        let (x, _) = s.value(0.2);
        assert!(x > 0.0 && x < 0.06, "{x}");
    }

    #[test]
    fn axes_and_triggers() {
        assert_eq!(
            Axis::from_code(Node::Nunchuk, 0x11),
            Some(Axis::Y(Stick::Nunchuk))
        );
        assert_eq!(Axis::from_code(Node::Classic, 0x16), Some(Axis::TriggerR));
        // The IR camera uses the same codes for its dots.
        assert_eq!(Axis::from_code(Node::Ir, 0x10), None);
        assert_eq!(trigger_value(8), 0.0);
        assert_eq!(trigger_value(62), 1.0);
        assert!(trigger_value(34) > 0.4 && trigger_value(34) < 0.6);
    }
}
