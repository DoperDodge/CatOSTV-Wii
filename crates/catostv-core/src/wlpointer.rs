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
use crate::wayland::{Arg, Conn, DISPLAY, REGISTRY, connect, encode, now, rd_str, rd_u32};
use std::os::fd::BorrowedFd;
use std::os::unix::net::UnixStream;
use std::time::Duration;

const MANAGER: &str = "zwlr_virtual_pointer_manager_v1";
const OUTPUTS: &str = "zxdg_output_manager_v1";

/// One notch of a wheel, as libinput reports it.
const NOTCH: f64 = 15.0;
/// Programs move their page by one to twelve pixels for each unit two fingers
/// move (Chromium: twelve). This many pixels of the hand are one unit, so the
/// page stays about where the hand has it.
const PAGE_STEP: f64 = 5.0;

/// A display, where it is in the layout (logical pixels).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Output {
    /// `HDMI-A-1`
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// The displays as the compositor lays them out.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Layout {
    pub outputs: Vec<Output>,
}

/// Steps the layout is divided in for the protocol's absolute motion.
const EXTENT: u32 = 1 << 24;

impl Layout {
    /// The display to point at: the named one, else the first.
    pub fn choose(&self, name: &str) -> Option<&Output> {
        self.outputs
            .iter()
            .find(|o| !name.is_empty() && o.name == name)
            .or(self.outputs.first())
    }

    /// Width divided by height of that display.
    pub fn aspect(&self, name: &str) -> Option<f64> {
        self.choose(name)
            .map(|o| f64::from(o.w) / f64::from(o.h.max(1)))
    }

    /// A place on the display (0..=1) in the whole layout, in steps of
    /// [`EXTENT`]. The far edges are the last pixel, not the next display.
    fn place(&self, name: &str, x: f64, y: f64) -> Option<(u32, u32)> {
        let on = self.choose(name)?;
        let left = self.outputs.iter().map(|o| o.x).min()?;
        let top = self.outputs.iter().map(|o| o.y).min()?;
        let right = self.outputs.iter().map(|o| o.x + o.w).max()?;
        let bottom = self.outputs.iter().map(|o| o.y + o.h).max()?;
        let step = |at: f64, from: i32, size: i32, low: i32, high: i32| {
            let px = f64::from(from - low) + at.clamp(0.0, 1.0) * f64::from((size - 1).max(0));
            (px / f64::from((high - low).max(1)) * f64::from(EXTENT)).round() as u32
        };
        Some((
            step(x, on.x, on.w, left, right),
            step(y, on.y, on.h, top, bottom),
        ))
    }
}

/// A `wl_output` and what is known about it.
struct Known {
    /// Its number in the registry.
    global: u32,
    /// Its `zxdg_output_v1`.
    xdg: u32,
    output: Output,
}

pub struct VirtualPointer {
    conn: Conn,
    manager: u32,
    /// Made with the first movement: a pointer that is there shows a cursor.
    pointer: Option<u32>,
    /// Buttons held through it.
    down: Vec<u16>,
    /// The connection broke.
    gone: bool,
    outputs_manager: Option<u32>,
    known: Vec<Known>,
    layout: Layout,
}

/// The globals of interest: (number, version).
#[derive(Default)]
struct Globals {
    manager: Option<(u32, u32)>,
    outputs_manager: Option<(u32, u32)>,
    outputs: Vec<(u32, u32)>,
}

impl Globals {
    fn add(&mut self, args: &[u8]) {
        let mut at = 4;
        let global = rd_u32(args, 0).unwrap_or(0);
        let interface = rd_str(args, &mut at).unwrap_or_default();
        let version = rd_u32(args, at).unwrap_or(1);
        match interface.as_str() {
            MANAGER => self.manager = Some((global, version)),
            OUTPUTS => self.outputs_manager = Some((global, version)),
            "wl_output" => self.outputs.push((global, version)),
            _ => {}
        }
    }
}

fn bind(conn: &mut Conn, global: u32, interface: &str, version: u32) -> Result<u32> {
    let id = conn.new_id();
    conn.send(
        REGISTRY,
        0,
        &[
            Arg::U(global),
            Arg::S(interface),
            Arg::U(version),
            Arg::U(id),
        ],
    )?;
    Ok(id)
}

impl VirtualPointer {
    /// The pointer of this session's compositor.
    pub fn connect() -> Result<Self> {
        Self::on(connect()?)
    }

    pub fn on(s: UnixStream) -> Result<Self> {
        let mut conn = Conn::new(s);
        conn.send(DISPLAY, 1, &[Arg::U(REGISTRY)])?;
        let mut globals = Globals::default();
        conn.roundtrip(|obj, op, args| {
            if (obj, op) == (REGISTRY, 0) {
                globals.add(args);
            }
        })?;
        let Some((manager, _)) = globals.manager else {
            return Err(Error::msg(format!(
                "the compositor does not let programs move the pointer ({MANAGER})"
            )));
        };
        let manager = bind(&mut conn, manager, MANAGER, 1)?;
        let outputs_manager = match globals.outputs_manager {
            Some((g, version)) => Some(bind(&mut conn, g, OUTPUTS, version.min(3))?),
            None => None,
        };
        let mut p = Self {
            conn,
            manager,
            pointer: None,
            down: Vec::new(),
            gone: false,
            outputs_manager,
            known: Vec::new(),
            layout: Layout::default(),
        };
        p.add_outputs(&globals.outputs)?;
        let mut events = Vec::new();
        p.conn.roundtrip(|obj, op, args| {
            events.push((obj, op, args.to_vec()));
        })?;
        for (obj, op, args) in events {
            p.event(obj, op, &args, &mut Globals::default());
        }
        p.lay_out();
        // Buttons go through here: a compositor that hangs must not hold
        // up the rest of the remote.
        p.conn.set_timeout(Duration::from_millis(200));
        Ok(p)
    }

    fn add_outputs(&mut self, outputs: &[(u32, u32)]) -> Result<()> {
        let Some(manager) = self.outputs_manager else {
            return Ok(());
        };
        for &(global, version) in outputs {
            let output = bind(&mut self.conn, global, "wl_output", version.min(2))?;
            let xdg = self.conn.new_id();
            // get_xdg_output(id, output)
            self.conn.send(manager, 1, &[Arg::U(xdg), Arg::U(output)])?;
            self.known.push(Known {
                global,
                xdg,
                output: Output::default(),
            });
        }
        Ok(())
    }

    fn event(&mut self, obj: u32, op: u16, args: &[u8], new: &mut Globals) {
        if obj == REGISTRY {
            match op {
                0 => new.add(args),
                1 => {
                    let gone = rd_u32(args, 0);
                    self.known.retain(|k| Some(k.global) != gone);
                }
                _ => {}
            }
            return;
        }
        let Some(k) = self.known.iter_mut().find(|k| k.xdg == obj) else {
            return;
        };
        let int = |at| rd_u32(args, at).unwrap_or(0) as i32;
        match op {
            0 => (k.output.x, k.output.y) = (int(0), int(4)),
            1 => (k.output.w, k.output.h) = (int(0), int(4)),
            3 => k.output.name = rd_str(args, &mut 0).unwrap_or_default(),
            _ => {}
        }
    }

    fn lay_out(&mut self) {
        self.layout.outputs = self
            .known
            .iter()
            .map(|k| k.output.clone())
            .filter(|o| o.w > 0 && o.h > 0)
            .collect();
        if self.layout.outputs.is_empty() {
            // Between two displays, or a compositor that does not say: the
            // whole layout is the display.
            self.layout.outputs.push(Output {
                name: String::new(),
                x: 0,
                y: 0,
                w: 1920,
                h: 1080,
            });
        }
    }

    /// Readable when [`Self::follow`] has something to do.
    pub fn as_fd(&self) -> BorrowedFd<'_> {
        self.conn.as_fd()
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    /// Take note of displays that came, went or changed. Call this now and
    /// then; an error means the connection is gone.
    pub fn follow(&mut self) -> Result<()> {
        let events = self.conn.pending()?;
        if events.is_empty() {
            return Ok(());
        }
        let mut new = Globals::default();
        for (obj, op, args) in events {
            self.event(obj, op, &args, &mut new);
        }
        self.add_outputs(&new.outputs)?;
        self.lay_out();
        Ok(())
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
        let Some((x, y)) = self.layout.place(display, x, y) else {
            return Ok(());
        };
        let t = now();
        self.requests(&[(
            1,
            &[
                Arg::U(t),
                Arg::U(x),
                Arg::U(y),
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
        let Some(o) = self.layout.choose(display) else {
            return Ok(());
        };
        let (x, y) = (
            -dx * f64::from(o.w) / PAGE_STEP,
            -dy * f64::from(o.h) / PAGE_STEP,
        );
        let t = now();
        self.requests(&[
            (3, &[Arg::U(t), Arg::U(0), Arg::I(fixed(y))]),
            (5, &[Arg::U(1)]), // from fingers
            (3, &[Arg::U(t), Arg::U(1), Arg::I(fixed(x))]),
            (5, &[Arg::U(1)]),
        ])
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
    use crate::uinput::{BTN_LEFT, BTN_RIGHT};
    use crate::wayland::fake::{Fake, pair};
    use std::time::Instant;

    fn output(name: &str, x: i32, y: i32, w: i32, h: i32) -> Output {
        Output {
            name: name.into(),
            x,
            y,
            w,
            h,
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
                (10, OUTPUTS, 3),
                (11, "wl_output", 4),
                (12, "wl_output", 4),
                (13, "wl_seat", 9),
            ] {
                self.send(REGISTRY, 0, &[Arg::U(n), Arg::S(name), Arg::U(version)]);
            }
            self.send(rd_u32(&sync, 0).unwrap(), 0, &[Arg::U(1)]);
            let manager = self.bound(9, MANAGER);
            let outputs = self.bound(10, OUTPUTS);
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

        fn bound(&mut self, global: u32, interface: &str) -> u32 {
            let (obj, op, args) = self.read();
            assert_eq!((obj, op), (REGISTRY, 0));
            assert_eq!(rd_u32(&args, 0), Some(global));
            let mut at = 4;
            assert_eq!(rd_str(&args, &mut at).as_deref(), Some(interface));
            rd_u32(&args, at + 4).unwrap()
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
