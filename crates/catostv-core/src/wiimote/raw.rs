//! A remote's own reports, as they come over Bluetooth. While a game has the
//! remote ([`super::lend`]) the kernel's Wii driver is not there to take them
//! apart. CatosTV then only listens: for Home, and for the D-pad and the hand
//! in Quick settings over the game.
//!
//! What a report holds is the game's choice. The buttons are in nearly all of
//! them, the camera's dots only while the game wants them.

use super::button::Button;
use super::device::Node;
use super::engine::{Engine, Out};

/// The buttons in the first two bytes.
const BUTTONS: [[(u8, Button); 5]; 2] = [
    [
        (0x01, Button::Left),
        (0x02, Button::Right),
        (0x04, Button::Down),
        (0x08, Button::Up),
        (0x10, Button::Plus),
    ],
    [
        (0x01, Button::Two),
        (0x02, Button::One),
        (0x04, Button::B),
        (0x08, Button::A),
        (0x10, Button::Minus),
    ],
];
const HOME: u8 = 0x80;
/// A dot the camera doesn't see.
const NO_DOT: (i32, i32) = (1023, 1023);

/// What a report says, as far as CatosTV uses it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    pub down: Vec<Button>,
    /// As the kernel's driver gives them.
    pub accel: Option<[i32; 3]>,
    pub dots: Option<[(i32, i32); 4]>,
    /// The battery's byte, in per cent of 255 (as `device::battery_bars`
    /// wants it).
    pub battery: Option<u8>,
}

/// `None`: it has no buttons, or is none.
pub fn parse(report: &[u8]) -> Option<Report> {
    let (&id, body) = report.split_first()?;
    let keys = body.get(..2)?;
    // Where the accelerometer and the camera are in it, and how the camera's
    // dots are packed.
    enum Dots {
        Two([usize; 2]),
        One(usize),
    }
    let (accel, dots) = match id {
        0x20..=0x22 | 0x30 | 0x32 | 0x34 => (false, None),
        0x31 | 0x35 => (true, None),
        0x33 => (true, Some(Dots::One(5))),
        0x36 => (false, Some(Dots::Two([2, 7]))),
        0x37 => (true, Some(Dots::Two([5, 10]))),
        // Everything about two dots, in turns. Its accelerometer is in
        // pieces, which nobody here needs.
        0x3E | 0x3F => (false, None),
        _ => return None,
    };
    let mut down = Vec::new();
    for (byte, all) in keys.iter().zip(BUTTONS) {
        down.extend(all.iter().filter(|(bit, _)| byte & bit != 0).map(|b| b.1));
    }
    if keys[1] & HOME != 0 {
        down.push(Button::Home);
    }
    let accel = body.get(2..5).filter(|_| accel).map(|a| {
        let low = [
            keys[0] >> 5 & 3,
            (keys[1] >> 5 & 1) << 1,
            (keys[1] >> 6 & 1) << 1,
        ];
        [0, 1, 2].map(|i| (i32::from(a[i]) << 2 | i32::from(low[i])) - 0x200)
    });
    let wide = |low: u8, high: u8| i32::from(low) | i32::from(high & 3) << 8;
    let dots = match dots {
        None => None,
        Some(Dots::One(at)) => body.get(at..at + 12).map(|d| {
            let mut dots = [NO_DOT; 4];
            for (dot, d) in dots.iter_mut().zip(d.as_chunks::<3>().0) {
                *dot = (wide(d[0], d[2] >> 4), wide(d[1], d[2] >> 6));
            }
            dots
        }),
        Some(Dots::Two(at)) => body.get(at[0]..at[1] + 5).map(|d| {
            let mut dots = [NO_DOT; 4];
            for (pair, d) in dots
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .zip(d.as_chunks::<5>().0)
            {
                pair[0] = (wide(d[0], d[2] >> 4), wide(d[1], d[2] >> 6));
                pair[1] = (wide(d[3], d[2]), wide(d[4], d[2] >> 2));
            }
            dots
        }),
    };
    let battery = (body.get(5).filter(|_| id == 0x20)).map(|b| (u16::from(*b) * 100 / 255) as u8);
    Some(Report {
        down,
        accel,
        dots,
        battery,
    })
}

/// Hands a report to the remote's engine.
pub fn feed(r: &Report, e: &mut Engine, now: f64) -> Vec<Out> {
    let mut outs = Vec::new();
    for (_, b) in BUTTONS.iter().flatten().chain(&[(0, Button::Home)]) {
        outs.extend(e.button(*b, r.down.contains(b), now));
    }
    if let Some(a) = r.accel {
        outs.extend(e.accel(a, now));
    }
    if let Some(dots) = r.dots {
        for ((x, y), code) in dots.iter().zip((0x10..).step_by(2)) {
            e.camera_axis(code, *x);
            e.camera_axis(code + 1, *y);
        }
        outs.extend(e.camera_frame(now));
    }
    outs
}

/// The parts of a remote that are not there while it is lent.
pub const GONE: [Node; 5] = [
    Node::Ir,
    Node::Accel,
    Node::MotionPlus,
    Node::Nunchuk,
    Node::Classic,
];

#[cfg(test)]
mod tests {
    use super::super::config::Config;
    use super::super::engine::{Play, Screen};
    use super::*;
    use crate::ipc::ShellCommand;
    use crate::uinput::Front;

    fn buttons(report: &[u8]) -> Vec<Button> {
        parse(report).unwrap().down
    }

    #[test]
    fn every_button_has_its_bit() {
        use Button::*;
        for (report, b) in [
            ([0x30, 0x01, 0], Left),
            ([0x30, 0x02, 0], Right),
            ([0x30, 0x04, 0], Down),
            ([0x30, 0x08, 0], Up),
            ([0x30, 0x10, 0], Plus),
            ([0x30, 0, 0x01], Two),
            ([0x30, 0, 0x02], One),
            ([0x30, 0, 0x04], B),
            ([0x30, 0, 0x08], A),
            ([0x30, 0, 0x10], Minus),
            ([0x30, 0, 0x80], Home),
        ] {
            assert_eq!(buttons(&report), [b]);
        }
        // The accelerometer's bits between them are none.
        assert_eq!(buttons(&[0x31, 0x60, 0x60, 1, 2, 3]), []);
        assert_eq!(buttons(&[0x30, 0x1F, 0x9F]).len(), 11);
    }

    #[test]
    fn reports_are_taken_apart_like_the_kernel_does() {
        // X = 0x80 and 11, Y = 0x81 and 1, Z = 0x9A and 0.
        let r = parse(&[0x31, 0x60, 0x20, 0x80, 0x81, 0x9A]).unwrap();
        let at = |high: i32, low: i32| (high << 2 | low) - 0x200;
        assert_eq!(r.accel, Some([at(0x80, 3), at(0x81, 2), at(0x9A, 0)]));
        // Three bytes for each dot: x, y, and their upper bits with the size.
        let dot = [0x34, 0x12, 0b1001_0011];
        let mut report = vec![0x33, 0, 0, 1, 2, 3];
        report.extend(dot);
        report.extend([0xFF; 9]);
        let r = parse(&report).unwrap();
        assert_eq!(r.dots, Some([(0x134, 0x212), NO_DOT, NO_DOT, NO_DOT]));
        // Five bytes for two.
        let pair = [0x34, 0x12, 0b10_01_01_11, 0x56, 0x78];
        for head in [&[0x36, 0, 0][..], &[0x37, 0, 0, 1, 2, 3]] {
            let report = [head, &pair, &[0xFF; 5], &[0; 9]].concat();
            let r = parse(&report).unwrap();
            let all = [(0x134, 0x212), (0x356, 0x178), NO_DOT, NO_DOT];
            assert_eq!(r.dots, Some(all), "{head:?}");
        }
        // The answer to a question, with the battery.
        let r = parse(&[0x20, 0, 0x80, 0x10, 0, 0, 0xC8]).unwrap();
        assert_eq!((r.battery, r.down), (Some(78), vec![Button::Home]));
    }

    #[test]
    fn what_is_cut_off_or_unknown_does_no_harm() {
        let mut long = vec![0x37, 0xFF, 0xFF];
        long.extend([0xAB; 30]);
        for id in 0..=0xFF {
            long[0] = id;
            for n in 0..long.len() {
                if let Some(r) = parse(&long[..n]) {
                    assert!(n > 2 && !(r.dots.is_some() && n < 13), "{id:#x} {n}");
                }
            }
        }
        // Only the extension's bytes.
        assert_eq!(parse(&[0x3D; 22]), None);
        assert_eq!(parse(&[]), None);
    }

    #[test]
    fn a_lent_remote_moves_through_quick_settings() {
        let mut e = Engine::new(Config::default(), Screen::default(), 0.0);
        let mut at = 0.0;
        let mut say = |e: &mut Engine, report: &[u8]| {
            at += 0.01;
            feed(&parse(report).unwrap(), e, at)
        };
        let down = Out::Shell(ShellCommand::NavDown);
        assert!(say(&mut e, &[0x30, 0x04, 0]).contains(&down));
        // Held is pressed once; a report without buttons lets go of none.
        assert!(!say(&mut e, &[0x30, 0x04, 0]).contains(&down));
        assert!(e.holds());
        say(&mut e, &[0x30, 0, 0]);
        assert!(!e.holds());
        let game = Screen {
            front: Front::App,
            game: Play::Wii,
            ..Screen::default()
        };
        e.screen(&game, 1.0);
        assert_eq!(feed(&parse(&[0x30, 0x1F, 0x1F]).unwrap(), &mut e, 1.1), []);
    }
}
