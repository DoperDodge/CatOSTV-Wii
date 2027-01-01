//! A virtual touch screen (`/dev/uinput`) with one finger for the hand of
//! every Wii Remote.
//!
//! Apps know what a finger on a screen means: a tap presses, holding still is
//! a long press, moving drags or scrolls and runs out. So the hand does the
//! same in every app without anybody having to know which of these it is
//! doing. To the compositor this is a real touch screen over all displays;
//! programs that know no touch get a mouse button and its movements from it.
//!
//! The screen reports like most of them do (the kernel's multi-touch protocol
//! B): a slot for every finger, and only what has changed.

use crate::uinput::{
    self, ABS_X, ABS_Y, EV_ABS, EV_KEY, EV_SYN, Identity, UI_SET_EVBIT, UI_SET_KEYBIT,
    UI_SET_PROPBIT, event_bytes,
};
use std::fs::File;
use std::io::{self, Write};

/// Fingers it can tell apart: one for each remote ([`crate::wiimote::seat::MAX`]).
pub const FINGERS: usize = 4;
/// Steps from one side to the other, far more than any display has pixels.
const STEPS: i32 = 65535;

const INPUT_PROP_DIRECT: u16 = 1;
const BTN_TOUCH: u16 = 0x14a;
const ABS_MT_SLOT: u16 = 0x2f;
const ABS_MT_POSITION_X: u16 = 0x35;
const ABS_MT_POSITION_Y: u16 = 0x36;
const ABS_MT_TRACKING_ID: u16 = 0x39;

type Event = (u16, u16, i32);

/// Which fingers are on the screen, and what it says when that changes.
#[derive(Debug, Default)]
struct Fingers {
    down: [bool; FINGERS],
    /// How often one came down: every time it is a new finger.
    count: u16,
}

impl Fingers {
    fn touch(&mut self, n: usize, (x, y): (f64, f64)) -> Vec<Event> {
        let Some(down) = self.down.get(n).copied() else {
            return Vec::new();
        };
        let first = !self.down.contains(&true);
        let mut says = vec![(EV_ABS, ABS_MT_SLOT, n as i32)];
        if !down {
            self.down[n] = true;
            self.count = self.count.wrapping_add(1);
            says.push((EV_ABS, ABS_MT_TRACKING_ID, i32::from(self.count)));
        }
        let steps = |share: f64| (share.clamp(0.0, 1.0) * f64::from(STEPS)).round() as i32;
        says.push((EV_ABS, ABS_MT_POSITION_X, steps(x)));
        says.push((EV_ABS, ABS_MT_POSITION_Y, steps(y)));
        if first {
            says.push((EV_KEY, BTN_TOUCH, 1));
        }
        says.push((EV_SYN, 0, 0));
        says
    }

    fn lift(&mut self, n: usize) -> Vec<Event> {
        if !self.down.get(n).is_some_and(|down| *down) {
            return Vec::new();
        }
        self.down[n] = false;
        let mut says = vec![
            (EV_ABS, ABS_MT_SLOT, n as i32),
            (EV_ABS, ABS_MT_TRACKING_ID, -1),
        ];
        if !self.down.contains(&true) {
            says.push((EV_KEY, BTN_TOUCH, 0));
        }
        says.push((EV_SYN, 0, 0));
        says
    }
}

/// The screen. Dropping it removes the device, and lifts every finger.
pub struct TouchScreen {
    file: File,
    fingers: Fingers,
}

impl TouchScreen {
    /// Create "CatosTV <what>". The compositor needs a moment to open it: what
    /// is done on it at once is lost.
    pub fn create(name: &str) -> io::Result<Self> {
        let bits = [
            (UI_SET_EVBIT, EV_KEY),
            (UI_SET_EVBIT, EV_ABS),
            (UI_SET_KEYBIT, BTN_TOUCH),
            (UI_SET_PROPBIT, INPUT_PROP_DIRECT),
        ];
        // (The single-touch axes are what it is recognised by.)
        let axes = [
            (ABS_X, 0, STEPS),
            (ABS_Y, 0, STEPS),
            (ABS_MT_SLOT, 0, FINGERS as i32 - 1),
            (ABS_MT_TRACKING_ID, 0, i32::from(u16::MAX)),
            (ABS_MT_POSITION_X, 0, STEPS),
            (ABS_MT_POSITION_Y, 0, STEPS),
        ];
        Ok(Self {
            file: uinput::create_device(name, &Identity::own(0x0004), &bits, &axes)?,
            fingers: Fingers::default(),
        })
    }

    fn say(&mut self, events: &[Event]) -> io::Result<()> {
        let bytes: Vec<u8> = events
            .iter()
            .flat_map(|&(kind, code, value)| event_bytes(kind, code, value))
            .collect();
        self.file.write_all(&bytes)
    }

    /// Finger `n` (from 0) comes down here, or moves here if it is down:
    /// shares of all displays together ([`crate::outputs::Layout::place`]).
    pub fn touch(&mut self, n: usize, at: (f64, f64)) -> io::Result<()> {
        let says = self.fingers.touch(n, at);
        self.say(&says)
    }

    pub fn lift(&mut self, n: usize) -> io::Result<()> {
        let says = self.fingers.lift(n);
        self.say(&says)
    }
}

impl Drop for TouchScreen {
    fn drop(&mut self) {
        uinput::destroy_device(&self.file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOWN: Event = (EV_KEY, BTN_TOUCH, 1);
    const UP: Event = (EV_KEY, BTN_TOUCH, 0);
    const DONE: Event = (EV_SYN, 0, 0);

    fn slot(n: i32) -> Event {
        (EV_ABS, ABS_MT_SLOT, n)
    }
    fn id(n: i32) -> Event {
        (EV_ABS, ABS_MT_TRACKING_ID, n)
    }
    fn at(x: i32, y: i32) -> [Event; 2] {
        [
            (EV_ABS, ABS_MT_POSITION_X, x),
            (EV_ABS, ABS_MT_POSITION_Y, y),
        ]
    }

    #[test]
    fn a_finger_comes_down_moves_and_lifts() {
        let mut f = Fingers::default();
        let [x, y] = at(0, STEPS);
        assert_eq!(f.touch(0, (0.0, 1.0)), [slot(0), id(1), x, y, DOWN, DONE]);
        let [x, y] = at(16384, 32768);
        assert_eq!(f.touch(0, (0.25, 0.5)), [slot(0), x, y, DONE]);
        assert_eq!(f.lift(0), [slot(0), id(-1), UP, DONE]);
        assert_eq!(f.lift(0), [], "only once");
        // The next time it is another finger.
        assert_eq!(f.touch(0, (0.0, 0.0))[1], id(2));
    }

    #[test]
    fn every_remote_has_its_own() {
        let mut f = Fingers::default();
        assert!(f.touch(1, (0.5, 0.5)).contains(&DOWN));
        let second = f.touch(3, (0.1, 0.1));
        assert_eq!(second[..2], [slot(3), id(2)]);
        assert!(!second.contains(&DOWN), "the screen is touched already");
        assert!(!f.lift(1).contains(&UP), "the other one is still there");
        assert!(f.lift(3).contains(&UP));
        // A fifth has none.
        assert_eq!(f.touch(FINGERS, (0.5, 0.5)), []);
        assert_eq!(f.lift(FINGERS), []);
        assert_eq!(FINGERS, usize::from(crate::wiimote::seat::MAX));
    }

    #[test]
    fn it_never_leaves_the_screen() {
        let mut f = Fingers::default();
        let [x, y] = at(0, STEPS);
        assert_eq!(f.touch(0, (-0.2, 1.3))[2..4], [x, y]);
        f.count = u16::MAX;
        assert_eq!(f.touch(1, (0.5, 0.5))[1], id(0), "ids begin again");
    }
}
