//! The Wii Remote service: the remotes' devices in; the hand, keys, a game
//! controller and commands for CatosTV out. What a press or a movement
//! means is decided in [`catostv_core::wiimote`].
//!
//! One thread waits for everything at once (the remotes, the compositor, the
//! shell's requests, changes in `/dev/input`) and sleeps while nothing
//! happens. Two things can take long and run elsewhere: starting the camera
//! and asking for the battery, where the driver waits for the remote's
//! answer, and bringing CatosTV to the front.
//!
//! A game that reads the remotes itself gets them for as long as it is in
//! front ([`lend`]).
//!
//! Nothing stays pressed when this ends, however it ends: the kernel lets go
//! of the virtual keyboard's and controller's buttons, the compositor of the
//! pointer's, and a rumble has a length.
//!
//! The log says that a remote came or went and what did not work. It never
//! says which buttons were pressed or what a remote's address is.

use super::log;
use super::mice::Mice;
use super::tv::{self, Sink, Tv};
use catostv_core::evdev::{self, EVENT_SIZE};
use catostv_core::ipc::ShellCommand;
use catostv_core::uinput::Front;
use catostv_core::wiimote::config::{Config, HandLook};
use catostv_core::wiimote::device::{Extension, Hid, Node, battery_bars};
use catostv_core::wiimote::engine::{Capture, Out, Play, Screen};
use catostv_core::wiimote::lend;
use catostv_core::wiimote::parts::{self, Found, Reader, State};
use catostv_core::wiimote::raw;
use catostv_core::wiimote::seat::{Id, MAX, Outs, Seat};
use catostv_core::wiimote::status::{self, CameraState, Control, LIGHTS_RUN, LIGHTS_STEP, Status};
use catostv_core::wiimote::theme::Look;
use catostv_core::{android, wait};
use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::{UnixDatagram, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime};

/// Seconds between looks at what is on the screen and at the settings, for
/// changes nobody announced.
const LOOK_EVERY: f64 = 0.5;
/// A device that could not be opened yet is tried again after this long
/// (udev may still be setting it up).
const RETRY: f64 = 1.0;
/// A camera that did not start.
const CAMERA_RETRY: f64 = 5.0;
const BATTERY_EVERY: f64 = 60.0;
/// The driver needs a moment until it can say something about the battery of
/// a new remote.
const BATTERY_FIRST: f64 = 0.5;
const BATTERY_AGAIN: f64 = 1.5;
const BATTERY_TRIES: u8 = 4;
/// With this many bars of four, somebody should have new ones at hand.
const WEAK: u8 = 1;
/// A remote that holds something down and says nothing for this long is asked
/// whether it is still there. When its batteries fall out, Bluetooth takes 20
/// seconds to notice, and an arrow or the volume would run all that time.
const SILENT: f64 = 0.7;
/// The driver waits a second for an answer.
const NO_ANSWER: Duration = Duration::from_millis(900);
/// udev needs a moment until a new device may be opened.
const PATIENCE: f64 = 2.0;
/// A remote that did not switch off is told again after this long.
const OFF_RETRY: f64 = 60.0;
/// The pointer stays as it is for the hands this much longer than the last
/// remote is there: one that comes back soon changes nothing.
const UNDRESS_AFTER: f64 = 10.0;
/// Status without a page watching: at most this often (seconds).
const STATUS_EVERY: f64 = 0.25;
/// The hand comes over something that can be pressed (milliseconds).
const HOVER_MS: u16 = 40;
/// So often a remote that is being lent is looked for where it will be.
const LEND_RETRY: f64 = 0.1;
/// Lending did not work: not again before this.
const LEND_AGAIN: f64 = 5.0;
/// A game that ended, or is no longer in front, gives the remotes back after
/// this long. What is in front changes in steps (from a game to Quick settings
/// over it), and a game must not see its remote go and come.
const GIVE_BACK: f64 = 0.4;
/// A remote that is lent or given back is between the kernel's drivers for a
/// moment. It is gone if it isn't back after this long.
const BETWEEN: f64 = 5.0;

const O_NONBLOCK: i32 = 0o4000;
const O_CLOEXEC: i32 = 0o2000000;
unsafe extern "C" {
    fn inotify_init1(flags: i32) -> i32;
    fn inotify_add_watch(fd: i32, path: *const std::ffi::c_char, mask: u32) -> i32;
}

// --------------------------------------------------- changed files

/// What a change in a directory means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Changed {
    /// An input device came, went, or may be opened now.
    Devices,
    /// Something else may be on the screen, or the settings changed.
    Screen,
}

/// The files the shell, the keyboard, Android's watcher and Dolphin write
/// (`look`).
const SCREEN_FILES: [&str; 9] = [
    "catostv-front",
    "catostv-front-app",
    "catostv-front-window",
    "catostv-pointer",
    "catostv-pad-keys",
    catostv_core::app_keyboard::STATE,
    "android-top",
    lend::UNDER,
    lend::GAME,
];

/// Directories the kernel tells about (inotify).
struct Watch {
    file: File,
    dirs: Vec<(i32, Changed)>,
}

impl Watch {
    fn new(dirs: &[(&Path, Changed)]) -> io::Result<Self> {
        const IN_ATTRIB: u32 = 0x4;
        const IN_CLOSE_WRITE: u32 = 0x8;
        const IN_MOVED_TO: u32 = 0x80;
        const IN_CREATE: u32 = 0x100;
        const IN_DELETE: u32 = 0x200;
        // SAFETY: no pointers; the result is checked below.
        let fd = unsafe { inotify_init1(O_NONBLOCK | O_CLOEXEC) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a new descriptor nobody else has.
        let file = unsafe { File::from_raw_fd(fd) };
        let dirs = dirs
            .iter()
            .filter_map(|(dir, means)| {
                let mask = match means {
                    Changed::Devices => IN_CREATE | IN_DELETE | IN_ATTRIB,
                    Changed::Screen => IN_CLOSE_WRITE | IN_MOVED_TO,
                };
                let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
                // SAFETY: `path` is a C string that outlives the call.
                let wd = unsafe { inotify_add_watch(fd, path.as_ptr(), mask) };
                (wd >= 0).then_some((wd, *means))
            })
            .collect();
        Ok(Self { file, dirs })
    }

    fn sees(&self, what: Changed) -> bool {
        self.dirs.iter().any(|(_, w)| *w == what)
    }

    /// What changed since the last time.
    fn take(&mut self) -> Vec<Changed> {
        let mut found = Vec::new();
        let mut buf = [0u8; 4096];
        while let Ok(n) = self.file.read(&mut buf) {
            if n == 0 {
                break;
            }
            for (wd, name) in inotify_events(&buf[..n]) {
                let Some((_, what)) = self.dirs.iter().find(|(d, _)| *d == wd) else {
                    continue;
                };
                let ours = *what == Changed::Devices || SCREEN_FILES.contains(&name.as_str());
                if ours && !found.contains(what) {
                    found.push(*what);
                }
            }
        }
        found
    }
}

/// `struct inotify_event`: wd, mask, cookie, len (32 bits each), then `len`
/// bytes of name padded with NULs.
fn inotify_events(mut bytes: &[u8]) -> Vec<(i32, String)> {
    let mut all = Vec::new();
    while let Some((head, rest)) = bytes.split_first_chunk::<16>() {
        let word = |i: usize| u32::from_ne_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]);
        let len = (word(12) as usize).min(rest.len());
        let name = rest[..len].split(|b| *b == 0).next().unwrap_or_default();
        all.push((word(0) as i32, String::from_utf8_lossy(name).into_owned()));
        bytes = &rest[len..];
    }
    all
}

// ----------------------------------------- what the driver waits for

enum Job {
    Camera(u64, PathBuf),
    Battery(u64, PathBuf),
    /// Run along the lights and leave the remote's own number lit.
    Lights(Vec<PathBuf>, Id),
}

enum Done {
    Camera(u64, io::Result<File>),
    /// The driver has that question now.
    Asking(u64),
    /// What the driver says, and whether the remote answered: if it doesn't,
    /// the driver repeats what it knew.
    Battery(u64, Option<u8>, bool),
}

fn open(path: &Path, write: bool) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(write)
        .custom_flags(O_NONBLOCK)
        .open(path)
}

fn set_lights(files: &[PathBuf], on: impl Fn(usize) -> bool) {
    for (i, f) in files.iter().enumerate() {
        let _ = std::fs::write(f, if on(i) { "1" } else { "0" });
    }
}

/// Everything that asks the remote and waits for its answer.
fn hardware(jobs: Receiver<Job>, done: Sender<Done>, mut wake: UnixStream) {
    let mut tell = |what| {
        let told = done.send(what).is_ok();
        let _ = wake.write(&[1]);
        told
    };
    for job in jobs {
        let result = match job {
            Job::Camera(remote, path) => Done::Camera(remote, open(&path, false)),
            Job::Battery(remote, hid) => {
                tell(Done::Asking(remote));
                let asked = Instant::now();
                let percent = parts::battery(&hid);
                Done::Battery(remote, percent, asked.elapsed() < NO_ANSWER)
            }
            Job::Lights(files, id) => {
                for light in LIGHTS_RUN {
                    set_lights(&files, |n| n + 1 == usize::from(light));
                    std::thread::sleep(LIGHTS_STEP);
                }
                set_lights(&files, |n| n + 1 == usize::from(id));
                continue;
            }
        };
        if !tell(result) {
            return;
        }
    }
}

// -------------------------------------------------------- the service

/// An open part of a remote.
struct Part {
    path: PathBuf,
    file: File,
    reader: Reader,
    /// Only this program gets its events.
    held: bool,
}

struct Remote {
    /// Not used again, unlike `id`: the camera may start for a remote that is
    /// gone.
    serial: u64,
    id: Id,
    hid: PathBuf,
    about: Hid,
    /// Its devices in `/dev/input`.
    nodes: Vec<(Node, PathBuf)>,
    parts: Vec<Part>,
    /// One of them could not be opened: not again before this.
    retry: f64,
    /// What the driver says is plugged in, and whether it called that unknown
    /// the last time.
    plugged: Extension,
    unknown: bool,
    camera: CameraState,
    camera_starting: bool,
    camera_retry: f64,
    battery: Option<u8>,
    battery_at: f64,
    /// How often it is still asked before its first answer; then 0.
    battery_tries: u8,
    /// Somebody was told that the batteries are weak.
    told_weak: bool,
    /// When it said something last.
    heard: f64,
    /// It is to be asked for its battery, after what comes first.
    asked: bool,
    /// The driver has that question since then.
    waits: Option<f64>,
    /// It has answered that before; a copy may never do.
    answers: bool,
    lights: Vec<PathBuf>,
    can_light: bool,
    /// Not told to switch off before this.
    off_at: f64,
    /// The device's rumble effect.
    rumble: i16,
    can_rumble: bool,
    pad: bool,
    lent: Lent,
}

/// Who has a remote.
#[derive(Default)]
enum Lent {
    #[default]
    Ours,
    /// On its way to the game, or back from it, since then.
    Between(f64),
    /// The game has it, and this listens along.
    Out(PathBuf, File),
}

/// The connection to `wii-lend`. The remotes named to it are lent for as long
/// as it lasts.
struct Lease {
    helper: UnixStream,
    named: HashSet<PathBuf>,
    /// No game wants them any more, since then.
    over: Option<f64>,
}

impl Remote {
    fn part(&self, node: Node) -> Option<usize> {
        self.parts.iter().position(|p| p.reader.node() == node)
    }

    fn node(&self, node: Node) -> Option<&PathBuf> {
        self.nodes.iter().find(|(n, _)| *n == node).map(|(_, p)| p)
    }
}

struct Service<S: Sink> {
    dev_dir: PathBuf,
    sys_dir: PathBuf,
    config_path: PathBuf,
    config_time: Option<SystemTime>,
    status_path: PathBuf,
    look: Box<dyn Fn() -> Screen>,
    sink: S,
    seat: Seat,
    remotes: Vec<Remote>,
    serial: u64,
    /// HID devices of more remotes than there can be.
    ignored: HashSet<PathBuf>,
    /// Devices that could not be opened, and how often.
    refused: Refused,
    start: Instant,
    watch: Option<Watch>,
    control: Option<UnixDatagram>,
    jobs: Sender<Job>,
    done: Receiver<Done>,
    wake: UnixStream,
    driver: bool,

    scan_at: Option<f64>,
    look_at: f64,
    watched_until: f64,
    capture_until: f64,
    /// What the system's pointer was told to look like, and when that
    /// changes.
    dressed: Option<Look>,
    dress_at: Option<f64>,
    /// Who moves it when no hand does.
    mice: Mice,
    /// Where the helper is that lends remotes, and where a game is told.
    lender: PathBuf,
    dev: PathBuf,
    lease: Option<Lease>,
    lend_at: f64,
    /// What the game was told last.
    told: Vec<PathBuf>,
    /// Something happened since the status was written.
    news: bool,
    status_at: f64,
    written: Option<Status>,
}

/// The same status without what changes all the time.
fn settled(s: &Status) -> Status {
    let mut s = s.clone();
    for r in &mut s.remotes {
        r.dots.clear();
        r.bar = false;
        r.aim = None;
        r.hand = None;
        r.source = None;
        r.roll = 0.0;
        r.buttons = Default::default();
        r.sticks = Default::default();
    }
    s
}

/// Devices that could not be opened: since when, and whether that was said.
#[derive(Default)]
struct Refused(HashMap<PathBuf, (f64, bool)>);

impl Refused {
    fn this(&mut self, path: &Path, now: f64) -> &mut (f64, bool) {
        self.0.entry(path.into()).or_insert((now, false))
    }

    /// Longer than the system needs to set a new device up.
    fn lasts(&mut self, path: &Path, now: f64) -> bool {
        now - self.this(path, now).0 >= PATIENCE
    }

    /// Whether to say it now: when it lasts, and once.
    fn worth_saying(&mut self, path: &Path, now: f64) -> bool {
        self.lasts(path, now) && !std::mem::replace(&mut self.this(path, now).1, true)
    }

    fn keep(&mut self, there: impl Fn(&Path) -> bool) {
        self.0.retain(|path, _| there(path));
    }
}

impl<S: Sink> Service<S> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        dev_dir: &Path,
        sys_dir: &Path,
        config_path: PathBuf,
        status_path: PathBuf,
        control: Option<UnixDatagram>,
        watch: Option<Watch>,
        look: Box<dyn Fn() -> Screen>,
        sink: S,
    ) -> io::Result<Self> {
        let (jobs, todo) = mpsc::channel();
        let (finished, done) = mpsc::channel();
        let (wake, waker) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        std::thread::Builder::new()
            .name("wii-hardware".into())
            .spawn(move || hardware(todo, finished, waker))?;
        let config = Config::load_from(&config_path);
        let screen = look();
        Ok(Self {
            dev_dir: dev_dir.into(),
            sys_dir: sys_dir.into(),
            config_time: modified(&config_path),
            config_path,
            status_path,
            look,
            sink,
            seat: Seat::new(config, screen),
            remotes: Vec::new(),
            serial: 0,
            ignored: HashSet::new(),
            refused: Refused::default(),
            start: Instant::now(),
            watch,
            control,
            jobs,
            done,
            wake,
            driver: parts::driver(Path::new("/")),
            scan_at: Some(0.0),
            look_at: 0.0,
            watched_until: 0.0,
            capture_until: 0.0,
            dressed: None,
            dress_at: None,
            mice: Mice::new(),
            lender: lend::SOCKET.into(),
            dev: dev_dir.parent().unwrap_or(Path::new("/dev")).into(),
            lease: None,
            lend_at: 0.0,
            told: Vec::new(),
            news: true,
            status_at: 0.0,
            written: None,
        })
    }

    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    fn act(&mut self, outs: Outs) {
        let moves = |o: &Out| matches!(o, Out::Hand(Some(_)) | Out::Move { .. } | Out::Finger(_));
        if outs.iter().any(|(_, o)| moves(o)) {
            self.mice.hand(self.now());
        }
        for (id, out) in outs {
            match out {
                Out::Rumble(ms) => self.rumble(id, ms),
                out => self.sink.act(id, out, &self.seat.config().pointer.display),
            }
        }
    }

    fn rumble(&mut self, id: Id, ms: u16) {
        let Some(r) = self.remotes.iter_mut().find(|r| r.id == id) else {
            return;
        };
        if let Some(i) = r.part(Node::Core).filter(|_| r.can_rumble)
            && evdev::rumble(&r.parts[i].file, &mut r.rumble, ms).is_err()
        {
            r.can_rumble = false;
            self.news = true;
        }
    }

    // --------------------------------------------- remotes come and go

    fn scan(&mut self, now: f64) {
        self.scan_at = None;
        let found = parts::find(&self.dev_dir, &self.sys_dir);
        self.ignored.retain(|h| found.iter().any(|f| f.hid == *h));
        self.refused
            .keep(|p| found.iter().any(|f| f.parts.iter().any(|(_, q)| q == p)));
        // What is not there any more is gone, whether reading it has failed
        // yet or not.
        let mut i = 0;
        while i < self.remotes.len() {
            let r = &self.remotes[i];
            let Some(f) = found.iter().find(|f| f.hid == r.hid) else {
                if !self.away(r) {
                    self.disconnect(i, now);
                    continue;
                }
                if matches!(r.lent, Lent::Ours) {
                    self.between(i, now);
                }
                i += 1;
                continue;
            };
            if r.part(Node::Core).is_none() {
                self.back(i, f.part(Node::Core).map(Path::to_path_buf), now);
                i += 1;
                continue;
            }
            let gone = r
                .parts
                .iter()
                .position(|p| f.part(p.reader.node()) != Some(&p.path));
            match gone {
                // (The remote itself, when it was the buttons' device.)
                Some(p) => self.close(i, p, now),
                None => i += 1,
            }
        }
        // The system has changed a device, maybe one that was still shut.
        for r in &mut self.remotes {
            (r.retry, r.camera_retry) = (0.0, 0.0);
        }
        for f in found {
            if self.ignored.contains(&f.hid) {
                continue;
            }
            match self.remotes.iter_mut().find(|r| r.hid == f.hid) {
                Some(r) if r.nodes != f.parts => {
                    r.nodes = f.parts;
                    self.news = true;
                }
                Some(_) => {}
                None => self.connect(f, now),
            }
        }
        if !self.remotes.is_empty() {
            self.mice.find(&self.dev_dir, &self.sys_dir);
        }
    }

    /// A device could not be opened.
    fn refuse(&mut self, path: &Path, node: Node, e: &io::Error, now: f64) {
        if self.refused.worth_saying(path, now) {
            log(&format!(
                "cannot open a Wii Remote's {node:?} device: {e} (is the user in the 'input' group?); will retry"
            ));
        }
    }

    fn connect(&mut self, f: Found, now: f64) {
        // The buttons' device comes first or a moment later.
        let Some(path) = f.part(Node::Core).map(Path::to_path_buf) else {
            return;
        };
        let opened = open(&path, true)
            .map(|file| (file, true))
            .or_else(|_| open(&path, false).map(|file| (file, false)));
        let (file, can_rumble) = match opened {
            Ok(o) => o,
            Err(e) => {
                self.scan_at = Some(now + RETRY);
                return self.refuse(&path, Node::Core, &e, now);
            }
        };
        let first = self.seat.is_empty();
        if first {
            self.look(now);
        }
        let Some(id) = self.seat.connect(now) else {
            log(&format!(
                "more than {MAX} Wii Remotes: this one is not used"
            ));
            self.ignored.insert(f.hid);
            return;
        };
        log(&format!(
            "Wii Remote {id} connected ({})",
            f.id.kind.revision()
        ));
        self.serial += 1;
        self.remotes.push(Remote {
            serial: self.serial,
            id,
            plugged: Extension::None,
            unknown: false,
            hid: f.hid,
            about: f.id,
            nodes: f.parts,
            parts: vec![Part {
                path,
                file,
                reader: Reader::new(Node::Core),
                held: false,
            }],
            retry: 0.0,
            camera: CameraState::Off,
            camera_starting: false,
            camera_retry: 0.0,
            battery: None,
            battery_at: now + BATTERY_FIRST,
            battery_tries: BATTERY_TRIES,
            told_weak: false,
            heard: now,
            asked: false,
            waits: None,
            answers: false,
            lights: Vec::new(),
            can_light: false,
            off_at: 0.0,
            rumble: -1,
            can_rumble,
            pad: false,
            lent: Lent::Ours,
        });
        self.light(self.remotes.len() - 1);
        self.news = true;
        if first {
            // Presses wait in the device while the keyboard is made.
            self.sink.active(true);
            self.look(now);
            self.sink.screen(self.seat.current_screen());
        }
        // It connects because somebody has pressed a button on it.
        let outs = self.seat.with(id, now, |e| e.is_there());
        self.act(outs);
    }

    /// Light the remote's number (the driver lights the first one on every
    /// remote), if that is allowed (70-catostv-wiimote.rules).
    fn light(&mut self, i: usize) {
        let r = &mut self.remotes[i];
        r.lights = parts::lights(&r.hid);
        let can = r
            .lights
            .iter()
            .any(|p| OpenOptions::new().write(true).open(p).is_ok());
        if can && !r.can_light {
            let id = usize::from(r.id);
            set_lights(&r.lights, |n| n + 1 == id);
            r.can_light = true;
            self.news = true;
        }
    }

    fn disconnect(&mut self, i: usize, now: f64) {
        let r = self.remotes.remove(i);
        log(&format!("Wii Remote {} disconnected", r.id));
        let outs = self.seat.disconnect(r.id, now);
        self.act(outs);
        self.sink.pad(r.id, false);
        if self.seat.is_empty() {
            self.sink.active(false);
            self.capture_until = 0.0;
            let outs = self.seat.capture(Capture::Off, now);
            self.act(outs);
        }
        self.news = true;
    }

    /// A part stopped answering or is not needed any more.
    fn close(&mut self, i: usize, part: usize, now: f64) {
        let r = &mut self.remotes[i];
        let gone = r.parts.remove(part).reader.node();
        let id = r.id;
        if gone == Node::Core {
            return match self.away(&self.remotes[i]) {
                true => self.between(i, now),
                false => self.disconnect(i, now),
            };
        }
        match gone {
            Node::Ir => r.camera = CameraState::Off,
            Node::Nunchuk | Node::Classic => r.plugged = Extension::None,
            _ => {}
        }
        let outs = self.seat.with(id, now, |e| {
            e.part_gone(gone, now);
            match gone {
                Node::Nunchuk | Node::Classic => e.extension(Extension::None, now),
                _ => Vec::new(),
            }
        });
        self.act(outs);
        self.news = true;
    }

    /// Start using an open device.
    fn add(&mut self, i: usize, node: Node, path: PathBuf, file: File, now: f64) {
        let mut part = Part {
            path,
            file,
            reader: Reader::new(node),
            held: false,
        };
        let state = State::read(node, &part.file).unwrap_or_default();
        let r = &mut self.remotes[i];
        let outs = self.seat.with(r.id, now, |e| {
            let mut outs = match node {
                Node::Nunchuk => e.extension(Extension::Nunchuk, now),
                Node::Classic => e.extension(Extension::Classic, now),
                _ => Vec::new(),
            };
            outs.extend(part.reader.begin(&state, e, now));
            outs
        });
        r.parts.push(part);
        self.act(outs);
        self.news = true;
    }

    // ------------------------------------------------- a game has them

    /// It has no devices of its own now, and that is as it should be.
    fn away(&self, r: &Remote) -> bool {
        let named = |l: &Lease| l.named.contains(&r.hid);
        let moves = match r.lent {
            Lent::Ours => self.lease.as_ref().is_some_and(named),
            Lent::Between(since) => self.now() < since + BETWEEN,
            Lent::Out(..) => true,
        };
        moves && lend::is_there(&r.hid)
    }

    /// Its devices are gone, the remote isn't.
    fn between(&mut self, i: usize, now: f64) {
        let r = &mut self.remotes[i];
        r.lent = Lent::Between(now);
        r.parts.clear();
        r.nodes.clear();
        (r.camera, r.plugged) = (CameraState::Off, Extension::None);
        // The driver that gets it back lights the first one again.
        r.can_light = false;
        let outs = self.seat.with(r.id, now, |e| {
            let mut outs = e.release(now);
            outs.extend(e.resync(Default::default(), now));
            for node in raw::GONE {
                e.part_gone(node, now);
            }
            outs.extend(e.extension(Extension::None, now));
            outs
        });
        self.act(outs);
        (self.lend_at, self.news) = (now, true);
    }

    /// The kernel's Wii driver has it again.
    fn back(&mut self, i: usize, core: Option<PathBuf>, now: f64) {
        let Some(path) = core else {
            return;
        };
        let opened = open(&path, true).or_else(|_| open(&path, false));
        match opened {
            Ok(file) => {
                self.remotes[i].lent = Lent::Ours;
                self.remotes[i].battery_at = now + BATTERY_FIRST;
                self.add(i, Node::Core, path, file, now);
                self.light(i);
            }
            Err(e) => {
                self.scan_at = Some(now + LEND_RETRY);
                self.refuse(&path, Node::Core, &e, now);
            }
        }
    }

    /// Lend the remotes to the game in front, and take them back after it.
    fn lend(&mut self, now: f64) {
        let wanted = self.seat.current_screen().game == Play::Wii;
        if let Some(lease) = self.lease.as_mut().filter(|_| wanted) {
            lease.over = None;
        }
        if !wanted {
            let since = self.lease.as_mut().map(|l| *l.over.get_or_insert(now));
            if since.is_some_and(|t| now < t + GIVE_BACK) {
                return;
            }
            if self.lease.take().is_some() {
                log("Wii Remotes: back from the game");
                for r in &mut self.remotes {
                    if !matches!(r.lent, Lent::Ours) {
                        r.lent = Lent::Between(now);
                    }
                }
                self.tell_game();
                self.scan_at = Some(now + LEND_RETRY);
            }
        } else if self.lease.is_none() && now >= self.lend_at {
            self.lend_at = now + LEND_AGAIN;
            let helper =
                UnixStream::connect(&self.lender).and_then(|s| s.set_nonblocking(true).map(|()| s));
            match helper {
                Ok(helper) => {
                    log("Wii Remotes: a game has them");
                    self.lease = Some(Lease {
                        helper,
                        named: HashSet::new(),
                        over: None,
                    });
                    self.lend_at = now;
                }
                Err(e) => log(&format!("Wii Remotes cannot be lent: {e}")),
            }
        }
        // One that nobody gave back is gone.
        for i in (0..self.remotes.len()).rev() {
            let r = &self.remotes[i];
            if !matches!(r.lent, Lent::Ours) && !self.away(r) {
                self.disconnect(i, now);
            }
        }
        let Some(lease) = &mut self.lease else {
            return;
        };
        if now < self.lend_at {
            return;
        }
        let mut waits = false;
        for r in &mut self.remotes {
            if !lease.named.contains(&r.hid) {
                let line = lend::name(&r.hid).map(|n| format!("{n}\n"));
                let line = line.unwrap_or_default();
                if lease.helper.write_all(line.as_bytes()).is_ok() {
                    lease.named.insert(r.hid.clone());
                }
                waits = true;
            } else if matches!(r.lent, Lent::Between(_)) {
                let path = lend::device(&r.hid, &self.dev);
                match path.and_then(|p| open(&p, false).ok().map(|f| (p, f))) {
                    Some((path, file)) => {
                        r.lent = Lent::Out(path, file);
                        r.heard = now;
                    }
                    None => waits = true,
                }
            }
        }
        self.lend_at = now + if waits { LEND_RETRY } else { LOOK_EVERY };
        self.tell_game();
    }

    /// What doesn't work, or nothing any more: then the remotes are back.
    fn lender_says(&mut self, now: f64) {
        let Some(l) = &mut self.lease else {
            return;
        };
        let mut buf = [0u8; 256];
        match l.helper.read(&mut buf) {
            Ok(n) if n > 0 => {
                let text = String::from_utf8_lossy(&buf[..n]);
                for line in text.lines().filter(|l| !l.is_empty()) {
                    log(&format!("Wii Remotes: {line}"));
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
            _ => {
                log("Wii Remotes: the helper that lends them has ended");
                self.lease = None;
                self.lend_at = now + LEND_AGAIN;
                for r in &mut self.remotes {
                    if !matches!(r.lent, Lent::Ours) {
                        r.lent = Lent::Between(now);
                    }
                }
                self.tell_game();
                self.scan_at = Some(now + LEND_RETRY);
            }
        }
    }

    /// Player 1 is the first one.
    fn tell_game(&mut self) {
        let mut all: Vec<(Id, &PathBuf)> = (self.remotes.iter())
            .filter_map(|r| match &r.lent {
                Lent::Out(path, _) => Some((r.id, path)),
                _ => None,
            })
            .collect();
        all.sort();
        let all: Vec<PathBuf> = all.into_iter().map(|(_, p)| p.clone()).collect();
        if all != self.told {
            let runtime = self.status_path.parent().unwrap_or(Path::new("/"));
            if let Err(e) = lend::tell(runtime, &all) {
                log(&format!("Wii Remotes: the game can't be told: {e}"));
            }
            self.told = all;
        }
    }

    /// A lent remote says something.
    fn overhear(&mut self, serial: u64) {
        let now = self.now();
        let Some(i) = self.remotes.iter().position(|r| r.serial == serial) else {
            return;
        };
        // All there is, a few at a time: it goes on saying things.
        for _ in 0..8 {
            let mut buf = [0u8; 64];
            let r = &mut self.remotes[i];
            let Lent::Out(_, file) = &mut r.lent else {
                return;
            };
            let n = match file.read(&mut buf) {
                Ok(n) if n > 0 => n,
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {
                    return;
                }
                // Out of reach, or taken back.
                _ => {
                    r.lent = Lent::Between(now);
                    self.lend_at = now;
                    self.scan_at = Some(now);
                    return self.tell_game();
                }
            };
            r.heard = now;
            let Some(report) = raw::parse(&buf[..n]) else {
                continue;
            };
            if let Some(percent) = report.battery.filter(|p| *p > 0) {
                r.battery = Some(battery_bars(percent));
            }
            let id = r.id;
            // A press must not go to what was in front a moment ago.
            let held = self.seat.engine(id).map(|e| e.buttons());
            if held.is_some_and(|h| report.down.iter().any(|b| !h.contains(*b))) {
                self.look(now);
                self.sink.pressed();
            }
            let outs = self.seat.with(id, now, |e| raw::feed(&report, e, now));
            self.act(outs);
            self.news = true;
        }
    }

    /// Open and close parts, and hold them, as what is on the screen asks
    /// for.
    fn needs(&mut self, now: f64) {
        let mut i = 0;
        while i < self.remotes.len() {
            if self.remotes[i].part(Node::Core).is_none() {
                i += 1;
                continue;
            }
            let Some(e) = self.seat.engine(self.remotes[i].id) else {
                i += 1;
                continue;
            };
            let camera = e.camera_wanted(now);
            let hold = !e.hands_off();
            let holds = e.holds();
            let pad = e.pad_wanted();
            let gyro = camera
                && (self.seat.config().pointer.motion || e.current_capture() == Capture::Test);
            let r = &mut self.remotes[i];

            if pad != r.pad {
                r.pad = pad;
                self.sink.pad(r.id, pad);
            }
            for p in &mut r.parts {
                // An error is no reason not to work: someone else may hold it.
                if p.held != hold {
                    p.held = hold;
                    let _ = evdev::hold(&p.file, hold);
                }
            }

            for (node, want) in [
                // An extension's buttons only come while its device is open.
                (Node::Nunchuk, true),
                (Node::Classic, true),
                (Node::Accel, camera),
                (Node::MotionPlus, gyro),
            ] {
                let r = &self.remotes[i];
                match (r.part(node), r.node(node).cloned()) {
                    (Some(p), _) if !want => self.close(i, p, now),
                    (None, Some(path)) if want && now >= r.retry => match open(&path, false) {
                        Ok(file) => self.add(i, node, path, file, now),
                        Err(e) => {
                            self.remotes[i].retry = now + RETRY;
                            self.refuse(&path, node, &e, now);
                        }
                    },
                    _ => {}
                }
            }

            let r = &mut self.remotes[i];
            match r.part(Node::Ir) {
                Some(p) if !camera => self.close(i, p, now),
                None if camera && !r.camera_starting && now >= r.camera_retry => {
                    if let Some(path) = r.node(Node::Ir).cloned() {
                        r.camera_starting = true;
                        let _ = self.jobs.send(Job::Camera(r.serial, path));
                    }
                }
                _ => {}
            }
            let r = &mut self.remotes[i];
            let silent = holds && r.answers && now >= r.heard + SILENT;
            if !r.asked && (silent || now >= r.battery_at) {
                r.asked = true;
                let _ = self.jobs.send(Job::Battery(r.serial, r.hid.clone()));
                if now >= r.battery_at {
                    self.light(i);
                }
                self.remotes[i].battery_at = now + BATTERY_EVERY;
            }
            self.rest(i, now);
            i += 1;
        }
    }

    /// When an unused remote is switched off.
    fn off_at(&self, r: &Remote) -> Option<f64> {
        if r.about.address.is_empty() {
            return None;
        }
        let at = self.seat.engine(r.id)?.switch_off_at()?;
        Some(at.max(r.off_at))
    }

    /// A Wii switches a remote off that nobody uses. Any button brings it
    /// back.
    fn rest(&mut self, i: usize, now: f64) {
        let r = &self.remotes[i];
        if self.off_at(r).is_none_or(|t| now < t) {
            return;
        }
        log(&format!("Wii Remote {}: not used, switching it off", r.id));
        self.sink.switch_off(&r.about.address);
        self.remotes[i].off_at = now + OFF_RETRY;
    }

    /// What the system's pointer has to look like. A hand that moves it is
    /// drawn by somebody else; whoever takes a mouse gets their arrow.
    fn pointers_look(&self) -> Look {
        let p = &self.seat.config().pointer;
        let in_app = self.seat.current_screen().front != Front::Shell;
        let arrow = match p.look {
            HandLook::Always => Look::Hand,
            HandLook::WithRemote | HandLook::Never => Look::Usual,
        };
        if !p.enabled {
            Look::Usual
        } else if self.remotes.is_empty() || p.look == HandLook::Never && in_app {
            arrow
        } else if !self.sink.hands() {
            // The pointer itself is the hand then.
            match p.look {
                HandLook::Never => Look::Usual,
                _ => Look::Hand,
            }
        } else if self.mice.have() {
            arrow
        } else {
            Look::Unseen
        }
    }

    fn dress(&mut self, now: f64) {
        let look = self.pointers_look();
        if self.dressed == Some(look) {
            self.dress_at = None;
            return;
        }
        // A remote that is gone may be back in a moment.
        let left = self.seat.config().pointer.enabled
            && self.remotes.is_empty()
            && self.dressed.is_some_and(|d| d != Look::Usual)
            && !self.mice.have();
        let wait = if left { UNDRESS_AFTER } else { 0.0 };
        let at = *self.dress_at.get_or_insert(now + wait);
        // Android draws its own pointer, and is left in peace meanwhile.
        if now >= at.min(now + wait) && self.seat.current_screen().front != Front::Android {
            self.sink.dress(look);
            self.dressed = Some(look);
            self.dress_at = None;
            if self.remotes.is_empty() {
                self.mice.forget();
            }
        }
    }

    /// The batteries of this one are almost empty: say so, once.
    fn weak(&mut self, i: usize) {
        if std::mem::replace(&mut self.remotes[i].told_weak, true) {
            return;
        }
        let which = match self.remotes.len() {
            1 => "Wii Remote".into(),
            _ => format!("Wii Remote {}", self.remotes[i].id),
        };
        self.sink.note(&which, "The batteries are almost empty");
    }

    fn finished(&mut self, done: Done, now: f64) {
        let find = |remotes: &[Remote], serial| remotes.iter().position(|r| r.serial == serial);
        match done {
            Done::Asking(serial) => {
                if let Some(i) = find(&self.remotes, serial) {
                    self.remotes[i].waits = Some(now);
                }
            }
            Done::Battery(serial, percent, answered) => {
                if let Some(i) = find(&self.remotes, serial) {
                    let r = &mut self.remotes[i];
                    let (before, awaited) = (r.battery, r.battery_tries > 0);
                    if answered {
                        r.battery = percent.map(battery_bars);
                    }
                    r.battery_tries = match r.battery {
                        Some(_) => 0,
                        None => r.battery_tries.saturating_sub(1),
                    };
                    if r.battery_tries > 0 {
                        r.battery_at = now + BATTERY_AGAIN;
                    }
                    self.news |= awaited || r.battery != before;
                    r.asked = false;
                    let since = r.waits.take().unwrap_or(now);
                    if answered && percent.is_some() {
                        r.answers = true;
                        r.heard = now;
                    } else if r.answers && r.heard < since {
                        self.lost_touch(i, now);
                    }
                    // (A copy that doesn't know may always say 0.)
                    if answered && percent.is_some_and(|p| p > 0 && battery_bars(p) <= WEAK) {
                        self.weak(i);
                    }
                }
            }
            Done::Camera(serial, result) => {
                let Some(i) = find(&self.remotes, serial) else {
                    return;
                };
                let r = &mut self.remotes[i];
                r.camera_starting = false;
                match result {
                    Ok(file) => {
                        r.camera = CameraState::On;
                        let path = r.node(Node::Ir).cloned().unwrap_or_default();
                        // Not wanted any more by now: `needs` closes it.
                        self.add(i, Node::Ir, path, file, now);
                    }
                    Err(e) => {
                        let path = r.node(Node::Ir).cloned().unwrap_or_default();
                        let shut = [ErrorKind::PermissionDenied, ErrorKind::NotFound];
                        if shut.contains(&e.kind()) && !self.refused.lasts(&path, now) {
                            r.camera_retry = now + RETRY;
                            return;
                        }
                        r.camera_retry = now + CAMERA_RETRY;
                        if r.camera != CameraState::Failed {
                            r.camera = CameraState::Failed;
                            log(&format!("Wii Remote {}: camera did not start: {e}", r.id));
                            self.news = true;
                        }
                    }
                }
            }
        }
    }

    /// When a question counts as not answered. That it comes back is not worth
    /// waiting for: every few seconds the driver asks the remote things of
    /// its own, and is done with this one only after all of those ran out.
    fn no_answer_at(&self, r: &Remote) -> Option<f64> {
        let since = r.waits.filter(|_| r.answers)?;
        let holds = self.seat.engine(r.id)?.holds();
        holds.then(|| since.max(r.heard) + NO_ANSWER.as_secs_f64())
    }

    /// Who said nothing? What came in before `seen` has been dealt with: a
    /// moment without us is not theirs.
    fn silence(&mut self, seen: f64) {
        for i in 0..self.remotes.len() {
            if (self.no_answer_at(&self.remotes[i])).is_some_and(|t| seen >= t) {
                self.lost_touch(i, self.now());
            }
        }
    }

    /// It doesn't answer: nothing it held may go on.
    fn lost_touch(&mut self, i: usize, now: f64) {
        let id = self.remotes[i].id;
        if !self.seat.engine(id).is_some_and(|e| e.holds()) {
            return;
        }
        log(&format!(
            "Wii Remote {id} doesn't answer: letting go of its buttons"
        ));
        let outs = self.seat.with(id, now, |e| e.fell_silent(now));
        self.act(outs);
        self.news = true;
    }

    // ------------------------------------------------------------ input

    /// Read a part that has something to say.
    fn read(&mut self, serial: u64, node: Node) {
        let Some(i) = self.remotes.iter().position(|r| r.serial == serial) else {
            return;
        };
        let Some(p) = self.remotes[i].part(node) else {
            return;
        };
        let mut buf = [0u8; EVENT_SIZE * 64];
        let n = match self.remotes[i].parts[p].file.read(&mut buf) {
            Ok(0) => return self.close(i, p, self.now()),
            Ok(n) => n,
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => return,
            // Unplugged, switched off or out of reach.
            Err(_) => return self.close(i, p, self.now()),
        };
        let events = evdev::parse_events(&buf[..n]);
        let now = self.now();
        // A press must not go to the app that was in front a moment ago.
        if events
            .iter()
            .any(|e| e.ev_type == evdev::EV_KEY && e.value == 1)
        {
            self.look(now);
            self.sink.pressed();
        }
        let r = &mut self.remotes[i];
        r.heard = now;
        let Part { file, reader, .. } = &mut r.parts[p];
        let outs = self.seat.with(r.id, now, |e| {
            events
                .iter()
                .flat_map(|ev| reader.event(ev, e, now, || State::read(node, file)))
                .collect()
        });
        self.act(outs);
        self.news = true;
    }

    /// Ask the driver what is plugged into each remote. While an extension
    /// goes, it calls that unknown for a moment: so it has to say so twice.
    fn extensions(&mut self) {
        for r in &mut self.remotes {
            let says = parts::extension(&r.hid);
            let before = std::mem::replace(&mut r.unknown, says == Extension::Other);
            if (before || !r.unknown) && r.plugged != says {
                r.plugged = says;
                self.news = true;
            }
        }
    }

    /// Look at what is on the screen and at the settings.
    fn look(&mut self, now: f64) {
        self.look_at = now + LOOK_EVERY;
        let time = modified(&self.config_path);
        if time != self.config_time {
            self.reload(now);
        }
        let mut screen = (self.look)();
        let display = &self.seat.config().pointer.display;
        screen.aspect = match self.seat.is_empty() {
            true => self.seat.current_screen().aspect,
            false => self
                .sink
                .aspect(display)
                .unwrap_or(self.seat.current_screen().aspect),
        };
        if screen != *self.seat.current_screen() {
            let outs = self.seat.screen(screen, now);
            self.act(outs);
            // (Whatever was held was let go of where it was held.)
            self.sink.screen(self.seat.current_screen());
            self.news = true;
        }
    }

    fn reload(&mut self, now: f64) {
        self.config_time = modified(&self.config_path);
        let config = Config::load_from(&self.config_path);
        let outs = self.seat.configure(config, now);
        self.act(outs);
        self.news = true;
    }

    fn control(&mut self, c: Control, now: f64) {
        let lease = status::LEASE.as_secs_f64();
        let owner = self.seat.owner();
        match c {
            Control::Watch => {
                if now >= self.watched_until {
                    self.status_at = now;
                }
                self.watched_until = now + lease;
            }
            Control::Capture(what) => {
                self.capture_until = now + lease;
                // Only for its own pages, never over an app.
                if what == Capture::Off || self.seat.current_screen().front == Front::Shell {
                    let outs = self.seat.capture(what, now);
                    self.act(outs);
                }
            }
            Control::Rumble(id, ms) => self.rumble(id, ms),
            Control::Lights(id) => {
                if let Some(r) = self.remotes.iter().find(|r| r.id == id) {
                    let _ = self.jobs.send(Job::Lights(r.lights.clone(), id));
                }
            }
            Control::Hover(who) => {
                if self.seat.config().pointer.feedback
                    && let Some(id) = who.or(owner)
                {
                    self.rumble(id, HOVER_MS);
                }
            }
            Control::Mouse => self.seat.mouse_moves(),
            Control::Recenter => {
                if let Some(id) = owner {
                    let outs = self.seat.with(id, now, |e| {
                        e.recenter(now);
                        e.tick(now)
                    });
                    self.act(outs);
                }
            }
            Control::Unpick => {
                let outs = self.seat.unpick(now);
                self.act(outs);
            }
            Control::Reload => {
                self.look(now);
                self.reload(now);
                let outs = self.seat.show_again();
                self.act(outs);
            }
        }
        self.news = true;
    }

    // ----------------------------------------------------------- status

    fn status(&self) -> Status {
        let (pointer, keys) = self.sink.works();
        Status {
            pid: std::process::id(),
            driver: self.driver || !self.remotes.is_empty(),
            pointer,
            keys,
            remotes: self
                .remotes
                .iter()
                .filter_map(|r| {
                    use catostv_core::wiimote::button::Stick;
                    let e = self.seat.engine(r.id)?;
                    let t = e.tracker();
                    let on = r.camera == CameraState::On;
                    Some(status::Remote {
                        id: r.id,
                        kind: r.about.kind,
                        address: r.about.address.clone(),
                        battery: r.battery,
                        battery_awaited: r.battery_tries > 0,
                        extension: match e.current_extension() {
                            Extension::None => r.plugged,
                            known => known,
                        },
                        motionplus: r.node(Node::MotionPlus).is_some(),
                        camera: r.camera,
                        dots: if on {
                            t.camera().dots().collect()
                        } else {
                            Vec::new()
                        },
                        bar: on && t.signal().1,
                        aim: t.aim(),
                        hand: e.hand().map(|h| (h.x, h.y, h.roll.to_degrees())),
                        source: e.source(),
                        roll: t.roll().to_degrees(),
                        buttons: e.buttons(),
                        sticks: match e.current_extension() {
                            Extension::Classic => {
                                [e.stick(Stick::ClassicLeft), e.stick(Stick::ClassicRight)]
                            }
                            _ => [e.stick(Stick::Nunchuk), (0.0, 0.0)],
                        },
                        profile: e.profile().id.clone(),
                        switched: e.switched(),
                        switched_anywhere: e.switched_anywhere(),
                        owner: self.seat.owner() == Some(r.id),
                        points: e.points(),
                        rumble: r.can_rumble,
                        lights: r.can_light,
                    })
                })
                .collect(),
        }
    }

    fn publish(&mut self, now: f64) {
        if !self.news || now < self.status_at {
            return;
        }
        self.news = false;
        let watched = now < self.watched_until || self.seat.current_capture() != Capture::Off;
        self.status_at = now
            + if watched {
                status::FRAME.as_secs_f64()
            } else {
                STATUS_EVERY
            };
        let new = self.status();
        let calm = settled(&new);
        let changed = self.written.as_ref().map(settled).as_ref() != Some(&calm);
        if !changed && (!watched || self.written.as_ref() == Some(&new)) {
            return;
        }
        if status::write(&self.status_path, &new.encode()).is_ok() {
            self.written = Some(new);
            if changed {
                self.sink.act(0, Out::Shell(ShellCommand::WiiChanged), "");
            }
        }
    }

    // ------------------------------------------------------------- time

    /// When something has to happen without anything coming in.
    fn deadline(&self, now: f64) -> Option<f64> {
        let mut at: Vec<f64> = Vec::new();
        at.extend(self.scan_at);
        if !self
            .watch
            .as_ref()
            .is_some_and(|w| w.sees(Changed::Devices))
        {
            at.push(now + evdev::RESCAN_INTERVAL.as_secs_f64());
        }
        if self.news {
            at.push(self.status_at);
        }
        if self.seat.current_screen().front != Front::Android {
            at.extend(self.dress_at);
        }
        if !self.remotes.is_empty() {
            at.push(self.look_at);
            at.extend(self.seat.next_deadline());
            if self.lease.is_some() || self.seat.current_screen().game == Play::Wii {
                let back = self.lease.as_ref().and_then(|l| l.over);
                at.push(back.map_or(self.lend_at, |t| t + GIVE_BACK));
            }
            let ours = |r: &&Remote| r.part(Node::Core).is_some();
            for r in self.remotes.iter().filter(ours).filter(|r| !r.asked) {
                at.push(r.battery_at);
                if r.answers && self.seat.engine(r.id).is_some_and(|e| e.holds()) {
                    at.push(r.heard + SILENT);
                }
            }
            at.extend(self.remotes.iter().filter_map(|r| self.no_answer_at(r)));
            at.extend(self.remotes.iter().filter_map(|r| self.off_at(r)));
            at.extend(self.remotes.iter().map(|r| r.retry).filter(|t| *t > now));
            let wants_camera =
                |r: &Remote| (self.seat.engine(r.id)).is_some_and(|e| e.camera_wanted(now));
            at.extend(
                self.remotes
                    .iter()
                    .filter(|r| r.camera == CameraState::Failed && !r.camera_starting)
                    .filter(|r| wants_camera(r))
                    .map(|r| r.camera_retry),
            );
            if self.seat.current_capture() != Capture::Off {
                at.push(self.capture_until);
            }
        }
        at.into_iter().min_by(f64::total_cmp)
    }

    /// Wait for something to happen (at most `limit` seconds) and deal with
    /// it.
    fn turn(&mut self, limit: Option<f64>) -> io::Result<()> {
        #[derive(Clone, Copy)]
        enum From {
            Watch,
            Control,
            Wake,
            Sink(RawFd),
            Mouse,
            Part(u64, Node),
            Lent(u64),
            Lender,
        }
        let mut fds: Vec<(RawFd, From)> = Vec::new();
        if let Some(w) = &self.watch {
            fds.push((w.file.as_raw_fd(), From::Watch));
        }
        if let Some(c) = &self.control {
            fds.push((c.as_raw_fd(), From::Control));
        }
        fds.extend(self.sink.fds().into_iter().map(|fd| (fd, From::Sink(fd))));
        if !self.remotes.is_empty() || self.dress_at.is_some() {
            fds.extend(self.mice.fds().map(|fd| (fd, From::Mouse)));
        }
        for r in &self.remotes {
            for p in &r.parts {
                fds.push((p.file.as_raw_fd(), From::Part(r.serial, p.reader.node())));
            }
            if let Lent::Out(_, file) = &r.lent {
                fds.push((file.as_raw_fd(), From::Lent(r.serial)));
            }
        }
        if let Some(l) = &self.lease {
            fds.push((l.helper.as_raw_fd(), From::Lender));
        }
        // After the remotes: one that has just said something is there, even
        // if the driver gave up on it.
        fds.push((self.wake.as_raw_fd(), From::Wake));
        let again = self.sink.again().map(|t| t.as_secs_f64());
        let before = self.now();
        // Never less than a moment: whatever is overdue cannot spin.
        let due = [self.deadline(before).map(|t| t - before), again];
        let due = due.into_iter().flatten().map(|t| t.max(0.001));
        let timeout = due.chain(limit).min_by(f64::total_cmp);
        let raw: Vec<RawFd> = fds.iter().map(|f| f.0).collect();
        let timeout = timeout.and_then(|t| Duration::try_from_secs_f64(t.max(0.0)).ok());
        let ready = wait::readable(&raw, timeout)?;
        let now = self.now();
        for (_, from) in fds.iter().zip(ready).filter(|(_, r)| *r).map(|(f, _)| *f) {
            match from {
                From::Watch => {
                    let changes = self.watch.as_mut().map(Watch::take).unwrap_or_default();
                    for c in changes {
                        match c {
                            Changed::Devices => self.scan_at = Some(now),
                            // Nothing is left of a remote.
                            Changed::Screen
                                if self.remotes.is_empty()
                                    && self.dress_at.is_none()
                                    && !self.seat.left_pointer() => {}
                            Changed::Screen => self.look(now),
                        }
                    }
                }
                From::Control => {
                    let mut buf = [0u8; 64];
                    while let Some(n) = self.control.as_ref().and_then(|c| c.recv(&mut buf).ok()) {
                        if let Some(c) =
                            std::str::from_utf8(&buf[..n]).ok().and_then(Control::parse)
                        {
                            self.control(c, now);
                        }
                    }
                }
                From::Wake => {
                    let mut buf = [0u8; 16];
                    while matches!(self.wake.read(&mut buf), Ok(n) if n > 0) {}
                    while let Ok(d) = self.done.try_recv() {
                        self.finished(d, now);
                    }
                }
                From::Sink(fd) => {
                    if self.sink.ready(fd) {
                        self.look(now);
                    }
                }
                From::Mouse => self.mice.read(now),
                From::Part(serial, node) => self.read(serial, node),
                From::Lent(serial) => self.overhear(serial),
                From::Lender => self.lender_says(now),
            }
        }
        let now = self.now();
        let blind = !self
            .watch
            .as_ref()
            .is_some_and(|w| w.sees(Changed::Devices));
        if self.scan_at.is_some_and(|t| now >= t) || blind && self.scan_at.is_none() {
            self.scan(now);
            if blind && self.scan_at.is_none() {
                self.scan_at = Some(now + evdev::RESCAN_INTERVAL.as_secs_f64());
            }
        }
        if !self.remotes.is_empty() {
            if now >= self.look_at {
                self.look(now);
                self.extensions();
            }
            if self.seat.current_capture() != Capture::Off && now >= self.capture_until {
                let outs = self.seat.capture(Capture::Off, now);
                self.act(outs);
                self.news = true;
            }
            if self.seat.next_deadline().is_some_and(|t| now >= t) {
                let outs = self.seat.tick(now);
                self.act(outs);
                self.news = true;
            }
            self.silence(before);
            self.lend(now);
            self.needs(now);
        } else if self.lease.take().is_some() {
            self.tell_game();
        }
        self.dress(now);
        self.publish(now);
        Ok(())
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

/// The shell's requests.
fn listen(path: &Path) -> io::Result<UnixDatagram> {
    // Left over from the last run.
    let _ = std::fs::remove_file(path);
    let s = UnixDatagram::bind(path)?;
    s.set_nonblocking(true)?;
    Ok(s)
}

fn serve(dev_dir: &Path, sys_dir: &Path) -> io::Result<()> {
    let runtime = catostv_core::env::runtime_dir();
    let android = Path::new(android::TOP_PATH)
        .parent()
        .unwrap_or(Path::new("/run/catostv"));
    let watch = Watch::new(&[
        (dev_dir, Changed::Devices),
        (&runtime, Changed::Screen),
        (android, Changed::Screen),
    ])
    .ok();
    let control = listen(&status::socket_path())
        .map_err(|e| {
            log(&format!(
                "Wii Remote settings cannot reach this program: {e}"
            ))
        })
        .ok();
    // From before, if that ended in the middle of a game.
    let _ = lend::tell(&runtime, &[]);
    let mut service = Service::new(
        dev_dir,
        sys_dir,
        Config::path(),
        status::status_path(),
        control,
        watch,
        Box::new(tv::look),
        Tv::new()?,
    )?;
    loop {
        service.turn(None)?;
    }
}

pub fn start(dev_dir: PathBuf, sys_dir: PathBuf) -> io::Result<()> {
    std::thread::Builder::new()
        .name("wii-remotes".into())
        .spawn(move || {
            loop {
                // A bug here must not take the other remotes along, and the
                // Wii Remote only for a moment.
                let r = std::panic::catch_unwind(|| serve(&dev_dir, &sys_dir));
                match r {
                    Ok(Err(e)) => log(&format!("Wii Remotes: {e}; starting again")),
                    _ => log("Wii Remotes: starting again after an error"),
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use catostv_core::evdev::{EV_KEY, RawEvent, encode_event};
    use catostv_core::uinput::KEY_ENTER;
    use catostv_core::wiimote::action::Action;
    use catostv_core::wiimote::bindings::Trigger;
    use catostv_core::wiimote::button::Button;
    use catostv_core::wiimote::profile::Builtin;
    use std::cell::RefCell;
    use std::rc::Rc;

    const EV_ABS: u16 = 3;
    const ACCEL_FLAT: [(u16, i32); 3] = [(3, 0), (4, 0), (5, 100)];

    #[derive(Default)]
    struct Log {
        outs: Vec<(Id, Out)>,
        active: Vec<bool>,
        presses: usize,
        pads: Vec<(Id, bool)>,
        displays: Vec<String>,
        off: Vec<String>,
        /// What is in front, and how many outputs there were before.
        fronts: Vec<(Front, usize)>,
        dress: Vec<Look>,
        /// Nobody draws the hands.
        no_hands: bool,
        notes: Vec<(String, String)>,
        /// Happens while the next output is handed on.
        meanwhile: Option<Box<dyn FnOnce()>>,
    }

    struct Recorder(Rc<RefCell<Log>>);

    impl Sink for Recorder {
        fn active(&mut self, on: bool) {
            self.0.borrow_mut().active.push(on);
        }
        fn pressed(&mut self) {
            self.0.borrow_mut().presses += 1;
        }
        fn act(&mut self, id: Id, out: Out, display: &str) {
            let mut l = self.0.borrow_mut();
            if let Some(happens) = l.meanwhile.take() {
                happens();
            }
            l.outs.push((id, out));
            l.displays.push(display.into());
        }
        fn pad(&mut self, id: Id, wanted: bool) {
            self.0.borrow_mut().pads.push((id, wanted));
        }
        fn aspect(&mut self, _: &str) -> Option<f64> {
            Some(16.0 / 9.0)
        }
        fn screen(&mut self, screen: &Screen) {
            let mut l = self.0.borrow_mut();
            let before = l.outs.len();
            l.fronts.push((screen.front, before));
        }
        fn fds(&self) -> Vec<RawFd> {
            Vec::new()
        }
        fn ready(&mut self, _: RawFd) -> bool {
            false
        }
        fn works(&self) -> (bool, bool) {
            (true, true)
        }
        fn switch_off(&mut self, address: &str) {
            self.0.borrow_mut().off.push(address.into());
        }
        fn dress(&mut self, look: Look) {
            self.0.borrow_mut().dress.push(look);
        }
        fn hands(&self) -> bool {
            !self.0.borrow().no_hands
        }
        fn again(&mut self) -> Option<Duration> {
            None
        }
        fn note(&mut self, title: &str, text: &str) {
            let note = (title.into(), text.into());
            self.0.borrow_mut().notes.push(note);
        }
    }

    fn say(mut pipe: &File, events: &[(u16, u16, i32)]) {
        let mut bytes = Vec::new();
        for &(ev_type, code, value) in events.iter().chain([&(0, 0, 0)]) {
            bytes.extend(encode_event(&RawEvent {
                ev_type,
                code,
                value,
                ..RawEvent::default()
            }));
        }
        pipe.write_all(&bytes).unwrap();
    }

    /// The service with pipes for devices.
    struct Rig {
        dir: PathBuf,
        s: Service<Recorder>,
        log: Rc<RefCell<Log>>,
        screen: Rc<RefCell<Screen>>,
        pipes: HashMap<u32, File>,
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn screen(front: Front, app: Option<&str>, mouse: bool) -> Screen {
        Screen {
            front,
            app: app.map(Into::into),
            mouse,
            ..Screen::default()
        }
    }

    impl Rig {
        fn new(tag: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("catostv-wii-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            for d in ["dev", "sys", "hid"] {
                std::fs::create_dir_all(dir.join(d)).unwrap();
            }
            let log = Rc::new(RefCell::new(Log::default()));
            let screen = Rc::new(RefCell::new(Screen::default()));
            let seen = screen.clone();
            let s = Service::new(
                &dir.join("dev"),
                &dir.join("sys"),
                dir.join("wiimote.conf"),
                dir.join("status"),
                Some(listen(&dir.join("control")).unwrap()),
                Some(Watch::new(&[(&dir.join("dev"), Changed::Devices)]).unwrap()),
                Box::new(move || seen.borrow().clone()),
                Recorder(log.clone()),
            )
            .unwrap();
            Self {
                dir,
                s,
                log,
                screen,
                pipes: HashMap::new(),
            }
        }

        fn write(&self, path: &str, text: &str) {
            let p = self.dir.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }

        /// A device `eventN` of the remote `hid`.
        fn node(&mut self, n: u32, part: &str, hid: &str) {
            let name = format!("Nintendo Wii Remote{part}");
            self.write(
                &format!("hid/{hid}/uevent"),
                &format!(
                    "HID_ID=0005:0000057E:00000306\nHID_NAME=Nintendo RVL-CNT-01\nHID_UNIQ=00:1f:32:00:00:0{}\n",
                    hid.len()
                ),
            );
            self.write(&format!("sys/event{n}/device/name"), &name);
            std::os::unix::fs::symlink(
                self.dir.join("hid").join(hid),
                self.dir.join(format!("sys/event{n}/device/device")),
            )
            .unwrap();
            self.device(n);
        }

        /// A mouse, `eventN`.
        fn mouse(&mut self, n: u32) {
            for (what, says) in [
                ("name", "USB Mouse"),
                ("capabilities/rel", "1943"),
                ("capabilities/key", "ff0000 0 0 0 0"),
            ] {
                self.write(&format!("sys/event{n}/device/{what}"), says);
            }
            self.device(n);
        }

        /// Its four lights. The kernel's driver puts the first one on.
        fn lamps(&self, hid: &str) {
            for p in 0..4 {
                let lit = if p == 0 { "255" } else { "0" };
                self.write(&format!("hid/{hid}/leds/{hid}:blue:p{p}/brightness"), lit);
            }
        }

        /// Which of its lights are on, as "0100".
        fn lit(&self, hid: &str) -> String {
            let on = |f| std::fs::read_to_string(f).unwrap().trim() != "0";
            let all = parts::lights(&self.dir.join("hid").join(hid));
            all.iter().map(|f| ["0", "1"][usize::from(on(f))]).collect()
        }

        /// What can be read from it. Under its real name only once there is
        /// someone who writes.
        fn device(&mut self, n: u32) {
            let (tmp, path) = (
                self.dir.join(format!("dev/new{n}")),
                self.dir.join(format!("dev/event{n}")),
            );
            assert!(
                std::process::Command::new("mkfifo")
                    .arg(&tmp)
                    .status()
                    .unwrap()
                    .success()
            );
            let f = OpenOptions::new()
                .read(true)
                .write(true)
                .open(&tmp)
                .unwrap();
            self.pipes.insert(n, f);
            std::fs::hard_link(&tmp, &path).unwrap();
            std::fs::remove_file(&tmp).unwrap();
        }

        /// All the parts of a remote that is switched on, from `eventN` on.
        fn remote(&mut self, n: u32, hid: &str) {
            for (i, part) in ["", " Accelerometer", " IR"].into_iter().enumerate() {
                self.node(n + i as u32, part, hid);
            }
        }

        fn unplug(&mut self, n: u32) {
            std::fs::remove_file(self.dir.join(format!("dev/event{n}"))).unwrap();
            std::fs::remove_dir_all(self.dir.join(format!("sys/event{n}"))).unwrap();
            self.pipes.remove(&n);
        }

        fn send(&mut self, n: u32, events: &[(u16, u16, i32)]) {
            say(&self.pipes[&n], events);
        }

        fn button(&mut self, n: u32, b: Button, down: bool) {
            self.send(n, &[(EV_KEY, b.key().1, i32::from(down))]);
        }

        /// The camera sees the bar, its middle here.
        fn dots(&mut self, n: u32, x: i32, y: i32) {
            self.send(
                n,
                &[
                    (EV_ABS, 0x10, x - 80),
                    (EV_ABS, 0x11, y),
                    (EV_ABS, 0x12, x + 80),
                    (EV_ABS, 0x13, y),
                    (EV_ABS, 0x14, 1023),
                    (EV_ABS, 0x15, 1023),
                    (EV_ABS, 0x16, 1023),
                    (EV_ABS, 0x17, 1023),
                ],
            );
        }

        /// Let the service work until something is so.
        fn until(&mut self, what: &str, mut so: impl FnMut(&mut Self) -> bool) {
            let start = Instant::now();
            while !so(self) {
                assert!(
                    start.elapsed() < Duration::from_secs(5),
                    "never: {what}; {:?}",
                    self.log.borrow().outs
                );
                self.s.turn(Some(0.01)).unwrap();
            }
        }

        fn run(&mut self, secs: f64) {
            let start = Instant::now();
            while start.elapsed().as_secs_f64() < secs {
                self.s.turn(Some(0.005)).unwrap();
            }
        }

        /// How often it wakes up in a second.
        fn turns(&mut self) -> usize {
            self.run(0.6);
            let (mut turns, start) = (0, Instant::now());
            while start.elapsed() < Duration::from_secs(1) {
                self.s.turn(Some(1.0)).unwrap();
                turns += 1;
            }
            turns
        }

        fn did(&self, out: &Out) -> bool {
            self.log.borrow().outs.iter().any(|(_, o)| o == out)
        }

        fn forget(&self) {
            self.log.borrow_mut().outs.clear();
        }

        fn control(&self, c: Control) {
            c.send_to(&self.dir.join("control")).unwrap();
        }

        fn status(&self) -> Status {
            Status::parse(&std::fs::read_to_string(self.dir.join("status")).unwrap())
        }

        fn open(&self, i: usize, node: Node) -> bool {
            self.s.remotes[i].part(node).is_some()
        }

        /// The kernel's Wii driver is taken from a remote with devices from
        /// `eventN` on; the general one makes `/dev/NAME`.
        fn general_driver(&mut self, n: u32, hid: &str, name: &str) -> File {
            for n in n..n + 3 {
                self.unplug(n);
            }
            self.write(&format!("hid/{hid}/hidraw/{name}/dev"), "");
            let raw = self.dir.join(name);
            let made = std::process::Command::new("mkfifo").arg(&raw).status();
            assert!(made.unwrap().success());
            let file = OpenOptions::new().read(true).write(true).open(&raw);
            let link = self.dir.join(format!("hid/{hid}/driver"));
            std::os::unix::fs::symlink("drivers/hid-generic", link).unwrap();
            file.unwrap()
        }

        fn wii_driver(&mut self, n: u32, hid: &str, name: &str) {
            for gone in [format!("hid/{hid}/driver"), name.to_string()] {
                std::fs::remove_file(self.dir.join(gone)).unwrap();
            }
            self.remote(n, hid);
        }

        fn told_game(&self) -> Option<String> {
            std::fs::read_to_string(self.dir.join(lend::LENT)).ok()
        }

        /// Where the helper would answer, as `wii-lend` does.
        fn lender(&mut self) -> std::os::unix::net::UnixListener {
            self.s.lender = self.dir.join("lender");
            std::os::unix::net::UnixListener::bind(&self.s.lender).unwrap()
        }
    }

    fn in_game(front: Front) -> Screen {
        Screen {
            game: Play::Wii,
            ..screen(front, Some("dolphin"), true)
        }
    }

    #[test]
    fn a_game_gets_the_remotes_and_gives_them_back() {
        let mut rig = Rig::new("lend");
        let lender = rig.lender();
        for (n, hid) in [(3, "a"), (13, "b")] {
            rig.lamps(hid);
            rig.remote(n, hid);
        }
        rig.until("both", |r| r.s.remotes.len() == 2);
        assert_eq!((rig.lit("a"), rig.lit("b")), ("1000".into(), "0100".into()));
        // Still held when the game starts.
        rig.button(3, Button::Right, true);
        rig.until("a press", |r| r.did(&Out::Shell(ShellCommand::NavRight)));

        *rig.screen.borrow_mut() = in_game(Front::App);
        lender.set_nonblocking(true).unwrap();
        let mut helper = None;
        rig.until("somebody asks for it", |_| {
            helper = lender.accept().ok().map(|(s, _)| s);
            helper.is_some()
        });
        let mut helper = helper.unwrap();
        helper.set_nonblocking(true).unwrap();
        let mut named = String::new();
        rig.until("both are named", |_| {
            let _ = helper.read_to_string(&mut named);
            named == "a\nb\n"
        });
        // The second one is faster, and player 1 still comes first.
        let _b = rig.general_driver(13, "b", "hidraw7");
        let b = rig.dir.join("hidraw7").display().to_string();
        rig.until("one is there", |r| r.told_game() == Some(format!("{b}\n")));
        let mut a = rig.general_driver(3, "a", "hidraw8");
        let both = format!("{}\n{b}\n", rig.dir.join("hidraw8").display());
        rig.until("both are there", |r| r.told_game().as_ref() == Some(&both));
        assert_eq!(rig.s.remotes.len(), 2);
        assert_eq!(rig.log.borrow().active, [true], "never gone");

        // The game's buttons are the game's, except for Home when it is held.
        rig.forget();
        a.write_all(&[0x30, 0x04, 0x88]).unwrap();
        rig.run(0.5);
        // That the status has changed may be told a moment late.
        let quiet = |(_, o): &(u8, Out)| *o == Out::Shell(ShellCommand::WiiChanged);
        assert!(rig.log.borrow().outs.iter().all(quiet));
        rig.until("the way out", |r| r.did(&Out::Shell(ShellCommand::Quick)));
        // Quick settings are moved through with what the game gets, too.
        *rig.screen.borrow_mut() = in_game(Front::Shell);
        a.write_all(&[0x30, 0, 0]).unwrap();
        rig.run(0.1);
        a.write_all(&[0x30, 0x04, 0]).unwrap();
        rig.until("a step", |r| r.did(&Out::Shell(ShellCommand::NavDown)));
        a.write_all(&[0x20, 0, 0, 0, 0, 0, 0xC8]).unwrap();
        rig.until("the battery", |r| r.s.remotes[0].battery == Some(4));
        assert!(rig.told_game().is_some(), "the game still has them");
        // The shell writes down what is in front in more than one file, and
        // each is looked at right away.
        *rig.screen.borrow_mut() = screen(Front::App, None, true);
        rig.s.look(rig.s.now());
        rig.run(0.1);
        *rig.screen.borrow_mut() = in_game(Front::App);
        rig.s.look(rig.s.now());
        rig.run(0.6);
        let mut rest = [0; 8];
        let held = helper.read(&mut rest).unwrap_err().kind();
        assert_eq!(held, ErrorKind::WouldBlock, "it never let go");
        assert_eq!(rig.told_game().as_ref(), Some(&both));

        // It ends.
        rig.forget();
        *rig.screen.borrow_mut() = screen(Front::App, Some("dolphin"), true);
        rig.until("the helper is let go", |_| {
            matches!(helper.read(&mut rest), Ok(0))
        });
        assert_eq!(rig.told_game(), None);
        rig.lamps("a");
        rig.lamps("b");
        rig.wii_driver(23, "a", "hidraw8");
        rig.wii_driver(33, "b", "hidraw7");
        rig.until("ours again", |r| {
            r.open(0, Node::Core) && r.open(1, Node::Core)
        });
        assert_eq!((rig.lit("a"), rig.lit("b")), ("1000".into(), "0100".into()));
        assert_eq!(rig.log.borrow().active, [true]);
        assert!(!rig.did(&Out::Shell(ShellCommand::Wake)), "not a new one");
        *rig.screen.borrow_mut() = Screen::default();
        rig.button(23, Button::Up, true);
        rig.until("it works", |r| r.did(&Out::Shell(ShellCommand::NavUp)));
    }

    #[test]
    fn a_remote_that_goes_while_it_is_lent_is_gone() {
        let mut rig = Rig::new("lend-gone");
        let lender = rig.lender();
        rig.remote(3, "a");
        rig.until("connected", |r| r.s.remotes.len() == 1);
        *rig.screen.borrow_mut() = in_game(Front::App);
        rig.until("it is asked for", |r| {
            r.s.lease.as_ref().is_some_and(|l| !l.named.is_empty())
        });
        let helper = lender.accept().unwrap().0;
        let raw = rig.general_driver(3, "a", "hidraw8");
        rig.until("lent", |r| r.told_game().is_some());
        // Its batteries are empty. (A pipe without writers reads as ended.)
        std::fs::remove_dir_all(rig.dir.join("hid/a")).unwrap();
        drop(raw);
        rig.until("gone", |r| r.s.remotes.is_empty());
        rig.until("the game knows", |r| r.told_game().is_none());
        // The next one is a new one, and lent as well.
        rig.remote(13, "b");
        rig.until("connected", |r| r.s.remotes.len() == 1);
        rig.until("asked for again", |r| {
            r.s.lease.as_ref().is_some_and(|l| !l.named.is_empty())
        });
        // The helper ends, whyever: the remote has never left.
        drop((helper, lender.accept().unwrap()));
        rig.until("no lease", |r| r.s.lease.is_none());
        assert!(rig.open(0, Node::Core));
    }

    #[test]
    fn without_the_helper_the_remote_stays_what_it_is() {
        let mut rig = Rig::new("lend-none");
        rig.s.lender = rig.dir.join("nobody");
        rig.remote(3, "a");
        rig.until("connected", |r| r.s.remotes.len() == 1);
        *rig.screen.borrow_mut() = in_game(Front::App);
        rig.run(0.5);
        assert!(rig.open(0, Node::Core) && rig.s.lease.is_none());
        // And the way out is there all the same.
        rig.button(3, Button::Home, true);
        rig.until("the way out", |r| r.did(&Out::Shell(ShellCommand::Quick)));
        assert!(rig.turns() < 20, "it doesn't try all the time");
    }

    #[test]
    fn a_remote_connects_works_and_is_gone() {
        let mut rig = Rig::new("connect");
        rig.until("a first status", |r| r.dir.join("status").exists());
        assert!(rig.status().remotes.is_empty());
        assert!(rig.did(&Out::Shell(ShellCommand::WiiChanged)));
        rig.remote(3, "a");
        rig.write("hid/a/power_supply/wiimote_battery_x/capacity", "80\n");
        rig.until("connected", |r| !r.s.remotes.is_empty());
        rig.until("camera and accelerometer", |r| {
            r.open(0, Node::Ir) && r.open(0, Node::Accel)
        });
        rig.until("in the status", |r| r.status().remotes.len() == 1);
        assert_eq!(rig.log.borrow().active, [true]);
        // Pointing: the hand goes there.
        rig.send(4, &ACCEL_FLAT.map(|(c, v)| (EV_ABS, c, v)));
        for i in 0..40 {
            rig.dots(5, 400 + i, 384);
            rig.run(0.008);
        }
        rig.until("a hand", |r| {
            let l = r.log.borrow();
            l.outs.iter().any(|(_, o)| matches!(o, Out::Move { .. }))
        });
        assert_eq!(rig.log.borrow().presses, 0, "a hand that only moves");
        rig.button(3, Button::Right, true);
        rig.until("a step", |r| r.did(&Out::Shell(ShellCommand::NavRight)));
        assert_eq!(rig.log.borrow().presses, 1);
        assert!(rig.did(&Out::Hand(None)), "the D-pad has it now");
        rig.until("battery", |r| {
            r.s.remotes[0].battery_at = 0.0;
            r.status()
                .remotes
                .first()
                .is_some_and(|r| r.battery.is_some())
        });

        // It is switched off with the button held.
        for n in 3..6 {
            rig.unplug(n);
        }
        rig.until("gone", |r| r.s.remotes.is_empty());
        assert_eq!(rig.log.borrow().active, [true, false]);
        rig.forget();
        rig.run(0.6);
        assert!(!rig.did(&Out::Shell(ShellCommand::NavRight)), "still held");
        rig.until("not in the status", |r| r.status().remotes.is_empty());
    }

    /// Somebody has pressed a button on it, or it wouldn't connect.
    #[test]
    fn a_remote_that_connects_wakes_the_tv() {
        for front in [Front::Shell, Front::App] {
            let mut rig = Rig::new("wakes");
            *rig.screen.borrow_mut() = screen(front, None, false);
            for (n, hid) in [(3, "a"), (13, "b")] {
                rig.forget();
                rig.remote(n, hid);
                rig.until("connected", |r| {
                    r.s.remotes.iter().any(|r| r.hid.ends_with(hid))
                });
                let wakes = rig.did(&Out::Shell(ShellCommand::Wake));
                assert_eq!(wakes, front == Front::Shell, "{front:?} {hid}");
            }
        }
    }

    #[test]
    fn the_battery_is_asked_for_until_there_is_an_answer() {
        let mut rig = Rig::new("battery");
        rig.remote(3, "a");
        rig.until("in the status", |r| {
            r.dir.join("status").exists() && r.status().remotes.len() == 1
        });
        assert!(rig.status().remotes[0].battery_awaited);
        // The driver makes that part a moment later than the buttons.
        rig.until("asked in vain", |r| {
            r.s.remotes[0].battery_tries < BATTERY_TRIES
        });
        assert!(rig.status().remotes[0].battery_awaited);
        rig.write("hid/a/power_supply/wiimote_battery_x/capacity", "80\n");
        rig.until("an answer", |r| r.status().remotes[0].battery == Some(4));
        assert!(!rig.status().remotes[0].battery_awaited);
        // Later on it stops answering: what it said is not true for ever.
        rig.write("hid/a/power_supply/wiimote_battery_x/capacity", "?\n");
        rig.until("no answer", |r| {
            r.s.remotes[0].battery_at = 0.0;
            r.status().remotes[0].battery.is_none()
        });
        assert!(!rig.status().remotes[0].battery_awaited);
        // One that never says anything is not waited for much longer.
        rig.remote(8, "bb");
        rig.until("given up", |r| {
            let new = r.s.remotes.last_mut().unwrap();
            new.battery_at = 0.0;
            let s = r.status();
            s.remotes.len() == 2 && !s.remotes[1].battery_awaited
        });
    }

    #[test]
    fn weak_batteries_are_told_once() {
        fn level(rig: &mut Rig, hid: &str, percent: &str, bars: u8) {
            rig.write(
                &format!("hid/{hid}/power_supply/wiimote_battery_x/capacity"),
                percent,
            );
            let i = hid.len() - 1;
            rig.until("that level", |r| {
                r.s.remotes[i].battery_at = 0.0;
                r.status().remotes[i].battery == Some(bars)
            });
        }
        let notes = |rig: &Rig| -> Vec<String> {
            (rig.log.borrow().notes.iter())
                .map(|(title, text)| format!("{title}: {text}"))
                .collect()
        };
        let mut rig = Rig::new("weak");
        rig.remote(3, "a");
        rig.until("in the status", |r| {
            r.dir.join("status").exists() && r.status().remotes.len() == 1
        });
        level(&mut rig, "a", "80\n", 4);
        level(&mut rig, "a", "20\n", 2);
        level(&mut rig, "a", "0\n", 0);
        assert!(notes(&rig).is_empty(), "a copy may always say 0");
        level(&mut rig, "a", "15\n", 1);
        let first = "Wii Remote: The batteries are almost empty";
        assert_eq!(notes(&rig), [first]);
        // It goes up and down a little, then runs out: that is known.
        for (percent, bars) in [("20\n", 2), ("15\n", 1), ("2\n", 0)] {
            level(&mut rig, "a", percent, bars);
        }
        assert_eq!(notes(&rig).len(), 1);
        // With another one there it says which.
        rig.remote(8, "bb");
        rig.until("both", |r| r.status().remotes.len() == 2);
        level(&mut rig, "bb", "10\n", 1);
        assert_eq!(
            notes(&rig)[1],
            "Wii Remote 2: The batteries are almost empty"
        );
        // Used again with the same batteries: told again.
        for n in [3, 4, 5, 8, 9, 10] {
            rig.unplug(n);
        }
        rig.until("gone", |r| r.s.remotes.is_empty());
        rig.remote(3, "a");
        rig.until("told again", |r| r.log.borrow().notes.len() == 3);
        assert_eq!(notes(&rig)[2], first);
    }

    #[test]
    fn a_device_that_stays_closed_is_reported_once() {
        let mut r = Refused::default();
        let path = Path::new("/dev/input/event7");
        // udev opens it to us a moment after it appears.
        for i in 0..39 {
            assert!(!r.worth_saying(path, 10.0 + f64::from(i) * 0.05));
        }
        assert!(r.worth_saying(path, 12.0));
        assert!(!r.worth_saying(path, 13.0));
        // The next remote's has the same name.
        r.keep(|p| p != path);
        assert!(!r.worth_saying(path, 20.0));
    }

    #[test]
    fn keys_held_in_an_app_are_let_go_of() {
        let mut rig = Rig::new("held");
        *rig.screen.borrow_mut() = screen(Front::App, Some("cattube"), false);
        rig.remote(1, "a");
        rig.until("connected", |r| !r.s.remotes.is_empty());
        let key = |down| Out::Key {
            code: KEY_ENTER,
            down,
        };
        rig.button(1, Button::A, true);
        rig.until("OK down", |r| r.did(&key(true)));
        // The hand is for apps as well.
        rig.until("camera", |r| r.open(0, Node::Ir));
        // The app is left: before anything reaches the next one.
        *rig.screen.borrow_mut() = screen(Front::Android, None, false);
        rig.until("OK up", |r| r.did(&key(false)));
        rig.button(1, Button::A, false);
        rig.forget();
        rig.button(1, Button::A, true);
        rig.until("OK down again", |r| r.did(&key(true)));
        rig.unplug(1);
        rig.until("gone", |r| r.s.remotes.is_empty());
        assert!(rig.did(&key(false)));
    }

    #[test]
    fn whoever_acts_knows_what_is_in_front() {
        let mut rig = Rig::new("front");
        // The service started again while Android was there.
        *rig.screen.borrow_mut() = screen(Front::Android, None, false);
        rig.s.look(0.0);
        rig.log.borrow_mut().fronts.clear();
        rig.remote(1, "a");
        rig.until("connected", |r| !r.s.remotes.is_empty());
        let last = |r: &Rig| r.log.borrow().fronts.last().copied();
        assert_eq!(last(&rig).map(|f| f.0), Some(Front::Android));
        rig.button(1, Button::A, true);
        let up = |o: &(Id, Out)| matches!(o.1, Out::Key { down: false, .. });
        let down = Out::Key {
            code: KEY_ENTER,
            down: true,
        };
        rig.until("OK down", |r| r.did(&down));
        *rig.screen.borrow_mut() = screen(Front::App, Some("cattube"), false);
        rig.until("the app", |r| last(r).map(|f| f.0) == Some(Front::App));
        // What was held in Android was let go of there.
        let at = rig.log.borrow().outs.iter().position(up).unwrap();
        assert!(at < last(&rig).unwrap().1);
    }

    /// Somebody at the other end of the battery's file who takes a second,
    /// like the driver when the remote says nothing.
    fn nobody_answers(rig: &Rig) {
        nobody_answers_for(rig, 1);
    }

    fn nobody_answers_for(rig: &Rig, secs: u64) {
        let path = rig
            .dir
            .join("hid/a/power_supply/wiimote_battery_x/capacity");
        let _ = std::fs::remove_file(&path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        std::thread::spawn(move || {
            while let Ok(mut f) = OpenOptions::new().write(true).open(&path) {
                std::thread::sleep(Duration::from_secs(secs));
                let _ = f.write_all(b"80\n");
                drop(f);
                std::thread::sleep(Duration::from_millis(20));
            }
        });
    }

    #[test]
    fn a_remote_without_batteries_lets_go() {
        let mut rig = Rig::new("silent");
        *rig.screen.borrow_mut() = screen(Front::App, Some("cattube"), false);
        rig.write("hid/a/power_supply/wiimote_battery_x/capacity", "80\n");
        rig.remote(1, "a");
        rig.until("battery", |r| {
            r.s.remotes.first().is_some_and(|r| r.answers)
        });
        // One that holds nothing isn't asked all the time.
        let heard = rig.s.remotes[0].heard;
        rig.run(1.5);
        assert_eq!(rig.s.remotes[0].heard, heard);
        let down = |down| Out::Key {
            code: catostv_core::cursor::KEY_DOWN,
            down,
        };
        rig.button(1, Button::Down, true);
        rig.until("down", |r| r.did(&down(true)));
        rig.s.look_at = f64::INFINITY;
        let at = rig.s.deadline(rig.s.now()).unwrap();
        assert!(
            at <= rig.s.remotes[0].heard + SILENT,
            "it wakes up for that"
        );
        rig.s.look_at = 0.0;
        // It only speaks when something changes, and answers when asked.
        rig.run(2.0);
        assert!(!rig.did(&down(false)), "held for as long as you like");
        nobody_answers(&rig);
        // It says something else before it could have answered: it is there.
        rig.until("asked", |r| r.s.remotes[0].waits.is_some());
        rig.run(0.5);
        rig.button(1, Button::One, true);
        rig.until("no answer", |r| !r.s.remotes[0].asked);
        assert!(!rig.did(&down(false)));
        rig.until("let go", |r| r.did(&down(false)));
        assert_eq!(rig.s.remotes.len(), 1, "Bluetooth still believes in it");
        assert_eq!(rig.s.remotes[0].battery, Some(4), "the last it said");
        // It was only out of reach for a moment.
        rig.forget();
        rig.button(1, Button::Down, false);
        rig.button(1, Button::Down, true);
        rig.until("down again", |r| r.did(&down(true)));
    }

    /// It asks for the extension every few seconds and waits a second for
    /// each answer; nobody else gets a word in as long as that takes.
    #[test]
    fn a_driver_that_waits_itself_holds_nothing_up() {
        let mut rig = Rig::new("busy-driver");
        *rig.screen.borrow_mut() = screen(Front::App, Some("cattube"), false);
        rig.write("hid/a/power_supply/wiimote_battery_x/capacity", "80\n");
        rig.remote(1, "a");
        rig.until("battery", |r| {
            r.s.remotes.first().is_some_and(|r| r.answers)
        });
        nobody_answers_for(&rig, 6);
        let down = |down| Out::Key {
            code: catostv_core::cursor::KEY_DOWN,
            down,
        };
        rig.button(1, Button::Down, true);
        rig.until("down", |r| r.did(&down(true)));
        // The last it says comes when it has been asked already.
        rig.until("asked", |r| r.s.remotes[0].waits.is_some());
        rig.button(1, Button::One, true);
        let start = Instant::now();
        rig.run(0.1);
        // It wakes up for that and doesn't leave it to other things.
        rig.s.look_at += 10.0;
        rig.until("due", |r| {
            let at = r.s.remotes[0].heard + NO_ANSWER.as_secs_f64();
            r.s.deadline(r.s.now()) == Some(at)
        });
        rig.until("let go", |r| r.did(&down(false)));
        let took = start.elapsed().as_secs_f64();
        assert!((NO_ANSWER.as_secs_f64()..3.0).contains(&took), "{took}");
        assert!(rig.s.remotes[0].asked, "the driver isn't back yet");
        // That is said once, and then it can sleep again.
        rig.forget();
        rig.run(0.5);
        assert!(!rig.did(&down(false)));
        let now = rig.s.now();
        assert!(rig.s.deadline(now).is_none_or(|t| t > now));
        rig.button(1, Button::Down, false);
        rig.button(1, Button::Down, true);
        rig.until("down again", |r| r.did(&down(true)));
    }

    /// What the remote says while a slow screen keeps the service busy is
    /// still in the queue then.
    #[test]
    fn a_moment_without_us_is_no_silence() {
        // The driver is still waiting then, or has given up meanwhile.
        for secs in [4, 1] {
            let mut rig = Rig::new(&format!("slow-screen-{secs}"));
            *rig.screen.borrow_mut() = screen(Front::App, Some("cattube"), false);
            rig.write("hid/a/power_supply/wiimote_battery_x/capacity", "80\n");
            rig.remote(1, "a");
            rig.until("battery", |r| {
                r.s.remotes.first().is_some_and(|r| r.answers)
            });
            rig.node(11, "", "bb");
            rig.until("two", |r| r.s.remotes.len() == 2);
            nobody_answers_for(&rig, secs);
            let up = Out::Key {
                code: catostv_core::cursor::KEY_DOWN,
                down: false,
            };
            rig.button(1, Button::Down, true);
            rig.until("asked", |r| r.s.remotes[0].waits.is_some());
            let pipe = rig.pipes[&1].try_clone().unwrap();
            rig.log.borrow_mut().meanwhile = Some(Box::new(move || {
                std::thread::sleep(NO_ANSWER + Duration::from_millis(300));
                say(&pipe, &[(EV_KEY, Button::One.key().1, 1)]);
            }));
            // (A button on the other one is no sign of life from this one.)
            rig.button(11, Button::Right, true);
            let start = Instant::now();
            rig.until("busy", |r| r.log.borrow().meanwhile.is_none());
            assert!(start.elapsed() > NO_ANSWER);
            rig.run(0.3);
            assert!(!rig.did(&up), "it goes on talking ({secs} s)");
            rig.until("silent", |r| r.did(&up));
        }
    }

    #[test]
    fn waiting_for_other_things_is_no_silence() {
        let mut rig = Rig::new("queue");
        *rig.screen.borrow_mut() = screen(Front::App, Some("cattube"), false);
        rig.write("hid/a/power_supply/wiimote_battery_x/capacity", "80\n");
        rig.remote(1, "a");
        rig.until("battery", |r| {
            r.s.remotes.first().is_some_and(|r| r.answers)
        });
        let up = Out::Key {
            code: catostv_core::cursor::KEY_DOWN,
            down: false,
        };
        rig.button(1, Button::Down, true);
        // The lights of others run for longer than any answer takes.
        for _ in 0..4 {
            rig.s.jobs.send(Job::Lights(Vec::new(), 1)).unwrap();
        }
        rig.until("asked", |r| r.s.remotes[0].asked);
        let heard = rig.s.remotes[0].heard;
        rig.until("answered", |r| r.s.remotes[0].heard > heard);
        let now = rig.s.now();
        assert!(now - heard > SILENT + NO_ANSWER.as_secs_f64(), "it took");
        assert!(!rig.did(&up), "held for as long as you like");
    }

    #[test]
    fn a_silent_remote_doesnt_go_on_scrolling() {
        let mut rig = Rig::new("silent-stick");
        *rig.screen.borrow_mut() = screen(Front::App, Some("firefox"), false);
        rig.write("wiimote.conf", "version = 1\nprofile = pointer\n");
        rig.write("hid/a/power_supply/wiimote_battery_x/capacity", "80\n");
        rig.remote(1, "a");
        rig.until("battery", |r| {
            r.s.remotes.first().is_some_and(|r| r.answers)
        });
        rig.node(9, " Nunchuk", "a");
        rig.until("opened", |r| r.open(0, Node::Nunchuk));
        nobody_answers(&rig);
        // The last it says: the stick is pushed, a little.
        rig.send(9, &[(EV_ABS, 0x11, 35)]);
        let scrolls = |r: &Rig| {
            r.log
                .borrow()
                .outs
                .iter()
                .any(|(_, o)| matches!(o, Out::Wheel(_)))
        };
        rig.until("scrolls", |r| scrolls(r));
        let holds = |r: &Rig| r.s.seat.engine(1).is_some_and(|e| e.holds());
        assert!(holds(&rig));
        rig.until("let go", |r| !holds(r));
        rig.forget();
        rig.run(1.5);
        assert!(!scrolls(&rig));
        assert!(!rig.s.remotes[0].asked, "it is left in peace");
    }

    #[test]
    fn a_copy_that_never_answers_may_hold_its_buttons() {
        let mut rig = Rig::new("copy");
        *rig.screen.borrow_mut() = screen(Front::App, Some("cattube"), false);
        nobody_answers(&rig);
        rig.remote(1, "a");
        rig.until("connected", |r| !r.s.remotes.is_empty());
        rig.button(1, Button::A, true);
        rig.run(3.0);
        let up = Out::Key {
            code: KEY_ENTER,
            down: false,
        };
        assert!(!rig.did(&up));
        let r = &mut rig.s.remotes[0];
        assert!(!r.answers && r.battery.is_none(), "not empty: unknown");
        // It isn't asked for that again and again either.
        r.battery_tries = 0;
        r.battery_at = f64::MAX;
        rig.until("asked", |r| !r.s.remotes[0].asked);
        rig.run(0.5);
        assert!(!rig.s.remotes[0].asked);
    }

    #[test]
    fn a_press_goes_to_what_is_in_front_now() {
        let mut rig = Rig::new("front");
        *rig.screen.borrow_mut() = screen(Front::App, Some("cattube"), false);
        rig.remote(1, "a");
        rig.until("connected", |r| !r.s.remotes.is_empty());
        rig.run(0.05);
        // CatosTV came back, and nobody has said so yet.
        rig.s.look_at = f64::INFINITY;
        *rig.screen.borrow_mut() = Screen::default();
        rig.button(1, Button::B, true);
        rig.until("back in CatosTV", |r| {
            r.did(&Out::Shell(ShellCommand::NavBack))
        });
        let l = rig.log.borrow();
        assert!(!l.outs.iter().any(|(_, o)| matches!(o, Out::Key { .. })));
    }

    #[test]
    fn a_nunchuk_is_plugged_in_and_out() {
        let mut rig = Rig::new("nunchuk");
        rig.remote(1, "a");
        rig.until("connected", |r| !r.s.remotes.is_empty());
        rig.node(9, " Nunchuk", "a");
        rig.until("opened", |r| r.open(0, Node::Nunchuk));
        rig.until("in the status", |r| {
            r.status().remotes[0].extension == Extension::Nunchuk
        });
        rig.send(9, &[(EV_ABS, 0x10, 0), (EV_ABS, 0x11, 0)]);
        rig.send(9, &[(EV_ABS, 0x10, 100)]);
        rig.until("a step", |r| r.did(&Out::Shell(ShellCommand::NavRight)));
        rig.unplug(9);
        rig.until("closed", |r| !r.open(0, Node::Nunchuk));
        rig.forget();
        rig.run(0.6);
        assert!(!rig.did(&Out::Shell(ShellCommand::NavRight)), "still held");
        assert_eq!(rig.s.remotes.len(), 1, "the remote itself stays");
    }

    #[test]
    fn what_was_unplugged_leaves_no_name_behind() {
        let mut rig = Rig::new("unplugged");
        let told = |r: &mut Rig| r.status().remotes.first().map(|r| r.extension);
        // One look and what everybody hears of it. None by itself until the
        // next.
        let look = |r: &mut Rig| {
            (r.s.look_at, r.s.status_at, r.s.news) = (0.0, 0.0, false);
            r.s.turn(Some(0.0)).unwrap();
            r.s.look_at = f64::INFINITY;
            told(r).unwrap()
        };
        rig.until("a first status", |r| r.dir.join("status").exists());
        rig.remote(1, "a");
        rig.until("connected", |r| !r.s.remotes.is_empty());
        rig.write("hid/a/extension", "nunchuk\n");
        rig.node(9, " Nunchuk", "a");
        rig.until("in the status", |r| told(r) == Some(Extension::Nunchuk));
        assert_eq!(look(&mut rig), Extension::Nunchuk);
        // The driver calls it unknown, takes its device away, and only then
        // says that nothing is there.
        rig.write("hid/a/extension", "unknown\n");
        rig.unplug(9);
        rig.until("gone", |r| told(r) == Some(Extension::None));
        assert_eq!(look(&mut rig), Extension::None, "said in passing");
        rig.write("hid/a/extension", "none\n");
        assert_eq!(look(&mut rig), Extension::None);
        // Something it really doesn't know makes no device of its own.
        rig.write("hid/a/extension", "unknown\n");
        assert_eq!(look(&mut rig), Extension::None);
        assert_eq!(look(&mut rig), Extension::Other);
        rig.write("hid/a/extension", "none\n");
        assert_eq!(look(&mut rig), Extension::None);
    }

    #[test]
    fn settings_listen_for_as_long_as_they_say_so() {
        let mut rig = Rig::new("capture");
        rig.remote(1, "a");
        rig.until("connected", |r| !r.s.remotes.is_empty());
        rig.control(Control::Capture(Capture::Buttons));
        rig.until("listening", |r| {
            r.s.seat.current_capture() == Capture::Buttons
        });
        rig.button(1, Button::One, true);
        rig.until("the button itself", |r| {
            r.did(&Out::Shell(ShellCommand::WiiButton(Button::One, true)))
        });
        assert!(!rig.did(&Out::Shell(ShellCommand::NavMenu)));
        rig.until("in the status", |r| {
            r.status().remotes[0].buttons.contains(Button::One)
        });
        rig.button(1, Button::One, false);
        // The shell is gone.
        rig.until("over", |r| r.s.seat.current_capture() == Capture::Off);
        rig.button(1, Button::One, true);
        rig.until("options", |r| r.did(&Out::Shell(ShellCommand::NavMenu)));
        // Not while an app is in front.
        *rig.screen.borrow_mut() = screen(Front::App, None, false);
        rig.s.look_at = 0.0;
        rig.run(0.05);
        rig.control(Control::Capture(Capture::Buttons));
        rig.run(0.05);
        assert_eq!(rig.s.seat.current_capture(), Capture::Off);
    }

    #[test]
    fn settings_are_read_again_when_they_change() {
        let mut rig = Rig::new("config");
        rig.remote(1, "a");
        rig.until("connected", |r| !r.s.remotes.is_empty());
        rig.run(0.05);
        assert!(rig.log.borrow().pads.is_empty());
        let mut c = Config {
            profile: Builtin::Game.id().into(),
            ..Config::default()
        };
        c.pointer.display = "HDMI-A-2".into();
        c.save_to(&rig.dir.join("wiimote.conf")).unwrap();
        rig.control(Control::Reload);
        rig.until("a controller", |r| r.log.borrow().pads == [(1, true)]);
        // Up when it is held sideways.
        rig.button(1, Button::Right, true);
        rig.until("a step", |r| r.did(&Out::Shell(ShellCommand::NavUp)));
        assert_eq!(rig.log.borrow().displays.last().unwrap(), "HDMI-A-2");
        rig.until("in the status", |r| r.status().remotes[0].profile == "game");
        // Without being asked, too.
        c.profile = Builtin::HandsOff.id().into();
        std::thread::sleep(Duration::from_millis(20));
        c.save_to(&rig.dir.join("wiimote.conf")).unwrap();
        rig.until("no controller", |r| {
            r.log.borrow().pads == [(1, true), (1, false)]
        });
    }

    #[test]
    fn the_status_says_when_the_profile_was_switched() {
        let mut rig = Rig::new("switched");
        let mut c = Config::default();
        let p = c.get_mut("standard").unwrap();
        p.assign(Trigger::press(&[Button::One]), Action::NextProfile, true);
        c.save_to(&rig.dir.join("wiimote.conf")).unwrap();
        rig.control(Control::Reload);
        rig.remote(1, "a");
        rig.until("connected", |r| !r.s.remotes.is_empty());
        rig.run(0.6);
        let about = |r: &Rig| {
            let r = &r.status().remotes[0];
            (r.profile.clone(), r.switched, r.switched_anywhere)
        };
        assert_eq!(about(&rig), ("standard".into(), false, false));
        rig.button(1, Button::One, true);
        rig.button(1, Button::One, false);
        rig.until("switched", |r| about(r) == ("tv".into(), true, true));
        rig.control(Control::Unpick);
        rig.until("back", |r| about(r) == ("standard".into(), false, false));
    }

    #[test]
    fn an_unused_remote_is_switched_off_once() {
        let mut rig = Rig::new("off");
        rig.remote(1, "a");
        rig.until("connected", |r| !r.s.remotes.is_empty());
        rig.run(0.05);
        assert!(rig.log.borrow().off.is_empty());
        // Sixteen minutes later.
        rig.s.start -= Duration::from_secs(16 * 60);
        rig.until("switched off", |r| !r.log.borrow().off.is_empty());
        rig.run(0.1);
        assert_eq!(rig.log.borrow().off, ["00:1f:32:00:00:01"]);
        // It did not work: again after a while, unless it is used.
        rig.s.start -= Duration::from_secs(61);
        rig.until("told again", |r| r.log.borrow().off.len() == 2);
        rig.button(1, Button::B, true);
        rig.button(1, Button::B, false);
        rig.until("used", |r| r.did(&Out::Shell(ShellCommand::NavBack)));
        rig.s.start -= Duration::from_secs(61);
        rig.run(0.1);
        assert_eq!(rig.log.borrow().off.len(), 2);
        // One that can't be told keeps nobody awake.
        rig.s.remotes[0].about.address.clear();
        rig.s.start -= Duration::from_secs(3600);
        let turns = rig.turns();
        assert!(turns < 10, "{turns} turns in a second");
        assert_eq!(rig.log.borrow().off.len(), 2);
    }

    /// A remote that points, and its hand.
    fn with_a_hand(rig: &mut Rig) {
        if rig.s.remotes.is_empty() {
            rig.remote(1, "a");
            rig.until("connected", |r| !r.s.remotes.is_empty());
        }
        rig.until("camera", |r| r.open(0, Node::Ir));
        moves_the_hand(rig);
    }

    fn moves_the_hand(rig: &mut Rig) {
        for i in 0..40 {
            rig.dots(3, 400 + i, 384);
            rig.run(0.008);
        }
        let moves = |(_, o): &(Id, Out)| matches!(o, Out::Hand(Some(_)) | Out::Move { .. });
        rig.until("a hand", |r| r.log.borrow().outs.iter().any(moves));
        rig.run(0.01);
    }

    #[test]
    fn the_systems_pointer_is_out_of_sight_while_a_hand_moves_it() {
        use Look::{Unseen, Usual};
        let mut rig = Rig::new("dress");
        let dress = |r: &Rig| r.log.borrow().dress.clone();
        rig.run(0.05);
        assert_eq!(dress(&rig), [Usual], "whatever the last session left");
        // Whoever uses a mouse keeps the arrow until there is a hand.
        rig.remote(1, "a");
        rig.until("connected", |r| !r.s.remotes.is_empty());
        rig.run(0.05);
        assert_eq!(dress(&rig), [Usual]);
        with_a_hand(&mut rig);
        assert_eq!(dress(&rig), [Usual, Unseen]);
        // Gone for a moment: nothing changes.
        (1..4).for_each(|n| rig.unplug(n));
        rig.until("gone", |r| r.s.remotes.is_empty());
        rig.run(0.05);
        rig.node(1, "", "b");
        rig.until("back", |r| !r.s.remotes.is_empty());
        rig.s.start -= Duration::from_secs(11);
        rig.run(0.05);
        assert_eq!(dress(&rig), [Usual, Unseen]);
        // Gone for good, but Android is in front.
        *rig.screen.borrow_mut() = screen(Front::Android, None, false);
        rig.run(0.6);
        rig.unplug(1);
        rig.until("gone", |r| r.s.remotes.is_empty());
        rig.run(0.05);
        rig.s.start -= Duration::from_secs(11);
        rig.run(0.05);
        assert_eq!(dress(&rig), [Usual, Unseen]);
        let now = rig.s.now();
        assert!(
            rig.s.deadline(now).is_none_or(|t| t > now + 0.1),
            "it waits without spinning"
        );
        *rig.screen.borrow_mut() = Screen::default();
        rig.control(Control::Reload);
        rig.until("the arrow", |r| dress(r) == [Usual, Unseen, Usual]);
    }

    /// As the user wants it, at once; and where nobody draws the hands the
    /// pointer is one.
    #[test]
    fn the_settings_say_what_the_pointer_looks_like() {
        use HandLook::{Always, Never, WithRemote};
        use Look::{Hand, Unseen, Usual};
        for (look, enabled, drawn, alone, home, app) in [
            (WithRemote, true, true, Usual, Unseen, Unseen),
            (WithRemote, true, false, Usual, Hand, Hand),
            (Always, true, true, Hand, Unseen, Unseen),
            (Always, true, false, Hand, Hand, Hand),
            (Always, false, true, Usual, Usual, Usual),
            (Never, true, true, Usual, Unseen, Usual),
            (Never, true, false, Usual, Usual, Usual),
        ] {
            let tag = format!("look-{look:?}-{enabled}-{drawn}");
            let mut rig = Rig::new(&tag);
            rig.log.borrow_mut().no_hands = !drawn;
            let mut c = Config::default();
            (c.pointer.look, c.pointer.enabled) = (look, enabled);
            c.save_to(&rig.dir.join("wiimote.conf")).unwrap();
            rig.control(Control::Reload);
            rig.run(0.05);
            let last = |r: &Rig| *r.log.borrow().dress.last().unwrap();
            assert_eq!(last(&rig), alone, "{tag}");
            if enabled {
                with_a_hand(&mut rig);
            } else {
                rig.remote(1, "a");
                rig.until("connected", |r| !r.s.remotes.is_empty());
                rig.run(0.05);
            }
            assert_eq!(last(&rig), home, "{tag}");
            *rig.screen.borrow_mut() = screen(Front::App, Some("firefox"), true);
            rig.button(1, Button::Plus, true);
            rig.until("looked", |r| last(r) == app);
            rig.run(0.05);
            assert_eq!(last(&rig), app, "{tag}");
        }
    }

    #[test]
    fn whoever_takes_a_mouse_gets_the_arrow() {
        let mut rig = Rig::new("mouse");
        let last = |r: &Rig| r.log.borrow().dress.last().copied();
        rig.mouse(7);
        with_a_hand(&mut rig);
        assert_eq!(last(&rig), Some(Look::Unseen));
        // One that is plugged in meanwhile counts as well.
        rig.mouse(8);
        rig.run(0.05);
        for n in [7, 8] {
            say(&rig.pipes[&n], &[(2, 0, 30), (2, 1, -4)]);
            rig.until("the arrow", |r| last(r) == Some(Look::Usual));
            // The hand comes back when the mouse is left alone.
            moves_the_hand(&mut rig);
            assert_eq!(last(&rig), Some(Look::Usual));
            rig.s.start -= Duration::from_secs(3);
            moves_the_hand(&mut rig);
            assert_eq!(last(&rig), Some(Look::Unseen));
        }
        // The remote is gone: with a mouse in hand nobody waits for it.
        (1..4).for_each(|n| rig.unplug(n));
        rig.until("gone", |r| r.s.remotes.is_empty());
        rig.run(0.05);
        assert_eq!(last(&rig), Some(Look::Unseen));
        say(&rig.pipes[&8], &[(2, 0, 30)]);
        rig.until("the arrow", |r| last(r) == Some(Look::Usual));
        assert_eq!(rig.s.mice.fds().count(), 0, "nobody listens any more");
    }

    #[test]
    fn a_remote_that_is_gone_leaves_no_pointer_over_a_film() {
        // Long after that, and also when apps never show the hand.
        for (tag, look) in [
            ("left", HandLook::WithRemote),
            ("left-never", HandLook::Never),
        ] {
            let mut rig = Rig::new(tag);
            let mut c = Config::default();
            c.pointer.look = look;
            c.save_to(&rig.dir.join("wiimote.conf")).unwrap();
            rig.control(Control::Reload);
            rig.s.watch = Watch::new(&[
                (&rig.dir.join("dev"), Changed::Devices),
                (&rig.dir, Changed::Screen),
            ])
            .ok();
            let show = |rig: &mut Rig, s: Screen| {
                *rig.screen.borrow_mut() = s;
                rig.write("catostv-front", "");
                rig.run(0.05);
            };
            rig.remote(1, "a");
            rig.until("connected", |r| !r.s.remotes.is_empty());
            rig.until("camera", |r| r.open(0, Node::Ir));
            for i in 0..40 {
                rig.dots(3, 400 + i, 384);
                rig.run(0.008);
            }
            let points = |r: &Rig| {
                let l = r.log.borrow();
                l.outs.iter().any(|(_, o)| matches!(o, Out::Move { .. }))
            };
            rig.until("a hand", |r| points(r));
            (1..4).for_each(|n| rig.unplug(n));
            rig.until("gone", |r| r.s.remotes.is_empty());
            rig.run(0.05);
            rig.s.start -= Duration::from_secs(11);
            rig.run(0.05);
            assert_eq!(rig.log.borrow().dress.last(), Some(&Look::Usual));
            assert!(!rig.did(&Out::Park), "CatosTV hides it");
            show(&mut rig, screen(Front::App, Some("cattube"), false));
            assert!(rig.did(&Out::Park), "{tag}");
            // Once is enough: a mouse may move it from now on.
            rig.forget();
            show(&mut rig, Screen::default());
            show(&mut rig, screen(Front::App, Some("cattube"), false));
            assert!(!rig.did(&Out::Park), "{tag}");
        }
    }

    #[test]
    fn a_mouse_keeps_the_pointer_that_a_remote_left() {
        for mouse in [false, true] {
            let mut rig = Rig::new(if mouse { "mouse-has" } else { "mouse-not" });
            rig.s.watch = Watch::new(&[
                (&rig.dir.join("dev"), Changed::Devices),
                (&rig.dir, Changed::Screen),
            ])
            .ok();
            rig.remote(1, "a");
            rig.until("connected", |r| !r.s.remotes.is_empty());
            rig.until("camera", |r| r.open(0, Node::Ir));
            for i in 0..40 {
                rig.dots(3, 400 + i, 384);
                rig.run(0.008);
            }
            (1..4).for_each(|n| rig.unplug(n));
            rig.until("gone", |r| r.s.remotes.is_empty());
            assert!(rig.s.seat.left_pointer());
            if mouse {
                rig.control(Control::Mouse);
                rig.until("told", |r| !r.s.seat.left_pointer());
            }
            rig.forget();
            *rig.screen.borrow_mut() = screen(Front::App, Some("cattube"), false);
            rig.write("catostv-front", "");
            rig.run(0.1);
            assert_eq!(rig.did(&Out::Park), !mouse);
        }
    }

    #[test]
    fn there_are_four_remotes_at_most() {
        let mut rig = Rig::new("five");
        for i in 0..5 {
            rig.node(10 + i, "", &"r".repeat(i as usize + 1));
        }
        rig.until("four", |r| r.s.remotes.len() == 4);
        rig.run(0.05);
        assert_eq!(rig.s.remotes.len(), 4);
        rig.button(13, Button::Up, true);
        rig.until("the fourth works", |r| {
            let l = r.log.borrow();
            l.outs.contains(&(4, Out::Shell(ShellCommand::NavUp)))
        });
        // One leaves: the fifth is still ignored until it connects anew.
        rig.unplug(10);
        rig.until("three", |r| r.s.remotes.len() == 3);
        rig.unplug(14);
        rig.run(0.05);
        rig.node(14, "", "rrrrr");
        rig.until("four again", |r| r.s.remotes.len() == 4);
        assert_eq!(rig.s.remotes[3].id, 1);
    }

    #[test]
    fn an_idle_service_sleeps() {
        let mut rig = Rig::new("idle");
        rig.until("a first status", |r| r.dir.join("status").exists());
        rig.run(0.3);
        assert_eq!(rig.s.deadline(rig.s.now()), None, "nothing to wake up for");
        rig.remote(1, "a");
        rig.until("connected", |r| !r.s.remotes.is_empty());
        rig.until("camera", |r| r.open(0, Node::Ir));
        rig.run(0.6);
        // The remote lies on the table: only the look at the screen.
        let turns = rig.turns();
        assert!(turns < 10, "{turns} turns in a second");
    }

    /// The buttons work already, and the system is still busy with the rest.
    #[test]
    fn a_camera_that_is_ready_a_moment_later_has_not_failed() {
        let mut rig = Rig::new("camera-later");
        rig.remote(1, "a");
        let dir = rig.dir.clone();
        for n in [2, 3] {
            let device = dir.join(format!("dev/event{n}"));
            std::fs::rename(&device, dir.join(format!("aside{n}"))).unwrap();
            std::os::unix::fs::symlink(dir.join(format!("later{n}")), device).unwrap();
        }
        rig.until("tried in vain", |r| {
            r.s.remotes
                .first()
                .is_some_and(|r| r.retry > 0.0 && r.camera_retry > 0.0)
        });
        assert_eq!(rig.s.remotes[0].camera, CameraState::Off);
        for n in [2, 3] {
            std::fs::rename(dir.join(format!("aside{n}")), dir.join(format!("later{n}"))).unwrap();
        }
        // It says so when it changes a device.
        let other = dir.join("dev/event1");
        let as_before = std::fs::metadata(&other).unwrap().permissions();
        std::fs::set_permissions(&other, as_before).unwrap();
        let start = Instant::now();
        rig.until("all of it", |r| {
            r.open(0, Node::Ir) && r.open(0, Node::Accel)
        });
        assert!(start.elapsed().as_secs_f64() < RETRY / 2.0);

        // One that nobody may use is worth a word after a while.
        let mut rig = Rig::new("no-access");
        rig.remote(1, "a");
        let device = rig.dir.join("dev/event3");
        std::fs::remove_file(&device).unwrap();
        std::os::unix::fs::symlink("nowhere", &device).unwrap();
        rig.until("tried in vain", |r| {
            r.s.remotes.first().is_some_and(|r| r.camera_retry > 0.0)
        });
        rig.s.refused.0.get_mut(&device).unwrap().0 -= PATIENCE;
        rig.until("failed", |r| r.s.remotes[0].camera == CameraState::Failed);
    }

    #[test]
    fn a_camera_that_does_not_start_keeps_nobody_awake() {
        let mut rig = Rig::new("no-camera");
        rig.node(1, "", "a");
        rig.node(2, " Accelerometer", "a");
        // It is there, but nothing can be read from it.
        rig.write("sys/event3/device/name", "Nintendo Wii Remote IR");
        std::os::unix::fs::symlink(
            rig.dir.join("hid/a"),
            rig.dir.join("sys/event3/device/device"),
        )
        .unwrap();
        let _nobody = std::os::unix::net::UnixListener::bind(rig.dir.join("dev/event3")).unwrap();
        rig.until("tried in vain", |r| {
            r.s.remotes
                .first()
                .is_some_and(|r| r.camera == CameraState::Failed)
        });
        let turns = rig.turns();
        assert!(
            turns < 10,
            "{turns} turns in a second, waiting to try again"
        );
        // It is time to try again, but the app in front has no hand.
        let mut c = Config::default();
        (c.apps).insert("dolphin".into(), Builtin::HandsOff.id().into());
        c.save_to(&rig.dir.join("wiimote.conf")).unwrap();
        rig.control(Control::Reload);
        *rig.screen.borrow_mut() = screen(Front::App, Some("dolphin"), false);
        rig.run(0.6);
        assert!(!rig.s.seat.engine(1).unwrap().camera_wanted(rig.s.now()));
        rig.s.remotes[0].camera_retry = 0.0;
        let turns = rig.turns();
        assert!(turns < 10, "{turns} turns in a second, not wanted");
        // It takes its time to start.
        rig.s.remotes[0].camera_starting = true;
        *rig.screen.borrow_mut() = Screen::default();
        let turns = rig.turns();
        assert!(turns < 10, "{turns} turns in a second, starting");
    }

    #[test]
    fn inotify_events_are_taken_apart() {
        let mut b = Vec::new();
        for (wd, name) in [(1, "event7"), (2, ""), (3, "catostv-front")] {
            let mut n = name.as_bytes().to_vec();
            if !n.is_empty() {
                n.resize((n.len() / 16 + 1) * 16, 0);
            }
            for w in [wd, 0x100, 0, n.len() as u32] {
                b.extend(w.to_ne_bytes());
            }
            b.extend(n);
        }
        assert_eq!(
            inotify_events(&b),
            [
                (1, "event7".into()),
                (2, String::new()),
                (3, "catostv-front".into())
            ]
        );
        assert!(inotify_events(&b[..10]).is_empty());
        // A name that is cut off.
        assert_eq!(inotify_events(&b[..20]), [(1, "even".into())]);
    }
}
