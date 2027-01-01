//! What the Wii Remote service and the shell tell each other.
//!
//! The service (`catostv-inputd`) writes `$XDG_RUNTIME_DIR/catostv-wii-status`
//! when something changes and sends `ShellCommand::WiiChanged`; while a
//! settings page is watching it writes as often as the remote reports
//! (at most [`FRAME`]). The shell asks for things with one datagram each on
//! `$XDG_RUNTIME_DIR/catostv-wii.sock` ([`Control`]). Both live in the user's
//! private runtime directory and are gone after a restart; nothing here is
//! logged.

use super::button::ButtonSet;
use super::device::{Extension, Kind};
use super::engine::Capture;
use super::pointer::{Aim, Source};
use super::profile::Builtin;
use super::seat::Id;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Shortest time between two writes while a page is watching.
pub const FRAME: Duration = Duration::from_millis(33);
/// `Watch` and `Capture` last this long unless they are sent again: a shell
/// that hangs or ends never leaves the remote without its buttons.
pub const LEASE: Duration = Duration::from_millis(1500);
/// How often the shell sends them again.
pub const RENEW: Duration = Duration::from_millis(400);
/// "Find it": the lights that are on, one after the other.
pub const LIGHTS_RUN: [Id; 7] = [1, 2, 3, 4, 3, 2, 1];
pub const LIGHTS_STEP: Duration = Duration::from_millis(110);

pub fn status_path() -> PathBuf {
    crate::env::runtime_dir().join("catostv-wii-status")
}

pub fn socket_path() -> PathBuf {
    crate::env::runtime_dir().join("catostv-wii.sock")
}

/// The app to open for `ShellCommand::WiiLaunch` (its id on Home).
pub fn launch_path() -> PathBuf {
    crate::env::runtime_dir().join("catostv-wii-launch")
}

/// The app named there, if it can be one.
pub fn asked_app() -> Option<String> {
    let id = std::fs::read_to_string(launch_path()).ok()?;
    let id = id.trim();
    super::action::valid_app(id).then(|| id.to_string())
}

/// Replace a small runtime file in one step.
pub fn write(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    f.write_all(text.as_bytes())?;
    drop(f);
    std::fs::rename(&tmp, path)
}

/// The infrared camera of a remote.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum CameraState {
    /// Not needed right now (or this remote has none that answers yet).
    #[default]
    Off,
    On,
    /// It did not start.
    Failed,
}

impl CameraState {
    fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::On => "on",
            Self::Failed => "failed",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "on" => Self::On,
            "failed" => Self::Failed,
            _ => Self::Off,
        }
    }
}

/// What the camera says about the sensor bar. The bar itself cannot be
/// detected, only its light.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Infrared {
    Signal,
    NoSignal,
    /// Nothing needs the camera right now.
    Unused,
    /// The camera did not start.
    Failed,
}

impl Infrared {
    pub fn label(self) -> &'static str {
        match self {
            Self::Signal => "IR signal detected",
            Self::NoSignal => "No IR signal detected",
            Self::Unused => "Off",
            Self::Failed => "Didn't start",
        }
    }
}

/// One connected remote.
#[derive(Debug, Clone, PartialEq)]
pub struct Remote {
    pub id: Id,
    pub kind: Kind,
    /// Bluetooth address, to match it with its pairing.
    pub address: String,
    /// Bars, 0 to 4; `None` = not reported.
    pub battery: Option<u8>,
    /// Its first answer about the battery is still to come.
    pub battery_awaited: bool,
    pub extension: Extension,
    pub motionplus: bool,
    pub camera: CameraState,
    /// The camera's dots, in its own coordinates.
    pub dots: Vec<(i32, i32)>,
    /// The bar was found among them.
    pub bar: bool,
    pub aim: Option<Aim>,
    /// The hand: x, y (0..=1), roll in degrees.
    pub hand: Option<(f64, f64, f64)>,
    pub source: Option<Source>,
    /// How far it is rolled (degrees).
    pub roll: f64,
    pub buttons: ButtonSet,
    /// Left (or Nunchuk) and right stick.
    pub sticks: [(f64, f64); 2],
    /// The button profile it uses now.
    pub profile: String,
    /// … because "next profile" was pressed on it.
    pub switched: bool,
    /// That is so here or in some app.
    pub switched_anywhere: bool,
    /// This one moves the hand.
    pub owner: bool,
    /// It has a sensor bar to point with, or is turned instead, so its
    /// arrows are arrows in mouse mode too.
    pub points: bool,
    pub rumble: bool,
    pub lights: bool,
}

impl Default for Remote {
    fn default() -> Self {
        Self {
            id: 1,
            kind: Kind::Remote,
            address: String::new(),
            battery: None,
            battery_awaited: false,
            extension: Extension::None,
            motionplus: false,
            camera: CameraState::Off,
            dots: Vec::new(),
            bar: false,
            aim: None,
            hand: None,
            source: None,
            roll: 0.0,
            buttons: ButtonSet::EMPTY,
            sticks: [(0.0, 0.0); 2],
            profile: Builtin::Standard.id().into(),
            switched: false,
            switched_anywhere: false,
            owner: false,
            points: false,
            rumble: false,
            lights: false,
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Status {
    /// The service that wrote this.
    pub pid: u32,
    /// The kernel's driver for Wii Remotes can be used.
    pub driver: bool,
    /// The pointer can be moved (the compositor's virtual pointer).
    pub pointer: bool,
    /// Keys can be sent to apps (`/dev/uinput`).
    pub keys: bool,
    pub remotes: Vec<Remote>,
}

fn pair(s: &str) -> Option<(f64, f64)> {
    let (a, b) = s.split_once(' ')?;
    let (a, b): (f64, f64) = (a.parse().ok()?, b.parse().ok()?);
    (a.is_finite() && b.is_finite()).then_some((a, b))
}

impl Status {
    pub fn encode(&self) -> String {
        let mut t = format!(
            "pid={}\ndriver={}\npointer={}\nkeys={}\n",
            self.pid, self.driver, self.pointer, self.keys
        );
        for r in &self.remotes {
            t += &format!(
                "remote={}\nkind={}\naddress={}\nextension={}\nmotionplus={}\ncamera={}\n\
                 bar={}\nroll={:.1}\nprofile={}\nswitched={}\nswitched-anywhere={}\nowner={}\n\
                 points={}\nrumble={}\nlights={}\n",
                r.id,
                r.kind.revision(),
                r.address,
                r.extension.key(),
                r.motionplus,
                r.camera.name(),
                r.bar,
                r.roll,
                r.profile,
                r.switched,
                r.switched_anywhere,
                r.owner,
                r.points,
                r.rumble,
                r.lights,
            );
            if let Some(b) = r.battery {
                t += &format!("battery={b}\n");
            } else if r.battery_awaited {
                t += "battery=?\n";
            }
            for (x, y) in &r.dots {
                t += &format!("dot={x} {y}\n");
            }
            if let Some(a) = r.aim {
                t += &format!("aim={:.5} {:.5}\n", a.x, a.y);
            }
            if let Some((x, y, roll)) = r.hand {
                t += &format!("hand={x:.4} {y:.4}\nhand-roll={roll:.1}\n");
            }
            if let Some(s) = r.source {
                t += &format!("source={}\n", s.name());
            }
            if !r.buttons.is_empty() {
                t += &format!("buttons={}\n", r.buttons.encode());
            }
            for (key, (x, y)) in ["stick", "stick2"].into_iter().zip(r.sticks) {
                if (x, y) != (0.0, 0.0) {
                    t += &format!("{key}={x:.2} {y:.2}\n");
                }
            }
        }
        t
    }

    pub fn parse(text: &str) -> Self {
        let mut s = Self::default();
        for (key, v) in text.lines().filter_map(|l| l.split_once('=')) {
            match key {
                "pid" => s.pid = v.parse().unwrap_or(0),
                "driver" => s.driver = v == "true",
                "pointer" => s.pointer = v == "true",
                "keys" => s.keys = v == "true",
                "remote" => s.remotes.push(Remote {
                    id: v.parse().unwrap_or(1),
                    ..Remote::default()
                }),
                _ => {
                    if let Some(r) = s.remotes.last_mut() {
                        r.line(key, v);
                    }
                }
            }
        }
        s
    }

    /// What the running service says now; `None` when there is none.
    pub fn read() -> Option<Self> {
        let s = Self::parse(&std::fs::read_to_string(status_path()).ok()?);
        // The file of a service that ended is not news.
        (s.pid != 0 && Path::new(&format!("/proc/{}", s.pid)).exists()).then_some(s)
    }

    /// The remote the settings pages show: the one in use.
    pub fn main(&self) -> Option<&Remote> {
        self.remotes
            .iter()
            .find(|r| r.owner)
            .or(self.remotes.first())
    }

    pub fn by_address(&self, address: &str) -> Option<&Remote> {
        self.remotes
            .iter()
            .find(|r| !r.address.is_empty() && r.address.eq_ignore_ascii_case(address))
    }
}

impl Remote {
    pub fn infrared(&self) -> Infrared {
        match self.camera {
            _ if self.bar || !self.dots.is_empty() => Infrared::Signal,
            CameraState::On => Infrared::NoSignal,
            CameraState::Off => Infrared::Unused,
            CameraState::Failed => Infrared::Failed,
        }
    }

    fn line(&mut self, key: &str, v: &str) {
        let yes = v == "true";
        match key {
            "kind" => self.kind = Kind::of(&format!("Nintendo {v}")).unwrap_or(Kind::Remote),
            "address" => self.address = v.into(),
            "battery" => {
                self.battery = v.parse().ok().filter(|b| *b <= 4);
                self.battery_awaited = v == "?";
            }
            "extension" => self.extension = Extension::parse(v),
            "motionplus" => self.motionplus = yes,
            "camera" => self.camera = CameraState::parse(v),
            "bar" => self.bar = yes,
            "roll" => self.roll = v.parse().unwrap_or(0.0),
            "profile" => self.profile = v.into(),
            "switched" => self.switched = yes,
            "switched-anywhere" => self.switched_anywhere = yes,
            "owner" => self.owner = yes,
            "points" => self.points = yes,
            "rumble" => self.rumble = yes,
            "lights" => self.lights = yes,
            "dot" => {
                if let Some((x, y)) = pair(v)
                    && self.dots.len() < 4
                {
                    self.dots.push((x as i32, y as i32));
                }
            }
            "aim" => self.aim = pair(v).map(|(x, y)| Aim { x, y }),
            "hand" => self.hand = pair(v).map(|(x, y)| (x, y, 0.0)),
            "hand-roll" => {
                if let (Some(h), Ok(roll)) = (&mut self.hand, v.parse()) {
                    h.2 = roll;
                }
            }
            "source" => self.source = Source::ALL.into_iter().find(|s| s.name() == v),
            "buttons" => self.buttons = ButtonSet::parse(v).unwrap_or_default(),
            "stick" => self.sticks[0] = pair(v).unwrap_or_default(),
            "stick2" => self.sticks[1] = pair(v).unwrap_or_default(),
            _ => {}
        }
    }
}

/// What the shell asks of the service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    /// A page shows the remote: keep the status fresh (for [`LEASE`]).
    Watch,
    /// Listen instead of acting (for [`LEASE`]); `Off` ends it at once.
    Capture(Capture),
    /// Let a remote rumble (milliseconds), to test it.
    Rumble(Id, u16),
    /// Run its lights up and down once.
    Lights(Id),
    /// The hand of this remote came onto something that can be pressed;
    /// `None`: of the one that leads.
    Hover(Option<Id>),
    /// Somebody moves the pointer with a mouse: it is not where a hand left
    /// it any more.
    Mouse,
    /// This is the middle of the screen.
    Recenter,
    /// Back to the profiles the settings say, where the remote switched.
    Unpick,
    /// `wiimote.conf` changed.
    Reload,
}

impl Control {
    pub fn encode(self) -> String {
        match self {
            Self::Watch => "watch".into(),
            Self::Capture(c) => format!("capture {}", c.name()),
            Self::Rumble(id, ms) => format!("rumble {id} {ms}"),
            Self::Lights(id) => format!("lights {id}"),
            Self::Hover(None) => "hover".into(),
            Self::Hover(Some(id)) => format!("hover {id}"),
            Self::Mouse => "mouse".into(),
            Self::Recenter => "recenter".into(),
            Self::Unpick => "unpick".into(),
            Self::Reload => "reload".into(),
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        let mut words = s.trim().split(' ');
        let id = |w: Option<&str>| {
            w?.parse::<Id>()
                .ok()
                .filter(|n| (1..=super::seat::MAX).contains(n))
        };
        let c = match words.next()? {
            "watch" => Self::Watch,
            "capture" => Self::Capture(Capture::parse(words.next()?)?),
            // Longer than a test needs would be a stuck motor, and for the
            // kernel no time at all is for ever.
            "rumble" => Self::Rumble(
                id(words.next())?,
                (words.next()?.parse().ok()).filter(|ms| (1..=2000).contains(ms))?,
            ),
            "lights" => Self::Lights(id(words.next())?),
            "hover" => match words.next() {
                None => Self::Hover(None),
                who => Self::Hover(Some(id(who)?)),
            },
            "mouse" => Self::Mouse,
            "recenter" => Self::Recenter,
            "unpick" => Self::Unpick,
            "reload" => Self::Reload,
            _ => return None,
        };
        words.next().is_none().then_some(c)
    }

    /// Send it; an error means the service is not running.
    pub fn send(self) -> std::io::Result<()> {
        self.send_to(&socket_path())
    }

    pub fn send_to(self, path: &Path) -> std::io::Result<()> {
        let s = std::os::unix::net::UnixDatagram::unbound()?;
        s.set_nonblocking(true)?;
        s.send_to(self.encode().as_bytes(), path).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::super::button::Button;
    use super::*;

    #[test]
    fn status_round_trips() {
        let full = Status {
            pid: 42,
            driver: true,
            pointer: true,
            keys: false,
            remotes: vec![
                Remote {
                    id: 2,
                    kind: Kind::RemotePlus,
                    address: "e0:e7:51:00:11:22".into(),
                    battery: Some(3),
                    battery_awaited: false,
                    extension: Extension::Nunchuk,
                    motionplus: true,
                    camera: CameraState::On,
                    dots: vec![(400, 300), (510, 305)],
                    bar: true,
                    aim: Some(Aim {
                        x: -0.125,
                        y: 0.0625,
                    }),
                    hand: Some((0.25, 0.75, -12.5)),
                    source: Some(Source::Infrared),
                    roll: -12.5,
                    buttons: ButtonSet::of(&[Button::A, Button::Z]),
                    sticks: [(0.5, -1.0), (0.0, 0.0)],
                    profile: "user-1".into(),
                    switched: true,
                    switched_anywhere: true,
                    owner: true,
                    points: true,
                    rumble: true,
                    lights: false,
                },
                Remote::default(),
                Remote {
                    id: 3,
                    battery_awaited: true,
                    ..Remote::default()
                },
            ],
        };
        assert_eq!(Status::parse(&full.encode()), full);
        assert_eq!(full.main().unwrap().id, 2);
        assert_eq!(full.by_address("E0:E7:51:00:11:22").unwrap().id, 2);
        assert!(full.by_address("").is_none());
        assert_eq!(Status::parse(""), Status::default());
        // Cut anywhere, never a panic.
        let t = full.encode();
        for i in 0..t.len() {
            Status::parse(&t[..i]);
        }
    }

    #[test]
    fn controls_round_trip() {
        for c in [
            Control::Watch,
            Control::Capture(Capture::Buttons),
            Control::Capture(Capture::Test),
            Control::Capture(Capture::Off),
            Control::Rumble(1, 250),
            Control::Lights(4),
            Control::Hover(None),
            Control::Hover(Some(3)),
            Control::Mouse,
            Control::Recenter,
            Control::Unpick,
            Control::Reload,
        ] {
            assert_eq!(Control::parse(&c.encode()), Some(c));
        }
        for bad in [
            "",
            "rumble",
            "rumble 1",
            "rumble 0 10",
            "rumble 5 10",
            "rumble 1 0",
            "rumble 1 60000",
            "capture on",
            "watch now",
            "lights",
            "hover 9",
            "hover 1 2",
        ] {
            assert_eq!(Control::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn runtime_files_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testutil::TempDir::new("wii-status");
        let path = dir.path().join("status");
        write(&path, "pid=1\n").unwrap();
        write(&path, "pid=2\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "pid=2\n");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
