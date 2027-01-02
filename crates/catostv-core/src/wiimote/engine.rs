//! What one remote does, given what is on the screen.
//!
//! The hand is the same everywhere: it shows where the remote points, and A
//! presses there. Who feels it is not. CatosTV's own pages have the system's
//! pointer, which the hand moves and clicks with; everywhere else the hand is
//! a finger on a touch screen ([`Out::Finger`]), so that apps tap, drag,
//! scroll and press long by their own rules. Whoever uses the D-pad has no
//! hand until the remote is moved on purpose, and A is OK meanwhile.
//!
//! This is where that is decided. Input goes in with a time in seconds,
//! [`Out`]s come out; there are no devices and no clock here.
//!
//! Every press remembers what it did ([`Holding`]) and letting go undoes
//! exactly that, whatever has changed in between. When the app in front, the
//! profile or the remote itself goes away, everything held is let go of
//! first ([`Engine::release`]).

use super::action::{Action, PadButton};
use super::bindings::{Binding, Edge, Matcher, Trigger};
use super::button::{Axis, Button, ButtonSet, Stick, StickState, trigger_value};
use super::config::{Config, HandLook};
use super::device::{Extension, Node};
use super::pointer::{Pose, Source, Tracker};
use super::profile::{Builtin, Hand, Profile, StickUse};
use crate::app_keyboard;
use crate::cursor::{Dir, Motion};
use crate::gamepad::{REPEAT_DELAY, REPEAT_EVERY};
use crate::input::LONG_PRESS_SECS;
use crate::ipc::ShellCommand;
use crate::uinput::{self, Front};
use std::borrow::Cow;
use std::collections::BTreeMap;

/// The Home button held this long always goes Home, whatever the profile
/// says (seconds).
pub const WAY_HOME_SECS: f64 = 1.5;
/// The hand is taken off the screen when it rests this long.
const IDLE_SECS: f64 = 6.0;
/// It comes back when it moves this far: after resting, and after the D-pad
/// was used (screen widths).
const IDLE: f64 = 0.006;
const ASIDE: f64 = 0.06;
/// Whoever points holds the remote still now and then, and may lose sight of
/// the bar for a moment.
const STILL_SECS: f64 = 3.0;
const KEEP_SECS: f64 = 1.0;
/// After this long without use the camera is switched off (it costs the
/// batteries as much as everything else together).
pub const REST_SECS: f64 = 300.0;
/// A sensor bar that was out of view for this long may be switched off.
const BAR_SECS: f64 = 60.0;
/// A stick pushed this far is a direction, until it is back below the
/// second value.
const STICK_ON: f64 = 0.55;
const STICK_OFF: f64 = 0.4;
/// A stick all the way: wheel notches, and screen widths, per second.
const STICK_SCROLL: f64 = 14.0;
const STICK_POINTER: f64 = 0.55;
/// "Scroll by hand" takes hold of the page once the hand moved this far
/// (screen widths). Let go before that, and before a long press, it was Back.
const GRAB_MOVED: f64 = 0.012;
/// The same for what A presses. Nobody holds a remote quite still for a long
/// press, and a press that turns into a drag presses nothing.
const PRESS_MOVED: f64 = 0.022;
/// Wheel notches of a held scroll button, a second.
const WHEEL_EVERY: f64 = 0.08;

/// What a game in CatosTV's Dolphin wants of the remotes.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Play {
    #[default]
    No,
    /// The remotes themselves ([`super::lend`]).
    Wii,
    /// A controller.
    GameCube,
}

/// What is on the screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    pub front: Front,
    /// The app in front, by its id on Home.
    pub app: Option<String>,
    /// Mouse mode is on for it (`crate::cursor`). It has a break while the
    /// keyboard is open: the arrows move on that then.
    pub mouse: bool,
    /// The on-screen keyboard over the app, while it is open.
    pub keyboard: Option<app_keyboard::Spot>,
    /// It is one of CatosTV's own remote apps (`gamepad::REMOTE_APPS`).
    pub ours: bool,
    /// Its window is one of `gamepad::FOLLOWING`.
    pub follows: bool,
    /// A game in CatosTV's Dolphin, here or under Quick settings.
    pub game: Play,
    /// Width divided by height of the display the hand is on.
    pub aspect: f64,
}

impl Default for Screen {
    fn default() -> Self {
        Self {
            front: Front::Shell,
            app: None,
            mouse: false,
            keyboard: None,
            ours: false,
            follows: false,
            game: Play::No,
            aspect: 16.0 / 9.0,
        }
    }
}

/// Settings is listening instead of acting.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Capture {
    #[default]
    Off,
    /// Waiting for a button, or for a target to be aimed at: no hand.
    Buttons,
    /// The test page: buttons are shown, the hand moves.
    Test,
}

impl Capture {
    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Buttons => "buttons",
            Self::Test => "test",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Self::Off, Self::Buttons, Self::Test]
            .into_iter()
            .find(|c| c.name() == s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadAxis {
    LeftX,
    LeftY,
    RightX,
    RightY,
    LeftTrigger,
    RightTrigger,
}

/// The hand on the screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HandState {
    /// Where its finger points (0..=1 of the display).
    pub x: f64,
    pub y: f64,
    /// Turned clockwise, in whole degrees (-180..=180).
    pub roll: i16,
    pub pressed: bool,
    /// It has hold of something and moves it.
    pub holds: bool,
    /// It opens where there is nothing to press ([`crate::hands::Hand`]).
    pub opens: bool,
}

/// Something to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Out {
    /// For CatosTV, wherever it is.
    Shell(ShellCommand),
    /// For CatosTV, which has to come to the front first.
    Raise(ShellCommand),
    /// Go Home, from anywhere.
    Home,
    Key {
        code: u16,
        down: bool,
    },
    Mouse {
        button: MouseButton,
        down: bool,
    },
    /// Put the pointer here (0..=1 of the display).
    Move {
        x: f64,
        y: f64,
    },
    /// Out of the way: the hand is not used in this app, or points elsewhere.
    Park,
    /// The hand's finger touches the screen here, or moves there; `None` = it
    /// lifts.
    Finger(Option<(f64, f64)>),
    /// The finger is gone without having been lifted: the button is still
    /// down, but the app or the hand is not there any more. That is no press,
    /// for everybody who can tell the difference.
    Lost,
    /// Wheel notches, up is positive.
    Wheel(i32),
    /// Scroll with the hand: shares of the screen, right and down are
    /// positive (the page follows the hand).
    Drag {
        dx: f64,
        dy: f64,
    },
    /// The hand lets go of the page (which may roll on by itself).
    DragEnd,
    Pad {
        button: PadButton,
        down: bool,
    },
    PadAxis {
        axis: PadAxis,
        value: f64,
    },
    /// The hand, when it looks different or is somewhere else; `None` = gone.
    Hand(Option<HandState>),
    /// Mouse mode for the app in front.
    MouseMode(bool),
    /// Open the on-screen keyboard over the app, or close it.
    Keyboard,
    /// It is off, with Back.
    MouseEnds,
    /// Open an app on Home.
    Launch(String),
    /// Another profile is used now (its name).
    Profile(String),
    /// A short buzz (milliseconds).
    Rumble(u16),
}

impl Out {
    /// CatosTV notices it at once.
    fn is_heard(&self) -> bool {
        matches!(
            self,
            Self::Shell(_) | Self::Raise(_) | Self::Home | Self::Launch(_)
        )
    }
}

/// What a held action is doing, and so what ends it.
#[derive(Debug, Clone, PartialEq)]
enum Holding {
    Nothing,
    Key(u16),
    Mouse(MouseButton),
    Pad(PadButton),
    /// A command to CatosTV that repeats.
    Repeat(ShellCommand, f64),
    Wheel(i32, f64),
    /// OK in CatosTV: a press when let go, options when held. `by_hand`:
    /// where the hand was.
    Ok {
        since: f64,
        by_hand: Option<(f64, f64)>,
    },
    /// The hand's finger is on the screen, where it came down or (`moved`)
    /// where the hand is.
    Finger {
        from: (f64, f64),
        moved: bool,
    },
    Grab {
        since: f64,
        /// Where the page was taken along to; `moved`: at all.
        at: Option<(f64, f64)>,
        moved: bool,
        /// Android's pages are moved with the finger.
        finger: bool,
    },
    /// An arrow moves the pointer (mouse mode without a sensor bar).
    Steer(Dir),
}

#[derive(Debug, Clone, PartialEq)]
struct Held {
    action: Action,
    what: Holding,
}

/// The hand waits out of sight until it is moved on purpose.
#[derive(Debug, Clone, Copy)]
struct Waiting {
    /// Drifts after the hand, so that only a quick movement counts. `None`
    /// = wherever it is seen next.
    anchor: Option<(f64, f64)>,
    why: Why,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    /// It was not moved for a while.
    Rests,
    /// The D-pad was used last.
    Arrows,
}

impl Why {
    /// How far "on purpose" is.
    fn far(self) -> f64 {
        match self {
            Self::Rests => IDLE,
            Self::Arrows => ASIDE,
        }
    }
}

/// How far apart two places are, in screen widths.
fn across(a: (f64, f64), b: (f64, f64), aspect: f64) -> f64 {
    (a.0 - b.0).hypot((a.1 - b.1) / aspect.max(0.1))
}

/// What was done with a remote, in case another one's hand leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    /// It was moved on purpose, in view of the bar, or a button was pressed
    /// that needs no hand.
    Use,
    Press,
    /// A press of the D-pad that moved the selection.
    Arrows,
}

/// A profile picked with the remote.
struct Picked {
    id: String,
    /// What it was picked with goes on switching: most profiles have no
    /// button for that, and there would be no way on or back. (The buttons as
    /// they are on the remote, whichever way it is held.)
    with: Vec<Trigger>,
}

/// Picks end when one of these is changed: the profile for everything,
/// those for single apps, the buttons that switch.
fn switching(c: &Config) -> (&str, &BTreeMap<String, String>, Vec<Trigger>) {
    let with = c.profiles.iter().flat_map(Profile::switches).collect();
    (&c.profile, &c.apps, with)
}

/// One remote.
pub struct Engine {
    config: Config,
    screen: Screen,
    /// What the buttons do now ([`Self::current`]).
    profile: Profile,
    /// Profiles picked with the remote ("next profile"), by app.
    picked: BTreeMap<Option<String>, Picked>,
    capture: Capture,
    extension: Extension,

    matcher: Matcher,
    /// What is physically down.
    buttons: ButtonSet,
    home_since: Option<f64>,
    /// Nothing led Home in the profile it was pressed in.
    home_lost: bool,
    held: Vec<Held>,

    sticks: [(Stick, StickState); 3],
    /// Directions the sticks press now.
    stick_dirs: [Option<Action>; 2],
    /// Sticks must come back to the middle before they act (a new app).
    stick_armed: bool,
    triggers: [f64; 2],
    axes_sent: [f64; 6],
    scroll_rest: f64,

    tracker: Tracker,
    /// The bar was in view since the remote connected.
    bar_known: bool,
    /// When a sensor bar was in view last, and whether the remote counts as
    /// pointing at one (see `look_for_bar`).
    bar_at: f64,
    aims: bool,
    /// The system's pointer follows this hand (every remote has one).
    owner: bool,
    /// "Hand pointer on / off".
    hand_off: bool,
    steer: Motion,
    waiting: Option<Waiting>,
    request: Option<Request>,
    /// Where this remote put the pointer, unless it is out of sight.
    placed: Option<(f64, f64)>,
    look: Option<HandState>,
    pose: Option<Pose>,
    moved_at: f64,
    /// Last use of any kind.
    used_at: f64,
    last_tick: f64,
}

impl Engine {
    pub fn new(config: Config, screen: Screen, now: f64) -> Self {
        let tracker = Tracker::new(&config.pointer, screen.aspect);
        let profile = config.active().clone();
        let mut e = Self {
            matcher: Matcher::new(profile.bindings.clone()),
            profile,
            config,
            screen,
            picked: BTreeMap::new(),
            capture: Capture::Off,
            extension: Extension::None,
            buttons: ButtonSet::EMPTY,
            home_since: None,
            home_lost: false,
            held: Vec::new(),
            sticks: [Stick::Nunchuk, Stick::ClassicLeft, Stick::ClassicRight]
                .map(|s| (s, StickState::new(s))),
            stick_dirs: [None, None],
            stick_armed: true,
            triggers: [0.0; 2],
            axes_sent: [0.0; 6],
            scroll_rest: 0.0,
            tracker,
            bar_known: false,
            bar_at: f64::NEG_INFINITY,
            aims: false,
            owner: true,
            hand_off: false,
            steer: Motion::default(),
            waiting: None,
            request: None,
            placed: None,
            look: None,
            pose: None,
            moved_at: now,
            used_at: now,
            last_tick: now,
        };
        e.pick_profile();
        e
    }

    // ------------------------------------------------- circumstances

    pub fn configure(&mut self, config: &Config, now: f64) -> Vec<Out> {
        let mut out = Vec::new();
        let picked = !self.picked.is_empty();
        if switching(&self.config) != switching(config) {
            self.picked.clear();
        }
        let dropped = picked && self.picked.is_empty();
        self.config = config.clone();
        self.tracker
            .configure(&self.config.pointer, self.screen.aspect);
        // A slider in Settings is moved with this very remote: what is held
        // only ends when the buttons mean something else now.
        if dropped || *self.current() != self.profile {
            out = self.release(now);
            self.pick_profile();
        }
        if !self.hand_wanted() {
            self.hide(&mut out);
        }
        self.show(now, &mut out);
        out
    }

    /// Something else is on the screen.
    pub fn screen(&mut self, screen: &Screen, now: f64) -> Vec<Out> {
        if self.screen == *screen {
            return Vec::new();
        }
        self.look_for_bar(now);
        let mut out = Vec::new();
        if self.screen.aspect != screen.aspect {
            self.tracker.configure(&self.config.pointer, screen.aspect);
        }
        let same = Screen {
            aspect: screen.aspect,
            keyboard: screen.keyboard.clone(),
            ..self.screen.clone()
        } == *screen;
        if same {
            self.screen = screen.clone();
        } else {
            out = self.release(now);
            self.screen = screen.clone();
            self.pick_profile();
            self.tracker.put_away();
            if !self.hand_wanted() {
                self.hide(&mut out);
            }
        }
        self.show(now, &mut out);
        if self.pose.is_none() || self.screen.front == Front::Android {
            // CatosTV hides a pointer that nobody moves, an app doesn't, and
            // Android draws one of its own where it is.
            self.park(&mut out);
        }
        out
    }

    pub fn capture(&mut self, capture: Capture, now: f64) -> Vec<Out> {
        if self.capture == capture {
            return Vec::new();
        }
        let mut out = self.release(now);
        self.capture = capture;
        self.waiting = None;
        if capture != Capture::Off {
            self.tracker.wake();
        }
        self.used_at = now;
        if !self.hand_wanted() {
            self.hide(&mut out);
        }
        self.show(now, &mut out);
        out
    }

    pub fn extension(&mut self, extension: Extension, now: f64) -> Vec<Out> {
        if self.extension == extension {
            return Vec::new();
        }
        // Its buttons and sticks are gone with it, held or not.
        for b in Button::ALL {
            if b.key().0 != Node::Core {
                self.buttons.remove(b);
            }
        }
        if !self.buttons.contains(Button::Home) {
            self.home_since = None;
        }
        self.sticks = self.sticks.map(|(s, _)| (s, StickState::new(s)));
        self.triggers = [0.0; 2];
        let out = self.release(now);
        self.extension = extension;
        self.pick_profile();
        out
    }

    /// Back to the profiles the settings say, wherever another one was picked
    /// with the remote.
    pub fn unpick(&mut self, now: f64) -> Vec<Out> {
        if self.picked.is_empty() {
            return Vec::new();
        }
        self.picked.clear();
        let mut out = self.release(now);
        self.pick_profile();
        if !self.hand_wanted() {
            self.hide(&mut out);
        }
        self.show(now, &mut out);
        out
    }

    /// A part of the remote is gone (unplugged, or switched off).
    pub fn part_gone(&mut self, node: Node, now: f64) {
        match node {
            Node::Ir => {
                self.look_for_bar(now);
                self.tracker.camera_gone(now);
            }
            Node::MotionPlus => self.tracker.gyro_gone(),
            _ => {}
        }
    }

    /// The app whose profile is used: none on CatosTV's own screens.
    fn app(&self) -> Option<String> {
        match self.screen.front {
            Front::Shell => None,
            _ => self.screen.app.clone(),
        }
    }

    /// The profile for what is on the screen, as it is used: whatever it was
    /// picked with goes on to the next one.
    fn current(&self) -> Cow<'_, Profile> {
        if self.lends() {
            return Cow::Owned(Builtin::HandsOff.profile());
        }
        let app = self.app();
        let picked = self.picked.get(&app);
        let profile = match picked.and_then(|p| self.config.get(&p.id)) {
            Some(picked) => picked,
            None => self.config.for_app(app.as_deref()),
        };
        // It knows no Wii Remote: the remote is a controller there.
        let pad = self.screen.game == Play::GameCube && self.screen.front == Front::App;
        let pads = || self.config.get(Builtin::Game.id());
        let profile = match pad && profile.base != Builtin::Game {
            true => pads().unwrap_or(profile),
            false => profile,
        };
        let mut profile = if self.screen.front == Front::Shell && profile.base == Builtin::HandsOff
        {
            // CatosTV itself always needs a remote.
            Cow::Owned(Builtin::Standard.profile())
        } else {
            Cow::Borrowed(profile)
        };
        for t in picked.iter().flat_map(|p| &p.with) {
            let t = match profile.turned(self.extension) {
                true => t.map(Button::sideways),
                false => *t,
            };
            profile.to_mut().assign(t, Action::NextProfile, true);
        }
        profile
    }

    fn pick_profile(&mut self) {
        self.profile = self.current().into_owned();
        self.matcher = Matcher::new(self.profile.bindings.clone());
        if self.screen.front == Front::Shell && !self.has_switch() {
            self.hand_off = false;
        }
        // Whoever used the D-pad still does in the next app, unless that one
        // is made for a mouse.
        if self.needs_pointer() && self.hand_wanted() {
            self.waiting = None;
        }
    }

    // -------------------------------------------- what is needed

    /// A button that switches the hand off, and on again.
    fn has_switch(&self) -> bool {
        let switches = |b: &Binding| b.action == Action::Pointer;
        self.profile.bindings.iter().any(switches)
    }

    /// The hand may be on the screen.
    fn hand_wanted(&self) -> bool {
        match self.capture {
            Capture::Buttons => return false,
            Capture::Test => return true,
            Capture::Off => {}
        }
        self.config.pointer.enabled
            && !self.hands_off()
            && !(self.hand_off && self.has_switch())
            && self.profile.hand != Hand::Never
    }

    /// An app made for a mouse, or buttons that are one: without a pointer OK
    /// would press nothing.
    fn needs_pointer(&self) -> bool {
        match self.screen.front {
            Front::Shell => false,
            Front::App => self.screen.mouse || self.profile.hand == Hand::Always,
            Front::Android => self.profile.hand == Hand::Always,
        }
    }

    /// The system's pointer is where this hand is. Android has none: it would
    /// draw an arrow of its own there.
    fn leads(&self) -> bool {
        self.owner && self.screen.front != Front::Android
    }

    /// The camera and the accelerometer have to run. Not needing them, or
    /// not using the remote for a while, saves its batteries.
    pub fn camera_wanted(&self, now: f64) -> bool {
        self.capture != Capture::Off || now - self.used_at < REST_SECS && self.hand_wanted()
    }

    /// Nobody has used this remote for as long as the user wants it to stay
    /// on. (An app that reads it itself may be using it without us.)
    pub fn switch_off_at(&self) -> Option<f64> {
        let minutes = self.config.off_after;
        (minutes > 0 && !self.hands_off() && self.buttons.is_empty())
            .then(|| self.used_at + f64::from(minutes) * 60.0)
    }

    /// Somebody who was told of the hand started again and knows nothing.
    pub fn show_again(&mut self) -> Vec<Out> {
        self.look = None;
        let mut out = Vec::new();
        self.show_look(&mut out);
        out
    }

    /// The game in front has the remote, whatever its profile says.
    fn lends(&self) -> bool {
        self.screen.game == Play::Wii && self.screen.front != Front::Shell
    }

    /// The app reads the remote itself.
    pub fn hands_off(&self) -> bool {
        self.capture == Capture::Off && self.profile.base == Builtin::HandsOff
    }

    /// Games get a game controller: now, or in an app that is set up so (it
    /// has to be there when the game starts, many look only once).
    pub fn pad_wanted(&self) -> bool {
        self.profile.is_pad()
            || self
                .config
                .apps
                .values()
                .filter_map(|id| self.config.get(id))
                .any(Profile::is_pad)
    }

    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// It is one that was picked with the remote ("next profile").
    pub fn switched(&self) -> bool {
        (self.picked.get(&self.app())).is_some_and(|p| self.config.get(&p.id).is_some())
    }

    /// One was picked here or in some app.
    pub fn switched_anywhere(&self) -> bool {
        (self.picked.values()).any(|p| self.config.get(&p.id).is_some())
    }

    pub fn tracker(&self) -> &Tracker {
        &self.tracker
    }

    /// The hand, while it is on the screen.
    pub fn hand(&self) -> Option<Pose> {
        self.pose
    }

    pub fn buttons(&self) -> ButtonSet {
        self.buttons
    }

    pub fn stick(&self, stick: Stick) -> (f64, f64) {
        self.sticks
            .iter()
            .find(|(s, _)| *s == stick)
            .map_or((0.0, 0.0), |(_, st)| st.value(self.dead()))
    }

    fn dead(&self) -> f64 {
        0.05 + f64::from(self.config.pointer.dead_zone) / 100.0 * 0.35
    }

    // ------------------------------------------------------ buttons

    /// A button of any part of the remote (evdev key code).
    pub fn key(&mut self, node: Node, code: u16, down: bool, now: f64) -> Vec<Out> {
        match Button::from_key(node, code) {
            Some(b) => self.button(b, down, now),
            None => Vec::new(),
        }
    }

    pub fn button(&mut self, b: Button, down: bool, now: f64) -> Vec<Out> {
        let mut out = Vec::new();
        if down == self.buttons.contains(b) {
            return out;
        }
        // What was due before comes first. It may be the next profile, where
        // this button does something else.
        let due = self.matcher.tick(now);
        self.edges(due, now, &mut out);
        if down {
            self.buttons.insert(b);
        } else {
            self.buttons.remove(b);
        }
        if matches!(b, Button::Home | Button::ClassicHome) {
            self.home_since = down.then_some(now);
            self.home_lost = !self.profile.reaches_home();
        }
        let rested = now - self.used_at >= REST_SECS;
        self.used_at = now;
        self.moved_at = now;
        if down {
            self.request = Some(Request::Press);
        }
        if self.capture != Capture::Off {
            out.push(Out::Shell(ShellCommand::WiiButton(b, down)));
            self.show_look(&mut out);
            return out;
        }
        if self.hands_off() {
            return out;
        }
        let b = if self.profile.turned(self.extension) {
            b.sideways()
        } else {
            b
        };
        if down && self.profile.needs_no_hand(b) {
            self.request = Some(Request::Use);
        }
        // The camera was asleep, or somebody walked past the bar and the hand
        // was gone from an app that is made for one: this press brings it and
        // does nothing else, or it would press whatever happened to be there.
        // So it is on Home next to somebody else's hand, which has selected
        // what OK would open. Everywhere else A is OK while there is no hand:
        // a film stops with the first press.
        let others = self.screen.front == Front::Shell && !self.owner;
        let gone = (self.needs_pointer() || others) && self.pose.is_none() && self.tracker.shown();
        // Where it went to rest by itself. Everybody has seen it there.
        let rests = (self.waiting)
            .filter(|w| w.why == Why::Rests)
            .and_then(|w| w.anchor);
        let points = match self.profile.action_of(Trigger::press(&[b])) {
            Some(Action::Select | Action::Click) => true,
            Some(Action::Options | Action::RightClick | Action::MiddleClick) => gone,
            _ => false,
        };
        let brings = down
            && points
            && self.hand_wanted()
            && !self.by_d_pad()
            && (self.screen.front == Front::Shell || self.needs_pointer());
        let there = rests.is_some() || self.sees_bar();
        if brings && (rested && self.bar_known || gone && there) {
            self.waiting = None;
            self.tracker.wake();
            if rested {
                out.push(Out::Shell(ShellCommand::Wake));
                if self.screen.front != Front::Shell {
                    // Movement, for a display that was switched off.
                    out.push(Out::Park);
                }
            }
            self.show(now, &mut out);
            let at = self.pose.map(|p| (p.x, p.y));
            let still = at
                .zip(rests)
                .is_some_and(|(a, b)| self.across(a, b) <= IDLE);
            if rested || !still {
                out.push(Out::Rumble(40));
                return out;
            }
        }
        let edges = self.matcher.on_button(b, down, now);
        self.edges(edges, now, &mut out);
        if down && !self.profile.uses(b) {
            out.extend(self.is_there());
        }
        self.look_for_bar(now);
        out
    }

    /// Somebody has the remote in hand and does nothing that CatosTV would
    /// notice. The TV may be dark: say so.
    pub fn is_there(&self) -> Vec<Out> {
        let notices = self.screen.front == Front::Shell;
        Vec::from_iter(notices.then_some(Out::Shell(ShellCommand::Wake)))
    }

    /// The kernel dropped events: these are down now.
    pub fn resync(&mut self, down: ButtonSet, now: f64) -> Vec<Out> {
        let mut out = Vec::new();
        for b in Button::ALL {
            if down.contains(b) != self.buttons.contains(b) {
                out.extend(self.button(b, down.contains(b), now));
            }
        }
        out
    }

    fn edges(&mut self, edges: Vec<Edge>, now: f64, out: &mut Vec<Out>) {
        for edge in edges {
            match edge {
                Edge::Down(Action::NextProfile) => {
                    self.press(Action::NextProfile, now, out);
                    // The new profile doesn't know what else goes down with
                    // it, and would never let go of that.
                    return;
                }
                Edge::Down(a) => self.press(a, now, out),
                Edge::Up(a) => {
                    let dragged = self.drags();
                    self.let_go(&a, now, out);
                    if dragged && !self.drags() {
                        // The pointer comes along now, even to a hand that
                        // holds quite still.
                        self.show(now, out);
                    }
                }
            }
        }
    }

    fn press(&mut self, action: Action, now: f64, out: &mut Vec<Out>) {
        let before = out.len();
        let what = if self.screen.front == Front::Shell {
            self.press_in_shell(&action, now, out)
        } else {
            self.press_in_app(&action, now, out)
        };
        if what != Holding::Nothing {
            self.held.push(Held { action, what });
        } else if !out[before..].iter().any(Out::is_heard) {
            out.extend(self.is_there());
        }
        // The hand shows that it presses.
        self.show_look(out);
    }

    /// What is the same everywhere; `None` when it depends.
    fn press_anywhere(&mut self, a: &Action, now: f64, out: &mut Vec<Out>) -> Option<Holding> {
        let repeat = |cmd: ShellCommand, out: &mut Vec<Out>| {
            out.push(Out::Shell(cmd));
            Holding::Repeat(cmd, now + REPEAT_DELAY)
        };
        Some(match a {
            Action::Home => {
                out.push(Out::Home);
                Holding::Nothing
            }
            Action::Quick => {
                out.push(Out::Shell(ShellCommand::Quick));
                Holding::Nothing
            }
            Action::Power => {
                out.push(Out::Raise(ShellCommand::Power));
                Holding::Nothing
            }
            Action::VolumeUp => repeat(ShellCommand::VolumeUp, out),
            Action::VolumeDown => repeat(ShellCommand::VolumeDown, out),
            Action::Mute => {
                out.push(Out::Shell(ShellCommand::Mute));
                Holding::Nothing
            }
            Action::Launch(id) => {
                out.push(Out::Launch(id.clone()));
                Holding::Nothing
            }
            Action::Recenter => {
                self.recenter(now);
                Holding::Nothing
            }
            Action::NextProfile => {
                let app = self.app();
                let id = self.config.next_after(&self.profile.id).to_string();
                let mut with = self.picked.remove(&app).map_or_else(Vec::new, |p| p.with);
                let turned = self.profile.turned(self.extension);
                for t in self.profile.switches() {
                    let t = if turned { t.map(Button::upright) } else { t };
                    if !with.contains(&t) {
                        with.push(t);
                    }
                }
                // Once round: it is the one Settings shows, and its buttons
                // do what they do there.
                if self.config.for_app(app.as_deref()).id != id {
                    self.picked.insert(app, Picked { id, with });
                }
                out.extend(self.release(now));
                self.look_for_bar(now);
                self.pick_profile();
                out.push(Out::Profile(self.profile.name.clone()));
                if !self.hand_wanted() {
                    self.hide(out);
                }
                Holding::Nothing
            }
            // Without a sensor bar the arrows move the pointer, as far as
            // mouse mode is on.
            Action::Pointer if self.screen.front == Front::App && !self.points() => {
                out.push(Out::MouseMode(!self.screen.mouse));
                Holding::Nothing
            }
            // (CatosTV's own pages have theirs.)
            Action::Keyboard => {
                if self.screen.front != Front::Shell {
                    out.push(Out::Keyboard);
                }
                Holding::Nothing
            }
            Action::Pointer => {
                // Off, if it is there: nobody would notice otherwise.
                self.hand_off = self.pose.is_some();
                if self.hand_off {
                    self.hide(out);
                } else {
                    self.waiting = None;
                    self.tracker.wake();
                    self.show(now, out);
                }
                Holding::Nothing
            }
            Action::PlayPause
            | Action::Stop
            | Action::Rewind
            | Action::Forward
            | Action::Previous
            | Action::Next
            | Action::Key(_) => self.press_key(a.app_key(), out),
            _ => return None,
        })
    }

    fn press_key(&mut self, code: Option<u16>, out: &mut Vec<Out>) -> Holding {
        let Some(code) = code else {
            return Holding::Nothing;
        };
        let code = uinput::translate(code, self.screen.front);
        out.push(Out::Key { code, down: true });
        Holding::Key(code)
    }

    fn press_in_shell(&mut self, a: &Action, now: f64, out: &mut Vec<Out>) -> Holding {
        // A game controller navigates CatosTV like any other.
        let nav = match a {
            Action::Pad(b) => match b {
                PadButton::Up => Action::Up,
                PadButton::Down => Action::Down,
                PadButton::Left => Action::Left,
                PadButton::Right => Action::Right,
                PadButton::A => Action::Select,
                PadButton::B => Action::Back,
                PadButton::Y | PadButton::Menu => Action::Options,
                PadButton::X | PadButton::View => Action::Quick,
                PadButton::Guide => Action::Home,
                _ => return Holding::Nothing,
            },
            // The wheel moves the selection there.
            Action::ScrollUp => Action::Up,
            Action::ScrollDown => Action::Down,
            Action::Click => Action::Select,
            Action::RightClick => Action::Options,
            Action::Grab => Action::Back,
            other => other.clone(),
        };
        let direction = |cmd: ShellCommand, out: &mut Vec<Out>| {
            out.push(Out::Shell(cmd));
            Holding::Repeat(cmd, now + REPEAT_DELAY)
        };
        match nav {
            Action::Up | Action::Down | Action::Left | Action::Right => {
                // The D-pad has it now: the hand would take the selection
                // back with the next tremor.
                self.put_aside(Why::Arrows, out);
                self.request = Some(Request::Arrows);
                direction(
                    match nav {
                        Action::Up => ShellCommand::NavUp,
                        Action::Down => ShellCommand::NavDown,
                        Action::Left => ShellCommand::NavLeft,
                        _ => ShellCommand::NavRight,
                    },
                    out,
                )
            }
            Action::Select => self.ok(now),
            Action::Back => {
                out.push(Out::Shell(ShellCommand::NavBack));
                Holding::Nothing
            }
            Action::Options => {
                out.push(Out::Shell(ShellCommand::NavMenu));
                Holding::Nothing
            }
            other => self
                .press_anywhere(&other, now, out)
                .unwrap_or(Holding::Nothing),
        }
    }

    fn press_in_app(&mut self, a: &Action, now: f64, out: &mut Vec<Out>) -> Holding {
        if let Some(h) = self.press_anywhere(a, now, out) {
            return h;
        }
        let steering = self.steering();
        if let Some(d) = self.arrow(a).filter(|_| steering) {
            let (dx, dy) = self.steer.press(d, now);
            self.steer_by(dx, dy);
            return Holding::Steer(d);
        }
        let android = self.screen.front == Front::Android;
        match a {
            Action::Up | Action::Down | Action::Left | Action::Right => {
                // As in CatosTV: the D-pad has it now. (On a website it
                // scrolls, and OK would press nothing.)
                if !self.needs_pointer() {
                    self.put_aside(Why::Arrows, out);
                    self.request = Some(Request::Arrows);
                }
                self.press_key(a.app_key(), out)
            }
            Action::Select
            | Action::Options
            | Action::Click
            | Action::RightClick
            | Action::MiddleClick
                if steering && self.pose.is_none() =>
            {
                // There is no telling where a press would land.
                self.tracker.appear();
                self.show(now, out);
                Holding::Nothing
            }
            // It would press where the pointer rests, out of sight.
            Action::Click | Action::RightClick | Action::MiddleClick if self.pose.is_none() => {
                Holding::Nothing
            }
            Action::Select if self.pose.is_some() && self.screen.follows => self.ok(now),
            Action::Select if self.pose.is_some() => self.touch(now, out),
            Action::Click if android => self.touch(now, out),
            // Like every remote in mouse mode.
            Action::Back if steering && self.profile.hand == Hand::Auto => {
                out.push(Out::MouseEnds);
                Holding::Nothing
            }
            Action::Options | Action::RightClick if android => {
                self.press_key(Some(crate::cursor::KEY_MENU), out)
            }
            Action::MiddleClick if android => Holding::Nothing,
            // Options is the right button, as in mouse mode; without a
            // pointer the context menu key (CatosTV's own apps know F2).
            Action::Options if !self.screen.ours => match self.pose {
                Some(_) => self.click(MouseButton::Right, now, out),
                None => self.press_key(Some(crate::cursor::KEY_COMPOSE), out),
            },
            Action::Click => self.click(MouseButton::Left, now, out),
            Action::RightClick => self.click(MouseButton::Right, now, out),
            Action::MiddleClick => self.click(MouseButton::Middle, now, out),
            // A wheel turns what the pointer is on, and Android has none.
            Action::ScrollUp if android => self.press_key(Action::Up.app_key(), out),
            Action::ScrollDown if android => self.press_key(Action::Down.app_key(), out),
            Action::ScrollUp | Action::ScrollDown => {
                let n = if *a == Action::ScrollUp { 1 } else { -1 };
                out.push(Out::Wheel(n));
                Holding::Wheel(n, now + REPEAT_DELAY / 2.0)
            }
            Action::Grab => Holding::Grab {
                since: now,
                at: self.pose.map(|p| (p.x, p.y)),
                moved: false,
                finger: android,
            },
            Action::Pad(b) => {
                out.push(Out::Pad {
                    button: *b,
                    down: true,
                });
                Holding::Pad(*b)
            }
            other => self.press_key(other.app_key(), out),
        }
    }

    /// A press, a long one, or taking hold of the page: on pages whose
    /// selection follows the pointer that shows later.
    fn ok(&mut self, now: f64) -> Holding {
        self.tracker.grip(now);
        Holding::Ok {
            since: now,
            by_hand: self.pose.map(|p| (p.x, p.y)),
        }
    }

    /// The hand's finger comes down where it points.
    fn touch(&mut self, now: f64, out: &mut Vec<Out>) -> Holding {
        let Some(at) = self.pose.map(|p| (p.x, p.y)) else {
            return Holding::Nothing;
        };
        self.tracker.grip(now);
        out.push(Out::Finger(Some(at)));
        Holding::Finger {
            from: at,
            moved: false,
        }
    }

    /// A button of a real mouse, where the hand points.
    fn click(&mut self, button: MouseButton, now: f64, out: &mut Vec<Out>) -> Holding {
        self.tracker.grip(now);
        if let Some(p) = self.pose {
            self.bring_pointer((p.x, p.y), out);
        }
        out.push(Out::Mouse { button, down: true });
        Holding::Mouse(button)
    }

    /// The system's pointer may be at another hand. This one is here, or was.
    fn bring_pointer(&mut self, was: (f64, f64), out: &mut Vec<Out>) {
        if !self.owner {
            let (x, y) = self.pose.map_or(was, |p| (p.x, p.y));
            out.push(Out::Move { x, y });
        }
    }

    fn let_go(&mut self, a: &Action, now: f64, out: &mut Vec<Out>) {
        let Some(i) = self.held.iter().position(|h| h.action == *a) else {
            return;
        };
        let h = self.held.remove(i);
        match h.what {
            // Let go in time: a press after all.
            Holding::Ok {
                by_hand: Some(at), ..
            } => {
                self.bring_pointer(at, out);
                for down in [true, false] {
                    out.push(Out::Mouse {
                        button: MouseButton::Left,
                        down,
                    });
                }
            }
            Holding::Ok { by_hand: None, .. } => out.push(Out::Shell(ShellCommand::NavOk)),
            Holding::Grab {
                since,
                moved: false,
                ..
            } if now - since < LONG_PRESS_SECS => {
                if let Holding::Key(code) = self.press_key(Action::Back.app_key(), out) {
                    out.push(Out::Key { code, down: false });
                }
            }
            Holding::Finger { .. }
            | Holding::Grab {
                moved: true,
                finger: true,
                ..
            } => out.push(Out::Finger(None)),
            what => self.end(what, now, out),
        }
        self.show_look(out);
    }

    /// Undo what is held, without what letting go would do.
    fn end(&mut self, what: Holding, now: f64, out: &mut Vec<Out>) {
        match what {
            Holding::Key(code) => out.push(Out::Key { code, down: false }),
            Holding::Mouse(button) => out.push(Out::Mouse {
                button,
                down: false,
            }),
            Holding::Pad(button) => out.push(Out::Pad {
                button,
                down: false,
            }),
            Holding::Steer(d) => self.steer.release(d, now),
            Holding::Finger { .. } => out.push(Out::Lost),
            Holding::Grab {
                moved: true,
                finger,
                ..
            } => out.push(match finger {
                true => Out::Lost,
                false => Out::DragEnd,
            }),
            Holding::Nothing
            | Holding::Repeat(..)
            | Holding::Wheel(..)
            | Holding::Ok { .. }
            | Holding::Grab { .. } => {}
        }
    }

    /// Something acts for as long as it is held: a button, or a stick that is
    /// pushed.
    pub fn holds(&self) -> bool {
        !self.held.is_empty() || self.axes_sent.iter().any(|v| *v != 0.0) || self.stick_running()
    }

    /// Let go of everything: the app in front changes, the buttons mean
    /// something else from now on, or the remote is gone. Nothing acts.
    pub fn release(&mut self, now: f64) -> Vec<Out> {
        let mut out = Vec::new();
        self.matcher.release_all();
        for h in std::mem::take(&mut self.held) {
            self.end(h.what, now, &mut out);
        }
        self.stick_dirs = [None, None];
        self.stick_armed = self
            .stick_values()
            .iter()
            .all(|v| v.0.hypot(v.1) < STICK_OFF);
        self.scroll_rest = 0.0;
        self.steer = Motion::default();
        for (i, axis) in AXES.into_iter().enumerate() {
            if self.axes_sent[i] != 0.0 {
                self.axes_sent[i] = 0.0;
                out.push(Out::PadAxis { axis, value: 0.0 });
            }
        }
        out
    }

    /// It doesn't answer any more. Where its sticks are is not known then:
    /// they wait for what it says next.
    pub fn fell_silent(&mut self, now: f64) -> Vec<Out> {
        let out = self.release(now);
        self.stick_armed = false;
        out
    }

    /// The remote is gone, or the program ends.
    pub fn disconnect(&mut self, now: f64) -> Vec<Out> {
        let mut out = self.release(now);
        self.buttons = ButtonSet::EMPTY;
        self.home_since = None;
        self.hide(&mut out);
        out
    }

    // ------------------------------------------------ analog input

    /// A value of an extension's stick or shoulder button.
    pub fn axis(&mut self, node: Node, code: u16, value: i32, now: f64) -> Vec<Out> {
        let mut out = Vec::new();
        match Axis::from_code(node, code) {
            Some(Axis::X(s)) => self.set_stick(s, false, value),
            Some(Axis::Y(s)) => self.set_stick(s, true, value),
            Some(Axis::TriggerL) => self.triggers[0] = trigger_value(value),
            Some(Axis::TriggerR) => self.triggers[1] = trigger_value(value),
            None => return out,
        }
        self.sticks_moved(now, &mut out);
        out
    }

    fn set_stick(&mut self, stick: Stick, vertical: bool, value: i32) {
        if let Some((_, s)) = self.sticks.iter_mut().find(|(s, _)| *s == stick) {
            s.set(vertical, value);
        }
    }

    /// The stick for the profile's stick use, and the Classic Controller's
    /// other one.
    fn stick_values(&self) -> [(f64, f64); 2] {
        match self.extension {
            Extension::Classic => [
                self.stick(Stick::ClassicLeft),
                self.stick(Stick::ClassicRight),
            ],
            _ => [self.stick(Stick::Nunchuk), (0.0, 0.0)],
        }
    }

    fn stick_uses(&self) -> [StickUse; 2] {
        let main = match self.profile.stick {
            StickUse::Scroll if self.screen.front == Front::Android => StickUse::Navigate,
            other => other,
        };
        let other = match (self.extension, main) {
            (Extension::Classic, StickUse::Pad) => StickUse::Pad,
            (Extension::Classic, StickUse::Off) => StickUse::Off,
            (Extension::Classic, _) => StickUse::Scroll,
            _ => StickUse::Off,
        };
        [main, other]
    }

    fn sticks_moved(&mut self, now: f64, out: &mut Vec<Out>) {
        let values = self.stick_values();
        if values.iter().any(|v| v.0.hypot(v.1) > 0.3) {
            self.used_at = now;
        }
        if !self.stick_armed {
            self.stick_armed = values.iter().all(|v| v.0.hypot(v.1) < STICK_OFF);
            if !self.stick_armed {
                return;
            }
        }
        if self.capture != Capture::Off || self.hands_off() {
            return;
        }
        let in_shell = self.screen.front == Front::Shell;
        let mut axes = [0.0; 6];
        for (i, ((x, y), using)) in values.into_iter().zip(self.stick_uses()).enumerate() {
            // CatosTV has no sticks: they navigate there.
            let navigates = using == StickUse::Navigate
                || in_shell && matches!(using, StickUse::Pad | StickUse::Scroll);
            let dir = navigates.then(|| self.direction(i, x, y)).flatten();
            if dir != self.stick_dirs[i] {
                if let Some(old) = self.stick_dirs[i].take() {
                    self.let_go(&old, now, out);
                }
                if let Some(new) = dir.clone() {
                    self.press(new, now, out);
                }
                self.stick_dirs[i] = dir;
            }
            if using == StickUse::Pad && !in_shell {
                axes[2 * i] = x;
                axes[2 * i + 1] = y;
            }
        }
        if self.extension == Extension::Classic && self.profile.stick == StickUse::Pad && !in_shell
        {
            axes[4] = self.triggers[0];
            axes[5] = self.triggers[1];
        }
        for (i, axis) in AXES.into_iter().enumerate() {
            // A hundredth is finer than any of these sticks.
            let value = (axes[i] * 100.0).round() / 100.0;
            if value != self.axes_sent[i] {
                self.axes_sent[i] = value;
                out.push(Out::PadAxis { axis, value });
            }
        }
    }

    /// A stick as an arrow, with some slack so that it does not flicker.
    fn direction(&self, i: usize, x: f64, y: f64) -> Option<Action> {
        let held = self.stick_dirs[i].as_ref();
        let along = |a: &Action| match a {
            Action::Right => x,
            Action::Left => -x,
            Action::Down => y,
            _ => -y,
        };
        if let Some(a) = held
            && along(a) > STICK_OFF
            && along(a) >= 0.7 * x.abs().max(y.abs())
        {
            return held.cloned();
        }
        [Action::Left, Action::Right, Action::Up, Action::Down]
            .into_iter()
            .find(|a| along(a) > STICK_ON && along(a) >= x.abs().max(y.abs()))
    }

    // --------------------------------------------------- the hand

    /// Where the remote points now is the middle of the screen.
    pub fn recenter(&mut self, now: f64) {
        self.tracker.recenter();
        self.waiting = None;
        self.moved_at = now;
    }

    pub fn camera_axis(&mut self, code: u16, value: i32) {
        self.tracker.camera_axis(code, value);
    }

    /// The camera's report is complete.
    pub fn camera_frame(&mut self, now: f64) -> Vec<Out> {
        // (The last report may be old: a remote that lies still sends none.)
        self.look_for_bar(now);
        self.tracker.camera_frame(now);
        self.bar_known |= self.sees_bar();
        self.look_for_bar(now);
        self.tick(now)
    }

    /// Does it point at a sensor bar? A bar can go off, so having seen one
    /// is not enough: not after a while, nor when somebody goes on with the
    /// D-pad. In an app made for a mouse the answer stays until the bar is
    /// seen, or the arrows would change their meaning in the middle of it.
    fn look_for_bar(&mut self, now: f64) {
        if self.sees_bar() {
            self.bar_at = now;
            self.aims = true;
        } else if !self.needs_pointer() || !self.hand_wanted() {
            self.aims &= !self.by_d_pad() && now - self.bar_at < BAR_SECS;
        }
    }

    pub fn accel(&mut self, raw: [i32; 3], now: f64) -> Vec<Out> {
        self.tracker.accel(raw, now);
        if self.config.pointer.motion && !self.tracker.signal().1 {
            return self.tick(now);
        }
        Vec::new()
    }

    pub fn gyro(&mut self, raw: [i32; 3], now: f64) -> Vec<Out> {
        self.tracker.gyro(raw, now);
        if self.config.pointer.motion && !self.tracker.signal().1 {
            return self.tick(now);
        }
        Vec::new()
    }

    /// Something moves the hand but the arrows: a sensor bar, turning the
    /// remote, or a stick.
    pub fn points(&self) -> bool {
        let stick = matches!(self.extension, Extension::Nunchuk | Extension::Classic)
            && self.profile.stick == StickUse::Pointer;
        self.aims || self.config.pointer.motion || stick
    }

    /// In mouse mode, with a remote that doesn't point at a sensor bar, the
    /// arrows move the pointer, like those of every other remote. Android is
    /// made for arrows: there only if the profile has none anyway.
    fn steering(&self) -> bool {
        let arrows = self.profile.has(&Action::Up) && self.profile.has(&Action::Down);
        self.needs_pointer()
            && !(self.screen.front == Front::Android && arrows)
            && self.hand_wanted()
            && !self.points()
    }

    /// Where this moves the pointer then. With a D-pad that scrolls up and
    /// down ("Pointer and mouse") it would only get to the sides, so that
    /// counts too: B and the D-pad together still scroll.
    fn arrow(&self, a: &Action) -> Option<Dir> {
        Some(match a {
            Action::Up => Dir::Up,
            Action::Down => Dir::Down,
            Action::Left => Dir::Left,
            Action::Right => Dir::Right,
            Action::ScrollUp if !self.profile.has(&Action::Up) => Dir::Up,
            Action::ScrollDown if !self.profile.has(&Action::Down) => Dir::Down,
            _ => return None,
        })
    }

    /// Mouse mode's own steps are in pixels of a 1080p screen.
    fn steer_by(&mut self, dx: i32, dy: i32) {
        if self.waiting.is_some_and(|w| w.why == Why::Rests) {
            self.waiting = None;
        }
        self.tracker
            .nudge(f64::from(dx) / 1920.0, f64::from(dy) / 1080.0);
    }

    /// The D-pad was used last, not the hand.
    fn by_d_pad(&self) -> bool {
        self.waiting.is_some_and(|w| w.why == Why::Arrows)
    }

    /// Take the hand away until it is moved on purpose.
    fn put_aside(&mut self, why: Why, out: &mut Vec<Out>) {
        let anchor = self.tracker.shown().then(|| self.tracker.at());
        self.waiting = Some(Waiting { anchor, why });
        self.take_away(out);
        // (A pointer that rests stays: moving it away would bring a player's
        // buttons back over the film.)
        if why == Why::Arrows {
            self.park(out);
        }
    }

    fn pressing(&self) -> bool {
        if self.capture == Capture::Test {
            return self.buttons.contains(Button::A);
        }
        self.held.iter().any(|h| {
            matches!(
                h.what,
                Holding::Ok {
                    by_hand: Some(_),
                    ..
                } | Holding::Finger { .. }
                    | Holding::Mouse(_)
                    | Holding::Grab { .. }
            )
        })
    }

    /// It has hold of something and moves it.
    fn moves_something(&self) -> bool {
        if self.capture == Capture::Test {
            return self.buttons.contains(Button::B);
        }
        self.held.iter().any(|h| {
            matches!(
                h.what,
                Holding::Finger { moved: true, .. } | Holding::Grab { moved: true, .. }
            )
        })
    }

    /// Apps may show their own pointer instead (Settings). Android has none.
    fn drawn(&self) -> bool {
        self.screen.front != Front::App || self.config.pointer.look != HandLook::Never
    }

    /// Say how the hand looks, when that changed.
    fn show_look(&mut self, out: &mut Vec<Out>) {
        let opens = self.leads() && self.screen.front == Front::Shell;
        let look = self.pose.filter(|_| self.drawn()).map(|p| HandState {
            x: p.x,
            y: p.y,
            roll: p.roll.to_degrees().round() as i16,
            pressed: self.pressing(),
            holds: self.moves_something(),
            opens,
        });
        // A degree is not worth a message on its own.
        let same = match (look, self.look) {
            (Some(a), Some(b)) => {
                a == HandState { roll: a.roll, ..b } && (a.roll - b.roll).abs() < 2
            }
            (a, b) => a == b,
        };
        if !same {
            self.look = look;
            out.push(Out::Hand(look));
        }
    }

    /// Take the hand off the screen, and the pointer with it.
    fn hide(&mut self, out: &mut Vec<Out>) {
        self.take_away(out);
        self.park(out);
    }

    fn take_away(&mut self, out: &mut Vec<Out>) {
        self.pose = None;
        // What it drags stays where it is.
        for h in &mut self.held {
            match &mut h.what {
                Holding::Mouse(button) => {
                    out.push(Out::Mouse {
                        button: *button,
                        down: false,
                    });
                    h.what = Holding::Nothing;
                }
                Holding::Finger { .. }
                | Holding::Grab {
                    moved: true,
                    finger: true,
                    ..
                } => {
                    out.push(Out::Lost);
                    h.what = Holding::Nothing;
                }
                Holding::Grab { at, moved, .. } => {
                    *at = None;
                    if *moved {
                        out.push(Out::DragEnd);
                    }
                }
                _ => {}
            }
        }
        self.show_look(out);
    }

    /// An app shows the pointer where it is left, and what is under it looks
    /// as if it were chosen.
    fn park(&mut self, out: &mut Vec<Out>) {
        if self.screen.front != Front::Shell && self.placed.take().is_some() {
            out.push(Out::Park);
        }
    }

    fn across(&self, a: (f64, f64), b: (f64, f64)) -> f64 {
        across(a, b, self.screen.aspect)
    }

    /// Bring the hand up to date.
    fn show(&mut self, now: f64, out: &mut Vec<Out>) {
        let pose = self.tracker.tick(now).filter(|_| self.hand_wanted());
        let Some(p) = pose else {
            if self.pose.is_some() {
                self.hide(out);
            }
            if let Some(w) = self.waiting.as_mut().filter(|w| w.why == Why::Arrows) {
                w.anchor = None;
            }
            return;
        };
        if self.pose.is_none() && self.tracker.lies(now) {
            // Nobody has moved the remote. Whoever walks past the bar would
            // show the hand over and over again.
            return;
        }
        let at = (p.x, p.y);
        let aspect = self.screen.aspect;
        let across = |a, b| across(a, b, aspect);
        if let Some(w) = &mut self.waiting {
            let anchor = w.anchor.get_or_insert(at);
            if across(at, *anchor) <= w.why.far() {
                let k = 1.0 - (-(now - self.last_tick).clamp(0.0, 0.1) / 0.8).exp();
                anchor.0 += (at.0 - anchor.0) * k;
                anchor.1 += (at.1 - anchor.1) * k;
                return;
            }
            self.waiting = None;
        }
        let moved = self.pose.is_none_or(|q| (q.x, q.y) != at);
        if moved {
            // What it has hold of follows the hand.
            for h in &mut self.held {
                match &mut h.what {
                    Holding::Finger { from, moved } => {
                        if *moved || across(at, *from) > PRESS_MOVED {
                            *moved = true;
                            out.push(Out::Finger(Some(at)));
                        }
                    }
                    Holding::Grab {
                        at: from,
                        moved,
                        finger,
                        ..
                    } => {
                        let last = *from.get_or_insert(at);
                        if *moved || across(at, last) > GRAB_MOVED {
                            if *finger && !*moved {
                                out.push(Out::Finger(Some(last)));
                            }
                            *moved = true;
                            *from = Some(at);
                            out.push(match finger {
                                true => Out::Finger(Some(at)),
                                false => Out::Drag {
                                    dx: at.0 - last.0,
                                    dy: at.1 - last.1,
                                },
                            });
                        }
                    }
                    Holding::Ok {
                        since,
                        by_hand: Some(from),
                    } if across(at, *from) > PRESS_MOVED => {
                        // No press any more: the page scrolls.
                        out.push(Out::Drag {
                            dx: at.0 - from.0,
                            dy: at.1 - from.1,
                        });
                        h.what = Holding::Grab {
                            since: *since,
                            at: Some(at),
                            moved: true,
                            finger: false,
                        };
                    }
                    _ => {}
                }
            }
            self.moved_at = now;
            // A remote that lies still does not move the hand: this one is
            // in use.
            self.used_at = now;
            if !self.owner {
                self.request.get_or_insert(Request::Use);
            }
        }
        if self.leads() && !self.drags() && self.placed != Some(at) {
            self.placed = Some(at);
            out.push(Out::Move { x: at.0, y: at.1 });
        }
        if self.goes_by_itself() && now - self.moved_at > IDLE_SECS {
            self.put_aside(Why::Rests, out);
            return;
        }
        self.pose = Some(p);
        self.show_look(out);
    }

    /// The pointer waits where the finger came down, or where a page was taken
    /// hold of: what scrolls is under it, and nothing that the hand passes is
    /// pointed at.
    fn drags(&self) -> bool {
        self.held.iter().any(|h| {
            matches!(
                h.what,
                Holding::Finger { .. } | Holding::Grab { moved: true, .. }
            )
        })
    }

    /// A hand that rests goes: it would lie over every film.
    fn goes_by_itself(&self) -> bool {
        self.capture == Capture::Off && !self.pressing()
    }

    // ------------------------------------------------------- time

    /// Time passes: long presses, repeats, the hand on its way.
    pub fn tick(&mut self, now: f64) -> Vec<Out> {
        let mut out = Vec::new();
        let due = self.matcher.tick(now);
        self.edges(due, now, &mut out);
        if let Some(t) = self.home_since
            && now - t >= WAY_HOME_SECS
        {
            self.home_since = None;
            if self.capture == Capture::Buttons {
                // Settings asks for a button: out of the question, not out
                // of Settings.
                out.push(Out::Shell(ShellCommand::NavBack));
            } else if self.capture == Capture::Test || self.hands_off() || self.home_lost {
                out.extend(self.release(now));
                out.push(match self.lends() {
                    // The game waits under it, and can be ended there.
                    true => Out::Shell(ShellCommand::Quick),
                    false => Out::Home,
                });
            }
        }
        let mut longer = false;
        for h in &mut self.held {
            match &mut h.what {
                Holding::Repeat(cmd, next) if now >= *next => {
                    out.push(Out::Shell(*cmd));
                    // A late loop does not catch up on missed repeats.
                    *next = now + REPEAT_EVERY;
                }
                Holding::Wheel(n, next) if now >= *next => {
                    out.push(Out::Wheel(*n));
                    *next = now + WHEEL_EVERY;
                }
                Holding::Ok { since, .. } if now - *since >= LONG_PRESS_SECS => {
                    h.what = Holding::Nothing;
                    longer = true;
                }
                _ => {}
            }
        }
        if longer {
            if self.screen.front == Front::Shell {
                out.push(Out::Shell(ShellCommand::NavMenu));
            } else if let Holding::Key(code) = self.press_key(Action::Options.app_key(), &mut out) {
                out.push(Out::Key { code, down: false });
            }
            self.show_look(&mut out);
        }
        let dt = (now - self.last_tick).clamp(0.0, 0.05);
        self.analog(dt, now, &mut out);
        self.show(now, &mut out);
        self.last_tick = now;
        out
    }

    /// Sticks and arrows that move or scroll for as long as they are held.
    fn analog(&mut self, dt: f64, now: f64, out: &mut Vec<Out>) {
        if self.steer.moving(now) {
            let (dx, dy) = self.steer.step(now);
            self.steer_by(dx, dy);
        }
        if !self.stick_armed || self.capture != Capture::Off || self.hands_off() {
            return;
        }
        let in_shell = self.screen.front == Front::Shell;
        for ((x, y), using) in self.stick_values().into_iter().zip(self.stick_uses()) {
            match using {
                StickUse::Scroll if !in_shell => {
                    // Stick up (negative) scrolls up.
                    self.scroll_rest -= y * STICK_SCROLL * dt;
                    let n = self.scroll_rest.trunc();
                    if n != 0.0 {
                        self.scroll_rest -= n;
                        out.push(Out::Wheel(n as i32));
                    }
                }
                StickUse::Pointer if (x, y) != (0.0, 0.0) && self.hand_wanted() => {
                    let len = x.hypot(y);
                    let accel = f64::from(self.config.pointer.acceleration) / 100.0 * 2.0;
                    let k = 2f64.powf((f64::from(self.config.pointer.sensitivity) - 50.0) / 50.0)
                        * STICK_POINTER
                        * len.powf(accel)
                        * dt;
                    self.tracker.nudge(x * k, y * k * self.screen.aspect);
                }
                _ => {}
            }
        }
    }

    /// When [`Self::tick`] has something to do without new input.
    pub fn next_deadline(&self) -> Option<f64> {
        let held = self.held.iter().filter_map(|h| match h.what {
            Holding::Repeat(_, next) | Holding::Wheel(_, next) => Some(next),
            Holding::Ok { since, .. } => Some(since + LONG_PRESS_SECS),
            _ => None,
        });
        let home = self.home_since.map(|t| t + WAY_HOME_SECS);
        let idle = (self.pose.is_some() && self.goes_by_itself())
            .then_some(self.moved_at + IDLE_SECS + 0.01);
        let running = (self.steer.moving(self.last_tick) || self.stick_running())
            .then_some(self.last_tick + 0.008);
        let hand = self
            .hand_wanted()
            .then(|| self.tracker.next_deadline())
            .flatten();
        held.chain(self.matcher.next_deadline())
            .chain(home)
            .chain(idle)
            .chain(running)
            .chain(hand)
            .min_by(f64::total_cmp)
    }

    fn stick_running(&self) -> bool {
        self.stick_armed
            && self.capture == Capture::Off
            && self
                .stick_values()
                .into_iter()
                .zip(self.stick_uses())
                .any(|(v, using)| {
                    v != (0.0, 0.0)
                        && match using {
                            StickUse::Scroll => self.screen.front != Front::Shell,
                            StickUse::Pointer => self.hand_wanted(),
                            _ => false,
                        }
                })
    }

    /// What moves the hand, for the settings page.
    pub fn source(&self) -> Option<Source> {
        self.pose.map(|p| p.source)
    }

    /// It points at the bar (and not at a lamp).
    pub fn sees_bar(&self) -> bool {
        self.tracker.sees_bar()
    }

    pub fn current_capture(&self) -> Capture {
        self.capture
    }

    pub fn current_extension(&self) -> Extension {
        self.extension
    }

    pub fn used_at(&self) -> f64 {
        self.used_at
    }

    /// Somebody points with it, or did until a moment ago.
    pub fn is_pointing(&self, now: f64) -> bool {
        let there = self.pose.is_some() || now - self.bar_at < KEEP_SECS;
        there && (!self.buttons.is_empty() || now - self.used_at < STILL_SECS)
    }

    /// What was done with it since the last time.
    pub fn request(&mut self) -> Option<Request> {
        self.request.take()
    }

    /// The pointer follows this hand from now on. The last one left it there.
    pub fn take_the_lead(&mut self, left: Option<(f64, f64)>, now: f64) -> Vec<Out> {
        let mut out = Vec::new();
        self.owner = true;
        self.placed = left;
        self.show(now, &mut out);
        if self.pose.is_none() {
            self.park(&mut out);
        }
        out
    }

    /// It follows another one. This one stays where it is.
    pub fn give_the_lead(&mut self) -> Vec<Out> {
        let mut out = Vec::new();
        self.owner = false;
        self.show_look(&mut out);
        out
    }

    /// Somebody chooses with the D-pad of another one: the hand would take the
    /// selection back.
    pub fn step_aside(&mut self) -> Vec<Out> {
        let mut out = Vec::new();
        self.put_aside(Why::Arrows, &mut out);
        out
    }

    /// Where this remote left the pointer, unless it is out of sight. From now
    /// on that is another one's business.
    pub fn leave_pointer(&mut self) -> Option<(f64, f64)> {
        self.placed.take()
    }

    /// Somebody moves the pointer with a mouse. While the hand is on the
    /// screen it still has it, too.
    pub fn mouse_moves(&mut self) {
        if self.pose.is_none() {
            self.placed = None;
        }
    }
}

const AXES: [PadAxis; 6] = [
    PadAxis::LeftX,
    PadAxis::LeftY,
    PadAxis::RightX,
    PadAxis::RightY,
    PadAxis::LeftTrigger,
    PadAxis::RightTrigger,
];

#[cfg(test)]
mod tests {
    use super::super::sim::{Remote, Room, Somebody};
    use super::*;
    use crate::cursor::{
        KEY_BACK, KEY_COMPOSE, KEY_ENTER, KEY_ESC, KEY_F2, KEY_MENU, KEY_RIGHT, KEY_UP,
    };

    const DT: f64 = 0.01;

    /// A remote in a room, in front of some screen.
    struct Rig {
        e: Engine,
        room: Room,
        r: Remote,
        now: f64,
        outs: Vec<Out>,
    }

    fn in_shell() -> Screen {
        Screen::default()
    }

    fn in_app(app: &str, mouse: bool) -> Screen {
        Screen {
            front: Front::App,
            app: Some(app.into()),
            mouse,
            ours: crate::gamepad::REMOTE_APPS.contains(&app),
            ..Screen::default()
        }
    }

    fn on_android() -> Screen {
        Screen {
            front: Front::Android,
            app: Some("com.example.tv".into()),
            ..Screen::default()
        }
    }

    fn with_profile(b: Builtin) -> Config {
        Config {
            profile: b.id().into(),
            ..Config::default()
        }
    }

    impl Rig {
        fn new(config: Config, screen: Screen) -> Self {
            Self {
                e: Engine::new(config, screen, 1.0),
                room: Room::default(),
                r: Remote::default(),
                now: 1.0,
                outs: Vec::new(),
            }
        }

        /// The camera runs and sees what there is to see.
        fn run(&mut self, secs: f64) {
            for _ in 0..(secs / DT).round() as usize {
                self.now += DT;
                self.outs.extend(self.e.accel(self.r.accel(), self.now));
                let before = *self.e.tracker().camera();
                for (i, (x, y)) in self.r.dots(&self.room).into_iter().enumerate() {
                    self.e.camera_axis(0x10 + 2 * i as u16, x);
                    self.e.camera_axis(0x11 + 2 * i as u16, y);
                }
                // The kernel only tells what has changed.
                if *self.e.tracker().camera() != before {
                    self.outs.extend(self.e.camera_frame(self.now));
                } else if self.e.next_deadline().is_some_and(|t| t <= self.now) {
                    self.outs.extend(self.e.tick(self.now));
                }
            }
        }

        /// Only time passes, as the device side lets it: from one deadline
        /// to the next.
        fn wait(&mut self, secs: f64) {
            let end = self.now + secs;
            for _ in 0..100_000 {
                let Some(t) = self.e.next_deadline().filter(|t| *t <= end) else {
                    self.now = end;
                    return;
                };
                self.now = t.max(self.now);
                self.outs.extend(self.e.tick(self.now));
            }
            panic!("it never comes to rest: {:?}", self.e.next_deadline());
        }

        fn point(&mut self, x: f64, y: f64) {
            self.r.aim_at(&self.room, x, y);
            self.run(0.6);
        }

        fn down(&mut self, b: Button) {
            self.outs.extend(self.e.button(b, true, self.now));
        }
        fn up(&mut self, b: Button) {
            self.outs.extend(self.e.button(b, false, self.now));
        }
        fn tap(&mut self, b: Button) {
            self.down(b);
            self.wait(0.1);
            self.up(b);
        }

        fn show(&mut self, screen: Screen) {
            self.outs.extend(self.e.screen(&screen, self.now));
        }

        fn stick(&mut self, x: i32, y: i32) {
            for (code, v) in [(0x10, x), (0x11, y)] {
                self.outs
                    .extend(self.e.axis(Node::Nunchuk, code, v, self.now));
            }
        }

        /// Everything since the last call.
        fn all(&mut self) -> Vec<Out> {
            std::mem::take(&mut self.outs)
        }

        /// The same, but of the hand only where the pointer went.
        fn pointer(&mut self) -> Vec<Out> {
            let mut all = self.all();
            all.retain(|o| !matches!(o, Out::Hand(_)));
            all
        }

        /// The same without the movements of the hand.
        fn did(&mut self) -> Vec<Out> {
            let mut all = self.all();
            all.retain(|o| !matches!(o, Out::Move { .. } | Out::Hand(_)));
            all
        }
    }

    fn cmd(c: ShellCommand) -> Out {
        Out::Shell(c)
    }

    fn key(code: u16) -> [Out; 2] {
        [true, false].map(|down| Out::Key { code, down })
    }

    fn click(button: MouseButton) -> [Out; 2] {
        [true, false].map(|down| Out::Mouse { button, down })
    }

    /// Its finger came down where the hand is, and lifted again.
    fn taps(rig: &mut Rig) -> bool {
        let hand = rig.e.hand();
        match rig.did()[..] {
            [Out::Finger(Some(at)), Out::Finger(None)] => hand.is_some_and(|h| at == (h.x, h.y)),
            _ => false,
        }
    }

    /// What is still down after all of this.
    fn still_down(outs: &[Out]) -> Vec<String> {
        let mut down: Vec<String> = Vec::new();
        for o in outs {
            let (name, pressed) = match o {
                Out::Key { code, down } => (format!("key {code}"), *down),
                Out::Mouse { button, down } => (format!("{button:?}"), *down),
                Out::Pad { button, down } => (format!("pad {button:?}"), *down),
                Out::PadAxis { axis, value } => (format!("{axis:?}"), *value != 0.0),
                Out::Drag { .. } => ("page".into(), true),
                Out::DragEnd => ("page".into(), false),
                Out::Finger(at) => ("finger".into(), at.is_some()),
                Out::Lost => ("finger".into(), false),
                _ => continue,
            };
            down.retain(|d| *d != name);
            if pressed {
                down.push(name);
            }
        }
        down
    }

    // ------------------------------------------------ CatosTV itself

    #[test]
    fn without_a_sensor_bar_it_is_a_complete_remote() {
        let mut rig = Rig::new(Config::default(), in_shell());
        rig.room.off = true;
        rig.run(1.0);
        assert_eq!(rig.all(), vec![], "no bar, no hand");
        rig.tap(Button::Down);
        rig.tap(Button::Right);
        rig.tap(Button::A);
        rig.tap(Button::B);
        rig.tap(Button::One);
        rig.tap(Button::Plus);
        assert_eq!(
            rig.did(),
            [
                ShellCommand::NavDown,
                ShellCommand::NavRight,
                ShellCommand::NavOk,
                ShellCommand::NavBack,
                ShellCommand::NavMenu,
                ShellCommand::VolumeUp,
            ]
            .map(cmd)
        );
    }

    #[test]
    fn holding_repeats_and_letting_go_ends_it() {
        let mut rig = Rig::new(Config::default(), in_shell());
        rig.down(Button::Down);
        rig.wait(REPEAT_DELAY - 0.02);
        assert_eq!(rig.did(), vec![cmd(ShellCommand::NavDown)]);
        rig.wait(3.0 * REPEAT_EVERY);
        assert_eq!(rig.did(), vec![cmd(ShellCommand::NavDown); 3]);
        rig.up(Button::Down);
        rig.wait(5.0);
        assert_eq!(rig.did(), vec![]);
        assert_eq!(rig.e.next_deadline(), None, "nothing left to do");
    }

    #[test]
    fn it_is_known_whether_something_is_held() {
        let mut rig = Rig::new(Config::default(), in_app("cattube", false));
        assert!(!rig.e.holds());
        rig.down(Button::Home);
        assert!(!rig.e.holds(), "done at once");
        rig.up(Button::Home);
        rig.down(Button::Down);
        assert!(rig.e.holds());
        let now = rig.now;
        rig.e.release(now);
        assert!(!rig.e.holds(), "although it is still down");
        rig.up(Button::Down);
        rig.down(Button::Down);
        assert!(rig.e.holds());
        rig.up(Button::Down);
        assert!(!rig.e.holds());

        let mut rig = Rig::new(with_profile(Builtin::Game), in_app("moonlight", false));
        rig.e.extension(Extension::Nunchuk, 0.0);
        rig.e.axis(Node::Nunchuk, 0x10, 90, 0.1);
        assert!(rig.e.holds(), "a car that steers");
        rig.e.release(0.2);
        assert!(!rig.e.holds());
    }

    #[test]
    fn ok_held_opens_the_options_and_does_not_press_as_well() {
        let mut rig = Rig::new(Config::default(), in_shell());
        rig.down(Button::A);
        rig.wait(LONG_PRESS_SECS + 0.5);
        rig.up(Button::A);
        assert_eq!(rig.did(), vec![cmd(ShellCommand::NavMenu)]);
    }

    #[test]
    fn cattubes_pages_are_worked_like_home() {
        // They have a selection that follows the pointer, and no idea of
        // fingers.
        let screen = Screen {
            follows: true,
            ..in_app("cattube", false)
        };
        let mut rig = Rig::new(Config::default(), screen);
        rig.point(0.5, 0.5);
        rig.all();
        rig.down(Button::A);
        rig.wait(0.1);
        assert_eq!(rig.did(), vec![], "it may become something else");
        rig.up(Button::A);
        assert_eq!(rig.did(), click(MouseButton::Left));
        // Held it is the options of what it points at.
        rig.down(Button::A);
        rig.run(LONG_PRESS_SECS + 0.1);
        rig.up(Button::A);
        assert_eq!(rig.did(), key(uinput::KEY_F2));
        // Held and moved the page comes along.
        rig.down(Button::A);
        rig.point(0.5, 0.3);
        rig.up(Button::A);
        let did = rig.did();
        let (last, moves) = did.split_last().unwrap();
        assert_eq!(*last, Out::DragEnd);
        assert!(!moves.is_empty() && moves.iter().all(|o| matches!(o, Out::Drag { .. })));
        // The D-pad and OK are keys there, as ever.
        rig.tap(Button::Down);
        rig.tap(Button::A);
        let keys = [key(uinput::KEY_DOWN), key(uinput::KEY_ENTER)].concat();
        assert_eq!(rig.did(), [vec![Out::Park], keys].concat());
    }

    #[test]
    fn home_and_quick_settings_from_everywhere() {
        for screen in [in_shell(), in_app("firefox", true), on_android()] {
            for b in [
                Builtin::Standard,
                Builtin::Tv,
                Builtin::Pointer,
                Builtin::Game,
            ] {
                let mut rig = Rig::new(with_profile(b), screen.clone());
                rig.tap(Button::Home);
                assert_eq!(rig.did(), vec![Out::Home], "{b:?} {screen:?}");
                rig.down(Button::Home);
                rig.wait(3.0);
                rig.up(Button::Home);
                assert_eq!(rig.did(), vec![cmd(ShellCommand::Quick)], "{b:?}");
            }
        }
    }

    #[test]
    fn the_hand_presses_where_it_points() {
        let mut rig = Rig::new(Config::default(), in_shell());
        rig.point(0.5, 0.5);
        rig.point(0.25, 0.4);
        let hand = rig.e.hand().expect("the hand is there");
        assert!((hand.x - 0.25).abs() < 0.12 && (hand.y - 0.4).abs() < 0.2);
        assert!(matches!(
            rig.outs.iter().find(|o| matches!(o, Out::Hand(_))),
            Some(Out::Hand(Some(HandState { pressed: false, .. })))
        ));
        rig.all();

        rig.down(Button::A);
        assert!(
            matches!(
                rig.all()[..],
                [Out::Hand(Some(HandState { pressed: true, .. }))]
            ),
            "it shows the press and waits: it may become a long one"
        );
        rig.wait(0.1);
        rig.up(Button::A);
        assert_eq!(rig.did(), click(MouseButton::Left));
        // Held it is the options of what it points at.
        rig.down(Button::A);
        rig.run(LONG_PRESS_SECS + 0.1);
        rig.up(Button::A);
        assert_eq!(rig.did(), vec![cmd(ShellCommand::NavMenu)]);
    }

    #[test]
    fn the_d_pad_puts_the_hand_away_until_it_is_moved_on_purpose() {
        let mut rig = Rig::new(Config::default(), in_shell());
        rig.point(0.5, 0.5);
        assert!(rig.e.hand().is_some());
        rig.all();
        rig.tap(Button::Right);
        assert_eq!(
            rig.all(),
            vec![Out::Hand(None), cmd(ShellCommand::NavRight)],
        );
        // OK is the button again, not a click where the hand was.
        rig.tap(Button::A);
        assert_eq!(rig.did(), vec![cmd(ShellCommand::NavOk)]);
        // Holding a remote is not moving it: drifting along for ten seconds.
        for i in 0..10 {
            rig.r.aim_at(&rig.room, 0.5 + 0.015 * f64::from(i % 3), 0.5);
            rig.run(1.0);
        }
        assert!(rig.e.hand().is_none());
        assert!(!rig.all().iter().any(|o| matches!(o, Out::Move { .. })));
        rig.point(0.7, 0.5);
        assert!(rig.e.hand().is_some());
        // The same after an app: whoever navigates with the D-pad does
        // not get the hand on Home.
        rig.tap(Button::Left);
        rig.show(on_android());
        rig.run(0.5);
        rig.show(in_shell());
        rig.run(0.5);
        assert!(rig.e.hand().is_none());
        rig.point(0.4, 0.5);
        assert!(rig.e.hand().is_some());
    }

    #[test]
    fn a_resting_hand_leaves_the_screen_and_comes_back() {
        let mut rig = Rig::new(Config::default(), in_shell());
        rig.point(0.5, 0.5);
        rig.all();
        // The remote lies on the table and reports nothing new.
        rig.wait(IDLE_SECS + 1.0);
        assert_eq!(rig.all(), vec![Out::Hand(None)]);
        assert_eq!(rig.e.next_deadline(), None);
        // The camera runs until the remote has not been used for minutes.
        assert!(rig.e.camera_wanted(rig.now));
        rig.point(0.52, 0.5);
        assert!(rig.e.hand().is_some());
        rig.wait(REST_SECS + 1.0);
        assert!(!rig.e.camera_wanted(rig.now));
    }

    #[test]
    fn whoever_uses_the_d_pad_on_their_lap_gets_no_hand_by_the_way() {
        let mut rig = Rig::new(Config::default(), in_shell());
        rig.point(0.5, 0.5);
        rig.tap(Button::Down);
        rig.r.yaw = 1.2;
        rig.run(1.0);
        // The remote sees the bar again, somewhere else.
        rig.point(0.8, 0.4);
        assert!(rig.e.sees_bar() && rig.e.hand().is_none());
        // Moved on purpose:
        rig.point(0.7, 0.4);
        assert!(rig.e.hand().is_some());
    }

    /// Less than what could be the camera's flicker, but it stays. Nothing is
    /// reported after it.
    #[test]
    fn the_least_movement_arrives_too() {
        let mut rig = Rig::new(Config::default(), in_shell());
        rig.point(0.5, 0.5);
        rig.run(3.5);
        let was = rig.e.hand().expect("a hand");
        rig.point(0.507, 0.5);
        rig.run(0.4);
        let p = rig.e.hand().expect("a hand");
        // (It stops as soon as the aim is in its calm zone.)
        assert!((p.x - was.x - 0.007).abs() < 0.0035, "{was:?} {p:?}");
    }

    /// Lying there it still sees the bar, never quite still.
    #[test]
    fn a_remote_on_the_table_is_not_in_use() {
        let mut rig = Rig::new(Config::default(), in_shell());
        rig.r.flicker = 40;
        rig.r.roll = 0.2;
        rig.point(0.8, 0.2);
        assert!(rig.e.hand().is_some());
        rig.run(30.0);
        assert!(rig.e.hand().is_none(), "it leaves the screen");
        rig.all();
        rig.run(REST_SECS);
        assert_eq!(rig.all(), vec![], "and stays away");
        assert!(!rig.e.camera_wanted(rig.now));
        let off = rig.e.switch_off_at().expect("a time");
        assert!(off < rig.now + 900.0 - REST_SECS, "{off} {}", rig.now);

        // In an app it goes quietly: the pointer stays where it is, as a
        // player on a website only takes its buttons away when nothing moves.
        let mut rig = Rig::new(Config::default(), in_app("firefox", true));
        rig.r.flicker = 40;
        rig.r.roll = 0.2;
        rig.point(0.8, 0.2);
        rig.run(4.0);
        rig.all();
        rig.run(20.0);
        assert_eq!(rig.all(), vec![Out::Hand(None)]);
        rig.run(60.0);
        assert_eq!(rig.all(), vec![]);
        rig.run(REST_SECS);
        assert!(!rig.e.camera_wanted(rig.now));
        // Taken up again.
        rig.point(0.5, 0.5);
        let p = rig.e.hand().expect("a hand");
        assert!((p.x - 0.5).hypot(p.y - 0.5) < 0.02, "{p:?}");
        assert!(rig.e.camera_wanted(rig.now));
    }

    /// One of the lights is at the edge of the camera's view, somebody walks
    /// about in front of the bar, or the bar is as far away as can be seen.
    #[test]
    fn a_remote_is_not_in_use_because_lights_come_and_go() {
        for one in [true, false] {
            for (gone, there) in [(0.03, 0.3), (0.1, 5.0), (0.5, 0.5), (2.0, 2.0)] {
                let note = format!("one: {one}, {gone} s of {}", gone + there);
                let blinks = |rig: &mut Rig, secs: f64| {
                    for _ in 0..(secs / (gone + there)) as usize {
                        rig.room.covered = one.then_some(1);
                        rig.room.off = !one;
                        rig.run(gone);
                        rig.room.covered = None;
                        rig.room.off = false;
                        rig.run(there);
                    }
                };
                for screen in [in_shell(), in_app("firefox", true)] {
                    let mut rig = Rig::new(Config::default(), screen);
                    rig.r.noise = 1;
                    rig.r.flicker = 40;
                    rig.r.roll = 0.2;
                    rig.point(0.8, 0.2);
                    blinks(&mut rig, 30.0);
                    // Not even for a moment: it would lie over a film.
                    assert!(rig.e.hand().is_none(), "{note}");
                    rig.all();
                    blinks(&mut rig, 60.0);
                    assert_eq!(rig.all(), vec![], "{note}");
                    let off = rig.e.switch_off_at().expect("a time");
                    assert!(off < rig.now + 900.0 - 60.0, "{note}");
                    // Taken up again.
                    rig.point(0.5, 0.5);
                    let p = rig.e.hand().expect("a hand");
                    assert!((p.x - 0.5).hypot(p.y - 0.5) < 0.02, "{note}: {p:?}");
                }
            }
        }
    }

    #[test]
    fn an_unused_remote_is_switched_off() {
        let mut rig = Rig::new(Config::default(), in_shell());
        rig.tap(Button::B);
        let at = rig.e.switch_off_at().expect("a time");
        assert!((at - rig.now - 900.0).abs() < 0.2);
        rig.wait(100.0);
        rig.point(0.3, 0.3);
        assert!(rig.e.switch_off_at().expect("a time") > at + 90.0);
        // Held is used, for as long as it takes.
        rig.down(Button::Down);
        assert_eq!(rig.e.switch_off_at(), None);
        rig.up(Button::Down);
        // An app that reads the remote itself uses it without us.
        let rig = Rig::new(with_profile(Builtin::HandsOff), in_app("wiigame", false));
        assert!(rig.e.hands_off());
        assert_eq!(rig.e.switch_off_at(), None);
        let never = Config {
            off_after: 0,
            ..Config::default()
        };
        assert_eq!(Rig::new(never, in_shell()).e.switch_off_at(), None);
    }

    #[test]
    fn a_restarted_shell_hears_of_the_hand() {
        let mut rig = Rig::new(Config::default(), in_shell());
        assert!(rig.e.show_again().is_empty());
        rig.point(0.5, 0.5);
        assert!(matches!(rig.e.show_again()[..], [Out::Hand(Some(_))]));
        rig.wait(20.0);
        assert!(rig.e.hand().is_none());
        assert!(rig.e.show_again().is_empty());
    }

    /// The TV may be dark, and nothing else would tell it.
    #[test]
    fn a_button_that_does_nothing_there_says_that_somebody_is_there() {
        use Action::{MiddleClick, NextProfile, Pad, Pointer, Recenter};
        let says_so = |rig: &mut Rig| rig.did().contains(&cmd(ShellCommand::Wake));
        let z = |hold| match hold {
            true => Trigger::hold(&[Button::Z]),
            false => Trigger::press(&[Button::Z]),
        };
        let mut none = Config::default();
        let bindings = &mut none.get_mut("standard").unwrap().bindings;
        bindings.retain(|b| b.trigger != z(false));
        let mut configs = vec![none.clone()];
        for action in [
            MiddleClick,
            NextProfile,
            Pad(PadButton::Lb),
            Pointer,
            Recenter,
        ] {
            for hold in [false, true] {
                let mut c = none.clone();
                c.get_mut("standard").unwrap().bindings.push(Binding {
                    trigger: z(hold),
                    action: action.clone(),
                });
                configs.push(c);
            }
        }
        for c in configs {
            for (screen, there) in [(in_shell(), true), (in_app("vlc", false), false)] {
                let mut rig = Rig::new(c.clone(), screen);
                rig.down(Button::Z);
                rig.wait(1.0);
                let does = c.get("standard").unwrap().bindings.last();
                assert_eq!(says_so(&mut rig), there, "{does:?}");
                rig.up(Button::Z);
                assert!(!says_so(&mut rig));
            }
        }
        // The rest speaks for itself. More than one word would do something
        // on a TV that has only just been woken.
        let bindings = &mut none.get_mut("standard").unwrap().bindings;
        for (b, action) in [
            (Button::C, Action::Power),
            (Button::Z, Action::Launch("files".into())),
        ] {
            bindings.retain(|x| x.trigger != Trigger::press(&[b]));
            bindings.push(Binding {
                trigger: Trigger::press(&[b]),
                action,
            });
        }
        let mut rig = Rig::new(none, in_shell());
        for b in Button::ALL {
            rig.tap(b);
            assert!(!says_so(&mut rig), "{b:?}");
        }
    }

    #[test]
    fn the_first_press_after_a_long_rest_only_wakes_the_hand() {
        let mut rig = Rig::new(Config::default(), in_shell());
        rig.point(0.5, 0.5);
        rig.wait(REST_SECS + 1.0);
        rig.e.part_gone(Node::Ir, rig.now);
        rig.wait(1.0);
        rig.all();
        rig.tap(Button::A);
        assert_eq!(rig.did(), vec![cmd(ShellCommand::Wake), Out::Rumble(40)]);
        assert!(rig.e.camera_wanted(rig.now));
        rig.tap(Button::A);
        assert_eq!(rig.did(), vec![cmd(ShellCommand::NavOk)]);
        // Other buttons work at once, and so does a remote without a bar.
        rig.wait(REST_SECS + 1.0);
        rig.tap(Button::B);
        assert_eq!(rig.did(), vec![cmd(ShellCommand::NavBack)]);
        // Whoever used the D-pad does not wait for the hand.
        rig.tap(Button::Right);
        rig.wait(REST_SECS + 1.0);
        rig.did();
        rig.tap(Button::A);
        assert_eq!(rig.did(), vec![cmd(ShellCommand::NavOk)]);
        let mut rig = Rig::new(Config::default(), in_shell());
        rig.wait(REST_SECS + 1.0);
        rig.tap(Button::A);
        assert_eq!(rig.did(), vec![cmd(ShellCommand::NavOk)]);
    }

    #[test]
    fn somebody_who_walks_past_brings_no_pointer_over_a_film() {
        let mut rig = Rig::new(Config::default(), in_app("firefox", true));
        let walks_past = |rig: &mut Rig| {
            rig.room.off = true;
            rig.run(1.0);
            rig.room.off = false;
            rig.all()
        };
        rig.point(0.5, 0.5);
        // It lies on the table, in a picture that is perfectly still.
        rig.run(4.0);
        assert_eq!(walks_past(&mut rig).last(), Some(&Out::Park));
        rig.run(10.0);
        assert_eq!(rig.all(), vec![]);
        // Once the hand has gone by itself, nobody sees that somebody did.
        rig.point(0.45, 0.5);
        rig.run(10.0);
        assert_eq!(
            rig.pointer().last(),
            rig.e.placed.map(|(x, y)| Out::Move { x, y }).as_ref()
        );
        assert_eq!(walks_past(&mut rig), vec![]);
        // Whoever holds it sees the hand again.
        rig.point(0.4, 0.5);
        assert!(rig.e.hand().is_some());
        walks_past(&mut rig);
        rig.run(0.1);
        assert!(rig.e.hand().is_some());
    }

    /// Somebody this broad walks past, close to the TV.
    fn walks_past(rig: &mut Rig, broad: f64, speed: f64) {
        for s in Somebody::walks_past(broad, speed, 0.0) {
            rig.room.somebody = Some(s);
            rig.run(DT);
        }
        rig.room.somebody = None;
        rig.run(0.5);
    }

    fn moves(outs: &[Out]) -> usize {
        (outs.iter())
            .filter(|o| matches!(o, Out::Move { .. }))
            .count()
    }

    /// The lights of the bar are rows of LEDs. Somebody in front of them
    /// covers one LED after the other, and what is left of a light is a
    /// little beside where it was.
    #[test]
    fn nobody_walks_the_hand_of_a_remote_that_lies_there_onto_the_screen() {
        let lamp = vec![[0.45, 0.3, 0.0]];
        let shelf = vec![[-0.1, -0.5, 0.0], [0.1, -0.5, 0.0]];
        for (screen, others) in [
            (in_shell(), vec![]),
            (in_app("firefox", true), vec![]),
            (in_shell(), lamp.clone()),
            (in_app("firefox", true), lamp),
            (in_app("firefox", true), shelf),
        ] {
            for (far, wide) in [(1.5, 0.03), (2.5, 0.0), (2.5, 0.035), (4.0, 0.02)] {
                for (noise, flicker) in [(0, 0), (0, 40), (1, 40)] {
                    let mut rig = Rig::new(Config::default(), screen.clone());
                    let note = format!("{:?} {others:?} {far} m, {wide}", screen.front);
                    rig.r.at = [0.0, 0.0, far];
                    (rig.r.noise, rig.r.flicker) = (noise, flicker);
                    rig.room.wide = wide;
                    rig.room.others = others.clone();
                    rig.point(0.5, 0.5);
                    rig.run(10.0);
                    rig.all();
                    // An arm, a vase that just fits between the lights, a
                    // body, and somebody who stands there for a while.
                    for broad in [0.1, 0.19, 0.5, 4.0] {
                        for speed in [0.3, -0.3, 1.0, -1.0, 3.0, -3.0] {
                            walks_past(&mut rig, broad, speed);
                            let outs = rig.all();
                            assert_eq!(moves(&outs), 0, "{note}: {broad} m, {speed} m/s");
                        }
                    }
                    assert!(rig.e.hand().is_none(), "{note}");
                    // Taken up.
                    rig.point(0.3, 0.4);
                    let mut other = Rig::new(Config::default(), screen.clone());
                    other.r.at = rig.r.at;
                    other.room.others = others.clone();
                    other.point(0.3, 0.4);
                    let (p, q) = (rig.e.hand().expect(&note), other.e.hand().unwrap());
                    assert!((p.x - q.x).hypot(p.y - q.y) < 0.015, "{note}: {p:?} {q:?}");
                }
            }
        }
    }

    /// Whatever covers the bar for however long, and whatever lamps go on
    /// meanwhile.
    #[test]
    fn whatever_happens_in_front_of_a_remote_that_lies_there() {
        for evening in 1..=150u32 {
            let mut seed = evening.wrapping_mul(2_654_435_769);
            let mut any = move |n: usize| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 8) as usize % n
            };
            let screen = [in_shell(), in_app("firefox", true)][any(2)].clone();
            let mut rig = Rig::new(Config::default(), screen.clone());
            (rig.r.noise, rig.r.flicker) = [(0, 0), (0, 40), (1, 40), (0, 200)][any(4)];
            rig.r.roll = [0.0, 0.2, -0.3, 1.4][any(4)];
            rig.r.at[2] = [2.0, 2.5, 3.5][any(3)];
            rig.room.wide = [0.0, 0.02, 0.035][any(3)];
            let place = |n: usize| 0.2 + 0.1 * n as f64;
            rig.point(place(any(7)), place(any(7)));
            let mut story = vec![format!("{:?} {:?}", screen.front, rig.r.at)];
            // It is put down, perhaps with somebody already in front of it.
            rig.run([0.5, 1.5, 4.0, 20.0][any(4)]);
            let lights = |rig: &Rig| rig.e.tracker().signal().0;
            if lights(&rig) == 0 {
                continue; // too close to see the bar from there
            }
            assert!(moves(&rig.all()) > 0, "{story:?}");
            rig.room.off = any(2) == 0;
            story.push(format!("bar off: {}", rig.room.off));
            rig.run(4.0);
            rig.all();
            for _ in 0..12 {
                match any(8) {
                    0 => rig.room.off = !rig.room.off,
                    1..=3 => {
                        rig.room.off = false;
                        rig.room.covered = any(3).checked_sub(1);
                    }
                    4 if rig.room.others.is_empty() => {
                        let x = [-0.5, -0.2, 0.3, 0.5][any(4)];
                        let y = [-0.1, 0.2, 0.4][any(3)];
                        rig.room.others.push([x, y, 0.0]);
                    }
                    4 => rig.room.others.clear(),
                    _ => {
                        let broad = [0.1, 0.19, 0.5, 2.0][any(4)];
                        let speed = [0.5, 1.0, 2.0][any(3)] * [1.0, -1.0][any(2)];
                        walks_past(&mut rig, broad, speed);
                        story.push(format!("{broad} m walk past at {speed} m/s"));
                    }
                }
                rig.run([0.02, 0.05, 0.1, 0.3, 1.0, 2.0, 3.5, 6.0][any(8)]);
                let (off, covered) = (rig.room.off, rig.room.covered);
                let lamps = &rig.room.others;
                story.push(format!("off {off}, covered {covered:?}, {lamps:?}"));
                assert_eq!(moves(&rig.all()), 0, "{evening}: {story:#?}");
            }
            // Somebody takes it up and points somewhere.
            (rig.room.off, rig.room.covered) = (false, None);
            rig.room.others.clear();
            rig.run([0.02, 0.5, 5.0][any(3)]);
            let (x, y) = (place(any(7)), place(any(7)));
            for i in 0..=20 {
                let k = f64::from(i) / 20.0;
                rig.r
                    .aim_at(&rig.room, x + 0.2 * (1.0 - k), y + 0.2 * (1.0 - k));
                rig.run(DT);
            }
            rig.point(x, y);
            let mut other = Rig::new(Config::default(), screen);
            (other.r.at, other.r.roll) = (rig.r.at, rig.r.roll);
            other.point(x, y);
            // (With one light in view, this one may know which it is.)
            let near = [9.9, 0.15, 0.03][lights(&rig)];
            let (p, q) = (rig.e.hand(), other.e.hand());
            let there = match (p, q) {
                (Some(p), Some(q)) => (p.x - q.x).hypot(p.y - q.y) < near,
                (p, q) => p.is_none() && q.is_none(),
            };
            assert!(there, "{evening}: {p:?} {q:?} {story:#?}");
        }
    }

    /// Taken up while somebody stood in front of the bar: the hand is there as
    /// soon as the bar is.
    #[test]
    fn a_remote_that_was_taken_up_meanwhile_points_at_once() {
        for (screen, covered) in [
            (in_shell(), None),
            (in_app("firefox", true), None),
            (in_app("firefox", true), Some(1)),
        ] {
            let mut rig = Rig::new(Config::default(), screen);
            rig.point(0.5, 0.5);
            rig.run(10.0);
            rig.room.off = true;
            rig.run(2.0);
            rig.point(0.3, 0.3);
            rig.room.off = false;
            rig.room.covered = covered;
            assert!(rig.e.hand().is_none());
            rig.run(DT);
            if covered.is_some() {
                // This could be a lamp, but it goes with the remote. (Nobody
                // stops there to a degree.)
                assert!(rig.e.hand().is_none());
                for _ in 0..4 {
                    rig.r.yaw += 0.005;
                    rig.run(DT);
                }
            }
            assert!(rig.e.hand().is_some(), "{covered:?}");
        }
    }

    /// Somebody still stands in front of one end of the bar, and the remote
    /// is not quite where it was.
    #[test]
    fn one_light_that_moves_goes_on_from_where_the_bar_was() {
        let mut rig = Rig::new(Config::default(), in_app("firefox", true));
        rig.point(0.5, 0.5);
        rig.run(5.0);
        rig.room.off = true;
        rig.point(0.45, 0.47);
        rig.run(5.0);
        rig.room.off = false;
        rig.room.covered = Some(1);
        rig.run(0.5);
        assert!(rig.e.hand().is_none());
        for _ in 0..10 {
            rig.r.yaw += 0.002;
            rig.run(DT);
        }
        rig.run(0.5);
        let one = rig.e.hand().expect("it moves");
        rig.room.covered = None;
        rig.run(1.0);
        let both = rig.e.hand().unwrap();
        assert!(
            (one.x - both.x).hypot(one.y - both.y) < 0.02,
            "{one:?} {both:?}"
        );
    }

    #[test]
    fn an_odd_picture_before_somebody_walks_past_is_no_movement() {
        let mut rig = Rig::new(Config::default(), in_app("vlc", true));
        rig.point(0.5, 0.5);
        rig.run(2.0);
        // Four pixels.
        rig.r.yaw += 0.003;
        rig.run(DT);
        rig.r.yaw -= 0.003;
        rig.room.off = true;
        rig.run(4.0);
        assert!(rig.e.hand().is_none());
        rig.room.off = false;
        rig.run(3.0);
        assert!(rig.e.hand().is_none());
    }

    /// The website's buttons for the hand: what they do there.
    const PRESSES: [(Builtin, Button, Option<MouseButton>); 4] = [
        (Builtin::Standard, Button::A, None),
        (Builtin::Standard, Button::One, Some(MouseButton::Right)),
        (Builtin::Pointer, Button::A, Some(MouseButton::Left)),
        (Builtin::Pointer, Button::Two, Some(MouseButton::Right)),
    ];

    /// The finger taps, or the mouse clicks, and nothing else.
    fn presses(rig: &mut Rig, does: Option<MouseButton>) -> bool {
        match does {
            Some(button) => rig.did() == click(button),
            None => taps(rig),
        }
    }

    /// It went by itself and is where everybody saw it last.
    #[test]
    fn a_press_counts_although_the_hand_has_gone_to_rest() {
        for (profile, button, does) in PRESSES {
            for bar in [true, false] {
                let note = format!("{profile:?} {button:?} {bar}");
                let mut rig = Rig::new(with_profile(profile), in_app("firefox", true));
                rig.room.off = !bar;
                match bar {
                    true => rig.point(0.3, 0.6),
                    // The arrows move the pointer then.
                    false => rig.tap(Button::A),
                }
                let was = rig.e.hand().expect(&note);
                rig.run(20.0);
                assert!(rig.e.hand().is_none(), "{note}");
                rig.did();
                rig.tap(button);
                assert!(presses(&mut rig, does), "{note}");
                let p = rig.e.hand().expect(&note);
                assert!((p.x - was.x).hypot(p.y - was.y) < 0.01, "{was:?} {p:?}");
            }
        }
        // Where a film may run A is OK, for the film.
        for screen in [in_app("cattube", false), on_android()] {
            let mut rig = Rig::new(Config::default(), screen);
            rig.point(0.5, 0.5);
            rig.run(20.0);
            rig.did();
            rig.tap(Button::A);
            assert_eq!(rig.did(), key(KEY_ENTER));
            assert!(rig.e.hand().is_none(), "over the film");
        }
    }

    /// Nobody saw where a press would land: it brings the pointer back, and
    /// the next one counts.
    #[test]
    fn a_press_brings_back_the_pointer_somebody_walked_away() {
        {
            for (profile, button, does) in PRESSES {
                let mut rig = Rig::new(with_profile(profile), in_app("firefox", true));
                rig.point(0.5, 0.5);
                rig.run(4.0);
                let was = rig.e.hand().expect("a hand");
                // The volume is no reason to show it over a film.
                rig.room.off = true;
                rig.run(1.0);
                rig.tap(Button::Plus);
                rig.room.off = false;
                rig.run(1.0);
                rig.tap(Button::Plus);
                rig.run(1.0);
                assert!(rig.e.hand().is_none());
                rig.did();
                rig.tap(button);
                assert_eq!(rig.did(), [Out::Rumble(40)], "{profile:?} {button:?}");
                let p = rig.e.hand().expect("it is back");
                assert!((p.x - was.x).hypot(p.y - was.y) < 0.01, "{was:?} {p:?}");
                rig.tap(button);
                assert!(presses(&mut rig, does), "{profile:?} {button:?}");
            }
        }
    }

    #[test]
    fn a_press_without_a_pointer_to_bring_does_its_job() {
        // In CatosTV everybody sees what is selected.
        let mut rig = Rig::new(Config::default(), in_shell());
        rig.point(0.5, 0.5);
        rig.run(10.0);
        rig.room.off = true;
        rig.run(1.0);
        rig.room.off = false;
        rig.run(1.0);
        assert!(rig.e.hand().is_none());
        rig.did();
        rig.tap(Button::A);
        assert_eq!(rig.did(), [cmd(ShellCommand::NavOk)]);
        rig.wait(REST_SECS + 1.0);
        rig.did();
        rig.tap(Button::One);
        assert_eq!(rig.did(), [cmd(ShellCommand::NavMenu)]);
        // Whoever points at the floor in front of the TV has none in an app.
        let mut rig = Rig::new(Config::default(), in_app("firefox", true));
        rig.point(0.5, 0.5);
        rig.point(0.5, 1.6);
        assert!(rig.e.hand().is_none() && rig.e.sees_bar());
        rig.did();
        rig.tap(Button::A);
        assert_eq!(rig.did(), key(KEY_ENTER));
    }

    #[test]
    fn a_press_after_a_long_rest_shows_the_hand_in_an_app() {
        let mut rig = Rig::new(Config::default(), in_app("firefox", true));
        rig.point(0.5, 0.5);
        rig.run(REST_SECS + 1.0);
        assert!(!rig.e.camera_wanted(rig.now));
        rig.e.part_gone(Node::Ir, rig.now);
        rig.wait(1.0);
        // Somebody is there, without having moved it. The volume is no reason
        // to show it, but the camera is ready for the next button.
        rig.tap(Button::Plus);
        assert!(rig.e.camera_wanted(rig.now));
        rig.run(0.1);
        assert!(rig.e.hand().is_none());
        rig.did();
        rig.tap(Button::A);
        assert!(taps(&mut rig));
        // A wakes the camera itself, and only that.
        rig.run(REST_SECS + 1.0);
        rig.e.part_gone(Node::Ir, rig.now);
        rig.wait(1.0);
        rig.did();
        rig.tap(Button::A);
        let wakes = [cmd(ShellCommand::Wake), Out::Park, Out::Rumble(40)];
        assert_eq!(rig.did(), wakes);
        rig.run(0.1);
        assert!(rig.e.hand().is_some());
    }

    #[test]
    fn a_game_controllers_buttons_navigate_catostv() {
        let mut rig = Rig::new(with_profile(Builtin::Game), in_shell());
        // Held sideways, the D-pad is under the left thumb: its right end is
        // up.
        rig.tap(Button::Right);
        rig.tap(Button::Two);
        rig.tap(Button::A);
        assert_eq!(
            rig.did(),
            [
                ShellCommand::NavUp,
                ShellCommand::NavOk,
                ShellCommand::NavBack
            ]
            .map(cmd)
        );
        // With a Nunchuk it is held upright.
        rig.e.extension(Extension::Nunchuk, rig.now);
        rig.tap(Button::Right);
        assert_eq!(rig.did(), vec![cmd(ShellCommand::NavRight)]);
    }

    // --------------------------------------------------------- apps

    /// Every app that is not made for a mouse, and one that is.
    fn apps() -> [Screen; 3] {
        [in_app("vlc", false), in_app("firefox", true), on_android()]
    }

    #[test]
    fn without_the_hand_an_app_gets_a_remotes_keys() {
        for (screen, keys) in [
            (on_android(), [KEY_UP, KEY_ENTER, KEY_BACK, KEY_MENU]),
            (
                in_app("vlc", false),
                [KEY_UP, KEY_ENTER, KEY_ESC, KEY_COMPOSE],
            ),
            // CatosTV's own apps have their options on F2.
            (
                in_app("cattube", false),
                [KEY_UP, KEY_ENTER, KEY_ESC, KEY_F2],
            ),
        ] {
            let note = format!("{:?}", screen.app);
            let mut rig = Rig::new(Config::default(), screen);
            rig.room.off = true;
            rig.run(0.5);
            for b in [Button::Up, Button::A, Button::B, Button::One] {
                rig.tap(b);
            }
            let want: Vec<Out> = keys.into_iter().flat_map(key).collect();
            assert_eq!(rig.all(), want, "{note}");
            // Held is held: the app's own long press and repeat.
            rig.down(Button::A);
            rig.wait(2.0);
            assert_eq!(rig.did(), key(KEY_ENTER)[..1], "{note}");
            rig.up(Button::A);
            assert_eq!(rig.did(), key(KEY_ENTER)[1..], "{note}");
        }
    }

    #[test]
    fn the_hand_is_a_finger_in_every_app() {
        for screen in apps() {
            let note = format!("{:?}", screen.app);
            let android = screen.front == Front::Android;
            let mut rig = Rig::new(Config::default(), screen);
            rig.point(0.4, 0.5);
            let hand = rig.e.hand().expect(&note);
            let all = rig.all();
            assert!(
                all.iter()
                    .any(|o| matches!(o, Out::Hand(Some(h)) if !h.pressed && !h.opens)),
                "{note}"
            );
            // Android would draw a pointer of its own.
            assert_eq!(moves(&all) == 0, android, "{note}");
            rig.tap(Button::A);
            assert!(taps(&mut rig), "{note}");

            // It stays down for as long as the button, and where it came
            // down: that is a long press.
            rig.down(Button::A);
            let all = rig.all();
            assert_eq!(all[0], Out::Finger(Some((hand.x, hand.y))), "{note}");
            assert!(matches!(
                all[1..],
                [Out::Hand(Some(HandState {
                    pressed: true,
                    holds: false,
                    ..
                }))]
            ));
            for i in 0..8 {
                // Nobody holds a remote quite still.
                rig.point(0.4 + 0.012 * f64::from(i % 2), 0.5);
            }
            assert_eq!(rig.did(), vec![], "{note}");
            // Moved on purpose it takes along what it touches.
            rig.point(0.7, 0.3);
            let drags = rig.all();
            let last = drags.iter().rev().find_map(|o| match o {
                Out::Finger(at) => *at,
                _ => None,
            });
            let hand = rig.e.hand().expect(&note);
            assert!((hand.x - 0.7).abs() < 0.03, "{note} {hand:?}");
            assert_eq!(last, Some((hand.x, hand.y)), "{note}");
            assert!(
                drags
                    .iter()
                    .any(|o| matches!(o, Out::Hand(Some(h)) if h.holds))
            );
            rig.up(Button::A);
            assert_eq!(rig.did(), vec![Out::Finger(None)], "{note}");
            assert!(matches!(
                rig.e.look,
                Some(HandState {
                    pressed: false,
                    holds: false,
                    ..
                })
            ));

            // The other buttons: options and Back.
            rig.tap(Button::One);
            let want = match android {
                true => key(KEY_MENU),
                false => click(MouseButton::Right),
            };
            assert_eq!(rig.did(), want, "{note}");
            rig.tap(Button::B);
            assert_eq!(rig.did(), key(if android { KEY_BACK } else { KEY_ESC }));
            // It points beside the screen: whatever it holds is let go of.
            rig.down(Button::A);
            rig.did();
            rig.r.yaw = 1.2;
            rig.run(1.0);
            let did = rig.did();
            assert_eq!(did[0], Out::Lost, "{note}");
            assert_eq!(did[1..], if android { vec![] } else { vec![Out::Park] });
            rig.up(Button::A);
            assert_eq!(rig.did(), vec![], "{note}");
        }
        // CatosTV's own apps have their options on F2, hand or not.
        let mut rig = Rig::new(Config::default(), in_app("cattube", false));
        rig.point(0.5, 0.5);
        rig.did();
        rig.tap(Button::One);
        assert_eq!(rig.did(), key(KEY_F2));
    }

    /// As on Home: whoever takes the D-pad has no hand until the remote is
    /// moved on purpose, and A is OK meanwhile.
    #[test]
    fn the_d_pad_takes_over_in_an_app_too() {
        for screen in [in_app("vlc", false), on_android()] {
            let mut rig = Rig::new(Config::default(), screen);
            rig.point(0.5, 0.5);
            rig.all();
            rig.tap(Button::Down);
            let all = rig.all();
            assert_eq!(all[0], Out::Hand(None));
            assert_eq!(all[all.len() - 2..], key(crate::cursor::KEY_DOWN));
            rig.tap(Button::A);
            assert_eq!(rig.did(), key(KEY_ENTER));
            rig.point(0.52, 0.5);
            assert!(rig.e.hand().is_none(), "only trembling");
            rig.did();
            rig.point(0.7, 0.5);
            assert!(rig.e.hand().is_some());
            rig.did();
            rig.tap(Button::A);
            assert!(taps(&mut rig));
            // The same in the next app.
            rig.tap(Button::Down);
            rig.show(in_app("stremio", false));
            rig.run(0.5);
            assert!(rig.e.hand().is_none());
        }
        // On a website the D-pad scrolls, and OK would press nothing.
        let mut rig = Rig::new(Config::default(), in_app("firefox", true));
        rig.point(0.5, 0.5);
        rig.did();
        rig.tap(Button::Down);
        assert_eq!(rig.did(), key(crate::cursor::KEY_DOWN));
        assert!(rig.e.hand().is_some());
        rig.tap(Button::A);
        assert!(taps(&mut rig));
    }

    /// Home's pages move with the hand that holds them, and what it pressed
    /// first is not opened.
    #[test]
    fn holding_a_moves_catostvs_pages() {
        let mut rig = Rig::new(Config::default(), in_shell());
        rig.point(0.5, 0.7);
        let from = rig.e.hand().unwrap();
        rig.all();
        rig.down(Button::A);
        rig.point(0.5, 0.3);
        let to = rig.e.hand().unwrap();
        assert!(matches!(rig.e.look, Some(HandState { holds: true, .. })));
        // Long enough for the options, if it had not moved.
        rig.run(LONG_PRESS_SECS);
        rig.up(Button::A);
        let did = rig.did();
        let (mut x, mut y) = (0.0, 0.0);
        for o in &did[..did.len() - 1] {
            let Out::Drag { dx, dy } = o else {
                panic!("{o:?}");
            };
            (x, y) = (x + dx, y + dy);
        }
        assert!((x - (to.x - from.x)).abs() < 1e-9 && (y - (to.y - from.y)).abs() < 1e-9);
        assert_eq!(did.last(), Some(&Out::DragEnd));
    }

    /// What is dragged scrolls where it was taken hold of: nothing that the
    /// hand passes on its way is pointed at.
    #[test]
    fn the_pointer_stays_where_something_is_dragged() {
        for (config, screen, button) in [
            (Config::default(), in_shell(), Button::A),
            (Config::default(), in_app("firefox", true), Button::A),
            (
                with_profile(Builtin::Pointer),
                in_app("firefox", true),
                Button::B,
            ),
        ] {
            let note = format!("{:?} {button:?}", screen.app);
            let mut rig = Rig::new(config, screen);
            rig.point(0.5, 0.7);
            rig.all();
            rig.down(button);
            for (x, y) in [(0.45, 0.6), (0.4, 0.5), (0.3, 0.3)] {
                rig.point(x, y);
            }
            let all = rig.all();
            let hand = rig.e.hand().unwrap();
            let shown = all.iter().rev().find_map(|o| match o {
                Out::Hand(Some(h)) => Some((h.x, h.y)),
                _ => None,
            });
            assert_eq!(shown, Some((hand.x, hand.y)), "{note}");
            let drags = |o: &Out| matches!(o, Out::Drag { .. } | Out::Finger(Some(_)));
            let begun = all.iter().position(drags).unwrap();
            assert!(all.iter().filter(|o| drags(o)).count() > 2, "{note}");
            assert_eq!(moves(&all[begun..]), 0, "{note}");
            rig.up(button);
            let (x, y) = (hand.x, hand.y);
            assert_eq!(rig.pointer().last(), Some(&Out::Move { x, y }), "{note}");
        }
        // Somebody drags with the mouse's button: that is the pointer itself.
        let mut rig = Rig::new(with_profile(Builtin::Pointer), in_app("firefox", true));
        rig.point(0.5, 0.7);
        rig.all();
        rig.down(Button::A);
        rig.point(0.3, 0.3);
        assert!(moves(&rig.all()) > 5);
    }

    /// The setting for apps: their own pointer instead of the hand. In Android
    /// there is none.
    #[test]
    fn the_hand_can_leave_apps_their_own_pointer() {
        let mut c = Config::default();
        c.pointer.look = HandLook::Never;
        for (screen, shown) in [
            (in_shell(), true),
            (in_app("vlc", false), false),
            (on_android(), true),
        ] {
            let mut rig = Rig::new(c.clone(), screen);
            rig.point(0.5, 0.5);
            assert!(rig.e.hand().is_some());
            let all = rig.all();
            assert_eq!(all.iter().any(|o| matches!(o, Out::Hand(_))), shown);
            assert!(shown || moves(&all) > 0);
        }
    }

    #[test]
    fn the_pointer_is_never_left_lying_on_the_picture() {
        // From CatosTV into Android, which would draw one there.
        let mut rig = Rig::new(Config::default(), in_shell());
        rig.point(0.5, 0.5);
        rig.all();
        rig.show(on_android());
        assert_eq!(rig.pointer(), vec![Out::Park]);
        assert!(rig.e.hand().is_some());
        // Also when it was resting there.
        rig.show(in_shell());
        rig.run(0.5);
        rig.wait(IDLE_SECS + 1.0);
        rig.all();
        rig.show(in_app("vlc", false));
        assert_eq!(rig.all(), vec![Out::Park]);
        // Pointing elsewhere, and after the D-pad.
        rig.point(0.45, 0.5);
        rig.all();
        rig.r.yaw = 1.2;
        rig.run(1.0);
        assert_eq!(rig.did(), vec![Out::Park]);
        rig.point(0.4, 0.5);
        rig.all();
        rig.tap(Button::Up);
        assert_eq!(rig.pointer()[0], Out::Park);
        rig.run(1.0);
        assert_eq!(rig.all(), vec![]);
        // It was hidden in CatosTV, and an app opens that may have it.
        rig.show(in_shell());
        rig.point(0.5, 0.5);
        rig.r.yaw = 1.2;
        rig.run(1.0);
        rig.all();
        rig.show(in_app("firefox", true));
        assert_eq!(rig.all(), vec![Out::Park]);
        rig.point(0.5, 0.5);
        assert!(rig.e.hand().is_some());
    }

    #[test]
    fn nothing_is_pressed_or_dragged_where_nobody_points() {
        let mut rig = Rig::new(with_profile(Builtin::Pointer), in_app("firefox", false));
        rig.point(0.5, 0.5);
        rig.all();
        // Something is dragged, and the remote points elsewhere: let go of
        // it first, or it would be dragged to where the pointer rests.
        rig.down(Button::A);
        rig.r.yaw = 1.2;
        rig.run(1.0);
        let [down, up] = click(MouseButton::Left);
        assert_eq!(rig.did(), vec![down, up, Out::Park]);
        rig.up(Button::A);
        // On somebody's lap.
        rig.tap(Button::A);
        rig.tap(Button::Two);
        assert_eq!(rig.did(), vec![]);
        // The same with a page that is held.
        rig.point(0.5, 0.5);
        rig.down(Button::B);
        rig.point(0.5, 0.7);
        assert!(rig.all().iter().any(|o| matches!(o, Out::Drag { .. })));
        rig.r.yaw = 1.2;
        rig.run(1.0);
        assert_eq!(rig.did(), vec![Out::DragEnd, Out::Park]);
        // The hand comes back somewhere else: the page stays where it is.
        rig.point(0.2, 0.2);
        let far: f64 = (rig.all().iter())
            .map(|o| match o {
                Out::Drag { dx, dy } => dx.abs() + dy.abs(),
                _ => 0.0,
            })
            .sum();
        assert!(far < 0.1, "{far}");
        rig.up(Button::B);
        assert!(!rig.did().iter().any(|o| matches!(o, Out::Key { .. })));
        // Without a sensor bar the first click brings the pointer.
        let mut rig = Rig::new(with_profile(Builtin::Pointer), in_app("firefox", false));
        rig.room.off = true;
        rig.run(0.5);
        rig.tap(Button::A);
        assert_eq!(rig.pointer(), vec![Out::Move { x: 0.5, y: 0.5 }]);
        rig.tap(Button::A);
        assert_eq!(rig.did(), click(MouseButton::Left));
    }

    #[test]
    fn pointer_and_mouse_is_complete_without_a_sensor_bar() {
        for screen in [in_app("firefox", false), on_android()] {
            let about = format!("{:?}", screen.front);
            let android = screen.front == Front::Android;
            let mut rig = Rig::new(with_profile(Builtin::Pointer), screen);
            rig.room.off = true;
            rig.run(0.5);
            assert_eq!(rig.all(), vec![]);
            rig.tap(Button::A);
            let place = Out::Move { x: 0.5, y: 0.5 };
            assert_eq!(rig.pointer(), if android { vec![] } else { vec![place] });
            assert!(rig.e.hand().is_some(), "{about}");
            // All of the D-pad moves it: with half of it scrolling there
            // would be no way up.
            the_d_pad_moves_the_pointer(&mut rig, &about);
            rig.all();
            rig.tap(Button::A);
            match android {
                true => assert!(taps(&mut rig)),
                false => assert_eq!(rig.did(), click(MouseButton::Left)),
            }
            rig.tap(Button::Two);
            let options = match android {
                true => key(KEY_MENU),
                false => click(MouseButton::Right),
            };
            assert_eq!(rig.did(), options);
            // The page is scrolled with B, like by hand.
            let from = rig.e.hand().unwrap().y;
            rig.down(Button::B);
            rig.down(Button::Up);
            rig.run(0.5);
            rig.up(Button::Up);
            rig.up(Button::B);
            let did = rig.did();
            let up = |o: &Out| match o {
                Out::Drag { dy, .. } => *dy < 0.0,
                Out::Finger(Some((_, y))) => *y < from,
                _ => false,
            };
            assert!(did.iter().any(up), "{did:?}");
            let end = if android {
                Out::Finger(None)
            } else {
                Out::DragEnd
            };
            assert_eq!(did.last(), Some(&end));
            assert_eq!(still_down(&did), Vec::<String>::new());
            // With a bar in view the D-pad scrolls. (Android has no wheel.)
            rig.room.off = false;
            rig.point(0.5, 0.5);
            rig.all();
            rig.tap(Button::Up);
            let scrolls = match android {
                true => key(KEY_UP).to_vec(),
                false => vec![Out::Wheel(1)],
            };
            assert_eq!(rig.did(), scrolls);
        }
        // Buttons that scroll next to a D-pad with arrows go on scrolling.
        let mut c = with_profile(Builtin::Pointer);
        let p = c.get_mut("pointer").unwrap();
        for (b, arrow, other, scroll) in [
            (Button::Up, Action::Up, Button::Plus, Action::ScrollUp),
            (
                Button::Down,
                Action::Down,
                Button::Minus,
                Action::ScrollDown,
            ),
        ] {
            p.assign(Trigger::press(&[b]), arrow, true);
            p.assign(Trigger::press(&[other]), scroll, true);
        }
        let mut rig = Rig::new(c, in_app("firefox", false));
        rig.room.off = true;
        rig.tap(Button::A);
        the_d_pad_moves_the_pointer(&mut rig, "with arrows");
        rig.all();
        rig.tap(Button::Plus);
        rig.tap(Button::Minus);
        assert_eq!(rig.did(), vec![Out::Wheel(1), Out::Wheel(-1)]);
    }

    /// Android's own screens are made for a D-pad: it is only taken for the
    /// pointer where the profile leaves no other use for it.
    #[test]
    fn a_d_pad_that_navigates_does_so_on_android() {
        let mut c = Config::default();
        c.get_mut("standard").unwrap().hand = Hand::Always;
        let mut rig = Rig::new(c, on_android());
        rig.room.off = true;
        rig.run(0.5);
        rig.tap(Button::Up);
        rig.tap(Button::B);
        rig.tap(Button::A);
        let did = rig.did();
        assert_eq!(did[..2], key(KEY_UP));
        assert_eq!(did.len(), 6);
        assert!(did.iter().all(|o| matches!(o, Out::Key { .. })), "{did:?}");
    }

    #[test]
    fn mouse_mode_without_a_sensor_bar_works_like_with_any_remote() {
        let mut rig = Rig::new(Config::default(), in_app("firefox", true));
        rig.room.off = true;
        rig.run(0.5);
        assert_eq!(rig.all(), vec![]);
        assert!(!rig.e.points());
        // The first press shows where the pointer is instead of pressing
        // something unseen.
        rig.tap(Button::A);
        assert_eq!(rig.pointer(), vec![Out::Move { x: 0.5, y: 0.5 }]);
        rig.down(Button::Right);
        rig.wait(1.0);
        rig.up(Button::Right);
        let x = rig.e.hand().unwrap().x;
        assert!((0.6..0.9).contains(&x), "{x}");
        assert!(!rig.did().iter().any(|o| matches!(o, Out::Key { .. })));
        rig.tap(Button::A);
        assert!(taps(&mut rig));
        rig.tap(Button::B);
        assert_eq!(rig.did(), vec![Out::MouseEnds]);
        // Home does not show a hand that nothing points with.
        rig.show(in_shell());
        rig.wait(0.1);
        assert!(rig.e.hand().is_none());
        // A lamp is no sensor bar, nor are two on top of each other.
        for lamps in [
            vec![[0.4, 0.3, 0.0]],
            vec![[0.4, 0.1, 0.0], [0.4, 0.5, 0.0]],
        ] {
            rig.room.others = lamps;
            rig.run(1.0);
            assert!(rig.e.tracker().signal().0 > 0);
            assert!(!rig.e.points(), "{:?}", rig.room.others);
        }
        rig.room.others.clear();
        // Once it saw a bar, the arrows are arrows.
        rig.room.off = false;
        rig.show(in_app("firefox", true));
        rig.point(0.5, 0.5);
        assert!(rig.e.points());
        rig.all();
        rig.tap(Button::Up);
        assert_eq!(rig.did(), key(KEY_UP));
    }

    /// Battery bars switch themselves off, others lose their power with the
    /// TV: who turns mouse mode on with the D-pad then gets to use it.
    #[test]
    fn the_keyboard_takes_no_hand_away() {
        let keyboard = Some(("HDMI-A-1".to_string(), [0.2, 0.6, 0.8, 1.0]));
        for mouse in [false, true] {
            let before = in_app("firefox", mouse);
            let open = Screen {
                keyboard: keyboard.clone(),
                ..in_app("firefox", false)
            };
            let mut rig = Rig::new(Config::default(), before.clone());
            rig.point(0.5, 0.7);
            for screen in [open.clone(), before.clone(), open.clone()] {
                rig.all();
                rig.show(screen);
                assert_eq!(rig.pointer(), vec![], "{mouse}");
                assert!(rig.e.hand().is_some(), "{mouse}");
                rig.tap(Button::A);
                assert!(taps(&mut rig), "{mouse}");
            }
            // B is Back there, never the end of mouse mode.
            rig.tap(Button::B);
            assert_eq!(rig.did(), key(KEY_ESC));
        }
        // What is held while it opens stays held: another hand may have
        // opened it.
        let mut rig = Rig::new(Config::default(), in_app("firefox", false));
        rig.point(0.5, 0.3);
        rig.down(Button::A);
        rig.all();
        rig.show(Screen {
            keyboard: keyboard.clone(),
            ..in_app("firefox", false)
        });
        assert_eq!(rig.did(), vec![]);
        rig.up(Button::A);
        assert_eq!(rig.did(), vec![Out::Finger(None)]);
        // The arrows that move the pointer in mouse mode move on the keys.
        let mut rig = Rig::new(Config::default(), in_app("firefox", true));
        rig.room.off = true;
        rig.run(0.5);
        rig.tap(Button::Right);
        assert!(rig.e.hand().is_some());
        rig.show(Screen {
            keyboard,
            ..in_app("firefox", false)
        });
        assert!(rig.e.hand().is_none());
        rig.all();
        rig.tap(Button::Right);
        rig.tap(Button::A);
        assert_eq!(rig.did(), [key(KEY_RIGHT), key(KEY_ENTER)].concat());
        rig.show(in_app("firefox", true));
        rig.tap(Button::Right);
        assert!(rig.e.hand().is_some());
        assert_eq!(rig.did(), vec![]);
    }

    #[test]
    fn a_button_can_open_the_keyboard_over_an_app() {
        let mut c = Config::default();
        let bindings = &mut c.get_mut("standard").unwrap().bindings;
        bindings.retain(|b| b.trigger != Trigger::press(&[Button::One]));
        bindings.push(Binding {
            trigger: Trigger::press(&[Button::One]),
            action: Action::Keyboard,
        });
        for (screen, opens) in [
            (in_app("firefox", false), true),
            (on_android(), true),
            (in_shell(), false),
        ] {
            let mut rig = Rig::new(c.clone(), screen);
            rig.tap(Button::One);
            assert_eq!(rig.did().contains(&Out::Keyboard), opens);
        }
    }

    #[test]
    fn mouse_mode_goes_by_what_the_remote_does_now() {
        let mut rig = Rig::new(Config::default(), in_shell());
        let steers = |rig: &mut Rig| {
            rig.all();
            rig.tap(Button::Right);
            let arrow = rig.did().iter().any(|o| matches!(o, Out::Key { .. }));
            assert_eq!(arrow, rig.e.points());
            !arrow
        };
        rig.point(0.5, 0.5);
        assert!(rig.e.points());
        // Lowered for a moment, as people do while an app opens.
        rig.room.off = true;
        rig.run(20.0);
        assert!(rig.e.points());
        rig.show(in_app("firefox", true));
        assert!(!steers(&mut rig));
        // The arrows don't change their meaning in the middle of an app.
        rig.wait(600.0);
        assert!(!steers(&mut rig));
        rig.show(in_shell());
        rig.tap(Button::B);
        assert!(!rig.e.points(), "not seen for long");

        // The bar goes off, and somebody goes on with the D-pad.
        rig.room.off = false;
        rig.point(0.5, 0.5);
        rig.room.off = true;
        rig.run(1.0);
        rig.tap(Button::Down);
        assert!(!rig.e.points());
        rig.show(in_app("firefox", true));
        assert!(steers(&mut rig), "it shows where the pointer is");
        assert!(steers(&mut rig));
        rig.tap(Button::B);
        assert_eq!(rig.did(), vec![Out::MouseEnds]);

        // With the bar in view the D-pad changes nothing, and seeing it in
        // the app is enough.
        rig.room.off = false;
        rig.show(in_shell());
        rig.point(0.5, 0.5);
        rig.tap(Button::Down);
        rig.run(1.0);
        assert!(rig.e.points());
        rig.show(in_app("firefox", true));
        assert!(!steers(&mut rig));
        rig.show(in_shell());
        rig.room.off = true;
        rig.run(1.0);
        rig.tap(Button::Down);
        rig.show(in_app("firefox", true));
        assert!(steers(&mut rig));
        rig.room.off = false;
        rig.point(0.4, 0.4);
        assert!(!steers(&mut rig));

        // The time counts in an app without the hand, too: mouse mode may be
        // switched on in the middle of it.
        rig.show(in_app("firefox", false));
        rig.room.off = true;
        rig.run(1.0);
        rig.wait(BAR_SECS);
        rig.show(in_app("firefox", true));
        assert!(steers(&mut rig));
    }

    /// The pointer goes where the arrows say, all four ways.
    fn the_d_pad_moves_the_pointer(rig: &mut Rig, about: &str) {
        for (b, x, y) in [
            (Button::Right, 1.0, 0.0),
            (Button::Up, 0.0, -1.0),
            (Button::Left, -1.0, 0.0),
            (Button::Down, 0.0, 1.0),
        ] {
            let from = rig.e.hand().expect(about);
            rig.down(b);
            rig.run(0.4);
            rig.up(b);
            rig.run(1.0);
            let to = rig.e.hand().expect(about);
            let (dx, dy) = (to.x - from.x, to.y - from.y);
            assert!(dx * x + dy * y > 0.02, "{about}, {b:?}: {dx} {dy}");
            // (The jitter filter lets it lag a little.)
            assert!((dx * y + dy * x).abs() < 0.01, "{about}, {b:?}: {dx} {dy}");
        }
    }

    /// To the camera a lamp or the sun in the window is a light like those of
    /// the sensor bar.
    #[test]
    fn a_lamp_does_not_take_the_pointer_from_the_d_pad() {
        // In the middle, further up, and so far to the side that the hand
        // would be beside the screen.
        for lamp in [[0.0, 0.0, 0.0], [0.4, 0.3, 0.0], [0.8, 0.0, 0.0]] {
            let mut rig = Rig::new(Config::default(), in_shell());
            rig.room.off = true;
            rig.room.others = vec![lamp];
            rig.run(0.5);
            assert_eq!(rig.e.tracker().signal(), (1, true), "the best guess");
            rig.show(in_app("firefox", true));
            rig.run(1.0);
            assert!(!rig.e.points() && !rig.e.sees_bar());
            // A shows the pointer where the lamp doesn't.
            if rig.e.hand().is_none() {
                rig.tap(Button::A);
            }
            the_d_pad_moves_the_pointer(&mut rig, &format!("{lamp:?}"));
            // It stays there however the remote is held meanwhile.
            let at = rig.e.hand().unwrap();
            rig.r.yaw += 0.1;
            rig.run(0.5);
            let still = rig.e.hand().unwrap();
            assert_eq!((still.x, still.y), (at.x, at.y));
            rig.all();
            rig.tap(Button::A);
            assert!(taps(&mut rig));
            // While nobody touches it, there is nothing to do.
            rig.wait(10.0);
            assert_eq!(rig.e.next_deadline(), None, "{lamp:?}");
            // Two lights are a sensor bar: that one has the last word.
            rig.room.others.clear();
            rig.room.off = false;
            rig.point(0.3, 0.6);
            let p = rig.e.hand().unwrap();
            assert!(
                (p.x - 0.3).abs() < 0.03 && (p.y - 0.6).abs() < 0.05,
                "{p:?}"
            );
            assert!(rig.e.points() && rig.e.sees_bar());
            // And one of them is enough from now on.
            rig.room.covered = Some(0);
            rig.run(0.1);
            assert!(rig.e.sees_bar());
        }
    }

    #[test]
    fn a_lamp_is_no_sensor_bar_just_because_there_was_one() {
        let mut rig = Rig::new(Config::default(), in_shell());
        rig.room.others = vec![[0.5, 0.2, 0.0]];
        rig.point(0.5, 0.5);
        assert!(rig.e.sees_bar());
        // It goes off, and somebody goes on with the D-pad.
        rig.room.off = true;
        rig.run(1.0);
        assert_eq!(rig.e.tracker().signal().0, 1);
        assert!(!rig.e.sees_bar());
        assert!(rig.e.points(), "it may only be out of view");
        rig.tap(Button::Down);
        rig.run(0.1);
        assert!(!rig.e.points());
        rig.show(in_app("firefox", true));
        rig.run(0.5);
        the_d_pad_moves_the_pointer(&mut rig, "off");
        rig.all();
        rig.tap(Button::B);
        assert_eq!(rig.did(), vec![Out::MouseEnds]);

        // Nothing is in view for a moment, and then the lamp.
        let mut rig = Rig::new(Config::default(), in_shell());
        rig.point(0.5, 0.5);
        rig.room.off = true;
        rig.run(0.5);
        assert_eq!(rig.e.tracker().signal(), (0, false));
        rig.room.others = vec![[0.5, 0.2, 0.0]];
        rig.run(0.1);
        assert_eq!(rig.e.tracker().signal(), (1, true));
        assert!(!rig.e.sees_bar());
    }

    #[test]
    fn one_end_of_the_bar_is_enough_once_both_were_seen() {
        let mut rig = Rig::new(Config::default(), in_shell());
        rig.point(0.5, 0.5);
        // Something stands before one end.
        for end in [0, 1] {
            rig.room.covered = Some(end);
            rig.point(0.3, 0.4);
            rig.point(0.7, 0.6);
            assert_eq!(rig.e.tracker().signal(), (1, true));
            assert!(rig.e.sees_bar(), "end {end} is covered");
            rig.room.covered = None;
            rig.point(0.5, 0.5);
        }
        // A flick of the wrist takes it far across the picture.
        rig.room.covered = Some(0);
        rig.run(0.1);
        for far in [0.2, -0.3, 0.1] {
            rig.r.yaw += far;
            rig.run(0.1);
            assert!(rig.e.sees_bar(), "{far}");
        }
        // With a lamp in view it could be that one.
        rig.room.others = vec![[0.5, 0.2, 0.0]];
        rig.room.covered = None;
        rig.run(0.1);
        rig.room.off = true;
        rig.run(0.1);
        assert_eq!(rig.e.tracker().signal(), (1, true));
        assert!(!rig.e.sees_bar());
        // Lowered for a moment.
        rig.room = Room::default();
        rig.point(0.5, 0.5);
        rig.room.covered = Some(0);
        rig.run(0.1);
        rig.r.yaw += 1.0;
        rig.run(1.0);
        assert!(!rig.e.sees_bar());
        rig.r.yaw -= 1.0;
        rig.run(0.1);
        assert!(rig.e.sees_bar());
        // But not for ever: it may be a lamp after all.
        rig.run(70.0);
        assert_eq!(rig.e.tracker().signal(), (1, true));
        assert!(!rig.e.sees_bar());

        // It was never more than one: the hand follows it until the arrows
        // are used, and again on the next screen.
        let mut rig = Rig::new(Config::default(), in_app("firefox", true));
        rig.room.covered = Some(0);
        rig.point(0.5, 0.5);
        let from = rig.e.hand().unwrap().x;
        rig.point(0.7, 0.5);
        assert!(rig.e.hand().unwrap().x > from + 0.1);
        rig.tap(Button::Left);
        rig.run(0.5);
        let from = rig.e.hand().unwrap().x;
        rig.point(0.5, 0.5);
        assert_eq!(rig.e.hand().unwrap().x, from);
        rig.show(in_shell());
        rig.point(0.49, 0.5);
        let from = rig.e.hand().unwrap().x;
        rig.point(0.7, 0.5);
        assert!(rig.e.hand().unwrap().x > from + 0.1);
    }

    #[test]
    fn a_stick_for_the_hand_counts_while_it_is_there() {
        let mut c = Config::default();
        c.get_mut("standard").unwrap().stick = StickUse::Pointer;
        let mut rig = Rig::new(c, in_app("firefox", true));
        rig.e.extension(Extension::Nunchuk, rig.now);
        assert!(rig.e.points());
        rig.tap(Button::Up);
        assert_eq!(rig.did(), key(KEY_UP));
        // It moves the hand with a lamp in view, too.
        rig.room.off = true;
        rig.room.others = vec![[0.0, 0.0, 0.0]];
        rig.run(0.5);
        let from = rig.e.hand().unwrap().x;
        rig.stick(90, 0);
        rig.run(0.5);
        rig.stick(0, 0);
        assert!(rig.e.hand().unwrap().x > from + 0.1);
        rig.room.others.clear();
        rig.run(0.5);
        rig.all();
        // Without the Nunchuk only the arrows are left to move it.
        rig.e.extension(Extension::None, rig.now);
        assert!(!rig.e.points());
        rig.tap(Button::Up);
        assert_eq!(rig.did(), vec![]);
        assert!(rig.e.hand().is_some());
    }

    #[test]
    fn scrolling_by_hand() {
        let mut rig = Rig::new(with_profile(Builtin::Pointer), in_app("firefox", true));
        rig.point(0.5, 0.5);
        rig.all();
        // A short press is Back.
        rig.tap(Button::B);
        assert_eq!(rig.did(), key(KEY_ESC));
        // With a tremor too, but not when it was held for long.
        rig.down(Button::B);
        rig.run(1.0);
        rig.up(Button::B);
        assert_eq!(rig.did(), vec![]);
        // The page goes as far as the hand.
        let from = rig.e.hand().unwrap().y;
        rig.down(Button::B);
        rig.point(0.5, 0.8);
        rig.up(Button::B);
        let to = rig.e.hand().unwrap().y;
        let did = rig.did();
        let dragged: f64 = did
            .iter()
            .filter_map(|o| match o {
                Out::Drag { dy, .. } => Some(*dy),
                _ => None,
            })
            .sum();
        assert!((dragged - (to - from)).abs() < 0.03, "{dragged}");
        assert_eq!(did.last(), Some(&Out::DragEnd));
        assert!(!did.iter().any(|o| matches!(o, Out::Key { .. })));
        // The wheel buttons repeat.
        rig.down(Button::Up);
        rig.wait(1.0);
        rig.up(Button::Up);
        let n = rig.did().iter().filter(|o| **o == Out::Wheel(1)).count();
        assert!((8..=12).contains(&n), "{n}");
    }

    #[test]
    fn sticks_navigate_scroll_and_point() {
        let mut rig = Rig::new(Config::default(), in_shell());
        rig.e.extension(Extension::Nunchuk, rig.now);
        rig.stick(0, 90);
        rig.wait(REPEAT_DELAY + 0.05);
        assert_eq!(rig.did(), vec![cmd(ShellCommand::NavUp); 2]);
        // Not quite back in the middle is not a new direction.
        rig.stick(10, 45);
        rig.wait(1.0);
        rig.all();
        rig.stick(0, 0);
        rig.wait(1.0);
        assert_eq!(rig.did(), vec![]);
        // Held while an app comes to the front: nothing until it was back.
        rig.stick(90, 0);
        rig.all();
        rig.show(on_android());
        rig.stick(92, 0);
        rig.wait(1.0);
        assert_eq!(rig.did(), vec![]);
        rig.stick(0, 0);
        rig.stick(90, 0);
        rig.stick(0, 0);
        assert_eq!(rig.did(), key(crate::cursor::KEY_RIGHT));

        // Scrolling: up is up, faster further out.
        let mut rig = Rig::new(with_profile(Builtin::Pointer), in_app("firefox", true));
        rig.e.extension(Extension::Nunchuk, rig.now);
        rig.stick(0, 100);
        rig.wait(1.0);
        rig.stick(0, 0);
        rig.wait(0.5);
        let up: i32 = rig
            .did()
            .iter()
            .map(|o| match o {
                Out::Wheel(n) => *n,
                other => panic!("{other:?}"),
            })
            .sum();
        assert!((8..=16).contains(&up), "{up}");
        assert_eq!(rig.e.next_deadline(), None);

        // A stick can move the hand when there is no sensor bar.
        let mut c = Config::default();
        c.get_mut("standard").unwrap().stick = StickUse::Pointer;
        let mut rig = Rig::new(c, in_shell());
        rig.e.extension(Extension::Nunchuk, rig.now);
        rig.stick(100, 0);
        rig.wait(0.5);
        rig.stick(0, 0);
        let hand = rig.e.hand().unwrap();
        assert!(hand.x > 0.6 && hand.source == Source::Stick, "{hand:?}");
        rig.all();
        rig.tap(Button::A);
        assert_eq!(rig.did(), click(MouseButton::Left));
    }

    #[test]
    fn a_game_gets_a_controller() {
        // It is there before the game starts, and only for who wants one.
        let mut c = Config::default();
        assert!(!Rig::new(c.clone(), in_shell()).e.pad_wanted());
        c.apps
            .insert("retroarch".into(), Builtin::Game.id().to_string());
        assert!(Rig::new(c, in_shell()).e.pad_wanted());

        let mut rig = Rig::new(with_profile(Builtin::Game), in_app("retroarch", false));
        assert!(rig.e.pad_wanted());
        rig.down(Button::Two);
        rig.down(Button::Right);
        let pad = |button, down| Out::Pad { button, down };
        assert_eq!(
            rig.did(),
            vec![pad(PadButton::A, true), pad(PadButton::Up, true)]
        );
        rig.up(Button::Two);
        rig.up(Button::Right);
        assert_eq!(
            rig.did(),
            vec![pad(PadButton::A, false), pad(PadButton::Up, false)]
        );
        // Classic Controller: both sticks and the shoulder buttons.
        rig.e.extension(Extension::Classic, rig.now);
        for (code, v) in [(0x12, 30), (0x15, -30), (0x17, 62)] {
            rig.outs.extend(rig.e.axis(Node::Classic, code, v, rig.now));
        }
        let axes: Vec<Out> = rig.did();
        assert_eq!(
            axes,
            vec![
                Out::PadAxis {
                    axis: PadAxis::LeftX,
                    value: 1.0
                },
                Out::PadAxis {
                    axis: PadAxis::RightY,
                    value: 1.0
                },
                Out::PadAxis {
                    axis: PadAxis::LeftTrigger,
                    value: 1.0
                },
            ]
        );
        // Unplugged with the stick pushed: it is let go of.
        rig.outs = axes;
        rig.outs.extend(rig.e.extension(Extension::None, rig.now));
        assert_eq!(still_down(&rig.all()), Vec::<String>::new());
    }

    #[test]
    fn hands_off_leaves_the_app_alone_but_not_catostv() {
        let mut rig = Rig::new(with_profile(Builtin::HandsOff), in_app("dolphin-emu", true));
        assert!(rig.e.hands_off());
        assert!(!rig.e.camera_wanted(rig.now));
        rig.tap(Button::A);
        rig.tap(Button::Home);
        assert_eq!(rig.all(), vec![]);
        // The way Home that no profile can take away.
        rig.down(Button::Home);
        rig.wait(WAY_HOME_SECS + 0.1);
        assert_eq!(rig.did(), vec![Out::Home]);
        rig.up(Button::Home);
        rig.show(in_shell());
        assert!(!rig.e.hands_off());
        rig.tap(Button::A);
        assert_eq!(rig.did(), vec![cmd(ShellCommand::NavOk)]);
        // Not even one that somebody gave a Home button: it does nothing
        // here either.
        let mut c = with_profile(Builtin::HandsOff);
        c.get_mut("hands-off").unwrap().bindings.push(Binding {
            trigger: Trigger::press(&[Button::Home]),
            action: Action::Home,
        });
        // … or the hand.
        c.get_mut("hands-off").unwrap().hand = Hand::Always;
        let mut rig = Rig::new(c, in_app("dolphin-emu", false));
        assert!(!rig.e.camera_wanted(rig.now));
        rig.point(0.5, 0.5);
        assert_eq!(rig.all(), vec![]);
        rig.down(Button::Home);
        rig.wait(WAY_HOME_SECS + 0.1);
        assert_eq!(rig.did(), vec![Out::Home]);
    }

    #[test]
    fn a_game_that_has_the_remote_is_left_by_holding_home() {
        // Whatever the app is set up with: in its menus that is used.
        let menus = in_app("dolphin", true);
        let game = Screen {
            game: Play::Wii,
            ..menus.clone()
        };
        let mut rig = Rig::new(with_profile(Builtin::Standard), menus.clone());
        assert!(!rig.e.hands_off() && rig.e.camera_wanted(rig.now));
        rig.show(game.clone());
        assert!(rig.e.hands_off() && !rig.e.camera_wanted(rig.now));
        rig.tap(Button::A);
        rig.tap(Button::Home);
        assert_eq!(rig.did(), vec![]);
        rig.down(Button::Home);
        rig.wait(WAY_HOME_SECS + 0.1);
        assert_eq!(rig.did(), vec![cmd(ShellCommand::Quick)]);
        // Quick settings are CatosTV's, over the game.
        rig.show(Screen {
            game: Play::Wii,
            ..in_shell()
        });
        rig.up(Button::Home);
        assert_eq!(rig.did(), vec![]);
        rig.tap(Button::A);
        assert_eq!(rig.did(), vec![cmd(ShellCommand::NavOk)]);
        rig.show(game);
        rig.tap(Button::A);
        assert_eq!(rig.did(), vec![]);
        rig.show(menus.clone());
        assert!(!rig.e.hands_off());
        // A GameCube game knows controllers only.
        rig.show(Screen {
            game: Play::GameCube,
            ..menus
        });
        assert_eq!(rig.e.profile().base, Builtin::Game);
        rig.tap(Button::Home);
        assert_eq!(rig.did(), vec![Out::Home]);
    }

    #[test]
    fn an_app_can_have_its_own_profile() {
        let mut c = Config::default();
        c.apps.insert("retroarch".into(), "game".into());
        let mut rig = Rig::new(c, in_shell());
        assert_eq!(rig.e.profile().id, "standard");
        rig.show(in_app("retroarch", false));
        assert_eq!(rig.e.profile().id, "game");
        rig.show(in_app("vlc", false));
        assert_eq!(rig.e.profile().id, "standard");
    }

    #[test]
    fn the_next_profile_is_for_this_app_only() {
        let mut c = Config::default();
        c.get_mut("standard").unwrap().bindings.push(Binding {
            trigger: Trigger::press(&[Button::One, Button::Two]),
            action: Action::NextProfile,
        });
        let mut rig = Rig::new(c, in_app("vlc", false));
        rig.down(Button::One);
        rig.down(Button::Two);
        rig.up(Button::One);
        rig.up(Button::Two);
        assert_eq!(rig.did(), vec![Out::Profile("TV navigation".into())]);
        assert_eq!(rig.e.profile().id, "tv");
        assert!(rig.e.switched() && rig.e.switched_anywhere());
        rig.show(in_shell());
        assert_eq!(rig.e.profile().id, "standard");
        assert!(!rig.e.switched() && rig.e.switched_anywhere());
        rig.show(in_app("vlc", false));
        assert_eq!(rig.e.profile().id, "tv");
        // Settings can end that from CatosTV's side.
        rig.show(in_shell());
        rig.outs.extend(rig.e.unpick(rig.now));
        assert!(!rig.e.switched_anywhere());
        rig.show(in_app("vlc", false));
        assert_eq!(rig.e.profile().id, "standard");
    }

    #[test]
    fn a_round_through_the_profiles_ends_where_it_began() {
        // Two profiles have a button for the next one, and what they have it
        // on does something else in the other.
        let mut c = next_profile_on("standard", &[Button::One]);
        let p = c.get_mut("tv").unwrap();
        p.assign(Trigger::press(&[Button::Minus]), Action::NextProfile, true);
        // This app has a profile of its own.
        c.apps.insert("vlc".into(), "tv".into());
        let from_standard = [Button::One, Button::Minus, Button::One, Button::One];
        let from_tv = [Button::Minus, Button::Minus, Button::Minus, Button::One];
        for (screen, first, round) in [
            (in_shell(), "standard", from_standard),
            (in_app("firefox", false), "standard", from_standard),
            (in_app("vlc", false), "tv", from_tv),
        ] {
            let mut rig = Rig::new(c.clone(), screen);
            let other = match first {
                "tv" => Button::One,
                _ => Button::Minus,
            };
            rig.tap(other);
            let before = rig.did();
            assert!(!before.is_empty());
            for (i, b) in round.into_iter().enumerate() {
                assert_eq!(rig.e.switched(), i > 0);
                rig.tap(b);
            }
            assert_eq!(rig.e.profile().id, first);
            assert!(!rig.e.switched() && !rig.e.switched_anywhere());
            // As Settings shows it.
            assert_eq!(rig.e.profile(), c.for_app(rig.e.app().as_deref()));
            rig.all();
            rig.tap(other);
            assert_eq!(rig.did(), before);
            rig.tap(round[0]);
            assert!(rig.e.switched());
        }
    }

    #[test]
    fn the_button_that_switches_profiles_goes_on_doing_so() {
        let mut c = Config::default();
        // A button that means something else in the other profiles.
        let p = c.get_mut("standard").unwrap();
        p.bindings
            .retain(|b| b.trigger != Trigger::press(&[Button::One]));
        p.bindings.push(Binding {
            trigger: Trigger::press(&[Button::One]),
            action: Action::NextProfile,
        });
        for screen in [in_shell(), in_app("vlc", false)] {
            let mut rig = Rig::new(c.clone(), screen);
            let mut seen = Vec::new();
            assert!(!rig.e.switched());
            for _ in 0..5 {
                rig.tap(Button::One);
                rig.wait(1.0);
                let mut did = rig.did();
                did.retain(|o| *o != cmd(ShellCommand::Wake));
                assert_eq!(did.len(), 1, "it switches, nothing else");
                seen.push(rig.e.profile().id.clone());
                assert_eq!(rig.e.switched(), rig.e.profile().id != "standard");
            }
            assert_eq!(seen, ["tv", "pointer", "game", "standard", "tv"]);
            // The others do what they do in that profile.
            rig.tap(Button::Two);
            assert_ne!(rig.did(), vec![]);
            // Settings can lead back at once.
            rig.down(Button::A);
            rig.all();
            rig.outs.extend(rig.e.unpick(rig.now));
            assert!(!rig.e.switched() && !rig.e.holds());
            assert_eq!(rig.e.profile().id, "standard");
            assert_eq!(rig.e.unpick(rig.now), vec![]);
            rig.up(Button::A);
            rig.tap(Button::One);
            assert_eq!(rig.e.profile().id, "tv");
            // Another default: the button is the profile's own again.
            let mut other = c.clone();
            other.profile = "tv".into();
            let now = rig.now;
            rig.e.configure(&other, now);
            assert!(!rig.e.switched());
            rig.all();
            rig.tap(Button::One);
            assert_eq!(rig.e.profile().id, "tv");
            assert!(!rig.did().iter().any(|o| matches!(o, Out::Profile(_))));
        }
    }

    /// "Next button profile" on this, in the first profile.
    fn next_profile_on(first: &str, buttons: &[Button]) -> Config {
        let mut c = Config {
            profile: first.into(),
            ..Config::default()
        };
        let p = c.get_mut(first).unwrap();
        p.assign(Trigger::press(buttons), Action::NextProfile, false);
        c
    }

    #[test]
    fn the_button_that_switches_profiles_is_the_same_one_held_sideways() {
        for buttons in [
            [Button::Minus, Button::Up],
            [Button::One, Button::Left],
            [Button::Down, Button::Right],
        ] {
            // Set up for the remote as it is held in the first profile: the
            // D-pad of "Game controller" is turned.
            for (first, then) in [
                ("standard", ["tv", "pointer", "game", "standard", "tv"]),
                ("game", ["standard", "tv", "pointer", "game", "standard"]),
            ] {
                let mut rig = Rig::new(next_profile_on(first, &buttons), in_app("vlc", false));
                let mut hands = buttons;
                let mut press = |rig: &mut Rig| {
                    // There it is as it was set up, however the remote is
                    // held; all the others take over what it was.
                    let p = rig.e.profile();
                    if p.id == first {
                        hands = match p.turned(rig.e.current_extension()) {
                            true => buttons.map(Button::upright),
                            false => buttons,
                        };
                    }
                    hands.into_iter().for_each(|b| rig.down(b));
                    rig.wait(0.1);
                    hands.into_iter().for_each(|b| rig.up(b));
                    rig.wait(1.0);
                    rig.e.profile().id.clone()
                };
                let seen: Vec<String> = (0..5).map(|_| press(&mut rig)).collect();
                assert_eq!(seen, then, "{buttons:?} from {first}");
                // With a Nunchuk it is held upright, with "Game controller"
                // in use or before.
                for e in [Extension::Nunchuk, Extension::None] {
                    for at in ["game", "tv"] {
                        while rig.e.profile().id != at {
                            press(&mut rig);
                        }
                        rig.e.extension(e, rig.now);
                        for _ in 0..4 {
                            let was = rig.e.profile().id.clone();
                            assert_ne!(press(&mut rig), was, "{buttons:?} from {first}, {e:?}");
                        }
                        let other = [Extension::None, Extension::Nunchuk];
                        let other = other[usize::from(e == Extension::None)];
                        rig.e.extension(other, rig.now);
                    }
                    rig.e.extension(e, rig.now);
                }
            }
        }
    }

    #[test]
    fn a_button_pressed_as_the_profile_changes_is_let_go_of() {
        // The button waits, since two of them together do something else, and
        // the program is a little late.
        let mut c = next_profile_on("standard", &[Button::One]);
        let p = c.get_mut("standard").unwrap();
        p.assign(
            Trigger::press(&[Button::One, Button::Two]),
            Action::Mute,
            true,
        );
        let mut rig = Rig::new(c, in_app("vlc", false));
        rig.down(Button::One);
        rig.now += 0.5;
        rig.down(Button::Up);
        assert_eq!(rig.e.profile().id, "tv");
        rig.wait(1.0);
        rig.up(Button::Up);
        rig.up(Button::One);
        let did = rig.did();
        assert!(did.ends_with(&key(KEY_UP)), "{did:?}");
        // It does what it does in the new profile.
        let mut c = next_profile_on("tv", &[Button::One]);
        let p = c.get_mut("pointer").unwrap();
        p.assign(Trigger::press(&[Button::Up]), Action::VolumeUp, true);
        let mut rig = Rig::new(c, in_app("vlc", false));
        rig.down(Button::One);
        rig.now += 0.5;
        rig.tap(Button::Up);
        assert_eq!(rig.e.profile().id, "pointer");
        let did = rig.did();
        assert!(!did.contains(&key(KEY_UP)[0]), "{did:?}");

        // Two long presses are due together.
        let mut c = Config::default();
        let p = c.get_mut("standard").unwrap();
        p.assign(Trigger::hold(&[Button::One]), Action::NextProfile, true);
        p.assign(Trigger::hold(&[Button::Two]), Action::Up, true);
        let mut rig = Rig::new(c, in_app("vlc", false));
        rig.down(Button::One);
        rig.down(Button::Two);
        rig.wait(1.0);
        assert_eq!(rig.e.profile().id, "tv");
        rig.up(Button::One);
        rig.up(Button::Two);
        assert_eq!(still_down(&rig.did()), Vec::<String>::new());
        assert!(!rig.e.holds());
    }

    #[test]
    fn the_home_button_leads_home_whatever_else_it_does() {
        for screen in [in_app("vlc", false), on_android(), in_shell()] {
            let mut rig = Rig::new(next_profile_on("standard", &[Button::Home]), screen);
            for _ in 0..5 {
                let id = rig.e.profile().id.clone();
                rig.all();
                rig.down(Button::Home);
                rig.wait(WAY_HOME_SECS + 1.0);
                rig.up(Button::Home);
                let homes = rig.did().into_iter().filter(|o| *o == Out::Home).count();
                assert_eq!(homes, 1, "{id}");
                rig.tap(Button::Home);
                rig.wait(1.0);
                assert_ne!(rig.e.profile().id, id, "and pressed it switches");
            }
        }
        // Holding it switches as well, to a profile where it leads Home: it
        // was held for that in the one before.
        let mut c = Config::default();
        let p = c.get_mut("standard").unwrap();
        p.assign(Trigger::press(&[Button::Home]), Action::PlayPause, true);
        p.assign(Trigger::hold(&[Button::Home]), Action::NextProfile, true);
        let mut rig = Rig::new(c, in_app("vlc", false));
        rig.down(Button::Home);
        rig.wait(WAY_HOME_SECS + 1.0);
        rig.up(Button::Home);
        let switched = Out::Profile("TV navigation".into());
        assert_eq!(rig.did(), vec![switched, Out::Home]);
    }

    #[test]
    fn the_hand_is_there_as_soon_as_an_app_may_have_it() {
        let c = next_profile_on("tv", &[Button::B]);
        // CatosTV was used with the D-pad, and the profile with the hand is
        // picked in the app.
        let mut rig = Rig::new(c.clone(), in_shell());
        rig.room.off = true;
        rig.tap(Button::Down);
        rig.show(in_app("vlc", false));
        rig.tap(Button::B);
        assert_eq!(rig.e.profile().id, "pointer");
        rig.all();
        rig.tap(Button::A);
        assert_eq!(rig.pointer(), vec![Out::Move { x: 0.5, y: 0.5 }]);
        // The bar was seen, but long ago.
        let mut rig = Rig::new(c, in_shell());
        rig.point(0.5, 0.5);
        rig.show(in_app("vlc", false));
        rig.room.off = true;
        rig.run(0.1);
        rig.wait(BAR_SECS);
        rig.tap(Button::B);
        assert_eq!(rig.e.profile().id, "pointer");
        assert!(!rig.e.points());
        rig.all();
        rig.tap(Button::A);
        assert_eq!(rig.pointer(), vec![Out::Move { x: 0.5, y: 0.5 }]);
    }

    #[test]
    fn a_hand_switched_off_comes_back_with_the_button_for_it_gone() {
        let mut c = Config::default();
        let toggle = Binding {
            trigger: Trigger::hold(&[Button::One]),
            action: Action::Pointer,
        };
        c.get_mut("standard").unwrap().bindings.push(toggle.clone());
        let mut rig = Rig::new(c.clone(), in_shell());
        rig.point(0.5, 0.5);
        rig.down(Button::One);
        rig.run(1.0);
        rig.up(Button::One);
        assert!(rig.e.hand().is_none());
        // Another setting changes nothing about that.
        c.pointer.sensitivity = 60;
        rig.e.configure(&c, rig.now);
        rig.point(0.4, 0.4);
        assert!(rig.e.hand().is_none());
        // Nor does an app whose profile has no such button.
        c.apps.insert("moonlight".into(), "game".into());
        rig.e.configure(&c, rig.now);
        rig.show(in_app("moonlight", false));
        rig.run(0.5);
        rig.show(in_shell());
        rig.point(0.6, 0.6);
        assert!(rig.e.hand().is_none());
        c.get_mut("standard")
            .unwrap()
            .bindings
            .retain(|b| *b != toggle);
        rig.e.configure(&c, rig.now);
        rig.point(0.5, 0.5);
        assert!(rig.e.hand().is_some());
    }

    #[test]
    fn the_button_for_the_hand_brings_it_whoever_walked_past() {
        let mut c = Config::default();
        c.get_mut("standard").unwrap().bindings.push(Binding {
            trigger: Trigger::hold(&[Button::One]),
            action: Action::Pointer,
        });
        for passes in [false, true] {
            let mut rig = Rig::new(c.clone(), in_shell());
            rig.point(0.5, 0.5);
            for on in [false, true, false, true] {
                rig.down(Button::One);
                rig.run(1.0);
                rig.up(Button::One);
                assert_eq!(rig.e.hand().is_some(), on, "{passes}");
                if on {
                    // It leaves by itself, and with the remote on the table
                    // the next press brings it back.
                    rig.run(10.0);
                    assert!(rig.e.hand().is_none());
                    rig.room.off = passes;
                    rig.run(1.0);
                    rig.room.off = false;
                    rig.run(1.0);
                    rig.down(Button::One);
                    rig.run(1.0);
                    rig.up(Button::One);
                    assert!(rig.e.hand().is_some(), "{passes}");
                }
            }
        }
    }

    // ------------------------------------------------------- safety

    #[test]
    fn nothing_stays_pressed_whatever_happens() {
        type Happening = fn(&mut Rig);
        let happenings: [(&str, Happening); 7] = [
            ("another app", |r| r.show(on_android())),
            ("home", |r| r.show(in_shell())),
            ("mouse mode off", |r| r.show(in_app("firefox", false))),
            ("the remote is gone", |r| {
                let outs = r.e.disconnect(r.now);
                r.outs.extend(outs);
            }),
            ("another profile", |r| {
                let outs = r.e.configure(&with_profile(Builtin::Tv), r.now);
                r.outs.extend(outs);
            }),
            ("settings listens", |r| {
                let outs = r.e.capture(Capture::Buttons, r.now);
                r.outs.extend(outs);
            }),
            ("the extension is pulled", |r| {
                let outs = r.e.extension(Extension::None, r.now);
                r.outs.extend(outs);
            }),
        ];
        for b in [Builtin::Standard, Builtin::Pointer, Builtin::Game] {
            for (what, happen) in &happenings {
                let mut rig = Rig::new(with_profile(b), in_app("firefox", true));
                rig.e.extension(Extension::Nunchuk, rig.now);
                rig.point(0.5, 0.5);
                rig.all();
                rig.stick(100, 0);
                for button in Button::ALL {
                    // Home would go there.
                    if !matches!(button, Button::Home | Button::ClassicHome) {
                        rig.down(button);
                    }
                }
                rig.point(0.5, 0.7);
                assert_ne!(still_down(&rig.outs), Vec::<String>::new());
                happen(&mut rig);
                assert_eq!(still_down(&rig.outs), Vec::<String>::new(), "{b:?}: {what}");
                // Letting go of the real buttons later does nothing at all.
                rig.all();
                for button in Button::ALL {
                    rig.up(button);
                }
                rig.stick(0, 0);
                rig.wait(1.0);
                let outs = rig.did();
                assert!(
                    outs.iter()
                        .all(|o| matches!(o, Out::Shell(ShellCommand::WiiButton(..)))),
                    "{b:?}: {what}: {outs:?}"
                );
            }
        }
    }

    #[test]
    fn whatever_comes_in_whatever_order() {
        let mut seed = 5u32;
        let mut any = move |n: usize| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as usize % n
        };
        let screens = [
            in_shell(),
            in_app("firefox", true),
            in_app("cattube", false),
            in_app("moonlight", false),
            on_android(),
        ];
        let mut rig = Rig::new(Config::default(), in_shell());
        let mut history = Vec::new();
        for step in 0..6000 {
            match any(20) {
                0..=9 => {
                    let b = Button::ALL[any(Button::ALL.len())];
                    if rig.e.buttons().contains(b) {
                        rig.up(b);
                    } else {
                        rig.down(b);
                    }
                }
                10..=11 => rig.stick(any(5) as i32 * 50 - 100, any(5) as i32 * 50 - 100),
                12 => {
                    let at = |n| n as f64 / 10.0 - 0.1;
                    rig.r.aim_at(&rig.room, at(any(13)), at(any(13)));
                    rig.run(0.1);
                }
                13 => {
                    rig.room.off = any(3) == 0;
                    rig.room.covered = any(4).checked_sub(2);
                    rig.run(0.05);
                }
                14 => rig.show(screens[any(screens.len())].clone()),
                15 => {
                    let c = with_profile(Builtin::ALL[any(Builtin::ALL.len())]);
                    rig.outs.extend(rig.e.configure(&c, rig.now));
                }
                16 => {
                    let c = [Capture::Off, Capture::Buttons, Capture::Test][any(3)];
                    rig.outs.extend(rig.e.capture(c, rig.now));
                }
                17 => {
                    let e = [Extension::None, Extension::Nunchuk, Extension::Classic][any(3)];
                    rig.outs.extend(rig.e.extension(e, rig.now));
                }
                18 => rig.outs.extend(rig.e.release(rig.now)),
                _ if any(3) == 0 => rig.outs.extend(rig.e.give_the_lead()),
                _ => {
                    let left = rig.e.leave_pointer();
                    rig.outs.extend(rig.e.take_the_lead(left, rig.now));
                }
            }
            // As the device side does it: never sooner than in a moment.
            let end = rig.now + [0.0, 0.04, 0.3, 1.0, 9.0][any(5)];
            let mut at_once = 0;
            while let Some(t) = rig.e.next_deadline().filter(|t| *t <= end) {
                at_once = if t <= rig.now { at_once + 1 } else { 0 };
                assert!(at_once < 5, "step {step}: it cannot sleep");
                rig.now = t.max(rig.now + 0.001);
                rig.outs.extend(rig.e.tick(rig.now));
            }
            rig.now = rig.now.max(end);
            history.extend(rig.all());
        }
        for b in Button::ALL {
            rig.up(b);
        }
        rig.stick(0, 0);
        rig.wait(1.0);
        history.extend(rig.all());
        assert_eq!(still_down(&history), Vec::<String>::new());
        assert!(!rig.e.holds());
    }

    #[test]
    fn a_remote_that_fell_silent_does_nothing_any_more() {
        let mut rig = Rig::new(with_profile(Builtin::Pointer), in_app("firefox", false));
        rig.e.extension(Extension::Nunchuk, rig.now);
        let scrolls = |rig: &mut Rig| {
            rig.wait(1.0);
            rig.did().iter().any(|o| matches!(o, Out::Wheel(_)))
        };
        // Pushed all the way, and only a little.
        for push in [90, 35] {
            rig.stick(0, 0);
            rig.stick(0, push);
            assert!(scrolls(&mut rig), "{push}");
            rig.outs.extend(rig.e.fell_silent(rig.now));
            assert!(!rig.e.holds());
            assert_eq!(rig.e.next_deadline(), None);
            assert!(!scrolls(&mut rig), "{push}");
        }
        // It speaks again.
        rig.stick(0, 36);
        assert!(scrolls(&mut rig));
    }

    #[test]
    fn a_slider_in_settings_can_be_held() {
        let mut rig = Rig::new(Config::default(), in_shell());
        rig.down(Button::Right);
        let mut c = Config::default();
        for i in 0..5 {
            rig.wait(REPEAT_EVERY);
            c.pointer.sensitivity = 50 + i;
            rig.outs.extend(rig.e.configure(&c, rig.now));
        }
        rig.wait(1.0);
        assert!(rig.did().len() > 5, "saving a setting let go of the button");
    }

    #[test]
    fn settings_listens_and_nothing_acts() {
        let mut rig = Rig::new(Config::default(), in_shell());
        rig.point(0.5, 0.5);
        rig.all();
        rig.outs.extend(rig.e.capture(Capture::Buttons, rig.now));
        assert_eq!(rig.all(), vec![Out::Hand(None)]);
        rig.tap(Button::A);
        rig.down(Button::Down);
        rig.run(1.0);
        rig.up(Button::Down);
        let edge = |b, down| cmd(ShellCommand::WiiButton(b, down));
        assert_eq!(
            rig.all(),
            vec![
                edge(Button::A, true),
                edge(Button::A, false),
                edge(Button::Down, true),
                edge(Button::Down, false)
            ]
        );
        assert!(rig.e.tracker().aim().is_some(), "calibration needs it");
        // Home could be the answer; held, it is the way out of the question.
        rig.down(Button::Home);
        rig.wait(WAY_HOME_SECS + 0.1);
        rig.up(Button::Home);
        assert_eq!(
            rig.did(),
            vec![
                edge(Button::Home, true),
                cmd(ShellCommand::NavBack),
                edge(Button::Home, false)
            ]
        );

        // The test page shows the hand, and what A does to it.
        rig.outs.extend(rig.e.capture(Capture::Test, rig.now));
        rig.run(0.3);
        assert!(rig.e.hand().is_some());
        rig.all();
        rig.down(Button::A);
        rig.run(0.1);
        let outs = rig.all();
        assert!(
            outs.iter()
                .any(|o| matches!(o, Out::Hand(Some(HandState { pressed: true, .. }))))
        );
        assert!(!outs.iter().any(|o| matches!(o, Out::Mouse { .. })));
        // Home, held, is Home there.
        rig.up(Button::A);
        rig.down(Button::Home);
        rig.wait(WAY_HOME_SECS + 0.1);
        assert!(rig.did().contains(&Out::Home));
    }

    #[test]
    fn dropped_events_are_made_up_for() {
        let mut rig = Rig::new(Config::default(), on_android());
        rig.down(Button::Up);
        // The kernel's buffer ran over: Up came up, A went down.
        rig.outs
            .extend(rig.e.resync(Button::A.into(), rig.now + 0.1));
        assert_eq!(still_down(&rig.all()), vec![format!("key {KEY_ENTER}")]);
        rig.outs
            .extend(rig.e.resync(ButtonSet::EMPTY, rig.now + 0.2));
        assert_eq!(rig.did(), key(KEY_ENTER)[1..]);
    }

    #[test]
    fn turning_the_wrist_turns_the_hand_but_not_with_every_degree() {
        let mut rig = Rig::new(Config::default(), in_shell());
        rig.point(0.5, 0.5);
        rig.all();
        rig.r.roll = 0.5;
        rig.run(1.0);
        let rolls: Vec<i16> = rig
            .all()
            .iter()
            .filter_map(|o| match o {
                Out::Hand(Some(h)) => Some(h.roll),
                _ => None,
            })
            .collect();
        assert!((27..=30).contains(rolls.last().unwrap()), "{rolls:?}");
        assert!(rolls.len() <= 16, "{rolls:?}");
    }
}
