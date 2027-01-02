//! The on-screen keyboard over websites and apps: when it opens and closes,
//! and what its keys do. `catostv-overlay` draws it, and brings it together
//! with the programs ([`crate::typing`]), the hands ([`crate::hands`]) and
//! whatever presses on it.
//!
//! It opens where a press led to a text box:
//! * Wayland programs say when a text box waits for text, but also when one
//!   just comes back to the front or a page puts the cursor there. So it
//!   counts for [`LEADS`] after a press in the app: a hand's that didn't turn
//!   into a drag, or a click of mouse mode. A password box may take longer
//!   ([`LEADS_SECRET`]): many sites ask for it on a second page.
//! * In Android the hand's helper says it, and where the box is.
//!
//! Programs that say nothing of the kind (X11, Chromium) leave it to the user
//! to open it ([`Keyboard::ask`]), and then it stays until the user closes it.
//! Otherwise it goes when nobody waits for text any more, after Return, and
//! after a press elsewhere in the app, unless a text box comes of that.
//!
//! A terminal waits for text all the time, and where it does is often at the
//! lower end. So every press in it opens the keyboard, a press next to that
//! doesn't close it, and the terminal makes room ([`Keyboard::needs_room`]).
//!
//! While it is open the arrows, OK and Back of every remote work on it. The
//! keys of a real keyboard go to the program, and the on-screen one leaves.
//!
//! What is typed is not kept and not logged.

use crate::cursor::{Dir, KEY_DOWN, KEY_LEFT, KEY_RIGHT, KEY_UP, Role, role};
use crate::hands::Hand;
use crate::osk::{At, Edge, GAP, KEY_H, KeyKind, Keys, ROWS};
use crate::overlay::Who;
use crate::typing::{Event, KEY_BACKSPACE, KEY_ENTER, KEY_ESC, KEY_TAB};
use crate::wiimote::seat::Id;
use std::collections::{BTreeMap, BTreeSet};

/// Seconds after a press in which a text box counts as its work.
pub const LEADS: f64 = 2.0;
pub const LEADS_SECRET: f64 = 8.0;
/// A press next to a text box is told as "the box" and "no box" at once.
const SETTLES: f64 = 0.06;
/// Nobody waits for text: the next box may be on its way.
const GONE: f64 = 0.25;
/// Nothing came of a press elsewhere or of Return.
const AFTER: f64 = 0.35;
/// What was told in Android this long after a drag is the drag's work.
const DRAGGED: f64 = 1.0;
/// A held key: when it is pressed again, and how often then.
const ERASES: (f64, f64) = (0.5, 0.06);
const MOVES: (f64, f64) = (0.4, 0.1);
/// After it has closed the other keyboards are held until nothing was pressed
/// on them for this long, so that no key loses its other half. A key that
/// never comes up doesn't hold them for ever.
const QUIET: f64 = 0.3;
const STUCK: f64 = 3.0;
/// Ctrl, Shift, Alt and Logo. CatosTV itself uses them to switch between its
/// screen and the apps, so alone they are no typing yet.
const MODIFIERS: [u16; 8] = [29, 42, 54, 56, 97, 100, 125, 126];

/// How large it is, and how far from the edge (design units: the display is
/// 720 high), and what is around its keys.
pub const WIDTH: f64 = 980.0;
pub const HEIGHT: f64 = (KEY_H + GAP) as f64 * ROWS as f64 - GAP as f64 + 2.0 * PADDING;
pub const PADDING: f64 = 16.0;
const MARGIN: f64 = 24.0;
const DESIGN_H: f64 = 720.0;
/// At the bottom it covers the display from here on (share of the height).
const COVERS: f64 = 1.0 - (MARGIN + HEIGHT) / DESIGN_H;
/// What was pressed below this goes better with the keyboard at the top: the
/// next box of a form is often right under it.
const LOW: f64 = COVERS - 0.1;

/// Where it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Place {
    /// The display; empty: the first.
    pub display: String,
    pub top: bool,
}

impl Place {
    /// On a display of this size (logical pixels), `inset` of which (a share)
    /// the TV may cut off at each edge: left, top, width, height.
    pub fn on(&self, w: f64, h: f64, inset: f64) -> [f64; 4] {
        let (cut_x, cut_y) = (w * inset, h * inset);
        let unit = (h / DESIGN_H).min((w - 2.0 * cut_x) / (WIDTH + 2.0 * PADDING));
        let (kw, kh) = (WIDTH * unit, HEIGHT * unit);
        let y = if self.top {
            cut_y + MARGIN * unit
        } else {
            h - cut_y - MARGIN * unit - kh
        };
        [(w - kw) / 2.0, y, kw, kh]
    }
}

/// Where something is, seen from the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum On {
    Key(At),
    /// On it, between the keys or at its edge.
    Panel,
    Elsewhere,
}

impl On {
    fn key(self) -> Option<At> {
        match self {
            Self::Key(key) => Some(key),
            _ => None,
        }
    }
}

/// What is on it: whose hand, or the mouse pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Whose {
    Hand(Id),
    Pointer,
}

/// What is to be done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Do {
    /// See [`crate::typing::Typing`].
    Write(char),
    WithCtrl(char),
    Press(u16),
    Pass(u16, bool),
    Modifiers([u32; 4]),
    Hold,
    LetGo,
    /// This hand came onto another key: let it be felt.
    Feel(Id),
}

/// A press in the app that may lead to a text box.
#[derive(Debug, Clone)]
struct Press {
    /// Whose it is; `None`: of mouse mode, or of a key.
    by: Option<Id>,
    display: Option<String>,
    /// How far down (share of the height).
    y: Option<f64>,
    /// It is over since then.
    over: Option<f64>,
    /// It led to one: when, and its upper and lower edge, if that is known.
    came: Option<(f64, Option<(f64, f64)>)>,
}

/// What holds a key down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum By {
    Who(Who),
    Key(u16),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Again {
    Press(u16),
    Move(Edge),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Went {
    /// This key of another keyboard worked on ours …
    Here,
    /// … or went on to the program.
    On,
}

pub struct Keyboard {
    keys: Keys,
    open: Option<Place>,
    /// The user opened it: only the user closes it.
    asked: bool,
    /// The text box takes several lines, or is a terminal's.
    lines: bool,
    terminal: bool,
    /// Ctrl is pressed: with the next letter.
    ctrl: bool,
    press: Option<Press>,
    dragged: Option<f64>,
    /// Hands that are in the app: do they press? And those among them that
    /// press somewhere else than on the keyboard.
    hands: BTreeMap<Id, bool>,
    outside: BTreeSet<Id>,
    display: String,
    /// It closes then, unless a text box comes; it is because of a press.
    closes: Option<(f64, bool)>,
    /// The mouse pointer is on it.
    pointer: bool,
    /// What is on which key, and what presses which.
    over: BTreeMap<Whose, At>,
    down: BTreeMap<Who, At>,
    /// The arrows moved last, not a hand.
    arrows: bool,
    again: Option<(f64, Again, By)>,
    /// The other keyboards are held; the keys on them that are down; when
    /// the last one was pressed or let go of.
    holds: bool,
    held: BTreeMap<u16, Went>,
    key_at: f64,
    todo: Vec<Do>,
}

impl Default for Keyboard {
    fn default() -> Self {
        Self::new()
    }
}

impl Keyboard {
    pub fn new() -> Self {
        Self {
            keys: Keys::for_apps(),
            open: None,
            asked: false,
            lines: false,
            terminal: false,
            ctrl: false,
            press: None,
            dragged: None,
            hands: BTreeMap::new(),
            outside: BTreeSet::new(),
            display: String::new(),
            closes: None,
            pointer: false,
            over: BTreeMap::new(),
            down: BTreeMap::new(),
            arrows: false,
            again: None,
            holds: false,
            held: BTreeMap::new(),
            key_at: f64::NEG_INFINITY,
            todo: Vec::new(),
        }
    }

    pub fn keys(&self) -> &Keys {
        &self.keys
    }

    /// Where it is, while it is open.
    pub fn place(&self) -> Option<&Place> {
        self.open.as_ref()
    }

    /// It is in a terminal: that is to end where the keyboard begins.
    pub fn needs_room(&self) -> bool {
        self.open.is_some() && self.terminal
    }

    /// The key is lit: something is on it, presses it, or the arrows are
    /// there. Ctrl also while it waits.
    pub fn lit(&self, key: At) -> bool {
        if self.ctrl && self.keys.rows()[key.0][key.1].kind == KeyKind::Ctrl {
            return true;
        }
        let over = self.over.values().chain(self.down.values());
        let arrows = self.arrows || self.over.is_empty();
        over.copied().any(|k| k == key) || arrows && key == self.keys.focus()
    }

    pub fn pressed(&self, key: At) -> bool {
        self.down.values().any(|k| *k == key)
    }

    /// What has to be done because of all that happened.
    pub fn take(&mut self) -> Vec<Do> {
        std::mem::take(&mut self.todo)
    }

    /// News of a hand. `app`: an app is in front.
    pub fn hand(&mut self, hand: &Hand, on: On, app: bool, now: f64) {
        let id = hand.id;
        let before = self.hands.insert(id, hand.pressed).unwrap_or(false);
        self.comes(Whose::Hand(id), on.key());
        if hand.pressed && !before && app {
            self.display.clone_from(&hand.display);
            if on == On::Elsewhere {
                self.outside.insert(id);
                self.closes = None;
                self.press = Some(Press {
                    by: Some(id),
                    display: Some(hand.display.clone()),
                    y: Some(hand.y),
                    over: None,
                    came: None,
                });
            }
        }
        if hand.holds && self.outside.contains(&id) {
            self.drags(id);
        }
        if !hand.pressed {
            self.lets_go(id, now);
        }
        self.settle(now);
    }

    /// It is not shown any more.
    pub fn hand_gone(&mut self, id: Id, now: f64) {
        self.hands.remove(&id);
        self.comes(Whose::Hand(id), None);
        if self.outside.contains(&id) {
            self.drags(id);
        }
        self.lets_go(id, now);
        self.settle(now);
    }

    fn drags(&mut self, id: Id) {
        self.press.take_if(|p| p.by == Some(id) && p.over.is_none());
    }

    fn lets_go(&mut self, id: Id, now: f64) {
        if !self.outside.remove(&id) {
            return;
        }
        match &mut self.press {
            Some(p) if p.by == Some(id) => {
                p.over = Some(now);
                if self.terminal {
                    p.came = Some((now, None));
                } else if self.open.is_some() {
                    self.closes = Some((now + AFTER, true));
                }
            }
            _ => self.dragged = Some(now),
        }
    }

    /// Mouse mode clicked in the app.
    pub fn click(&mut self, now: f64) {
        if self.pointer {
            return;
        }
        self.press = Some(Press {
            by: None,
            display: None,
            y: None,
            over: Some(now),
            came: self.terminal.then_some((now, None)),
        });
        if self.open.is_some() && !self.terminal {
            self.closes = Some((now + AFTER, true));
        }
        self.settle(now);
    }

    /// Where that was.
    pub fn clicked_at(&mut self, display: &str, y: f64) {
        self.display = display.into();
        if let Some(p) = self.press.as_mut().filter(|p| p.by.is_none()) {
            (p.display, p.y) = (Some(display.into()), Some(y));
        }
    }

    /// A press in Android led to this text box, or nobody writes there any
    /// more. It may have been OK on a remote without a hand.
    pub fn in_android(&mut self, text: Option<([f64; 4], bool)>, now: f64) {
        match text {
            None => self.no_box(now),
            Some(([_, top, _, bottom], lines)) => {
                self.waits(lines, false);
                self.closes = None;
                let came = Some((now, Some((top, bottom))));
                match &mut self.press {
                    Some(p) if p.over.is_none() => p.came = came,
                    _ if !self.outside.is_empty() => {}
                    None if self.dragged.is_some_and(|t| now - t < DRAGGED) => {}
                    _ => {
                        self.press = Some(Press {
                            by: None,
                            display: None,
                            y: None,
                            over: Some(now),
                            came,
                        });
                    }
                }
            }
        }
        self.settle(now);
    }

    /// The user wants it to open or to close; `None`: the other way round.
    pub fn ask(&mut self, open: Option<bool>, now: f64) {
        if open.unwrap_or(self.open.is_none()) {
            if self.open.is_none() {
                self.opens(Place {
                    display: self.display.clone(),
                    top: false,
                });
            }
            self.asked = true;
        } else {
            self.shut();
        }
        self.settle(now);
    }

    /// News of the programs and of the other keyboards.
    pub fn hear(&mut self, event: Event, now: f64) {
        match event {
            Event::Box {
                lines,
                secret,
                terminal,
            } => {
                self.waits(lines, terminal);
                self.closes = None;
                let leads = if secret { LEADS_SECRET } else { LEADS };
                if let Some(p) = &mut self.press
                    && p.over.is_none_or(|t| now - t <= leads)
                {
                    p.came = Some((now, None));
                }
            }
            Event::NoBox => self.no_box(now),
            Event::Key { code, down } => self.key(code, down, false, now),
            Event::Written { code, down } => self.key(code, down, true, now),
            Event::Modifiers(state) => self.todo.push(Do::Modifiers(state)),
        }
        self.settle(now);
    }

    fn waits(&mut self, lines: bool, terminal: bool) {
        self.lines = lines || terminal;
        if self.terminal != terminal {
            self.terminal = terminal;
            self.ctrl = false;
            self.keys.in_terminal(terminal);
        }
    }

    fn no_box(&mut self, now: f64) {
        // (The keys stay as they are until it has gone.)
        self.terminal = false;
        if let Some(p) = &mut self.press {
            p.came = None;
        }
        if self.open.is_some() && !self.asked {
            self.closes = Some((now + GONE, false));
        }
    }

    /// A key of another keyboard, while they are held, or a character that
    /// was `written` from somewhere else.
    fn key(&mut self, code: u16, down: bool, written: bool, now: f64) {
        self.key_at = now;
        if !down {
            self.again.take_if(|a| a.2 == By::Key(code));
            // One that went down before that is the program's to let go of.
            if self.held.remove(&code) != Some(Went::Here) {
                self.todo.push(Do::Pass(code, false));
            }
            return;
        }
        let elsewhere = !self.outside.is_empty() || self.closes.is_some_and(|c| c.1);
        let ours = match role(code) {
            _ if self.open.is_none() || elsewhere => false,
            _ if written => {
                self.shut();
                false
            }
            Role::Move(dir) => {
                let to = match dir {
                    Dir::Up => Edge::Up,
                    Dir::Down => Edge::Down,
                    Dir::Left => Edge::Left,
                    Dir::Right => Edge::Right,
                };
                self.moves(to);
                self.again = Some((now + MOVES.0, Again::Move(to), By::Key(code)));
                true
            }
            Role::Click => {
                self.arrows = true;
                self.act(By::Key(code), now);
                true
            }
            // The options key: capitals, and back.
            Role::RightClick => {
                self.keys.shift();
                true
            }
            Role::Leave => {
                self.shut();
                true
            }
            Role::Typing if MODIFIERS.contains(&code) => false,
            Role::Typing => {
                self.shut();
                false
            }
            Role::Scroll(_) | Role::Pass => false,
        };
        if ours {
            self.held.insert(code, Went::Here);
        } else {
            self.held.insert(code, Went::On);
            self.todo.push(Do::Pass(code, true));
        }
    }

    fn moves(&mut self, to: Edge) {
        self.keys.step_round(to);
        self.arrows = true;
    }

    /// Where the mouse pointer is.
    pub fn pointer(&mut self, on: On) {
        self.pointer = on != On::Elsewhere;
        // A click is told before the pointer has come along for it: that one
        // was for a key.
        let click =
            self.closes.is_some_and(|c| c.1) && self.press.as_ref().is_some_and(|p| p.by.is_none());
        if self.pointer && click {
            (self.press, self.closes) = (None, None);
        }
        self.comes(Whose::Pointer, on.key());
    }

    fn comes(&mut self, who: Whose, on: Option<At>) {
        let on = on.filter(|_| self.open.is_some());
        let before = match on {
            Some(key) => self.over.insert(who, key),
            None => self.over.remove(&who),
        };
        if let Some(key) = on.filter(|_| before != on) {
            self.keys.set_focus(key.0, key.1);
            self.arrows = false;
            if let Whose::Hand(id) = who {
                self.todo.push(Do::Feel(id));
            }
        }
    }

    /// Something presses this key.
    pub fn down(&mut self, who: Who, key: At, now: f64) {
        if self.open.is_some() {
            self.keys.set_focus(key.0, key.1);
            self.arrows = false;
            self.down.insert(who, key);
            self.act(By::Who(who), now);
            self.settle(now);
        }
    }

    pub fn up(&mut self, who: Who) {
        self.down.remove(&who);
        self.again.take_if(|a| a.2 == By::Who(who));
    }

    /// The focused key is pressed.
    fn act(&mut self, by: By, now: f64) {
        let mut press = |code| {
            self.todo.push(Do::Press(code));
            self.again = Some((now + ERASES.0, Again::Press(code), by));
        };
        match self.keys.press() {
            KeyKind::Char(c) if std::mem::take(&mut self.ctrl) => {
                self.todo.push(Do::WithCtrl(c));
            }
            KeyKind::Char(c) => self.todo.push(Do::Write(c)),
            KeyKind::Escape => self.todo.push(Do::Press(KEY_ESC)),
            KeyKind::Ctrl => self.ctrl = !self.ctrl,
            KeyKind::Arrow(Edge::Up) => press(KEY_UP),
            KeyKind::Arrow(Edge::Down) => press(KEY_DOWN),
            KeyKind::Arrow(Edge::Left) => press(KEY_LEFT),
            KeyKind::Arrow(Edge::Right) => press(KEY_RIGHT),
            KeyKind::Space => self.todo.push(Do::Write(' ')),
            KeyKind::Erase => press(KEY_BACKSPACE),
            KeyKind::Next => self.todo.push(Do::Press(KEY_TAB)),
            KeyKind::Enter => {
                self.todo.push(Do::Press(KEY_ENTER));
                if let Some(here) = self.open.as_ref().filter(|_| !self.lines && !self.asked) {
                    self.press = Some(Press {
                        by: None,
                        display: Some(here.display.clone()),
                        // (To the same end again.)
                        y: Some(f64::from(u8::from(here.top))),
                        over: Some(now),
                        came: None,
                    });
                    self.closes = Some((now + AFTER, false));
                }
            }
            KeyKind::Move => {
                if let Some(place) = &mut self.open {
                    place.top = !place.top;
                }
            }
            KeyKind::Done => self.shut(),
            KeyKind::Shift | KeyKind::Symbols => {}
        }
    }

    fn opens(&mut self, place: Place) {
        if self.open.is_none() {
            self.keys = Keys::for_apps();
            self.keys.in_terminal(self.terminal);
            self.ctrl = false;
            self.arrows = false;
            self.asked = false;
        }
        self.display.clone_from(&place.display);
        self.open = Some(place);
        self.closes = None;
    }

    fn shut(&mut self) {
        self.open = None;
        self.asked = false;
        self.press = None;
        self.closes = None;
        self.again = None;
        self.over.clear();
        self.down.clear();
    }

    /// Everything that is due by now.
    pub fn tick(&mut self, now: f64) {
        if let Some(Press {
            over: Some(_),
            came: Some((t, sides)),
            ..
        }) = self.press
            && now >= t + SETTLES
            && let Some(press) = self.press.take()
        {
            let display = press.display.unwrap_or_else(|| self.display.clone());
            let stays = self.open.as_ref().filter(|p| p.display == display);
            let top = match (sides, press.y, stays) {
                // It may be larger than what is left above or below.
                (Some((top, bottom)), ..) => bottom > COVERS && top >= 1.0 - COVERS,
                (None, _, Some(here)) => here.top,
                (None, Some(y), None) => y > LOW,
                (None, None, None) => false,
            };
            self.opens(Place { display, top });
        }
        if let Some((_, by_press)) = self.closes.take_if(|c| now >= c.0)
            && !(by_press && self.asked)
        {
            let press = self.press.take();
            self.shut();
            // A box may still come of it.
            self.press = press;
        }
        if let Some((t, what, by)) = self.again
            && now >= t
        {
            let every = match what {
                Again::Press(code) => {
                    self.todo.push(Do::Press(code));
                    ERASES.1
                }
                Again::Move(to) => {
                    self.moves(to);
                    MOVES.1
                }
            };
            // What was missed is not made up for.
            let next = if t + every > now { t } else { now } + every;
            self.again = Some((next, what, by));
        }
        self.settle(now);
    }

    /// When something is due next.
    pub fn next(&self) -> Option<f64> {
        let opens = self.press.as_ref().and_then(|p| {
            let (t, _) = p.came.filter(|_| p.over.is_some())?;
            Some(t + SETTLES)
        });
        let lets_go = (self.holds && self.open.is_none()).then(|| self.quiet());
        let closes = self.closes.map(|c| c.0);
        let again = self.again.map(|a| a.0);
        [opens, lets_go, closes, again]
            .into_iter()
            .flatten()
            .reduce(f64::min)
    }

    /// The other keyboards can be let go of then.
    fn quiet(&self) -> f64 {
        self.key_at + if self.held.is_empty() { QUIET } else { STUCK }
    }

    /// Hold the other keyboards, or let go of them. In the app a hand may be
    /// a key, too, and that is not meant for us then.
    fn settle(&mut self, now: f64) {
        let hold = match &self.open {
            Some(_) => self.outside.is_empty() && !self.closes.is_some_and(|c| c.1),
            None => self.holds && self.outside.is_empty() && now < self.quiet(),
        };
        if hold != self.holds {
            self.holds = hold;
            let held = std::mem::take(&mut self.held);
            if hold {
                self.todo.push(Do::Hold);
                return;
            }
            // What we pressed is ours to let go of, too.
            let on = held.into_iter().filter(|(_, went)| *went == Went::On);
            self.todo.extend(on.map(|(code, _)| Do::Pass(code, false)));
            self.todo.push(Do::LetGo);
        }
    }
}

/// The display the keyboard is on while it is open, and its left, top, right
/// and lower side (shares of that).
pub type Spot = (String, [f64; 4]);

/// The name of the file in `$XDG_RUNTIME_DIR` with that, for `catostv-inputd`:
/// a hand there is a plain finger, and mouse mode has a break.
pub const STATE: &str = "catostv-keyboard";

/// Write it. Empty: it is not open.
pub fn say(at: Option<&Spot>) {
    let path = crate::env::runtime_dir().join(STATE);
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, write(at)).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

pub fn said() -> Option<Spot> {
    parse(&std::fs::read_to_string(crate::env::runtime_dir().join(STATE)).ok()?)
}

fn write(at: Option<&Spot>) -> String {
    at.map_or(String::new(), |(display, [l, t, r, b])| {
        format!("{display} {l:.4} {t:.4} {r:.4} {b:.4}\n")
    })
}

fn parse(text: &str) -> Option<Spot> {
    let mut words = text.split_ascii_whitespace();
    let display = words.next()?;
    let sides: Vec<f64> = words.map(|w| w.parse().ok()).collect::<Option<_>>()?;
    Some((display.into(), sides.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::{KEY_BACK, KEY_F2, KEY_OK};

    const fn text_box(lines: bool, secret: bool, terminal: bool) -> Event {
        Event::Box {
            lines,
            secret,
            terminal,
        }
    }
    const BOX: Event = text_box(false, false, false);
    const PASSWORD: Event = text_box(false, true, false);
    const NOTES: Event = text_box(true, false, false);
    const TERMINAL: Event = text_box(false, false, true);

    fn hand(id: Id, y: f64, pressed: bool) -> Hand {
        Hand {
            id,
            display: "TV".into(),
            x: 0.5,
            y,
            pressed,
            ..Default::default()
        }
    }

    impl Keyboard {
        /// Everything that is due until then, when it is due.
        fn until(&mut self, now: f64) {
            while let Some(t) = self.next().filter(|t| *t <= now) {
                self.tick(t);
            }
            self.tick(now);
        }

        fn tap(&mut self, y: f64, now: f64) {
            self.hand(&hand(1, y, true), On::Elsewhere, true, now);
            self.hand(&hand(1, y, false), On::Elsewhere, true, now + 0.1);
        }

        fn is_open(&self) -> bool {
            self.open.is_some()
        }

        fn hits(&mut self, kind: KeyKind, now: f64) {
            let key = |k: &(At, crate::osk::KeyCap, [f32; 4])| k.1.kind == kind;
            let at = self.keys.places(900.0).into_iter().find(key).unwrap().0;
            self.down(Who::Finger(0), at, now);
            self.up(Who::Finger(0));
        }

        fn set_focus_elsewhere(&mut self) {
            self.keys.set_focus(2, 2);
        }

        fn strikes(&mut self, code: u16, now: f64) {
            for down in [true, false] {
                self.hear(Event::Key { code, down }, now);
            }
        }
    }

    /// Open, because of a press into a text box; that was at 1.
    fn opened() -> Keyboard {
        let mut k = Keyboard::new();
        k.tap(0.3, 0.5);
        k.hear(BOX, 0.62);
        k.until(1.0);
        assert!(k.is_open());
        assert_eq!(k.take(), [Do::Hold]);
        k
    }

    #[test]
    fn a_terminal_waits_all_the_time_and_makes_room() {
        let mut k = Keyboard::new();
        k.hear(TERMINAL, 1.0);
        k.until(5.0);
        assert!(!k.is_open(), "not by itself");
        k.tap(0.2, 9.0);
        k.until(10.0);
        assert!(k.is_open() && k.needs_room());
        assert_eq!(k.take(), [Do::Hold]);
        // Ctrl is for one letter, and is lit until then.
        let ctrl = (0, 1);
        k.hits(KeyKind::Ctrl, 11.0);
        k.set_focus_elsewhere();
        assert!(k.lit(ctrl) && k.take().is_empty());
        k.hits(KeyKind::Char('c'), 11.1);
        k.hits(KeyKind::Char('c'), 11.2);
        assert_eq!(k.take(), [Do::WithCtrl('c'), Do::Write('c')]);
        assert!(!k.lit(ctrl));
        k.hits(KeyKind::Escape, 11.3);
        k.hits(KeyKind::Arrow(Edge::Up), 11.4);
        k.hits(KeyKind::Enter, 11.5);
        let pressed = [KEY_ESC, KEY_UP, KEY_ENTER].map(Do::Press);
        assert_eq!(k.take(), pressed);
        // Neither Return nor a press in the terminal closes it.
        k.tap(0.3, 12.0);
        k.until(20.0);
        assert!(k.is_open() && k.needs_room());
        // Its window is gone: so is the keyboard, and the next box is none.
        k.hear(Event::NoBox, 21.0);
        k.until(22.0);
        assert!(!k.is_open() && !k.needs_room());
        k.tap(0.3, 23.0);
        k.until(25.0);
        assert!(!k.is_open());
        k.tap(0.3, 30.0);
        k.hear(BOX, 30.2);
        k.until(31.0);
        assert!(k.is_open() && !k.needs_room());
        assert_eq!(k.keys().rows()[0][0].label, "1");
    }

    #[test]
    fn a_press_that_leads_to_a_text_box_opens_it() {
        let mut k = Keyboard::new();
        k.tap(0.3, 1.0);
        k.until(1.5);
        assert!(!k.is_open() && k.take().is_empty());
        k.hear(BOX, 1.5);
        k.until(1.55);
        assert!(!k.is_open(), "it may say that it is none at once");
        k.until(1.57);
        let place = |top| Place {
            display: "TV".into(),
            top,
        };
        assert_eq!(k.place(), Some(&place(false)));
        assert_eq!(k.take(), [Do::Hold]);
        // Lower down it would be covered, or the next one would.
        for (y, top) in [(0.1, false), (0.45, false), (0.5, true), (0.95, true)] {
            let mut k = Keyboard::new();
            k.tap(y, 1.0);
            k.hear(BOX, 1.2);
            k.until(2.0);
            assert_eq!(k.place(), Some(&place(top)), "{y}");
        }
        // Mouse mode; where that was comes a moment later.
        for (y, top) in [(None, false), (Some(0.2), false), (Some(0.8), true)] {
            let mut k = Keyboard::new();
            k.click(1.0);
            k.hear(BOX, 1.01);
            if let Some(y) = y {
                k.clicked_at("TV", y);
            }
            k.until(2.0);
            assert_eq!(k.place().map(|p| p.top), Some(top));
        }
    }

    #[test]
    fn nothing_else_opens_it() {
        // Nobody pressed: a page that puts the cursor somewhere by itself.
        let mut k = Keyboard::new();
        k.hear(BOX, 1.0);
        k.until(2.0);
        assert!(!k.is_open());
        // On nothing, while a text box had the focus.
        k.tap(0.3, 3.0);
        k.hear(BOX, 3.2);
        k.hear(Event::NoBox, 3.2);
        k.until(6.0);
        assert!(!k.is_open());
        // Too late, but a password is often asked for on the next page.
        k.tap(0.3, 10.0);
        k.hear(BOX, 12.2);
        k.until(12.5);
        assert!(!k.is_open());
        k.hear(PASSWORD, 16.0);
        k.until(16.5);
        assert!(k.is_open());
        // A drag that began on a text box.
        let mut k = Keyboard::new();
        k.hand(&hand(1, 0.3, true), On::Elsewhere, true, 1.0);
        k.hear(BOX, 1.1);
        k.until(3.0);
        assert!(!k.is_open(), "not as long as it presses");
        let holds = Hand {
            holds: true,
            ..hand(1, 0.2, true)
        };
        k.hand(&holds, On::Elsewhere, true, 3.0);
        k.hand(&hand(1, 0.1, false), On::Elsewhere, true, 3.5);
        k.until(5.0);
        assert!(!k.is_open());
        // A hand that goes while it presses, and one on our own pages.
        k.hand(&hand(1, 0.3, true), On::Elsewhere, true, 6.0);
        k.hear(BOX, 6.1);
        k.hand_gone(1, 6.2);
        k.until(7.0);
        k.hand(&hand(1, 0.3, true), On::Elsewhere, false, 8.0);
        k.hand(&hand(1, 0.3, false), On::Elsewhere, false, 8.1);
        k.hear(BOX, 8.2);
        k.until(9.0);
        assert!(!k.is_open() && k.take().is_empty());
    }

    #[test]
    fn it_closes_when_nobody_waits_for_text() {
        let mut k = opened();
        k.hear(Event::NoBox, 2.0);
        k.hear(BOX, 2.2);
        k.until(3.0);
        assert!(k.is_open(), "the next box");
        k.hear(Event::NoBox, 3.0);
        k.until(3.2);
        assert!(k.is_open());
        k.until(3.3);
        assert!(!k.is_open());
        assert_eq!(k.take(), [Do::LetGo]);
        // The same box again without a press: it stays away.
        k.hear(BOX, 4.0);
        k.until(5.0);
        assert!(!k.is_open());
    }

    #[test]
    fn a_press_elsewhere_closes_it_unless_a_text_box_comes_of_it() {
        let mut k = opened();
        k.hand(&hand(1, 0.2, true), On::Elsewhere, true, 2.0);
        assert_eq!(k.take(), [Do::LetGo], "the hand may be a key there");
        k.until(3.0);
        k.hand(&hand(1, 0.2, false), On::Elsewhere, true, 3.0);
        k.until(3.3);
        assert!(k.is_open());
        k.until(3.4);
        assert!(!k.is_open() && k.take().is_empty());

        let mut k = opened();
        k.tap(0.5, 2.0);
        k.hear(BOX, 2.2);
        k.until(4.0);
        assert_eq!(k.place().map(|p| p.top), Some(false), "it stays there");
        assert_eq!(k.take(), [Do::LetGo, Do::Hold]);
        // A drag changes nothing.
        let holds = Hand {
            holds: true,
            ..hand(1, 0.2, true)
        };
        k.hand(&hand(1, 0.3, true), On::Elsewhere, true, 5.0);
        k.hand(&holds, On::Elsewhere, true, 5.1);
        k.until(6.0);
        assert_eq!(k.take(), [Do::LetGo]);
        k.hand(&hand(1, 0.1, false), On::Elsewhere, true, 6.0);
        k.until(8.0);
        assert!(k.is_open());
        assert_eq!(k.take(), [Do::Hold]);
        // On the keyboard, but next to its keys.
        k.hand(&hand(1, 0.9, true), On::Panel, true, 8.0);
        k.hand(&hand(1, 0.9, false), On::Panel, true, 8.1);
        k.pointer(On::Panel);
        k.click(8.2);
        k.until(9.0);
        assert!(k.is_open() && k.take().is_empty());
        k.pointer(On::Elsewhere);
        k.click(9.0);
        k.until(10.0);
        assert!(!k.is_open());
    }

    #[test]
    fn what_the_user_opened_the_user_closes() {
        let mut k = Keyboard::new();
        k.hand(&hand(1, 0.9, true), On::Elsewhere, true, 0.1);
        k.hand(&hand(1, 0.9, false), On::Elsewhere, true, 0.2);
        k.ask(Some(true), 1.0);
        assert_eq!(k.place().unwrap().display, "TV");
        assert_eq!(k.take(), [Do::Hold]);
        k.hear(Event::NoBox, 1.5);
        k.hits(KeyKind::Enter, 2.0);
        k.until(3.0);
        k.tap(0.2, 3.0);
        k.until(5.0);
        assert!(k.is_open());
        assert_eq!(k.take(), [Do::Press(KEY_ENTER), Do::LetGo, Do::Hold]);
        k.ask(None, 5.0);
        assert!(!k.is_open());
        k.ask(None, 6.0);
        assert!(k.is_open());
        k.ask(Some(false), 7.0);
        assert!(!k.is_open());
        // One that a text box opened stays when the user wants it to.
        let mut k = opened();
        k.ask(Some(true), 2.0);
        k.hear(Event::NoBox, 2.1);
        k.until(4.0);
        assert!(k.is_open());
        k.hits(KeyKind::Done, 4.0);
        assert!(!k.is_open());
        // And the next is as usual.
        k.tap(0.3, 5.0);
        k.hear(BOX, 5.2);
        k.until(6.0);
        k.hear(Event::NoBox, 6.0);
        k.until(7.0);
        assert!(!k.is_open());
    }

    #[test]
    fn return_ends_it_unless_it_begins_a_new_line() {
        let mut k = opened();
        k.hits(KeyKind::Enter, 2.0);
        k.until(2.3);
        assert!(k.is_open());
        k.until(2.4);
        assert!(!k.is_open());
        // The page that came asks for the password.
        k.hear(Event::NoBox, 4.0);
        k.hear(PASSWORD, 5.0);
        k.until(5.5);
        assert_eq!(k.place().map(|p| p.top), Some(false));
        k.hits(KeyKind::Move, 6.0);
        k.hits(KeyKind::Enter, 7.0);
        k.until(8.0);
        k.hear(PASSWORD, 9.0);
        k.until(9.5);
        assert_eq!(k.place().map(|p| p.top), Some(true), "where it was");
        // Something of this box is told after it, or it has lines.
        k.hits(KeyKind::Enter, 10.0);
        k.hear(BOX, 10.1);
        k.until(11.0);
        assert!(k.is_open());
        k.hear(NOTES, 11.0);
        k.hits(KeyKind::Enter, 11.5);
        k.until(13.0);
        assert!(k.is_open());
    }

    #[test]
    fn what_is_pressed_on_it_is_typed() {
        let mut k = opened();
        k.hits(KeyKind::Char('q'), 2.0);
        k.hits(KeyKind::Shift, 2.1);
        k.hits(KeyKind::Char('W'), 2.2);
        k.hits(KeyKind::Char('e'), 2.3);
        k.hits(KeyKind::Space, 2.4);
        k.hits(KeyKind::Next, 2.5);
        let typed = [
            Do::Write('q'),
            Do::Write('W'),
            Do::Write('e'),
            Do::Write(' '),
            Do::Press(KEY_TAB),
        ];
        assert_eq!(k.take(), typed);
        // Delete goes on as long as it is held.
        let delete = (4, 3);
        k.down(Who::Finger(1), delete, 3.0);
        assert!(k.pressed(delete) && k.lit(delete));
        k.until(3.49);
        assert_eq!(k.take().len(), 1);
        k.until(3.69);
        assert_eq!(k.take(), [Do::Press(KEY_BACKSPACE); 4]);
        k.up(Who::Finger(2));
        k.until(3.81);
        assert_eq!(k.take().len(), 2, "that was another finger");
        // (A program that hung for a while doesn't make up for it.)
        k.tick(10.0);
        assert_eq!(k.take().len(), 1);
        k.up(Who::Finger(1));
        k.until(20.0);
        assert!(k.take().is_empty() && !k.pressed(delete));
        k.hits(KeyKind::Done, 20.0);
        assert!(!k.is_open());
        k.down(Who::Pointer, (1, 0), 20.1);
        assert_eq!(k.take(), [Do::LetGo], "nothing is typed any more");
    }

    #[test]
    fn the_keys_of_remotes_work_on_it() {
        let mut k = opened();
        let key = |code, down| Event::Key { code, down };
        k.strikes(KEY_RIGHT, 2.0);
        assert_eq!(k.keys().focused_key().label, "w");
        k.strikes(KEY_OK, 2.1);
        assert_eq!(k.take(), [Do::Write('w')]);
        k.strikes(KEY_F2, 2.2);
        k.strikes(KEY_OK, 2.3);
        assert_eq!(k.take(), [Do::Write('W')]);
        // An arrow that is held goes on.
        k.hear(key(KEY_DOWN, true), 3.0);
        k.until(3.39);
        assert_eq!(k.keys().focused_key().label, "s");
        k.until(3.55);
        assert_eq!(k.keys().focus().0, 4);
        k.hear(key(KEY_DOWN, false), 3.55);
        k.until(4.0);
        assert_eq!(k.keys().focus().0, 4);
        // So does delete.
        k.keys.set_focus(4, 3);
        k.hear(key(KEY_OK, true), 5.0);
        k.until(5.57);
        k.hear(key(KEY_OK, false), 5.57);
        k.until(6.0);
        assert_eq!(k.take(), [Do::Press(KEY_BACKSPACE); 3]);
        // What was down before is the program's to let go of.
        k.hear(key(KEY_LEFT, false), 6.0);
        assert_eq!(k.take(), [Do::Pass(KEY_LEFT, false)]);
        // Volume is not for us.
        k.strikes(115, 6.1);
        assert_eq!(k.take(), [Do::Pass(115, true), Do::Pass(115, false)]);
        // Back closes it, and the others are held until it is up again.
        k.hear(key(KEY_BACK, true), 7.0);
        assert!(!k.is_open());
        k.until(7.9);
        assert!(k.take().is_empty());
        k.hear(key(KEY_BACK, false), 8.0);
        k.until(8.2);
        assert!(k.take().is_empty());
        k.until(8.4);
        assert_eq!(k.take(), [Do::LetGo]);
        assert_eq!(k.next(), None);
    }

    #[test]
    fn a_real_keyboard_takes_over() {
        let mut k = opened();
        let key = |code, down| Event::Key { code, down };
        // Shift, h, i; the last two overlap.
        k.hear(key(42, true), 2.0);
        assert!(k.is_open());
        k.hear(key(35, true), 2.1);
        assert!(!k.is_open());
        k.hear(key(23, true), 2.2);
        for (code, at) in [(35, 2.25), (42, 2.3), (23, 2.5)] {
            k.hear(key(code, false), at);
        }
        let passed = [
            (42, true),
            (35, true),
            (23, true),
            (35, false),
            (42, false),
            (23, false),
        ];
        assert_eq!(k.take(), passed.map(|(c, d)| Do::Pass(c, d)));
        k.until(2.7);
        assert!(k.take().is_empty());
        k.until(3.0);
        assert_eq!(k.take(), [Do::LetGo]);
        // A key that never comes up.
        let mut k = opened();
        k.hear(key(35, true), 2.0);
        k.until(4.9);
        assert_eq!(k.take(), [Do::Pass(35, true)]);
        k.until(5.1);
        assert_eq!(k.take(), [Do::Pass(35, false), Do::LetGo]);
    }

    #[test]
    fn shift_goes_on_together_with_what_it_is_for() {
        let mut k = opened();
        let key = |code, down| Event::Key { code, down };
        let shift = |n| Event::Modifiers([n, 0, 0, 0]);
        for e in [key(42, true), shift(1), key(35, true), key(35, false)] {
            k.hear(e, 2.0);
        }
        for e in [key(42, false), shift(0)] {
            k.hear(e, 2.0);
        }
        let want = [
            Do::Pass(42, true),
            Do::Modifiers([1, 0, 0, 0]),
            Do::Pass(35, true),
            Do::Pass(35, false),
            Do::Pass(42, false),
            Do::Modifiers([0; 4]),
        ];
        assert_eq!(k.take(), want);
    }

    /// Whatever the number of a character would be on a keyboard: Escape,
    /// OK, an arrow or Shift.
    #[test]
    fn what_the_phone_writes_reaches_the_program() {
        for code in [1, 28, 42, 103] {
            let mut k = opened();
            for down in [true, false] {
                k.hear(Event::Written { code, down }, 2.0);
            }
            assert_eq!(k.take(), [Do::Pass(code, true), Do::Pass(code, false)]);
            assert!(!k.is_open(), "{code}");
        }
    }

    /// The second player clicks on a key while the first one leads: the click
    /// is told at once, and where the pointer is a moment later.
    #[test]
    fn a_click_that_comes_before_its_pointer_is_no_click_elsewhere() {
        let mut k = opened();
        k.click(2.0);
        k.pointer(On::Key((1, 1)));
        k.until(3.0);
        assert!(k.is_open());
        // In the app it is.
        k.pointer(On::Elsewhere);
        k.click(4.0);
        k.until(5.0);
        assert!(!k.is_open());
        // After Return it goes, with the pointer on it or not.
        let mut k = opened();
        k.pointer(On::Key((1, 1)));
        k.hits(KeyKind::Enter, 2.0);
        k.pointer(On::Panel);
        k.until(3.0);
        assert!(!k.is_open());
    }

    #[test]
    fn in_android_the_helper_says_where_the_box_is() {
        let at = |top, bottom| Some(([0.2, top, 0.8, bottom], false));
        // It may know before the hand lets go.
        let mut k = Keyboard::new();
        k.hand(&hand(1, 0.3, true), On::Elsewhere, true, 1.0);
        k.in_android(at(0.25, 0.35), 1.1);
        k.until(2.0);
        assert!(!k.is_open());
        k.hand(&hand(1, 0.3, false), On::Elsewhere, true, 2.0);
        k.until(2.1);
        assert_eq!(k.place().map(|p| p.top), Some(false));
        // Return leads to the next one, which it would cover.
        k.hits(KeyKind::Enter, 3.0);
        k.in_android(at(0.6, 0.7), 3.2);
        k.until(4.0);
        assert_eq!(k.place().map(|p| p.top), Some(true));
        k.in_android(None, 4.0);
        k.until(5.0);
        assert!(!k.is_open());
        // One that fills the screen is covered anyway.
        k.in_android(at(0.1, 0.9), 6.0);
        k.until(6.1);
        assert_eq!(k.place().map(|p| p.top), Some(false), "OK on a remote");
        k.ask(Some(false), 7.0);
        // While a hand drags a list, and right after that.
        k.hand(&hand(1, 0.3, true), On::Elsewhere, true, 8.0);
        let holds = Hand {
            holds: true,
            ..hand(1, 0.2, true)
        };
        k.hand(&holds, On::Elsewhere, true, 8.1);
        k.in_android(at(0.2, 0.3), 8.2);
        k.hand(&hand(1, 0.1, false), On::Elsewhere, true, 9.0);
        k.in_android(at(0.2, 0.3), 9.1);
        k.until(11.0);
        assert!(!k.is_open());
        k.in_android(at(0.2, 0.3), 11.0);
        k.until(11.1);
        assert!(k.is_open());
    }

    #[test]
    fn keys_are_lit_under_every_hand() {
        let mut k = opened();
        let (q, w, e) = ((1, 0), (1, 1), (1, 2));
        assert!(k.lit(q), "where the arrows begin");
        k.hand(&hand(1, 0.9, false), On::Key(w), true, 2.0);
        k.hand(&hand(2, 0.9, false), On::Key(e), true, 2.0);
        k.hand(&hand(2, 0.9, false), On::Key(e), true, 2.1);
        assert!(!k.lit(q) && k.lit(w) && k.lit(e));
        assert_eq!(k.take(), [Do::Feel(1), Do::Feel(2)], "once each");
        // The arrows go on from there.
        k.strikes(KEY_RIGHT, 3.0);
        assert!(k.lit(w) && k.lit(e) && k.lit((1, 3)));
        k.hand(&hand(1, 0.9, false), On::Panel, true, 3.1);
        k.hand_gone(2, 3.2);
        k.pointer(On::Key(q));
        assert!(k.lit(q) && !k.lit(w) && !k.lit(e) && !k.lit((1, 3)));
        // It feels nothing where no keyboard is.
        k.ask(Some(false), 4.0);
        k.take();
        k.hand(&hand(1, 0.9, false), On::Key(w), true, 4.1);
        assert!(k.take().is_empty());
    }

    #[test]
    fn it_fits_on_every_display() {
        for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (1024.0, 768.0)] {
            for inset in [0.0, 0.05] {
                let bottom = Place::default().on(w, h, inset);
                let top = Place {
                    top: true,
                    ..Place::default()
                };
                let top = top.on(w, h, inset);
                for [x, y, kw, kh] in [bottom, top] {
                    assert!(x >= w * inset && x + kw <= w * (1.0 - inset) + 0.01);
                    assert!(y >= h * inset && y + kh <= h * (1.0 - inset) + 0.01);
                    assert!((kw / kh - WIDTH / HEIGHT).abs() < 0.001);
                }
                assert!(top[1] + top[3] < h * 0.5 && bottom[1] > h * 0.5);
            }
        }
        let [_, y, _, kh] = Place::default().on(1920.0, 1080.0, 0.0);
        assert!((y / 1080.0 - COVERS).abs() < 0.001);
        assert!((y + kh - (1080.0 - 36.0)).abs() < 0.01);
    }

    #[test]
    fn where_it_is_can_be_read() {
        let sides = [0.1, 0.5, 0.9, 1.0];
        let text = "HDMI-A-1 0.1000 0.5000 0.9000 1.0000\n";
        assert_eq!(parse(text), Some(("HDMI-A-1".into(), sides)));
        for text in ["", "HDMI-A-1", "A 1 2 3", "A 1 2 3 x", "A 1 2 3 4 5"] {
            assert_eq!(parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn where_it_is_can_be_written_down() {
        let at = ("HDMI-A-1".to_string(), [0.125, 0.5, 0.875, 1.0]);
        assert_eq!(parse(&write(Some(&at))), Some(at));
        assert_eq!(parse(&write(None)), None);
        for text in ["", "HDMI-A-1", "HDMI-A-1 0.1 0.2 0.3", "HDMI-A-1 a b c d"] {
            assert_eq!(parse(text), None, "{text:?}");
        }
    }
}
