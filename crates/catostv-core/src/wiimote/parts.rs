//! The parts of connected Wii Remotes in `/dev/input` and `/sys`, and what
//! their raw events mean.
//!
//! One remote is one HID device; its buttons, camera, accelerometer and
//! extension are separate input devices below it. That HID device is what
//! tells two remotes apart, and where the battery and the lights are.

use super::button::Button;
use super::device::{Extension, Hid, Node, parse_hid_uevent};
use super::engine::{Engine, Out};
use crate::evdev::{self, EV_KEY, EV_SYN, RawEvent, SYN_DROPPED};
use std::fs::File;
use std::path::{Path, PathBuf};

const EV_ABS: u16 = 3;
const SYN_REPORT: u16 = 0;

/// A connected remote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Its HID device in sysfs: the same for all its parts, another one after
    /// every connection.
    pub hid: PathBuf,
    pub id: Hid,
    /// Its input devices there are now.
    pub parts: Vec<(Node, PathBuf)>,
}

impl Found {
    pub fn part(&self, node: Node) -> Option<&Path> {
        self.parts
            .iter()
            .find(|(n, _)| *n == node)
            .map(|(_, p)| p.as_path())
    }
}

/// Every Wii Remote with an input device in `dev_dir` (`/dev/input`), in the
/// order they connected. `sys_class_input` is `/sys/class/input`.
pub fn find(dev_dir: &Path, sys_class_input: &Path) -> Vec<Found> {
    let mut nodes: Vec<(u32, Node, PathBuf, PathBuf)> = std::fs::read_dir(dev_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let id = e.file_name().to_str()?.to_string();
            let n: u32 = id.strip_prefix("event")?.parse().ok()?;
            let input = sys_class_input.join(&id).join("device");
            let node = Node::of(&std::fs::read_to_string(input.join("name")).ok()?)?;
            // …/inputN/device is the HID device.
            let hid = std::fs::canonicalize(input.join("device")).ok()?;
            Some((n, node, e.path(), hid))
        })
        .collect();
    nodes.sort_by_key(|n| n.0);
    let mut found: Vec<Found> = Vec::new();
    for (_, node, path, hid) in nodes {
        if let Some(f) = found.iter_mut().find(|f| f.hid == hid) {
            f.parts.push((node, path));
            continue;
        }
        let id = std::fs::read_to_string(hid.join("uevent"))
            .ok()
            .and_then(|t| parse_hid_uevent(&t));
        if let Some(id) = id.filter(|id| id.kind.is_remote()) {
            found.push(Found {
                hid,
                id,
                parts: vec![(node, path)],
            });
        }
    }
    found
}

/// What is plugged into it, as the driver says.
pub fn extension(hid: &Path) -> Extension {
    Extension::parse(
        std::fs::read_to_string(hid.join("extension"))
            .unwrap_or_default()
            .trim(),
    )
}

/// Battery charge in per cent. This asks the remote, so it can take a while.
pub fn battery(hid: &Path) -> Option<u8> {
    std::fs::read_dir(hid.join("power_supply"))
        .ok()?
        .flatten()
        .find_map(|e| {
            std::fs::read_to_string(e.path().join("capacity"))
                .ok()?
                .trim()
                .parse()
                .ok()
        })
}

/// The brightness files of its four player lights, first to last.
pub fn lights(hid: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(hid.join("leds"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(":blue:p"))
        .map(|e| e.path().join("brightness"))
        .collect();
    all.sort();
    all
}

/// Can this system drive a Wii Remote: is the kernel's driver loaded, built
/// in, or there to be loaded? `root` is `/`.
pub fn driver(root: &Path) -> bool {
    if root.join("sys/bus/hid/drivers/wiimote").exists() {
        return true;
    }
    let Ok(release) = std::fs::read_to_string(root.join("proc/sys/kernel/osrelease")) else {
        return false;
    };
    let modules = root.join("usr/lib/modules").join(release.trim());
    let dir = modules.join("kernel/drivers/hid");
    ["", ".zst", ".xz", ".gz"]
        .iter()
        .any(|end| dir.join(format!("hid-wiimote.ko{end}")).exists())
        || std::fs::read_to_string(modules.join("modules.builtin"))
            .is_ok_and(|t| t.contains("/hid-wiimote.ko"))
}

/// The axes of a part CatosTV uses.
fn axes(node: Node) -> std::ops::Range<u16> {
    match node {
        Node::Core => 0..0,
        // ABS_RX, RY, RZ
        Node::Accel | Node::MotionPlus => 3..6,
        // ABS_HAT0X to HAT3Y
        Node::Ir | Node::Classic => 0x10..0x18,
        Node::Nunchuk => 0x10..0x12,
    }
}

/// Reads one part: collects its events into whole reports and passes them to
/// the [`Engine`].
pub struct Reader {
    node: Node,
    /// The three values of the accelerometer or the gyroscope.
    xyz: [i32; 3],
    /// Something for the end of the report.
    changed: bool,
    /// The kernel dropped events: skip to the end of the report.
    lost: bool,
}

impl Reader {
    pub fn new(node: Node) -> Self {
        Self {
            node,
            xyz: [0; 3],
            changed: false,
            lost: false,
        }
    }

    pub fn node(&self) -> Node {
        self.node
    }

    fn axis(&mut self, code: u16, value: i32, e: &mut Engine, now: f64) -> Vec<Out> {
        if !axes(self.node).contains(&code) {
            return Vec::new();
        }
        self.changed = true;
        match self.node {
            Node::Accel | Node::MotionPlus => self.xyz[usize::from(code - 3)] = value,
            Node::Ir => e.camera_axis(code, value),
            node => return e.axis(node, code, value, now),
        }
        Vec::new()
    }

    /// One event. `state` asks the device for what it is like now, after the
    /// kernel dropped events.
    pub fn event(
        &mut self,
        ev: &RawEvent,
        e: &mut Engine,
        now: f64,
        state: impl FnOnce() -> Option<State>,
    ) -> Vec<Out> {
        match (ev.ev_type, ev.code) {
            (EV_SYN, SYN_DROPPED) => self.lost = true,
            (EV_SYN, SYN_REPORT) if self.lost => {
                self.lost = false;
                if let Some(state) = state() {
                    return self.catch_up(&state, e, now);
                }
            }
            _ if self.lost => {}
            (EV_SYN, SYN_REPORT) => return self.report(e, now),
            // 2 would be a repeat; these devices have none.
            (EV_KEY, code) if ev.value < 2 => {
                return e.key(self.node, code, ev.value == 1, now);
            }
            (EV_ABS, code) => return self.axis(code, ev.value, e, now),
            _ => {}
        }
        Vec::new()
    }

    /// The report is complete.
    fn report(&mut self, e: &mut Engine, now: f64) -> Vec<Out> {
        if !std::mem::take(&mut self.changed) {
            return Vec::new();
        }
        match self.node {
            Node::Ir => e.camera_frame(now),
            Node::Accel => e.accel(self.xyz, now),
            Node::MotionPlus => e.gyro(self.xyz, now),
            _ => Vec::new(),
        }
    }

    /// The device was just opened: where its axes are (evdev only tells what
    /// changes). Buttons held already belong to whoever saw them go down.
    pub fn begin(&mut self, state: &State, e: &mut Engine, now: f64) -> Vec<Out> {
        let mut outs = Vec::new();
        for &(code, value) in &state.axes {
            outs.extend(self.axis(code, value, e, now));
        }
        // Old values: wait for a real report before acting on them.
        self.changed = false;
        outs
    }

    fn catch_up(&mut self, state: &State, e: &mut Engine, now: f64) -> Vec<Out> {
        let mut down = e.buttons();
        for b in Button::ALL {
            let (node, code) = b.key();
            if node == self.node {
                if evdev::has_key(&state.keys, code) {
                    down.insert(b);
                } else {
                    down.remove(b);
                }
            }
        }
        let mut outs = e.resync(down, now);
        for &(code, value) in &state.axes {
            outs.extend(self.axis(code, value, e, now));
        }
        outs.extend(self.report(e, now));
        outs
    }
}

/// What a device says it is like at this moment.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct State {
    /// A bitmap of the keys that are down (`evdev::has_key`).
    pub keys: Vec<u64>,
    pub axes: Vec<(u16, i32)>,
}

impl State {
    /// `None` when it is not a real input device or already gone.
    pub fn read(node: Node, file: &File) -> Option<Self> {
        Some(Self {
            keys: evdev::keys_down(file)?,
            axes: axes(node)
                .filter_map(|code| Some((code, evdev::axis_now(file, code)?)))
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::button::{ButtonSet, Stick};
    use super::super::config::Config;
    use super::super::engine::{Capture, Screen};
    use super::super::sim::{Remote, Room};
    use super::*;
    use crate::ipc::ShellCommand;
    use crate::testutil::TempDir;

    /// `/dev/input` and `/sys` with one HID device per `hid`.
    pub fn fixture(tag: &str, nodes: &[(u32, &str, &str)]) -> TempDir {
        let t = TempDir::new(tag);
        for (n, name, hid) in nodes {
            t.write(&format!("dev/event{n}"), "");
            t.write(&format!("sys/event{n}/device/name"), &format!("{name}\n"));
            let link = t.path().join(format!("sys/event{n}/device/device"));
            std::os::unix::fs::symlink(t.path().join("hid").join(hid), link).unwrap();
        }
        t
    }

    fn hid(t: &TempDir, dir: &str, product: &str, name: &str, uniq: &str) {
        t.write(
            &format!("hid/{dir}/uevent"),
            &format!(
                "DRIVER=wiimote\nHID_ID=0005:0000057E:0000{product}\nHID_NAME={name}\n\
                 HID_PHYS=00:11:22:33:44:55\nHID_UNIQ={uniq}\nMODALIAS=hid:b0005\n"
            ),
        );
    }

    #[test]
    fn parts_are_grouped_by_the_remote_they_belong_to() {
        let t = fixture(
            "wii-parts",
            &[
                (12, "Nintendo Wii Remote", "b"),
                (3, "Nintendo Wii Remote", "a"),
                (1, "AT Translated Set 2 keyboard", "kbd"),
                (4, "Nintendo Wii Remote Accelerometer", "a"),
                (13, "Nintendo Wii Remote IR", "b"),
                (5, "Nintendo Wii Remote IR", "a"),
                (6, "Nintendo Wii Remote Nunchuk", "a"),
                (7, "Nintendo Wii Remote Pro Controller", "pro"),
                // Somebody else's device that only borrows the name.
                (20, "Nintendo Wii Remote", "fake"),
            ],
        );
        hid(&t, "a", "0306", "Nintendo RVL-CNT-01", "00:1f:32:00:00:01");
        hid(
            &t,
            "b",
            "0330",
            "Nintendo RVL-CNT-01-TR",
            "e0:e7:51:00:00:02",
        );
        hid(
            &t,
            "pro",
            "0330",
            "Nintendo RVL-CNT-01-UC",
            "e0:e7:51:00:00:03",
        );
        std::fs::create_dir_all(t.path().join("hid/fake")).unwrap();
        std::fs::create_dir_all(t.path().join("hid/kbd")).unwrap();
        let found = find(&t.path().join("dev"), &t.path().join("sys"));
        assert_eq!(found.len(), 2);
        assert!(found[0].hid.ends_with("hid/a"));
        assert_eq!(
            found[0].parts.iter().map(|p| p.0).collect::<Vec<_>>(),
            [Node::Core, Node::Accel, Node::Ir, Node::Nunchuk]
        );
        assert!(found[0].part(Node::Ir).unwrap().ends_with("event5"));
        assert_eq!(found[1].id.address, "e0:e7:51:00:00:02");
        assert_eq!(found[1].part(Node::Nunchuk), None);
        assert!(find(Path::new("/nonexistent"), Path::new("/nonexistent")).is_empty());
    }

    #[test]
    fn battery_lights_and_extension_come_from_sysfs() {
        let t = TempDir::new("wii-sysfs");
        assert_eq!(battery(t.path()), None);
        assert!(lights(t.path()).is_empty());
        assert_eq!(extension(t.path()), Extension::None);
        t.write("power_supply/wiimote_battery_aa/capacity", "78\n");
        t.write("extension", "nunchuk\n");
        for p in [2, 0, 3, 1] {
            t.write(
                &format!("leds/0005:057E:0306.0004:blue:p{p}/brightness"),
                "0\n",
            );
        }
        assert_eq!(battery(t.path()), Some(78));
        assert_eq!(extension(t.path()), Extension::Nunchuk);
        let l = lights(t.path());
        assert_eq!(l.len(), 4);
        assert!(l[3].to_string_lossy().contains(":p3/"));
    }

    /// The lights are root's; the service may switch them and nothing more.
    #[test]
    fn only_a_wii_remotes_lights_are_opened_up() {
        let rules =
            include_str!("../../../../target-root/etc/udev/rules.d/70-catostv-wiimote.rules");
        let rule = |l: &&str| !l.is_empty() && !l.starts_with('#');
        let rules: Vec<&str> = rules.lines().filter(rule).collect();
        assert_eq!(rules.len(), 2);
        for part in [
            "SUBSYSTEM==\"leds\"",
            "KERNEL==\"*:blue:p[0-3]\"",
            "DRIVERS==\"wiimote\"",
            "chgrp input /sys%p/brightness",
            "chmod g+w /sys%p/brightness",
        ] {
            assert!(rules[0].contains(part), "{part}");
        }
        assert!(!rules[0].contains("MODE="));
        // And what a game reads, of Nintendo's two kinds of remote alone.
        let raw = rules[1];
        assert!(
            raw.contains("SUBSYSTEM==\"hidraw\"") && raw.contains("GROUP=\"input\", MODE=\"0660\"")
        );
        let which = raw.split("KERNELS==\"").nth(1).unwrap();
        for one in which.split('"').next().unwrap().split('|') {
            let ours = one.strip_suffix(".*").and_then(|o| o.split_once(":057E:"));
            let (bus, product) = ours.unwrap();
            assert!(["0005", "0003"].contains(&bus) && ["0306", "0330"].contains(&product));
        }
    }

    #[test]
    fn the_driver_is_looked_for_where_it_can_be() {
        let t = TempDir::new("wii-driver");
        assert!(!driver(t.path()));
        t.write("proc/sys/kernel/osrelease", "6.18.1-arch1\n");
        t.write(
            "usr/lib/modules/6.18.1-arch1/modules.builtin",
            "kernel/a.ko\n",
        );
        assert!(!driver(t.path()));
        t.write(
            "usr/lib/modules/6.18.1-arch1/kernel/drivers/hid/hid-wiimote.ko.zst",
            "",
        );
        assert!(driver(t.path()));
        let t = TempDir::new("wii-driver-loaded");
        std::fs::create_dir_all(t.path().join("sys/bus/hid/drivers/wiimote")).unwrap();
        assert!(driver(t.path()));
    }

    fn ev(ev_type: u16, code: u16, value: i32) -> RawEvent {
        RawEvent {
            ev_type,
            code,
            value,
            ..RawEvent::default()
        }
    }

    const REPORT: (u16, u16, i32) = (EV_SYN, SYN_REPORT, 0);

    /// Feed events to one part.
    fn feed(
        r: &mut Reader,
        e: &mut Engine,
        now: f64,
        events: &[(u16, u16, i32)],
        state: Option<State>,
    ) -> Vec<Out> {
        events
            .iter()
            .flat_map(|&(t, c, v)| r.event(&ev(t, c, v), e, now, || state.clone()))
            .collect()
    }

    #[test]
    fn a_whole_remote_moves_the_hand() {
        let room = Room::default();
        let mut sim = Remote::default();
        sim.aim_at(&room, 0.25, 0.5);
        let mut e = Engine::new(Config::default(), Screen::default(), 0.0);
        let (mut ir, mut accel) = (Reader::new(Node::Ir), Reader::new(Node::Accel));
        let mut last = None;
        for i in 1..60 {
            let now = f64::from(i) * 0.01;
            let a = sim.accel();
            feed(
                &mut accel,
                &mut e,
                now,
                &[(3, 3, a[0]), (3, 4, a[1]), (3, 5, a[2]), REPORT],
                None,
            );
            let mut events = Vec::new();
            for (n, (x, y)) in sim.dots(&room).into_iter().enumerate() {
                events.push((3, 0x10 + 2 * n as u16, x));
                events.push((3, 0x11 + 2 * n as u16, y));
            }
            events.push(REPORT);
            for o in feed(&mut ir, &mut e, now, &events, None) {
                if let Out::Move { x, y } = o {
                    last = Some((x, y));
                }
            }
        }
        let (x, y) = last.expect("the hand moved");
        assert!((x - 0.25).abs() < 0.03 && (y - 0.5).abs() < 0.03, "{x} {y}");
    }

    #[test]
    fn dropped_events_are_made_up_for() {
        let mut e = Engine::new(Config::default(), Screen::default(), 0.0);
        e.capture(Capture::Test, 0.0);
        let mut core = Reader::new(Node::Core);
        let mut nunchuk = Reader::new(Node::Nunchuk);
        let a = Button::A.key().1;
        let b = Button::B.key().1;
        let z = Button::Z.key().1;
        feed(&mut core, &mut e, 1.0, &[(EV_KEY, a, 1), REPORT], None);
        feed(&mut nunchuk, &mut e, 1.0, &[(EV_KEY, z, 1), REPORT], None);
        // A was let go of and B pressed while nobody listened. What comes
        // between the notice and the end of its report is not whole.
        let mut keys = vec![0u64; 12];
        keys[usize::from(b) / 64] |= 1 << (b % 64);
        let outs = feed(
            &mut core,
            &mut e,
            1.1,
            &[
                (EV_SYN, SYN_DROPPED, 0),
                (EV_KEY, Button::One.key().1, 1),
                REPORT,
            ],
            Some(State { keys, axes: vec![] }),
        );
        assert_eq!(e.buttons(), ButtonSet::of(&[Button::B, Button::Z]));
        for (b, down) in [(Button::A, false), (Button::B, true)] {
            assert!(outs.contains(&Out::Shell(ShellCommand::WiiButton(b, down))));
        }
        // The device is gone by then: nothing to ask, and it goes on.
        feed(
            &mut core,
            &mut e,
            1.2,
            &[(EV_SYN, SYN_DROPPED, 0), REPORT, (EV_KEY, b, 0)],
            None,
        );
        assert_eq!(e.buttons(), Button::Z.into());
    }

    #[test]
    fn a_stick_held_when_it_is_plugged_in_is_known() {
        let mut e = Engine::new(Config::default(), Screen::default(), 0.0);
        e.extension(Extension::Nunchuk, 0.0);
        let mut r = Reader::new(Node::Nunchuk);
        r.begin(
            &State {
                keys: vec![],
                axes: vec![(0x10, 0), (0x11, 0)],
            },
            &mut e,
            0.0,
        );
        // Only x changes; its own accelerometer is not a stick.
        feed(
            &mut r,
            &mut e,
            0.1,
            &[(3, 0x10, 100), (3, 3, 499), REPORT],
            None,
        );
        let (x, y) = e.stick(Stick::Nunchuk);
        assert!(x > 0.8 && y == 0.0, "{x} {y}");
    }
}
