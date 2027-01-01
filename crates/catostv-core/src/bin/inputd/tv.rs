//! Where everything a Wii Remote does goes: the compositor's pointer, a
//! virtual keyboard, a game controller, and CatosTV itself; and what is on
//! the screen. The service (`wiimote.rs`) only knows the [`Sink`].

use super::{log, notify};
use catostv_core::ipc::{self, ShellCommand};
use catostv_core::process::SystemRunner;
use catostv_core::uinput::{self, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, Front, VirtualKeyboard};
use catostv_core::wiimote::engine::{MouseButton, Out, Screen};
use catostv_core::wiimote::pad::Pad;
use catostv_core::wiimote::seat::Id;
use catostv_core::wiimote::{
    status,
    theme::{self, Look},
};
use catostv_core::wlpointer::VirtualPointer;
use catostv_core::{android, apps, bluetooth, compositor, cursor, gamepad};
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fs::OpenOptions;
use std::io;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixDatagram;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

/// The compositor is asked again for a pointer after this long.
const POINTER_RETRY: Duration = Duration::from_secs(1);

/// Where everything a remote does goes.
pub trait Sink {
    /// The first remote connected, or the last one is gone.
    fn active(&mut self, on: bool);
    fn act(&mut self, id: Id, out: Out, display: &str);
    /// Remote `id` is a game controller, or not (any more).
    fn pad(&mut self, id: Id, wanted: bool);
    /// Width divided by height of a display.
    fn aspect(&mut self, display: &str) -> Option<f64>;
    /// Something to wait for, and what to do then.
    fn fd(&self) -> Option<RawFd>;
    fn ready(&mut self);
    /// The pointer can be moved; keys can be pressed.
    fn works(&self) -> (bool, bool);
    /// End the connection; the remote switches itself off then.
    fn switch_off(&mut self, address: &str);
    /// What the system's pointer looks like from now on.
    fn dress(&mut self, look: Look);
    /// A word on the screen, over whatever is there.
    fn note(&mut self, title: &str, text: &str);
}

/// Something that has to wait for the compositor.
enum Act {
    /// Bring CatosTV to the front, then tell it.
    Raise(ShellCommand),
    Launch(String),
    Note(String, String),
    SwitchOff(String),
    Dress(Look),
}

fn acts(rx: Receiver<Act>) {
    for act in rx {
        match act {
            Act::Raise(cmd) => {
                let _ = compositor::show_shell_workspace(&mut SystemRunner, true);
                let _ = ipc::send(cmd);
            }
            Act::Launch(app) => {
                if status::write(&status::launch_path(), &app).is_ok() {
                    let _ = ipc::send(ShellCommand::WiiLaunch);
                }
            }
            Act::Note(title, text) => notify(&title, &text),
            Act::SwitchOff(address) => {
                // BlueZ takes its time, and Home on another remote must not.
                let _ = std::thread::Builder::new().spawn(move || {
                    if bluetooth::disconnect(&mut SystemRunner, &address).is_err() {
                        log("could not switch the Wii Remote off");
                    }
                });
            }
            // (The installer's session has no hand.)
            Act::Dress(look) if look != Look::Usual && !theme::installed() => {}
            Act::Dress(look) => {
                if let Err(e) = theme::show(&mut SystemRunner, &theme::environments(), look) {
                    log(&format!("the pointer's look: {e}"));
                }
            }
        }
    }
}

/// The compositor, `/dev/uinput` and the shell.
pub struct Tv {
    keys: Option<VirtualKeyboard>,
    pointer: Option<VirtualPointer>,
    pointer_failed: Option<Instant>,
    pads: HashMap<Id, Pad>,
    shell: UnixDatagram,
    shell_path: PathBuf,
    acts: Sender<Act>,
    works: (bool, bool),
}

impl Tv {
    pub fn new() -> io::Result<Self> {
        let shell = UnixDatagram::unbound()?;
        // Never wait for the shell: the hand has to go on.
        shell.set_nonblocking(true)?;
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("wii-acts".into())
            .spawn(move || acts(rx))?;
        let mut tv = Self {
            keys: None,
            pointer: None,
            pointer_failed: None,
            pads: HashMap::new(),
            shell,
            shell_path: ipc::socket_path(),
            acts: tx,
            works: (
                false,
                OpenOptions::new().write(true).open("/dev/uinput").is_ok(),
            ),
        };
        // Can it be done here at all? Settings says so before the first
        // remote connects.
        tv.pointer();
        tv.pointer = None;
        Ok(tv)
    }

    fn pointer(&mut self) -> Option<&mut VirtualPointer> {
        if self.pointer.is_none()
            && self
                .pointer_failed
                .is_none_or(|t| t.elapsed() > POINTER_RETRY)
        {
            match VirtualPointer::connect() {
                Ok(p) => {
                    self.pointer = Some(p);
                    self.pointer_failed = None;
                    self.works.0 = true;
                }
                Err(e) => {
                    if self.pointer_failed.is_none() {
                        log(&format!("Wii Remote pointer: {e}"));
                    }
                    self.pointer_failed = Some(Instant::now());
                    self.works.0 = false;
                }
            }
        }
        self.pointer.as_mut()
    }

    /// Do something with the pointer; a connection that broke is made anew.
    fn point(&mut self, f: impl FnOnce(&mut VirtualPointer) -> catostv_core::Result<()>) {
        if let Some(p) = self.pointer()
            && let Err(e) = f(p)
        {
            log(&format!("Wii Remote pointer: {e}"));
            self.pointer = None;
            self.pointer_failed = Some(Instant::now());
        }
    }

    fn tell(&mut self, cmd: ShellCommand) {
        let _ = self
            .shell
            .send_to(cmd.encode().as_bytes(), &self.shell_path);
    }
}

impl Sink for Tv {
    fn active(&mut self, on: bool) {
        if !on {
            self.keys = None;
            self.pointer = None;
            self.pads.clear();
            return;
        }
        if self.keys.is_none() {
            match VirtualKeyboard::create_full(cursor::WII_KEYS_NAME) {
                Ok(k) => self.keys = Some(k),
                Err(e) => log(&format!("Wii Remote keys for apps: {e}")),
            }
            self.works.1 = self.keys.is_some();
        }
        self.pointer();
    }

    fn act(&mut self, id: Id, out: Out, display: &str) {
        match out {
            Out::Shell(cmd) => self.tell(cmd),
            Out::Hand(look) => self.tell(ShellCommand::WiiHand(look.map(|l| (id, l)))),
            Out::Raise(cmd) => _ = self.acts.send(Act::Raise(cmd)),
            Out::Home => _ = self.acts.send(Act::Raise(ShellCommand::Home)),
            Out::Launch(app) => _ = self.acts.send(Act::Launch(app)),
            Out::Profile(name) => self.note("Wii Remote", &name),
            Out::MouseMode(on) => cursor::set_on(on),
            Out::MouseEnds => cursor::end(),
            Out::Key { code, down } => {
                if let Some(k) = &mut self.keys
                    && k.key(code, down).is_err()
                {
                    self.keys = None;
                    self.works.1 = false;
                }
            }
            Out::Mouse { button, down } => {
                let code = match button {
                    MouseButton::Left => BTN_LEFT,
                    MouseButton::Right => BTN_RIGHT,
                    MouseButton::Middle => BTN_MIDDLE,
                };
                self.point(|p| p.button(code, down));
            }
            Out::Move { x, y } => self.point(|p| p.move_to(display, x, y)),
            // The corner, like mouse mode's.
            Out::Park => self.point(|p| p.move_to(display, 1.0, 1.0)),
            Out::Wheel(n) => self.point(|p| p.wheel(n)),
            Out::Drag { dx, dy } => self.point(|p| p.drag(display, dx, dy)),
            Out::DragEnd => self.point(VirtualPointer::drag_end),
            Out::Pad { button, down } => {
                if let Some(p) = self.pads.get_mut(&id) {
                    let _ = p.button(button, down);
                }
            }
            Out::PadAxis { axis, value } => {
                if let Some(p) = self.pads.get_mut(&id) {
                    let _ = p.axis(axis, value);
                }
            }
            // The service's own.
            Out::Rumble(_) => {}
        }
    }

    fn pad(&mut self, id: Id, wanted: bool) {
        if !wanted {
            self.pads.remove(&id);
        } else if let Entry::Vacant(place) = self.pads.entry(id) {
            match Pad::create() {
                Ok(p) => _ = place.insert(p),
                Err(e) => log(&format!("Wii Remote as a game controller: {e}")),
            }
        }
    }

    fn aspect(&mut self, display: &str) -> Option<f64> {
        self.pointer()?.layout().aspect(display)
    }

    fn fd(&self) -> Option<RawFd> {
        self.pointer.as_ref().map(|p| p.as_fd().as_raw_fd())
    }

    fn ready(&mut self) {
        self.point(VirtualPointer::follow);
    }

    fn works(&self) -> (bool, bool) {
        self.works
    }

    fn switch_off(&mut self, address: &str) {
        let _ = self.acts.send(Act::SwitchOff(address.into()));
    }

    fn dress(&mut self, look: Look) {
        let _ = self.acts.send(Act::Dress(look));
    }

    fn note(&mut self, title: &str, text: &str) {
        let _ = self.acts.send(Act::Note(title.into(), text.into()));
    }
}

/// What is on the screen now (the shape of the display is the sink's).
pub fn look() -> Screen {
    let front = uinput::front();
    let app = match front {
        Front::Shell => None,
        Front::App => uinput::front_app(),
        // One Android app can open another.
        Front::Android => android::read_top()
            .filter(|p| !android::is_android_home(p) && p != "com.google.android.gms")
            .map(|p| format!("android-{}", apps::slug(&p)))
            .or_else(uinput::front_app),
    };
    Screen {
        front,
        app,
        mouse: front == Front::App && cursor::is_on(),
        ours: front == Front::App && gamepad::keys_on(),
        ..Screen::default()
    }
}
