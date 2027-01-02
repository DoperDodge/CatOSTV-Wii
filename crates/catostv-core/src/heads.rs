//! The displays, and how large the compositor draws on each of them: what
//! `wlr-randr` does, without a program that has to start first
//! (`wlr-output-management-unstable-v1`). For changes while somebody is
//! looking ([`crate::zoom`]).

use crate::display::{Mode, Output};
use crate::error::{Error, Result};
use crate::wayland::{Arg, Conn, connect, encode, rd_str, rd_u32};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

const MANAGER: &str = "zwlr_output_manager_v1";

/// So long a window may take to answer when labwc gives it another size.
const ANSWERS: Duration = Duration::from_millis(100);

/// The protocol counts a scale in parts this small.
pub(crate) const PARTS: f32 = 256.0;

fn parts(scale: f32) -> i32 {
    (scale * PARTS).round() as i32
}

/// As far as the protocol can say, these are the same.
pub(crate) fn same_scale(a: f32, b: f32) -> bool {
    parts(a) == parts(b)
}

struct Head {
    object: u32,
    output: Output,
    /// The object of its mode.
    mode: u32,
}

#[derive(Default)]
struct List {
    manager: u32,
    /// What the next change has to refer to.
    serial: u32,
    heads: Vec<Head>,
    /// A mode's object, that of its display, and what it is.
    modes: Vec<(u32, u32, Mode)>,
}

impl List {
    fn take(&mut self, obj: u32, op: u16, args: &[u8]) {
        let n = |i: usize| rd_u32(args, i * 4).unwrap_or(0);
        if obj == self.manager {
            match op {
                0 => self.heads.push(Head {
                    object: n(0),
                    output: Output::new("", ""),
                    mode: 0,
                }),
                1 => self.serial = n(0),
                _ => {}
            }
        } else if let Some(h) = self.heads.iter_mut().find(|h| h.object == obj) {
            let o = &mut h.output;
            match op {
                0 => o.name = rd_str(args, &mut 0).unwrap_or_default(),
                3 => self.modes.push((n(0), obj, Mode::default())),
                4 => o.enabled = n(0) != 0,
                5 => h.mode = n(0),
                6 => o.position = Some((n(0).cast_signed(), n(1).cast_signed())),
                8 => o.scale = n(0) as f32 / PARTS,
                9 => self.heads.retain(|h| h.object != obj),
                _ => {}
            }
        } else if let Some((.., mode)) = self.modes.iter_mut().find(|m| m.0 == obj) {
            match op {
                0 => (mode.width, mode.height) = (n(0), n(1)),
                1 => mode.refresh_mhz = n(0),
                2 => mode.preferred = true,
                _ => {}
            }
        }
    }

    fn outputs(&self) -> Vec<Output> {
        let its = |h: &Head| Output {
            modes: self
                .modes
                .iter()
                .filter(|(_, of, _)| *of == h.object)
                .map(|(object, _, mode)| Mode {
                    current: *object == h.mode,
                    ..*mode
                })
                .collect(),
            ..h.output.clone()
        };
        self.heads.iter().map(its).collect()
    }
}

/// The displays, on a connection of their own. It is for one change: nobody
/// reads here what happens later.
pub struct Heads {
    conn: Conn,
    list: List,
}

impl Heads {
    pub fn open() -> Result<Self> {
        Self::on(connect()?)
    }

    fn on(s: UnixStream) -> Result<Self> {
        let mut conn = Conn::new(s);
        let globals = conn.globals()?;
        let Some((manager, ..)) = globals.iter().find(|(_, i, _)| i == MANAGER) else {
            return Err(Error::msg(
                "the compositor does not let anybody set displays",
            ));
        };
        let mut list = List {
            manager: conn.bind(*manager, MANAGER, 1)?,
            ..List::default()
        };
        conn.roundtrip(|obj, op, args| list.take(obj, op, args))?;
        Ok(Self { conn, list })
    }

    pub fn outputs(&self) -> Vec<Output> {
        self.list.outputs()
    }

    /// Draw that large on these displays, and have every window there follow.
    ///
    /// A hidden window is not drawn, and does not answer when it is told its
    /// new size. labwc goes on with the one it last had then, and says
    /// nothing when it gets just that one again: the window would come back
    /// with the other one. So each of them gets a size first that nobody
    /// has, and its own before labwc has given up on that.
    pub fn draw(&mut self, scales: &[(String, f32)]) -> Result<()> {
        let odd: Vec<_> = scales
            .iter()
            .map(|(name, scale)| (name.clone(), scale + 4.0 / PARTS))
            .collect();
        let mut done = false;
        for _ in 0..3 {
            let since = Instant::now();
            done = self.apply(&odd)? && self.apply(scales)?;
            if done && since.elapsed() < ANSWERS {
                break;
            }
        }
        if done {
            Ok(())
        } else {
            Err(Error::msg("the displays change all the time"))
        }
    }

    /// `false`: they have changed since they were listed.
    fn apply(&mut self, scales: &[(String, f32)]) -> Result<bool> {
        let config = self.conn.new_id();
        let mut all = encode(
            self.list.manager,
            0,
            &[Arg::U(config), Arg::U(self.list.serial)],
        );
        // Each has to be named. What is not said stays as it is.
        for h in &self.list.heads {
            if !h.output.enabled {
                all.extend(encode(config, 1, &[Arg::U(h.object)]));
                continue;
            }
            let its = self.conn.new_id();
            all.extend(encode(config, 0, &[Arg::U(its), Arg::U(h.object)]));
            let scale = scales.iter().find(|(name, _)| *name == h.output.name);
            if let Some((_, scale)) = scale {
                all.extend(encode(its, 4, &[Arg::I(parts(*scale))]));
            }
        }
        all.extend(encode(config, 2, &[]));
        self.conn.write(&all)?;
        let (list, mut answer) = (&mut self.list, None);
        self.conn.roundtrip(|obj, op, args| {
            if obj == config {
                answer = Some(op);
            } else {
                list.take(obj, op, args);
            }
        })?;
        match answer {
            Some(0) => Ok(true),
            Some(2) => Ok(false),
            _ => Err(Error::msg("the compositor refuses this size")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wayland::fake::{Fake, pair};
    use crate::wayland::{DISPLAY, REGISTRY};
    use std::thread;

    const TV: u32 = 0xff00_0000;
    const OFF: u32 = 0xff00_0001;
    const MODE: u32 = 0xff00_0002;

    /// A compositor with a TV and a display that is switched off. `answers`:
    /// what it says to each change. What was asked of it comes back.
    fn displays(answers: &'static [u16]) -> (Heads, thread::JoinHandle<Vec<String>>) {
        let (ours, mut fake) = pair();
        let run = thread::spawn(move || {
            assert_eq!(fake.read().0, DISPLAY); // get_registry
            fake.send(REGISTRY, 0, &[Arg::U(7), Arg::S(MANAGER), Arg::U(4)]);
            fake.sync();
            let manager = fake.bound(7, MANAGER);
            for (head, name) in [(TV, "HDMI-A-1"), (OFF, "eDP-1")] {
                fake.send(manager, 0, &[Arg::U(head)]);
                fake.send(head, 0, &[Arg::S(name)]);
                fake.send(head, 4, &[Arg::I(i32::from(head == TV))]);
            }
            fake.send(TV, 3, &[Arg::U(MODE)]);
            fake.send(MODE, 0, &[Arg::I(1920), Arg::I(1080)]);
            fake.send(MODE, 1, &[Arg::I(60000)]);
            fake.send(TV, 3, &[Arg::U(MODE + 1)]);
            fake.send(MODE + 1, 0, &[Arg::I(1280), Arg::I(720)]);
            fake.send(TV, 5, &[Arg::U(MODE)]);
            fake.send(TV, 6, &[Arg::I(1366), Arg::I(0)]);
            fake.send(TV, 8, &[Arg::I(360)]);
            fake.send(manager, 1, &[Arg::U(100)]);
            fake.sync();
            let mut asked = Vec::new();
            for (i, answer) in answers.iter().enumerate() {
                asked.push(change(&mut fake, manager, *answer, 101 + i as u32));
                fake.sync();
            }
            assert!(fake.next().is_none());
            asked
        });
        (Heads::on(ours).unwrap(), run)
    }

    /// Read one change, answer it.
    fn change(fake: &mut Fake, manager: u32, answer: u16, serial: u32) -> String {
        let n = |args: &[u8], i: usize| rd_u32(args, i * 4).unwrap();
        let (obj, op, args) = fake.read();
        assert_eq!((obj, op), (manager, 0), "create_configuration");
        let (config, mut said, mut of) = (n(&args, 0), format!("for {}:", n(&args, 1)), 0);
        loop {
            let (obj, op, args) = fake.read();
            match (obj == config, op) {
                (true, 0) => {
                    of = n(&args, 0);
                    said += if n(&args, 1) == TV { " TV" } else { " ?" };
                }
                (true, 1) => said += if n(&args, 0) == OFF { " off" } else { " ?" },
                (true, 2) => break,
                _ => {
                    assert_eq!((obj, op), (of, 4), "set_scale");
                    said += &format!(" {}/256", n(&args, 0));
                }
            }
        }
        if answer == 0 {
            fake.send(manager, 1, &[Arg::U(serial)]);
        }
        fake.send(config, answer, &[]);
        said
    }

    fn tv(scale: f32) -> Vec<(String, f32)> {
        vec![("HDMI-A-1".to_string(), scale)]
    }

    #[test]
    fn the_displays_are_as_the_compositor_says() {
        let (heads, run) = displays(&[]);
        let all = heads.outputs();
        assert_eq!(all.len(), 2);
        let tv = &all[0];
        assert!(tv.enabled && !all[1].enabled);
        assert_eq!((tv.name.as_str(), tv.scale), ("HDMI-A-1", 1.40625));
        assert_eq!(tv.position, Some((1366, 0)));
        let mode = tv.current_mode().unwrap();
        assert_eq!((mode.width, mode.height, tv.modes.len()), (1920, 1080, 2));
        drop(heads);
        assert!(run.join().unwrap().is_empty());
    }

    #[test]
    fn every_window_hears_of_its_size_by_way_of_another_one() {
        let (mut heads, run) = displays(&[0, 0]);
        heads.draw(&tv(1.0)).unwrap();
        drop(heads);
        let asked = run.join().unwrap();
        assert_eq!(
            asked,
            ["for 100: TV 260/256 off", "for 101: TV 256/256 off"]
        );
    }

    #[test]
    fn a_change_that_came_too_late_is_made_again() {
        // Something else has changed a display in between.
        let (mut heads, run) = displays(&[0, 2, 0, 0]);
        heads.draw(&tv(1.5)).unwrap();
        drop(heads);
        assert_eq!(run.join().unwrap().len(), 4);
        // And one that is refused is not.
        let (mut heads, run) = displays(&[1]);
        assert!(heads.draw(&tv(1.5)).is_err());
        drop(heads);
        assert_eq!(run.join().unwrap().len(), 1);
    }

    #[test]
    fn scales_are_compared_as_the_protocol_counts_them() {
        assert!(same_scale(1.1, 1.1015625) && same_scale(2.0, 2.0));
        assert!(!same_scale(1.0, 1.0 + 1.0 / PARTS));
    }
}
