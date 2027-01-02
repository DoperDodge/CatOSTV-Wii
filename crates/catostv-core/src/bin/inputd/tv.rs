//! Where everything a Wii Remote does goes: the compositor's pointer, a
//! virtual touch screen, keyboard and game controller, the program that draws
//! the hands (`catostv-overlay`), the helper inside Android
//! (`catostv_core::android_hand`), and CatosTV itself; and what is on the
//! screen. The service (`wiimote.rs`) only knows the [`Sink`].

use super::{log, notify};
use catostv_core::android_hand::{self, Do, Helper, Reach, Spot};
use catostv_core::hands::{self, Hand, News};
use catostv_core::ipc::{self, ShellCommand};
use catostv_core::process::SystemRunner;
use catostv_core::touch::TouchScreen;
use catostv_core::uinput::{
    self, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, Front, KEY_ENTER, VirtualKeyboard,
};
use catostv_core::wiimote::engine::{MouseButton, Out, Play, Screen};
use catostv_core::wiimote::pad::Pad;
use catostv_core::wiimote::seat::Id;
use catostv_core::wiimote::{
    lend, status,
    theme::{self, Look},
};
use catostv_core::wlpointer::VirtualPointer;
use catostv_core::{android, app_keyboard, apps, bluetooth, compositor, cursor, gamepad, x11};
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::OpenOptions;
use std::io;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// The compositor is asked again for a pointer after this long.
const POINTER_RETRY: Duration = Duration::from_secs(1);
/// The program that draws the hands may start again: it is not gone before
/// this long.
const HANDS_GONE: Duration = Duration::from_secs(2);
/// Seconds between looks whether X11 programs run that show an arrow.
const ARROW_EVERY: Duration = Duration::from_secs(2);
/// A helper in Android that ended, or that can't be had, is asked for again
/// after this long. Without Android in front for a while there is none.
const HELPER_AGAIN: Duration = Duration::from_secs(5);
const HELPER_RESTS: Duration = Duration::from_secs(60);

/// On a busy TV labwc may not answer in time. What the pointer should look
/// like is then asked for again after this long, this often in all: a mouse
/// would have no arrow otherwise.
const LOOK_AGAIN: Duration = Duration::from_secs(5);
const LOOK_TRIES: u32 = 12;

/// Where everything a remote does goes.
pub trait Sink {
    /// The first remote connected, or the last one is gone.
    fn active(&mut self, on: bool);
    /// A button of a remote goes down.
    fn pressed(&mut self);
    fn act(&mut self, id: Id, out: Out, display: &str);
    /// Remote `id` is a game controller, or not (any more).
    fn pad(&mut self, id: Id, wanted: bool);
    /// Width divided by height of a display.
    fn aspect(&mut self, display: &str) -> Option<f64>;
    /// This is on the screen from now on.
    fn screen(&mut self, screen: &Screen);
    /// Things to wait for, and what to do then. Returns whether the displays
    /// may have changed.
    fn fds(&self) -> Vec<RawFd>;
    fn ready(&mut self, fd: RawFd) -> bool;
    /// The pointer can be moved; keys can be pressed.
    fn works(&self) -> (bool, bool);
    /// Somebody draws the hands.
    fn hands(&self) -> bool;
    /// Do what has to be done again and again while there is a hand, if it is
    /// time; how long until the next time.
    fn again(&mut self) -> Option<Duration>;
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
    /// X11 programs show their arrow, or not.
    Arrow(bool),
}

/// What is to be done next: whatever comes, or the look that labwc did not take
/// once more.
fn next(rx: &Receiver<Act>, left: Option<(Look, u32)>, wait: Duration) -> Option<Act> {
    let Some((look, _)) = left else {
        return rx.recv().ok();
    };
    match rx.recv_timeout(wait) {
        Err(RecvTimeoutError::Timeout) => Some(Act::Dress(look)),
        act => act.ok(),
    }
}

fn acts(rx: Receiver<Act>) {
    let mut hidden: Option<x11::Hidden> = None;
    // A look that labwc did not take, and how often it was asked.
    let mut left: Option<(Look, u32)> = None;
    while let Some(act) = next(&rx, left, LOOK_AGAIN) {
        match act {
            Act::Arrow(true) => hidden = None,
            Act::Arrow(false) if hidden.is_some() || !x11::is_running(Path::new("/proc")) => {}
            Act::Arrow(false) => hidden = x11::hide_pointer().ok(),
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
                let tried = left
                    .take()
                    .filter(|(l, _)| *l == look)
                    .map_or(0, |(_, n)| n);
                if let Err(e) = theme::show(&mut SystemRunner, &theme::environments(), look) {
                    if tried == 0 {
                        log(&format!("the pointer's look: {e}"));
                    }
                    left = (tried + 1 < LOOK_TRIES).then_some((look, tried + 1));
                }
            }
        }
    }
}

/// Who holds OK. It is one key, down as long as anybody holds it: the hands in
/// Android, or buttons (`None`, which the remotes have counted already).
#[derive(Debug, Default)]
struct Holders(HashSet<Option<Id>>);

impl Holders {
    /// Whether the key goes down or up with that.
    fn changes(&mut self, hand: Option<Id>, down: bool) -> bool {
        let before = self.0.is_empty();
        match down {
            true => _ = self.0.insert(hand),
            false => _ = self.0.remove(&hand),
        }
        before != self.0.is_empty()
    }
}

/// The compositor, `/dev/uinput`, the program that draws the hands, and the
/// shell.
pub struct Tv {
    keys: Option<VirtualKeyboard>,
    /// Kept until this ends: to an app it is a part of the TV.
    touch: Option<TouchScreen>,
    pointer: Option<VirtualPointer>,
    pointer_failed: Option<Instant>,
    pads: HashMap<Id, Pad>,
    /// To the shell and to who draws the hands.
    socket: UnixDatagram,
    shell_path: PathBuf,
    hands_path: PathBuf,
    /// The hands on the screen, and when they were told of last.
    hands: HashMap<Id, News>,
    told: Instant,
    /// Since when nobody listens to that.
    unheard: Option<Instant>,
    look: Look,
    /// When to see to the X11 programs' arrow again.
    arrow_at: Instant,
    /// The hands in Android, and who helps them there.
    reach: Reach,
    helper: Option<Helper>,
    /// When to ask for it (again), or to let it go.
    helper_at: Instant,
    android: bool,
    /// The on-screen keyboard over the app.
    keyboard: Option<app_keyboard::Spot>,
    /// What they are on.
    frames: HashMap<Id, Spot>,
    ok: Holders,
    display: String,
    start: Instant,
    acts: Sender<Act>,
    works: (bool, bool),
}

impl Tv {
    pub fn new() -> io::Result<Self> {
        let socket = UnixDatagram::unbound()?;
        // Never wait for them: the hand has to go on.
        socket.set_nonblocking(true)?;
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("wii-acts".into())
            .spawn(move || acts(rx))?;
        let now = Instant::now();
        let mut tv = Self {
            keys: None,
            touch: None,
            pointer: None,
            pointer_failed: None,
            pads: HashMap::new(),
            socket,
            shell_path: ipc::socket_path(),
            hands_path: hands::socket_path(),
            hands: HashMap::new(),
            told: now,
            unheard: now.checked_sub(HANDS_GONE),
            look: Look::Usual,
            arrow_at: now,
            reach: Reach::default(),
            helper: None,
            helper_at: now,
            android: false,
            keyboard: None,
            frames: HashMap::new(),
            ok: Holders::default(),
            display: String::new(),
            start: now,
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
            .socket
            .send_to(cmd.encode().as_bytes(), &self.shell_path);
    }

    /// Tell who draws the hands.
    fn draw(&mut self, news: &News) {
        let said = self
            .socket
            .send_to(news.encode().as_bytes(), &self.hands_path);
        match said {
            Ok(_) => self.unheard = None,
            // Busy: this is made up for by what comes next.
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(_) => _ = self.unheard.get_or_insert_with(Instant::now),
        }
    }

    /// X11 programs draw an arrow of their own where the hand is.
    fn arrow(&mut self) {
        self.arrow_at = Instant::now() + ARROW_EVERY;
        let shows = self.look != Look::Unseen || uinput::front() != Front::App;
        let _ = self.acts.send(Act::Arrow(shows));
    }

    fn key(&mut self, code: u16, down: bool) {
        if let Some(k) = &mut self.keys
            && k.key(code, down).is_err()
        {
            self.keys = None;
            self.works.1 = false;
        }
    }

    /// OK, pressed by a hand in Android or with a button.
    fn ok(&mut self, hand: Option<Id>, down: bool) {
        if self.ok.changes(hand, down) {
            self.key(KEY_ENTER, down);
        }
    }

    // ------------------------------------------------- inside Android

    /// Seconds, for who has no clock.
    fn secs(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    /// What became of the hands in Android.
    fn reach(&mut self, f: impl FnOnce(&mut Reach, f64) -> Vec<Do>) {
        let now = self.secs();
        let mut todo = VecDeque::from(f(&mut self.reach, now));
        while let Some(d) = todo.pop_front() {
            match d {
                Do::Say(line) => {
                    if let Some(h) = &mut self.helper
                        && let Err(e) = h.say(&line)
                    {
                        todo.extend(self.without_helper(&e));
                    }
                }
                Do::Finger(id, at) => {
                    let display = self.display.clone();
                    self.touch(id, at, &display);
                }
                Do::Ok(id, down) => self.ok(Some(id), down),
                Do::Frame(id, spot) => {
                    match spot {
                        Some(s) => _ = self.frames.insert(id, s),
                        None => _ = self.frames.remove(&id),
                    }
                    if let Some(News::Hand(h)) = self.hands.get_mut(&id) {
                        h.frame = spot;
                        let news = News::Hand(h.clone());
                        self.draw(&news);
                    }
                }
                // (An app behind another one has no keyboard.)
                Do::Box(text) if self.android || text.is_none() => self.draw(&News::Text(text)),
                Do::Box(_) => {}
            }
        }
    }

    /// The hands in Android need to know where the keyboard is, if it is on
    /// their display.
    fn place_keyboard(&mut self) {
        let here = |name: &str| {
            let p = self.pointer.as_ref();
            p.is_none_or(|p| p.layout().choose(name) == p.layout().choose(&self.display))
        };
        let keyboard = self.keyboard.as_ref().filter(|k| here(&k.0));
        let at = keyboard.map(|k| k.1);
        self.reach(|r, now| r.keyboard(at, now));
    }

    fn without_helper(&mut self, why: &io::Error) -> Vec<Do> {
        if why.kind() != io::ErrorKind::UnexpectedEof {
            log(&format!("the hands' helper in Android: {why}"));
        }
        self.helper = None;
        self.helper_at = Instant::now() + HELPER_AGAIN;
        self.reach.gone(self.secs())
    }

    /// There is a helper as long as Android is in front (and a little
    /// longer: starting it takes a moment). How long until the next look.
    fn see_to_helper(&mut self) -> Option<Duration> {
        let wanted = self.android && self.keys.is_some();
        if wanted == self.helper.is_some() {
            return None;
        }
        let wait = self.helper_at.saturating_duration_since(Instant::now());
        if !wait.is_zero() {
            return Some(wait);
        }
        if !wanted {
            self.helper = None;
            self.reach(Reach::gone);
            return None;
        }
        match Helper::connect(Path::new(android_hand::SOCKET)) {
            Ok(h) => self.helper = Some(h),
            Err(e) => {
                // (Not there on a system without Android.)
                if e.kind() != io::ErrorKind::NotFound {
                    log(&format!("the hands' helper in Android: {e}"));
                }
                self.helper_at = Instant::now() + HELPER_AGAIN;
                return Some(HELPER_AGAIN);
            }
        }
        None
    }

    /// The finger of a remote's hand.
    fn touch(&mut self, id: Id, at: Option<(f64, f64)>, display: &str) {
        let n = usize::from(id).saturating_sub(1);
        let place = at.map(|(x, y)| {
            let p = self.pointer.as_ref();
            p.and_then(|p| p.layout().place(display, x, y))
        });
        let Some(screen) = &mut self.touch else {
            return;
        };
        let done = match place {
            Some(Some(at)) => screen.touch(n, at),
            // No display to touch.
            Some(None) => Ok(()),
            None => screen.lift(n),
        };
        if let Err(e) = done {
            log(&format!("Wii Remote touch screen: {e}"));
            self.touch = None;
        }
    }
}

impl Sink for Tv {
    fn pressed(&mut self) {
        hands::pressed();
    }

    fn active(&mut self, on: bool) {
        if !on {
            self.keys = None;
            self.pointer = None;
            self.pads.clear();
            self.ok = Holders::default();
            self.helper_at = Instant::now() + HELPER_RESTS;
            return;
        }
        // First: making the keyboard takes as long as the compositor needs to
        // open both.
        if self.touch.is_none() {
            match TouchScreen::create(cursor::WII_TOUCH_NAME) {
                Ok(t) => self.touch = Some(t),
                Err(e) => log(&format!("Wii Remote touch screen: {e}")),
            }
        }
        if self.keys.is_none() {
            match VirtualKeyboard::create_full(cursor::WII_KEYS_NAME) {
                Ok(k) => self.keys = Some(k),
                Err(e) => log(&format!("Wii Remote keys for apps: {e}")),
            }
            self.works.1 = self.keys.is_some();
        }
        self.pointer();
        // Is anybody there? (Nobody's hand.)
        self.draw(&News::Gone(0));
    }

    fn act(&mut self, id: Id, out: Out, display: &str) {
        if self.display != display {
            self.display = display.into();
            self.place_keyboard();
        }
        match out {
            Out::Shell(cmd) => {
                self.tell(cmd);
                if matches!(cmd, ShellCommand::WiiHand(_)) {
                    self.arrow();
                }
            }
            Out::Hand(Some(h)) => {
                let news = News::Hand(Hand {
                    id,
                    display: display.into(),
                    x: h.x,
                    y: h.y,
                    roll: h.roll,
                    pressed: h.pressed,
                    holds: h.holds,
                    opens: h.opens,
                    frame: self.frames.get(&id).copied(),
                });
                self.draw(&news);
                if self.hands.is_empty() {
                    self.told = Instant::now();
                }
                self.hands.insert(id, news);
                if self.android {
                    self.reach(|r, now| r.hand(id, Some((h.x, h.y)), now));
                }
            }
            Out::Hand(None) => {
                self.hands.remove(&id);
                self.draw(&News::Gone(id));
                self.reach(|r, now| r.hand(id, None, now));
            }
            Out::Finger(at) if self.android => self.reach(|r, now| r.finger(id, at, now)),
            Out::Finger(at) => self.touch(id, at, display),
            Out::Lost if self.android => self.reach(|r, _| r.lost(id)),
            // (The compositor knows no finger that only goes away.)
            Out::Lost => self.touch(id, None, display),
            Out::Raise(cmd) => _ = self.acts.send(Act::Raise(cmd)),
            Out::Home => _ = self.acts.send(Act::Raise(ShellCommand::Home)),
            Out::Launch(app) => _ = self.acts.send(Act::Launch(app)),
            Out::Profile(name) => self.note("Wii Remote", &name),
            Out::MouseMode(on) => cursor::set_on(on),
            Out::Keyboard => self.draw(&News::Keyboard(None)),
            Out::MouseEnds => cursor::end(),
            Out::Key {
                code: KEY_ENTER,
                down,
            } => {
                self.ok(None, down);
                if self.android && !down {
                    self.reach(|r, _| r.ok());
                }
            }
            Out::Key { code, down } => self.key(code, down),
            Out::Mouse { button, down } => {
                if button == MouseButton::Left && down {
                    self.draw(&News::Click);
                }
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

    fn screen(&mut self, screen: &Screen) {
        if self.keyboard != screen.keyboard {
            self.keyboard.clone_from(&screen.keyboard);
            self.place_keyboard();
        }
        let android = screen.front == Front::Android;
        if android == self.android {
            return;
        }
        self.android = android;
        if android {
            self.helper_at = Instant::now();
            for news in self.hands.values().cloned().collect::<Vec<_>>() {
                if let News::Hand(h) = news {
                    self.reach(|r, now| r.hand(h.id, Some((h.x, h.y)), now));
                }
            }
        } else {
            self.helper_at = Instant::now() + HELPER_RESTS;
            self.reach(Reach::leave);
        }
    }

    fn fds(&self) -> Vec<RawFd> {
        let pointer = self.pointer.as_ref().map(|p| p.as_fd().as_raw_fd());
        let helper = self.helper.as_ref().map(Helper::fd);
        pointer.into_iter().chain(helper).collect()
    }

    fn ready(&mut self, fd: RawFd) -> bool {
        let Some(h) = self.helper.as_mut().filter(|h| h.fd() == fd) else {
            self.point(VirtualPointer::follow);
            return true;
        };
        match h.lines() {
            Ok(lines) => {
                for line in lines {
                    self.reach(|r, now| r.heard(&line, now));
                }
            }
            Err(e) => {
                let then = self.without_helper(&e);
                self.reach(|_, _| then);
            }
        }
        false
    }

    fn works(&self) -> (bool, bool) {
        self.works
    }

    fn hands(&self) -> bool {
        self.unheard.is_none_or(|t| t.elapsed() < HANDS_GONE)
    }

    fn again(&mut self) -> Option<Duration> {
        let helper = self.see_to_helper();
        self.reach(Reach::tick);
        let now = self.secs();
        let reach =
            (self.reach.next()).and_then(|t| Duration::try_from_secs_f64((t - now).max(0.0)).ok());
        let android = [helper, reach].into_iter().flatten().min();
        if self.hands.is_empty() {
            return android;
        }
        if self.told.elapsed() >= hands::AGAIN {
            self.told = Instant::now();
            for news in self.hands.values().cloned().collect::<Vec<_>>() {
                self.draw(&news);
            }
        }
        if Instant::now() >= self.arrow_at {
            self.arrow();
        }
        let again = hands::AGAIN.saturating_sub(self.told.elapsed());
        Some(android.map_or(again, |t| t.min(again)))
    }

    fn switch_off(&mut self, address: &str) {
        let _ = self.acts.send(Act::SwitchOff(address.into()));
    }

    fn dress(&mut self, look: Look) {
        self.look = look;
        let _ = self.acts.send(Act::Dress(look));
        self.arrow();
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
    let keyboard = app_keyboard::said();
    let runtime = catostv_core::env::runtime_dir();
    let game = match lend::game(&runtime, Path::new("/proc")) {
        Some(g) if (app.clone().or_else(uinput::app_under)).as_ref() == Some(&g.app) => {
            match g.wii {
                true => Play::Wii,
                false => Play::GameCube,
            }
        }
        _ => Play::No,
    };
    Screen {
        front,
        app,
        mouse: front == Front::App && keyboard.is_none() && cursor::is_on(),
        keyboard,
        ours: front == Front::App && gamepad::keys_on(),
        follows: front == Front::App
            && uinput::front_window().is_some_and(|w| gamepad::FOLLOWING.contains(&w.as_str())),
        game,
        ..Screen::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn somebody_elses_ok_does_not_end_a_long_press() {
        let mut ok = Holders::default();
        assert!(ok.changes(Some(1), true));
        for who in [None, Some(2)] {
            assert!(!ok.changes(who, true) && !ok.changes(who, false));
        }
        assert!(ok.changes(Some(1), false));
        // Whoever it was has let go already.
        assert!(!ok.changes(Some(1), false));
    }

    #[test]
    fn a_look_that_labwc_did_not_take_comes_up_again() {
        let (tx, rx) = mpsc::channel();
        let wait = Duration::from_millis(10);
        let left = Some((Look::Usual, 1));
        let usual = |act| matches!(act, Some(Act::Dress(Look::Usual)));
        assert!(usual(next(&rx, left, wait)));
        assert!(usual(next(&rx, left, wait)));
        // What comes meanwhile does not wait for it, and another look is the
        // one that counts.
        tx.send(Act::Arrow(true)).unwrap();
        tx.send(Act::Dress(Look::Unseen)).unwrap();
        assert!(matches!(next(&rx, left, wait), Some(Act::Arrow(true))));
        assert!(matches!(
            next(&rx, left, wait),
            Some(Act::Dress(Look::Unseen))
        ));
        // The service ends.
        drop(tx);
        assert!(next(&rx, left, wait).is_none());
        assert!(next(&rx, None, wait).is_none());
    }
}
