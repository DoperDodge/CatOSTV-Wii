//! Mice and touchpads next to a Wii Remote. The system's pointer is out of
//! sight while a hand moves it; whoever takes a mouse wants the arrow back, and
//! so does whoever moves it with the arrows of another remote (mouse mode).
//!
//! They are only listened to, never held: the compositor gets everything they
//! say. And only until one of them has the pointer: from then on it is the
//! hand that has to take it back. Where a mouse goes and what it presses is
//! not kept.

use catostv_core::cursor;
use catostv_core::evdev::{self, EV_KEY, EVENT_SIZE, RawEvent};
use catostv_core::uinput::{BTN_LEFT, REL_X, REL_Y};
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// A mouse that was moved this far (its own steps), or a touchpad that said
/// this often where the finger is, within [`KNOCK`] seconds, is in use. Less
/// than that is somebody who walks past the table.
const USED: i32 = 8;
const KNOCK: f64 = 0.5;
/// A hand gets the pointer back when no mouse was used for this long. (It
/// trembles all the time, and the arrow would come and go.)
const PATIENCE: f64 = 2.0;

const EV_REL: u16 = 2;
const EV_ABS: u16 = 3;
const REL_HWHEEL: u16 = 6;
const REL_WHEEL: u16 = 8;
const ABS_X: u16 = 0;
const ABS_Y: u16 = 1;
/// `BTN_LEFT` to `BTN_TASK`.
const MOUSE_BUTTONS: u16 = 8;
const BTN_TOOL_FINGER: u16 = 0x145;
const O_NONBLOCK: i32 = 0o4000;

struct Mouse {
    path: PathBuf,
    file: File,
    /// That of mouse mode: an arrow key moves it, a little at a time and
    /// always on purpose.
    steps: bool,
}

pub struct Mice {
    there: Vec<Mouse>,
    /// One of them has the pointer, and not a hand. (So it is until the first
    /// hand comes.)
    have: bool,
    since: f64,
    /// How far they were moved, since when.
    moved: (f64, i32),
}

/// What a device can do, by its directory in sysfs.
fn is_mouse(device: &Path) -> bool {
    let can = |what: &str| {
        let text = std::fs::read_to_string(device.join("capabilities").join(what));
        evdev::parse_key_bitmap(&text.unwrap_or_default())
    };
    let keys = can("key");
    let moves = can("rel");
    let mouse = [REL_X, REL_Y].iter().all(|c| evdev::has_key(&moves, *c));
    mouse && evdev::has_key(&keys, BTN_LEFT) || evdev::has_key(&keys, BTN_TOOL_FINGER)
}

/// What an event says about somebody using it.
fn counts(e: &RawEvent) -> i32 {
    match (e.ev_type, e.code) {
        (EV_REL, REL_X | REL_Y) => e.value.saturating_abs(),
        (EV_REL, REL_WHEEL | REL_HWHEEL) => USED,
        (EV_ABS, ABS_X | ABS_Y) => 1,
        (EV_KEY, code) if e.value == 1 && (BTN_LEFT..BTN_LEFT + MOUSE_BUTTONS).contains(&code) => {
            USED
        }
        _ => 0,
    }
}

impl Mice {
    pub fn new() -> Self {
        Self {
            there: Vec::new(),
            have: true,
            since: f64::NEG_INFINITY,
            moved: (f64::NEG_INFINITY, 0),
        }
    }

    /// Look which are there.
    pub fn find(&mut self, dev_dir: &Path, sys_class_input: &Path) {
        let found: Vec<(PathBuf, bool)> = evdev::scan_devices(dev_dir, sys_class_input)
            .into_iter()
            .filter(|d| is_mouse(&sys_class_input.join(&d.id).join("device")))
            .map(|d| (d.path, d.name == cursor::MOUSE_NAME))
            .collect();
        (self.there).retain(|m| found.iter().any(|(path, _)| *path == m.path));
        for (path, steps) in found {
            if self.there.iter().any(|m| m.path == path) {
                continue;
            }
            // One that may not be opened yet comes with the next look.
            let opened = OpenOptions::new()
                .read(true)
                .custom_flags(O_NONBLOCK)
                .open(&path);
            if let Ok(file) = opened {
                self.there.push(Mouse { path, file, steps });
            }
        }
    }

    /// Nobody asks any more.
    pub fn forget(&mut self) {
        self.there.clear();
    }

    /// A mouse has the pointer.
    pub fn have(&self) -> bool {
        self.have
    }

    /// What to wait for: nothing once one of them has the pointer.
    pub fn fds(&self) -> impl Iterator<Item = RawFd> {
        let asked = if self.have { &[] } else { &self.there[..] };
        asked.iter().map(|m| m.file.as_raw_fd())
    }

    /// How much they say since the last time.
    fn listen(&mut self) -> i32 {
        let mut sum = 0i32;
        self.there.retain_mut(|m| {
            let mut buf = [0u8; EVENT_SIZE * 64];
            loop {
                match m.file.read(&mut buf) {
                    Ok(n) if n > 0 => {
                        let all = evdev::parse_events(&buf[..n]);
                        let all = all.iter().map(counts);
                        let all = all.map(|n| if m.steps && n > 0 { USED } else { n });
                        sum = all.fold(sum, i32::saturating_add);
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => return true,
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    // Unplugged.
                    _ => return false,
                }
            }
        });
        sum
    }

    /// One of them has something to say.
    pub fn read(&mut self, now: f64) {
        let says = self.listen();
        if now - self.moved.0 > KNOCK {
            self.moved = (now, 0);
        }
        self.moved.1 = self.moved.1.saturating_add(says);
        if self.moved.1 >= USED {
            self.have = true;
            self.since = now;
            self.moved = (f64::NEG_INFINITY, 0);
        }
    }

    /// A hand moves the pointer, or wants to.
    pub fn hand(&mut self, now: f64) {
        if !self.have || now - self.since < PATIENCE {
            return;
        }
        // In use all the while? At first it does not matter: that was before
        // there was a hand.
        let busy = self.listen() >= USED && self.since.is_finite();
        self.have = busy;
        self.since = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use catostv_core::evdev::encode_event;
    use std::io::Write;
    use std::os::unix::net::UnixStream;

    fn mice() -> (Mice, UnixStream) {
        let (ours, theirs) = UnixStream::pair().unwrap();
        ours.set_nonblocking(true).unwrap();
        let mut m = Mice::new();
        m.there.push(Mouse {
            path: "/dev/input/event9".into(),
            file: File::from(std::os::fd::OwnedFd::from(ours)),
            steps: false,
        });
        (m, theirs)
    }

    fn say(to: &mut UnixStream, events: &[(u16, u16, i32)]) {
        for &(ev_type, code, value) in events {
            let e = RawEvent {
                ev_type,
                code,
                value,
                ..RawEvent::default()
            };
            to.write_all(&encode_event(&e)).unwrap();
        }
    }

    #[test]
    fn a_mouse_gets_the_pointer_when_it_is_used() {
        let (mut m, mut to) = mice();
        assert!(m.have(), "there is no hand yet");
        assert_eq!(m.fds().count(), 0);
        m.hand(1.0);
        assert!(!m.have());
        assert_eq!(m.fds().count(), 1);
        // Somebody walks past the table, several times.
        for i in 0..20 {
            say(
                &mut to,
                &[(EV_REL, REL_X, 2), (EV_REL, REL_Y, -2), (0, 0, 0)],
            );
            m.read(2.0 + f64::from(i));
            assert!(!m.have(), "{i}");
        }
        for (i, used) in [
            vec![(EV_REL, REL_X, 5), (EV_REL, REL_Y, -4)],
            vec![(EV_REL, REL_WHEEL, -1)],
            vec![(EV_KEY, BTN_LEFT, 1)],
            vec![(EV_ABS, ABS_X, 500); 8],
        ]
        .into_iter()
        .enumerate()
        {
            let now = 30.0 + 10.0 * i as f64;
            say(&mut to, &used);
            m.read(now);
            assert!(m.have(), "{used:?}");
            assert_eq!(m.fds().count(), 0, "nobody has to wake up for it now");
            // The hand that trembles next to it has to wait a little.
            m.hand(now + 1.0);
            assert!(m.have());
            m.hand(now + PATIENCE);
            assert!(!m.have());
        }
        // A key that is let go of, or a finger on the remote's own screen.
        say(&mut to, &[(EV_KEY, BTN_LEFT, 0), (EV_KEY, 0x14a, 1)]);
        m.read(90.0);
        assert!(!m.have());
    }

    #[test]
    fn one_step_of_mouse_mode_is_enough() {
        let (mut m, mut to) = mice();
        m.there[0].steps = true;
        m.hand(1.0);
        m.read(2.0);
        assert!(!m.have());
        // An arrow of an ordinary remote, pressed once.
        say(&mut to, &[(EV_REL, REL_X, 3), (0, 0, 0)]);
        m.read(3.0);
        assert!(m.have());
    }

    #[test]
    fn the_hand_waits_until_the_mouse_is_left_alone() {
        let (mut m, mut to) = mice();
        m.hand(1.0);
        say(&mut to, &[(EV_REL, REL_X, 50)]);
        m.read(2.0);
        for i in 0..5 {
            say(&mut to, &[(EV_REL, REL_X, 50)]);
            m.hand(4.0 + 2.0 * f64::from(i));
            assert!(m.have(), "{i}");
        }
        m.hand(14.5);
        assert!(!m.have());
        // What it did before the first hand came is no reason to wait.
        let (mut m, mut to) = mice();
        say(&mut to, &[(EV_REL, REL_X, 50)]);
        m.hand(1.0);
        assert!(!m.have());
    }

    #[test]
    fn one_that_is_gone_is_forgotten() {
        let (mut m, to) = mice();
        m.hand(1.0);
        drop(to);
        m.read(2.0);
        assert_eq!(m.fds().count(), 0);
        assert!(!m.have());
    }

    #[test]
    fn mice_and_touchpads_are_told_by_what_they_can_do() {
        let dir = std::env::temp_dir().join(format!("catostv-mice-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (dev, sys) = (dir.join("dev"), dir.join("sys"));
        std::fs::create_dir_all(&dev).unwrap();
        // As the kernel writes them.
        for (n, rel, key) in [
            // A USB mouse, a touchpad.
            (1, "1943", "ff0000 0 0 0 0"),
            (2, "0", "e520 10000 0 0 0 0"),
            // A keyboard with a volume knob, a touch screen, a keyboard.
            (3, "1040", "e080ffdf01cfffff fffffffffffffffe"),
            (4, "0", "400 0 0 0 0 0"),
            (
                5,
                "0",
                "402000000 3803078f800d001 feffffdfffefffff fffffffffffffffe",
            ),
        ] {
            let caps = sys.join(format!("event{n}/device/capabilities"));
            std::fs::create_dir_all(&caps).unwrap();
            std::fs::write(caps.join("rel"), format!("{rel}\n")).unwrap();
            std::fs::write(caps.join("key"), format!("{key}\n")).unwrap();
            std::fs::write(dev.join(format!("event{n}")), "").unwrap();
        }
        // The one of mouse mode, which nobody can knock against.
        std::fs::write(sys.join("event1/device/name"), cursor::MOUSE_NAME).unwrap();
        let mut m = Mice::new();
        m.find(&dev, &sys);
        let steps: Vec<bool> = m.there.iter().map(|m| m.steps).collect();
        assert_eq!(steps, [true, false]);
        let names = |m: &Mice| -> Vec<String> {
            let name = |p: &Path| p.file_name().unwrap().to_string_lossy().into_owned();
            m.there.iter().map(|m| name(&m.path)).collect()
        };
        assert_eq!(names(&m), ["event1", "event2"]);
        std::fs::remove_file(dev.join("event1")).unwrap();
        m.find(&dev, &sys);
        assert_eq!(names(&m), ["event2"]);
        m.forget();
        assert_eq!(names(&m), [""; 0]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
