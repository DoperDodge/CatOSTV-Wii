//! The game controller games see while a game profile is on.
//!
//! The remote's buttons become buttons, a D-pad and triggers of an ordinary
//! controller ([`crate::uinput::VirtualGamepad`]). On that controller the
//! D-pad and the triggers are axes, which more than one thing can push: two
//! arrows, or a button and the Classic Controller's own trigger. [`State`]
//! puts them together.

use super::action::PadButton;
use super::engine::PadAxis;
use crate::uinput::{
    ABS_HAT0X, ABS_HAT0Y, ABS_RX, ABS_RY, ABS_RZ, ABS_X, ABS_Y, ABS_Z, VirtualGamepad,
};

/// Something to send to the controller.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Change {
    Button(u16, bool),
    Axis(u16, f64),
}

#[derive(Debug, Default)]
pub struct State {
    /// Up, down, left, right.
    dpad: [bool; 4],
    /// Left and right: pressed by a button, pulled this far.
    triggers: [(bool, f64); 2],
}

impl State {
    pub fn button(&mut self, b: PadButton, down: bool) -> Change {
        if let Some(code) = b.code() {
            return Change::Button(code, down);
        }
        match b {
            PadButton::Lt | PadButton::Rt => {
                let i = usize::from(b == PadButton::Rt);
                self.triggers[i].0 = down;
                self.trigger(i)
            }
            _ => {
                let i = match b {
                    PadButton::Up => 0,
                    PadButton::Down => 1,
                    PadButton::Left => 2,
                    _ => 3,
                };
                self.dpad[i] = down;
                let (code, low, high) = if i < 2 {
                    (ABS_HAT0Y, 0, 1)
                } else {
                    (ABS_HAT0X, 2, 3)
                };
                // Both at once push to neither side.
                let push = |i: usize| f64::from(u8::from(self.dpad[i]));
                Change::Axis(code, push(high) - push(low))
            }
        }
    }

    fn trigger(&self, i: usize) -> Change {
        let (pressed, pulled) = self.triggers[i];
        Change::Axis([ABS_Z, ABS_RZ][i], if pressed { 1.0 } else { pulled })
    }

    pub fn axis(&mut self, axis: PadAxis, value: f64) -> Change {
        let code = match axis {
            PadAxis::LeftX => ABS_X,
            PadAxis::LeftY => ABS_Y,
            PadAxis::RightX => ABS_RX,
            PadAxis::RightY => ABS_RY,
            PadAxis::LeftTrigger | PadAxis::RightTrigger => {
                let i = usize::from(axis == PadAxis::RightTrigger);
                self.triggers[i].1 = value;
                return self.trigger(i);
            }
        };
        Change::Axis(code, value)
    }
}

/// The controller of one remote.
pub struct Pad {
    device: VirtualGamepad,
    state: State,
}

impl Pad {
    pub fn create() -> std::io::Result<Self> {
        Ok(Self {
            device: VirtualGamepad::create(crate::cursor::WII_PAD_NAME)?,
            state: State::default(),
        })
    }

    fn send(&mut self, change: Change) -> std::io::Result<()> {
        match change {
            Change::Button(code, down) => self.device.button(code, down),
            Change::Axis(code, value) => self.device.axis(code, value),
        }
    }

    pub fn button(&mut self, b: PadButton, down: bool) -> std::io::Result<()> {
        let change = self.state.button(b, down);
        self.send(change)
    }

    pub fn axis(&mut self, axis: PadAxis, value: f64) -> std::io::Result<()> {
        let change = self.state.axis(axis, value);
        self.send(change)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_arrows_and_triggers_go_where_games_look() {
        let mut s = State::default();
        assert_eq!(s.button(PadButton::A, true), Change::Button(0x130, true));
        assert_eq!(s.button(PadButton::Up, true), Change::Axis(ABS_HAT0Y, -1.0));
        assert_eq!(
            s.button(PadButton::Right, true),
            Change::Axis(ABS_HAT0X, 1.0)
        );
        // Up is still held when down comes, and stays when down goes.
        assert_eq!(
            s.button(PadButton::Down, true),
            Change::Axis(ABS_HAT0Y, 0.0)
        );
        assert_eq!(
            s.button(PadButton::Down, false),
            Change::Axis(ABS_HAT0Y, -1.0)
        );
        assert_eq!(s.button(PadButton::Up, false), Change::Axis(ABS_HAT0Y, 0.0));
    }

    #[test]
    fn a_button_and_a_trigger_share_the_trigger() {
        let mut s = State::default();
        assert_eq!(s.axis(PadAxis::LeftTrigger, 0.4), Change::Axis(ABS_Z, 0.4));
        assert_eq!(s.button(PadButton::Lt, true), Change::Axis(ABS_Z, 1.0));
        assert_eq!(s.axis(PadAxis::LeftTrigger, 0.6), Change::Axis(ABS_Z, 1.0));
        assert_eq!(s.button(PadButton::Lt, false), Change::Axis(ABS_Z, 0.6));
        assert_eq!(s.button(PadButton::Rt, true), Change::Axis(ABS_RZ, 1.0));
        assert_eq!(s.axis(PadAxis::RightY, -1.0), Change::Axis(ABS_RY, -1.0));
    }

    #[test]
    fn every_button_does_something() {
        for b in PadButton::ALL {
            let mut s = State::default();
            let (on, off) = (s.button(b, true), s.button(b, false));
            assert_ne!(on, off, "{b:?}");
        }
    }
}
