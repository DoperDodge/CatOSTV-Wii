//! The Wii Remote's pointer: moves the compositor's cursor to a place on a
//! display, clicks and scrolls, through `zwlr_virtual_pointer_v1` (labwc
//! implements it).
//!
//! Why not a uinput device like mouse mode's mouse: that one moves by steps
//! and goes through pointer acceleration, while the remote says *where* the
//! hand is. (An absolute uinput device would be a graphics tablet or a touch
//! screen to libinput.) And what this connection holds down is let go of by
//! the compositor itself when the connection ends, however it ends.
//!
//! The displays are followed on the same connection: a place on the chosen
//! display is worked out as a place in the whole layout, which is what the
//! protocol's absolute motion means. (Tying the pointer to one output is
//! possible too, but labwc forgets that whenever its settings are read
//! again.)

use crate::error::{Error, Result};
use crate::outputs::{Layout, Outputs};
use crate::wayland::{Arg, Conn, Message, REGISTRY, connect, encode, now, rd_global, rd_u32};
use std::os::fd::BorrowedFd;
use std::os::unix::net::UnixStream;
use std::time::Duration;

const MANAGER: &str = "zwlr_virtual_pointer_manager_v1";

/// One notch of a wheel, as libinput reports it.
const NOTCH: f64 = 15.0;
/// Programs move their page by one to twelve pixels for each unit two fingers
/// move (Chromium: twelve). This many pixels of the hand are one unit, so the
/// page stays about where the hand has it.
pub const PAGE_STEP: f64 = 5.0;

/// Steps the layout is divided in for the protocol's absolute motion.
const EXTENT: u32 = 1 << 24;

pub struct VirtualPointer {
    conn: Conn,
    manager: u32,
    /// Made with the first movement: a pointer that is there shows a cursor.
    pointer: Option<u32>,
    /// Buttons held through it.
    down: Vec<u16>,
    /// The connection broke.
    gone: bool,
    outputs: Outputs,
}

impl VirtualPointer {
    /// The pointer of this session's compositor.
    pub fn connect() -> Result<Self> {
        Self::on(connect()?)
    }

    pub fn on(s: UnixStream) -> Result<Self> {
        let mut conn = Conn::new(s);
        let globals = conn.globals()?;
        let Some((manager, ..)) = globals.iter().find(|g| g.1 == MANAGER) else {
            return Err(Error::msg(format!(
                "the compositor does not let programs move the pointer ({MANAGER})"
            )));
        };
        let manager = conn.bind(*manager, MANAGER, 1)?;
        let mut outputs = Outputs::default();
        for (global, interface, version) in &globals {
            outputs.global(&mut conn, (*global, interface, *version))?;
        }
        outputs.settle(&mut conn)?;
        let mut events = Vec::new();
        conn.roundtrip(|obj, op, args| events.push((obj, op, args.to_vec())))?;
        let mut p = Self {
            conn,
            manager,
            pointer: None,
            down: Vec::new(),
            gone: false,
            outputs,
        };
        p.take_note(events)?;
        // Buttons go through here: a compositor that hangs must not hold
        // up the rest of the remote.
        p.conn.set_timeout(Duration::from_millis(200));
        Ok(p)
    }

    fn take_note(&mut self, events: Vec<Message>) -> Result<()> {
        for (obj, op, args) in events {
            match (obj, op) {
                (REGISTRY, 0) => {
                    let (global, interface, version) = rd_global(&args);
                    self.outputs
                        .global(&mut self.conn, (global, &interface, version))?;
                }
                (REGISTRY, 1) => self.outputs.gone(rd_u32(&args, 0).unwrap_or(0)),
                _ => self.outputs.event(obj, op, &args),
            }
        }
        self.outputs.settle(&mut self.conn)
    }

    /// Readable when [`Self::follow`] has something to do.
    pub fn as_fd(&self) -> BorrowedFd<'_> {
        self.conn.as_fd()
    }

    pub fn layout(&self) -> &Layout {
        self.outputs.layout()
    }

    /// Take note of displays that came, went or changed. Call this now and
    /// then; an error means the connection is gone.
    pub fn follow(&mut self) -> Result<()> {
        let events = self.conn.pending()?;
        if events.is_empty() {
            return Ok(());
        }
        self.take_note(events)
    }

    /// Requests of the pointer and the frame that ends them, in one write.
    fn requests(&mut self, requests: &[(u16, &[Arg])]) -> Result<()> {
        let mut bytes = Vec::with_capacity(96);
        let pointer = match self.pointer {
            Some(p) => p,
            None => {
                let p = self.conn.new_id();
                // create_virtual_pointer(seat: any, id)
                bytes.extend(encode(self.manager, 0, &[Arg::U(0), Arg::U(p)]));
                *self.pointer.insert(p)
            }
        };
        for (op, args) in requests {
            bytes.extend(encode(pointer, *op, args));
        }
        bytes.extend(encode(pointer, 4, &[]));
        let r = self.conn.write(&bytes);
        self.gone |= r.is_err();
        r
    }

    /// Move to a place (0..=1) on the display with this name (or the first).
    pub fn move_to(&mut self, display: &str, x: f64, y: f64) -> Result<()> {
        let Some((x, y)) = self.layout().place(display, x, y) else {
            return Ok(());
        };
        let step = |share: f64| (share * f64::from(EXTENT)).round() as u32;
        let t = now();
        self.requests(&[(
            1,
            &[
                Arg::U(t),
                Arg::U(step(x)),
                Arg::U(step(y)),
                Arg::U(EXTENT),
                Arg::U(EXTENT),
            ],
        )])
    }

    /// `code`: `BTN_LEFT` and so on. Letting go of a button that is not held
    /// here (it was pressed on a connection that is gone) does nothing.
    pub fn button(&mut self, code: u16, down: bool) -> Result<()> {
        if down == self.down.contains(&code) {
            return Ok(());
        }
        if down {
            self.down.push(code);
        } else {
            self.down.retain(|c| *c != code);
        }
        let t = now();
        self.requests(&[(
            2,
            &[Arg::U(t), Arg::U(u32::from(code)), Arg::U(u32::from(down))],
        )])
    }

    /// Turn the wheel: notches, up is positive.
    pub fn wheel(&mut self, notches: i32) -> Result<()> {
        let t = now();
        self.requests(&[
            (
                7,
                &[
                    Arg::U(t),
                    Arg::U(0), // vertical, down is positive
                    Arg::I(fixed(-f64::from(notches) * NOTCH)),
                    Arg::I(-notches),
                ],
            ),
            (5, &[Arg::U(0)]), // from a wheel
        ])
    }

    // What an axis comes from is said after it, for each: wlroots before 0.20
    // keeps that only for the axis named last, and two axes of one frame that
    // come from different things make the compositor abort.

    /// Take the page along with the hand by shares of the display, like two
    /// fingers on a touchpad.
    pub fn drag(&mut self, display: &str, dx: f64, dy: f64) -> Result<()> {
        let Some(o) = self.layout().choose(display) else {
            return Ok(());
        };
        let by = |share: f64, all: i32| fixed(-share * f64::from(all) / PAGE_STEP);
        let t = now();
        // An axis that rests is left out: 0 means that the fingers were lifted.
        let moves: Vec<_> = [(0, by(dy, o.h)), (1, by(dx, o.w))]
            .into_iter()
            .filter(|(_, by)| *by != 0)
            .map(|(axis, by)| [Arg::U(t), Arg::U(axis), Arg::I(by)])
            .collect();
        if moves.is_empty() {
            return Ok(());
        }
        let fingers = [Arg::U(1)];
        let all: Vec<(u16, &[Arg])> = (moves.iter())
            .flat_map(|m| [(3, &m[..]), (5, &fingers[..])])
            .collect();
        self.requests(&all)
    }

    /// The hand lets go of the page: programs let it roll on from here.
    pub fn drag_end(&mut self) -> Result<()> {
        let t = now();
        self.requests(&[
            (6, &[Arg::U(t), Arg::U(0)]),
            (5, &[Arg::U(1)]),
            (6, &[Arg::U(t), Arg::U(1)]),
            (5, &[Arg::U(1)]),
        ])
    }
}

impl Drop for VirtualPointer {
    /// Let go of everything and wait until the compositor has seen it: it
    /// does not read what is left on a connection that was closed, and an app
    /// would keep the button pressed (wlroots before 0.19).
    fn drop(&mut self) {
        if self.pointer.is_none() || self.gone {
            return;
        }
        for code in self.down.clone() {
            let _ = self.button(code, false);
        }
        if !self.gone {
            let _ = self.conn.roundtrip(|_, _, _| {});
        }
    }
}

/// Wayland's 24.8 fixed point.
fn fixed(v: f64) -> i32 {
    (v * 256.0).round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outputs::Output;
    use crate::uinput::{BTN_LEFT, BTN_RIGHT};
    use crate::wayland::DISPLAY;
    use crate::wayland::fake::{Fake, pair};
    use std::time::Instant;

    fn output(name: &str, x: i32, y: i32, w: i32, h: i32) -> Output {
        Output {
            name: name.into(),
            x,
            y,
            w,
            h,
            pixels: 0,
        }
    }

    impl Fake {
        /// Two displays side by side, announced as numbers 11 and 12; the
        /// protocol objects the client made: (pointer manager, outputs
        /// manager, xdg outputs).
        fn welcome(&mut self) -> (u32, u32, Vec<u32>) {
            assert_eq!(self.read().0, DISPLAY); // get_registry
            let (_, _, sync) = self.read();
            for (n, name, version) in [
                (9, MANAGER, 2),
                (10, "zxdg_output_manager_v1", 3),
                (11, "wl_output", 4),
                (12, "wl_output", 4),
                (13, "wl_seat", 9),
            ] {
                self.send(REGISTRY, 0, &[Arg::U(n), Arg::S(name), Arg::U(version)]);
            }
            self.send(rd_u32(&sync, 0).unwrap(), 0, &[Arg::U(1)]);
            let manager = self.bound(9, MANAGER);
            let outputs = self.bound(10, "zxdg_output_manager_v1");
            let xdg = [11, 12].map(|n| self.xdg_output(outputs, n)).to_vec();
            self.describe(xdg[0], &output("HDMI-A-1", 0, 0, 1920, 1080));
            self.describe(xdg[1], &output("DP-1", 1920, 0, 1280, 1024));
            self.sync();
            (manager, outputs, xdg)
        }

        /// The client makes its pointer.
        fn pointer(&mut self, manager: u32) -> u32 {
            let (obj, op, args) = self.read();
            assert_eq!((obj, op), (manager, 0));
            assert_eq!(rd_u32(&args, 0), Some(0), "any seat");
            rd_u32(&args, 4).unwrap()
        }

        fn xdg_output(&mut self, manager: u32, global: u32) -> u32 {
            let o = self.bound(global, "wl_output");
            let (obj, op, args) = self.read();
            assert_eq!((obj, op), (manager, 1));
            assert_eq!(rd_u32(&args, 4), Some(o));
            rd_u32(&args, 0).unwrap()
        }

        fn describe(&mut self, xdg: u32, o: &Output) {
            self.send(xdg, 0, &[Arg::I(o.x), Arg::I(o.y)]);
            self.send(xdg, 1, &[Arg::I(o.w), Arg::I(o.h)]);
            self.send(xdg, 3, &[Arg::S(&o.name)]);
            self.send(xdg, 2, &[]);
        }

        /// One request, its arguments as numbers.
        fn request(&mut self, pointer: u32) -> (u16, Vec<i32>) {
            let (obj, op, args) = self.read();
            assert_eq!(obj, pointer);
            (
                op,
                args.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|&c| i32::from_le_bytes(c))
                    .collect(),
            )
        }
    }

    #[test]
    fn it_points_clicks_and_scrolls() {
        let (client, mut fake) = pair();
        let t = std::thread::spawn(move || {
            let (m, _, _) = fake.welcome();
            (fake, m)
        });
        let mut v = VirtualPointer::on(client).unwrap();
        let (mut fake, manager) = t.join().unwrap();
        assert_eq!(v.layout().outputs.len(), 2);

        // The middle of the first display is not the middle of both.
        v.move_to("", 0.5, 0.5).unwrap();
        let p = fake.pointer(manager);
        let (op, a) = fake.request(p);
        assert_eq!(op, 1);
        let x = f64::from(a[1]) / f64::from(a[3]) * 3200.0;
        let y = f64::from(a[2]) / f64::from(a[4]) * 1080.0;
        assert!((x - 959.5).abs() < 0.01 && (y - 539.5).abs() < 0.01);
        assert_eq!(fake.request(p), (4, vec![]), "a frame ends it");
        v.move_to("DP-1", 1.0, 1.0).unwrap();
        let (_, a) = fake.request(p);
        let x = f64::from(a[1]) / f64::from(a[3]) * 3200.0;
        let y = f64::from(a[2]) / f64::from(a[4]) * 1080.0;
        assert!((x - 3199.0).abs() < 0.01 && (y - 1023.0).abs() < 0.01);
        fake.request(p);

        v.button(BTN_LEFT, true).unwrap();
        let (op, a) = fake.request(p);
        assert_eq!((op, &a[1..]), (2, &[0x110, 1][..]));
        fake.request(p);
        // Once is enough, and what is not held cannot be let go of.
        v.button(BTN_LEFT, true).unwrap();
        v.button(BTN_RIGHT, false).unwrap();
        v.button(BTN_LEFT, false).unwrap();
        let (op, a) = fake.request(p);
        assert_eq!((op, &a[1..]), (2, &[0x110, 0][..]));
        fake.request(p);
        // Up is up: the wheel's own numbers count down.
        v.wheel(2).unwrap();
        let (op, a) = fake.request(p);
        assert_eq!((op, &a[1..]), (7, &[0, -30 * 256, -2][..]));
        assert_eq!(fake.request(p), (5, vec![0]));
        fake.request(p);
        // The hand goes down and right, the page with it: it scrolls up
        // and to the left. Each axis is followed by where it comes from:
        // otherwise labwc on wlroots 0.19 and older aborts.
        v.drag("HDMI-A-1", 0.01, 0.1).unwrap();
        let (op, a) = fake.request(p);
        assert_eq!((op, a[1]), (3, 0));
        assert_eq!(a[2], fixed(-108.0 / PAGE_STEP));
        assert_eq!(fake.request(p), (5, vec![1]));
        let (op, a) = fake.request(p);
        assert_eq!((op, a[1]), (3, 1));
        assert_eq!(a[2], fixed(-19.2 / PAGE_STEP));
        assert_eq!(fake.request(p), (5, vec![1]));
        fake.request(p);
        // Straight down, or to the side: 0 on the other axis would mean that
        // the fingers were lifted, and a page would begin anew.
        v.drag("HDMI-A-1", 0.0, 0.0).unwrap();
        for (dx, dy, axis) in [(0.0, 0.1, 0), (0.01, 0.0, 1), (0.01, 1e-7, 1)] {
            v.drag("HDMI-A-1", dx, dy).unwrap();
            let (op, a) = fake.request(p);
            assert_eq!((op, a[1]), (3, axis));
            assert_eq!(fake.request(p), (5, vec![1]));
            assert_eq!(fake.request(p), (4, vec![]));
        }
        v.drag_end().unwrap();
        for axis in [0, 1] {
            let (op, a) = fake.request(p);
            assert_eq!((op, a[1]), (6, axis));
            assert_eq!(fake.request(p), (5, vec![1]));
        }
        assert_eq!(fake.request(p), (4, vec![]));
    }

    /// Not one that began with the service.
    #[test]
    fn events_carry_the_systems_time() {
        let (client, mut fake) = pair();
        let t = std::thread::spawn(move || {
            let (m, _, _) = fake.welcome();
            (fake, m)
        });
        let mut v = VirtualPointer::on(client).unwrap();
        let (mut fake, manager) = t.join().unwrap();
        let was = now();
        v.move_to("", 0.5, 0.5).unwrap();
        v.button(BTN_LEFT, true).unwrap();
        v.button(BTN_LEFT, false).unwrap();
        v.wheel(1).unwrap();
        v.drag("", 0.1, 0.1).unwrap();
        v.drag_end().unwrap();
        let passed = now().wrapping_sub(was);
        let p = fake.pointer(manager);
        let mut seen = Vec::new();
        while seen.len() < 8 {
            let (op, a) = fake.request(p);
            // Neither the frame nor the kind of wheel has a time.
            if ![4, 5].contains(&op) {
                let at = (a[0] as u32).wrapping_sub(was);
                assert!(at <= passed, "{op}: {at} of {passed}");
                seen.push(op);
            }
        }
        assert_eq!(seen, [1, 2, 2, 7, 3, 3, 6, 6]);
    }

    /// A connection that closes right after a request loses the request.
    #[test]
    fn it_lets_go_of_buttons_and_waits_until_that_is_done() {
        let (client, mut fake) = pair();
        let t = std::thread::spawn(move || {
            let (m, _, _) = fake.welcome();
            (fake, m)
        });
        let mut v = VirtualPointer::on(client).unwrap();
        let (mut fake, manager) = t.join().unwrap();
        v.button(BTN_LEFT, true).unwrap();
        v.move_to("", 1.0, 1.0).unwrap();
        let end = std::thread::spawn(move || drop(v));
        let p = fake.pointer(manager);
        assert_eq!(fake.request(p).1[1..], [0x110, 1]);
        fake.request(p);
        assert_eq!(fake.request(p).0, 1);
        fake.request(p);
        assert_eq!(fake.request(p).1[1..], [0x110, 0], "let go of");
        assert_eq!(fake.request(p), (4, vec![]));
        assert!(!end.is_finished());
        fake.sync();
        end.join().unwrap();

        // One that is gone already does not hold anything up.
        let (client, mut fake) = pair();
        let t = std::thread::spawn(move || fake.welcome());
        let mut v = VirtualPointer::on(client).unwrap();
        t.join().unwrap();
        let start = Instant::now();
        assert!(v.button(BTN_LEFT, true).is_err());
        drop(v);
        assert!(start.elapsed() < Duration::from_millis(150));
    }

    #[test]
    fn displays_come_and_go() {
        let (client, mut fake) = pair();
        let t = std::thread::spawn(move || {
            let (_, m, xdg) = fake.welcome();
            (fake, m, xdg)
        });
        let mut v = VirtualPointer::on(client).unwrap();
        let (mut fake, manager, xdg) = t.join().unwrap();
        assert_eq!(v.layout().choose("DP-1").unwrap().x, 1920);
        assert_eq!(v.layout().choose("gone").unwrap().name, "HDMI-A-1");
        assert!((v.layout().aspect("").unwrap() - 16.0 / 9.0).abs() < 1e-9);

        // The first one changes its resolution, the second is unplugged.
        fake.send(xdg[0], 1, &[Arg::I(3840), Arg::I(2160)]);
        fake.send(REGISTRY, 1, &[Arg::U(12)]);
        v.follow().unwrap();
        assert_eq!(v.layout().outputs, [output("HDMI-A-1", 0, 0, 3840, 2160)]);
        // Another one comes.
        fake.send(REGISTRY, 0, &[Arg::U(20), Arg::S("wl_output"), Arg::U(4)]);
        v.follow().unwrap();
        assert_eq!(v.layout().outputs.len(), 1, "not described yet");
        let x = fake.xdg_output(manager, 20);
        fake.describe(x, &output("HDMI-A-2", 3840, 0, 800, 600));
        v.follow().unwrap();
        assert_eq!(v.layout().choose("HDMI-A-2").unwrap().w, 800);
        // All of them go for a moment (the TV is switched off).
        for n in [11, 20] {
            fake.send(REGISTRY, 1, &[Arg::U(n)]);
        }
        v.follow().unwrap();
        v.move_to("", 0.5, 0.5).unwrap();
        drop(fake);
        assert!(v.follow().is_err());
    }

    #[test]
    fn a_compositor_without_the_protocol_is_reported() {
        let (client, mut fake) = pair();
        let t = std::thread::spawn(move || {
            fake.read();
            let (_, _, sync) = fake.read();
            fake.send(REGISTRY, 0, &[Arg::U(1), Arg::S("wl_seat"), Arg::U(9)]);
            fake.send(rd_u32(&sync, 0).unwrap(), 0, &[Arg::U(1)]);
        });
        let e = VirtualPointer::on(client).err().expect("no pointer");
        assert!(e.to_string().contains(MANAGER), "{e}");
        t.join().unwrap();
    }
}
