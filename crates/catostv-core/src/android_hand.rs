//! The hands in Android.
//!
//! Everywhere else a hand is a finger on a touch screen. Apps for Android TV
//! are made for a remote: many of their cards and buttons know only the
//! D-pad, and neither a finger nor a mouse does anything there. So a helper
//! inside Android (`android/hand/Hand.java`, which also describes what is
//! said) tells what lies under each hand and gives it the focus, and what the
//! finger does becomes what a remote would do: a press is OK, a long one is
//! OK held down, and a list that is taken hold of moves along. Where there is
//! nothing to help with (websites, games, apps for a phone), or while the
//! helper isn't there, a finger stays a finger. It also tells when a press led
//! to a text box, for the keyboard.
//!
//! The on-screen keyboard over an app is no business of Android's: a hand there
//! is a plain finger, and the helper doesn't hear of it.
//!
//! [`Reach`] is where that is decided. The engine's fingers and the helper's
//! lines go in with a time in seconds, [`Do`]s come out; there are no devices
//! and no clock. [`Helper`] is the line to it.

use crate::wiimote::seat::Id;
use std::collections::BTreeMap;
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::path::Path;

/// Where the helper is started by connecting (`catostv-android-hand.socket`).
pub const SOCKET: &str = "/run/catostv-android-hand.sock";

/// The helper hears of a hand that moves this often (seconds).
const EVERY: f64 = 0.03;
/// Held still this long, a press is a long one, where there are long ones.
/// (Android adds the time it takes a held OK to be one.)
const LONG: f64 = 0.4;
/// Without an answer for this long the finger does it: an app that hangs.
const PATIENCE: f64 = 1.0;
/// How long the finger of a short press is on the screen.
const TAP: f64 = 0.05;

/// Something on the screen: left, top, right, bottom (shares of the display).
pub type Spot = [f64; 4];

/// Something to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Do {
    /// A line for the helper.
    Say(String),
    /// A real finger touches the screen here; `None` = it lifts.
    Finger(Id, Option<(f64, f64)>),
    /// A remote's OK, down or up.
    Ok(Id, bool),
    /// A frame around what the hand is on, or none.
    Frame(Id, Option<Spot>),
    /// A press led to this text box (`true`: it takes several lines), or
    /// nobody writes there any more.
    Box(Option<(Spot, bool)>),
}

/// What a hand is on.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Under {
    /// Something for a finger, or nobody knows.
    Finger,
    /// A TV app, and nothing to press there.
    Nothing,
    Spot(Spot),
}

/// What became of A.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Press {
    /// The finger is on the screen.
    Finger,
    /// Pressed over a TV app then, and not moved yet.
    Open { from: (f64, f64), since: f64 },
    /// The helper was asked to give the focus to what is there. `up`: A is
    /// let go of already.
    Aims {
        from: (f64, f64),
        asked: f64,
        up: bool,
    },
    /// It has the focus and knows no long press: it is pressed once A is let
    /// go of, unless the hand moves on first.
    Rests { from: (f64, f64) },
    /// The helper presses it once A is let go of.
    Clicks,
    /// OK is held down.
    Ok,
    /// The hand moves: is that a list? Here it is now.
    Takes {
        from: (f64, f64),
        at: (f64, f64),
        asked: f64,
    },
    /// The helper moves the list along.
    List,
    /// A short press with the finger, which lifts then.
    Tap { until: f64 },
}

#[derive(Debug)]
struct Hand {
    at: (f64, f64),
    /// What the helper heard last, and when.
    told: Option<(f64, f64)>,
    told_at: f64,
    under: Under,
    press: Option<Press>,
}

/// The hands in Android, as far as they are more than fingers.
#[derive(Debug, Default)]
pub struct Reach {
    /// The helper listens.
    ready: bool,
    hands: BTreeMap<Id, Hand>,
    /// It spoke of a text box.
    text: bool,
    keyboard: Option<Spot>,
}

fn place(word: &str, n: Id, at: (f64, f64)) -> Do {
    Do::Say(format!("{word} {n} {:.4} {:.4}", at.0, at.1))
}

impl Reach {
    /// The hand is here, or gone (or Android is).
    pub fn hand(&mut self, n: Id, at: Option<(f64, f64)>, now: f64) -> Vec<Do> {
        let mut out = Vec::new();
        let Some(at) = at else {
            if let Some(h) = self.hands.remove(&n) {
                end(n, h.press, &mut out);
                if h.told.is_some() && self.ready {
                    out.push(Do::Say(format!("off {n}")));
                }
                if let Under::Spot(_) = h.under {
                    out.push(Do::Frame(n, None));
                }
            }
            return out;
        };
        let h = self.hands.entry(n).or_insert(Hand {
            at,
            told: None,
            told_at: f64::NEG_INFINITY,
            under: Under::Finger,
            press: None,
        });
        h.at = at;
        self.tell(n, now, &mut out);
        out
    }

    /// The hand's finger comes down here, moves here, or lifts
    /// (`engine::Out::Finger`).
    pub fn finger(&mut self, n: Id, at: Option<(f64, f64)>, now: f64) -> Vec<Do> {
        let mut out = Vec::new();
        let ready = self.ready && !at.is_some_and(|at| within(self.keyboard, at));
        let Some(h) = self.hands.get_mut(&n) else {
            out.push(Do::Finger(n, at));
            return out;
        };
        let Some(at) = at else {
            let was = h.press.take();
            match was {
                Some(Press::Open { from, .. }) => {
                    out.push(place("aim", n, from));
                    h.press = Some(Press::Aims {
                        from,
                        asked: now,
                        up: true,
                    });
                }
                Some(Press::Aims { from, asked, .. }) => {
                    h.press = Some(Press::Aims {
                        from,
                        asked,
                        up: true,
                    });
                }
                Some(Press::Rests { .. }) => out.extend([Do::Ok(n, true), Do::Ok(n, false)]),
                Some(Press::Clicks) => out.push(Do::Say(format!("click {n}"))),
                Some(Press::Tap { .. }) => h.press = was,
                None => {}
                _ => end(n, was, &mut out),
            }
            return out;
        };
        h.at = at;
        match h.press {
            Some(Press::Finger) => out.push(Do::Finger(n, Some(at))),
            Some(
                Press::Open { from, .. }
                | Press::Rests { from }
                | Press::Aims {
                    from, up: false, ..
                },
            ) if at != from => {
                out.push(Do::Say(format!(
                    "hold {n} {:.4} {:.4} {:.4} {:.4}",
                    from.0, from.1, at.0, at.1
                )));
                h.press = Some(Press::Takes {
                    from,
                    at,
                    asked: now,
                });
            }
            Some(Press::Takes { from, asked, .. }) => {
                h.press = Some(Press::Takes { from, at, asked });
            }
            Some(Press::List) => self.tell(n, now, &mut out),
            // Pressed again before the last press is through with.
            Some(Press::Tap { .. }) => {
                out.push(Do::Finger(n, None));
                h.press = begin(h, ready, n, at, now, &mut out);
            }
            Some(_) => {}
            None => h.press = begin(h, ready, n, at, now, &mut out),
        }
        out
    }

    /// The finger is gone without having been let go of: no press.
    pub fn lost(&mut self, n: Id) -> Vec<Do> {
        let mut out = Vec::new();
        match self.hands.get_mut(&n) {
            Some(h) => end(n, h.press.take(), &mut out),
            None => out.push(Do::Finger(n, None)),
        }
        out
    }

    /// OK of a remote was let go of, without a hand: the helper sees to the
    /// text box that this may have led to, too.
    pub fn ok(&self) -> Vec<Do> {
        match self.ready && self.keyboard.is_none() {
            true => vec![Do::Say("ok".into())],
            false => Vec::new(),
        }
    }

    /// The keyboard is there now, or nowhere.
    pub fn keyboard(&mut self, at: Option<Spot>, now: f64) -> Vec<Do> {
        let mut out = Vec::new();
        if self.keyboard != at {
            self.keyboard = at;
            for n in self.hands.keys().copied().collect::<Vec<_>>() {
                self.tell(n, now, &mut out);
            }
        }
        out
    }

    /// The helper hears where a hand is, unless it just did, or that it is on
    /// the keyboard now.
    fn tell(&mut self, n: Id, now: f64, out: &mut Vec<Do>) {
        let keyboard = self.keyboard;
        let Some(h) = self.hands.get_mut(&n).filter(|_| self.ready) else {
            return;
        };
        if h.types(keyboard) {
            if h.told.take().is_some() {
                out.push(Do::Say(format!("off {n}")));
            }
            if let Under::Spot(_) = std::mem::replace(&mut h.under, Under::Finger) {
                out.push(Do::Frame(n, None));
            }
            return;
        }
        let Some(word) = h.word() else {
            return;
        };
        if h.told == Some(h.at) || now - h.told_at < EVERY {
            return;
        }
        (h.told, h.told_at) = (Some(h.at), now);
        out.push(place(word, n, h.at));
    }

    /// The helper says something.
    pub fn heard(&mut self, line: &str, now: f64) -> Vec<Do> {
        let mut out = Vec::new();
        let words: Vec<&str> = line.split_ascii_whitespace().collect();
        if words == ["ready"] {
            self.ready = true;
            for n in self.hands.keys().copied().collect::<Vec<_>>() {
                self.tell(n, now, &mut out);
            }
            return out;
        }
        if let ["box", sides @ .., "lines"] | ["box", sides @ ..] = words.as_slice() {
            if let Some(at) = spot(sides) {
                self.text = true;
                out.push(Do::Box(Some((at, words.ends_with(&["lines"])))));
            }
            return out;
        }
        if words == ["nobox"] {
            self.no_text(&mut out);
            return out;
        }
        let Some((n, h)) = (words.get(1))
            .and_then(|w| w.parse().ok())
            .and_then(|n| Some((n, self.hands.get_mut(&n)?)))
        else {
            return out;
        };
        match (words[0], &words[2..]) {
            // (Too late: it is on the keyboard by now.)
            ("spot", _) if h.told.is_none() => {}
            ("spot", rest) => {
                let under = match rest {
                    [] => Under::Nothing,
                    ["finger"] => Under::Finger,
                    sides => match spot(sides) {
                        Some(s) => Under::Spot(s),
                        None => return out,
                    },
                };
                let frame = |u: Under| match u {
                    Under::Spot(s) => Some(s),
                    _ => None,
                };
                if frame(under) != frame(h.under) {
                    out.push(Do::Frame(n, frame(under)));
                }
                h.under = under;
            }
            ("aimed", [how]) => {
                let Some(Press::Aims { from, up, .. }) = h.press else {
                    return out;
                };
                h.press = match (*how, up) {
                    ("short", false) => Some(Press::Rests { from }),
                    ("ok" | "short", true) => {
                        out.extend([Do::Ok(n, true), Do::Ok(n, false)]);
                        None
                    }
                    ("ok", false) => {
                        out.push(Do::Ok(n, true));
                        Some(Press::Ok)
                    }
                    ("click", true) => {
                        out.push(Do::Say(format!("click {n}")));
                        None
                    }
                    ("click", false) => Some(Press::Clicks),
                    _ => touch(n, from, up, now, &mut out),
                };
                self.tell(n, now, &mut out);
            }
            ("held", [how]) => {
                let Some(Press::Takes { from, at, .. }) = h.press else {
                    return out;
                };
                if *how == "list" {
                    h.press = Some(Press::List);
                    self.tell(n, now, &mut out);
                } else {
                    out.extend([Do::Finger(n, Some(from)), Do::Finger(n, Some(at))]);
                    h.press = Some(Press::Finger);
                }
            }
            _ => {}
        }
        out
    }

    fn no_text(&mut self, out: &mut Vec<Do>) {
        if std::mem::take(&mut self.text) {
            out.push(Do::Box(None));
        }
    }

    /// The helper is gone. What was held stays held, by a finger.
    pub fn gone(&mut self, now: f64) -> Vec<Do> {
        let mut out = Vec::new();
        self.ready = false;
        self.no_text(&mut out);
        for (&n, h) in &mut self.hands {
            h.told = None;
            if let Under::Spot(_) = std::mem::replace(&mut h.under, Under::Finger) {
                out.push(Do::Frame(n, None));
            }
            h.press = match h.press {
                Some(Press::Open { from, .. } | Press::Rests { from }) => {
                    touch(n, from, false, now, &mut out)
                }
                Some(Press::Aims { from, up, .. }) => touch(n, from, up, now, &mut out),
                Some(Press::Takes { from, at, .. }) => {
                    out.extend([Do::Finger(n, Some(from)), Do::Finger(n, Some(at))]);
                    Some(Press::Finger)
                }
                Some(Press::Clicks | Press::List) => None,
                other => other,
            };
        }
        out
    }

    /// Android is not in front any more: nothing stays pressed there.
    pub fn leave(&mut self, now: f64) -> Vec<Do> {
        let hands: Vec<Id> = self.hands.keys().copied().collect();
        let mut out: Vec<Do> = (hands.into_iter())
            .flat_map(|n| self.hand(n, None, now))
            .collect();
        self.no_text(&mut out);
        out
    }

    /// Time passes.
    pub fn tick(&mut self, now: f64) -> Vec<Do> {
        let mut out = Vec::new();
        for n in self.hands.keys().copied().collect::<Vec<_>>() {
            let Some(h) = self.hands.get_mut(&n) else {
                continue;
            };
            if h.press.and_then(Press::due).is_some_and(|t| now >= t) {
                h.press = match h.press {
                    Some(Press::Open { from, .. }) => {
                        out.push(place("aim", n, from));
                        Some(Press::Aims {
                            from,
                            asked: now,
                            up: false,
                        })
                    }
                    Some(Press::Aims { from, up, .. }) => touch(n, from, up, now, &mut out),
                    Some(Press::Takes { from, at, .. }) => {
                        // It may take hold of the list yet.
                        out.push(Do::Say(format!("drop {n}")));
                        out.extend([Do::Finger(n, Some(from)), Do::Finger(n, Some(at))]);
                        Some(Press::Finger)
                    }
                    Some(Press::Tap { .. }) => {
                        out.push(Do::Finger(n, None));
                        None
                    }
                    other => other,
                };
            }
            self.tell(n, now, &mut out);
        }
        out
    }

    /// When [`Self::tick`] has something to do.
    pub fn next(&self) -> Option<f64> {
        let presses = self
            .hands
            .values()
            .filter_map(|h| h.press.and_then(Press::due));
        let moves = (self.hands.values())
            .filter(|h| self.ready && h.told != Some(h.at) && h.word().is_some())
            .filter(|h| !h.types(self.keyboard))
            .map(|h| h.told_at + EVERY);
        presses.chain(moves).min_by(f64::total_cmp)
    }
}

impl Hand {
    /// It is on the keyboard, and not busy with something in the app.
    fn types(&self, keyboard: Option<Spot>) -> bool {
        self.word() == Some("at") && within(keyboard, self.at)
    }

    /// How the helper is told where it is now, if that is of any use.
    fn word(&self) -> Option<&'static str> {
        match self.press {
            None | Some(Press::Finger | Press::Tap { .. } | Press::Ok) => Some("at"),
            Some(Press::List) => Some("drag"),
            // It knows where that began, and nothing else counts.
            Some(_) => None,
        }
    }
}

impl Press {
    /// When something happens by itself.
    fn due(self) -> Option<f64> {
        match self {
            Self::Open { since, .. } => Some(since + LONG),
            Self::Aims { asked, .. } | Self::Takes { asked, .. } => Some(asked + PATIENCE),
            Self::Tap { until } => Some(until),
            Self::Finger | Self::Rests { .. } | Self::Clicks | Self::Ok | Self::List => None,
        }
    }
}

/// A is pressed here.
fn begin(
    h: &Hand,
    ready: bool,
    n: Id,
    at: (f64, f64),
    now: f64,
    out: &mut Vec<Do>,
) -> Option<Press> {
    if ready && h.under != Under::Finger {
        return Some(Press::Open {
            from: at,
            since: now,
        });
    }
    if ready {
        out.push(place("touch", n, at));
    }
    out.push(Do::Finger(n, Some(at)));
    Some(Press::Finger)
}

/// A finger has to do it after all; `up`: A is let go of already.
fn touch(n: Id, from: (f64, f64), up: bool, now: f64, out: &mut Vec<Do>) -> Option<Press> {
    out.push(Do::Finger(n, Some(from)));
    Some(match up {
        true => Press::Tap { until: now + TAP },
        false => Press::Finger,
    })
}

fn within(spot: Option<Spot>, (x, y): (f64, f64)) -> bool {
    spot.is_some_and(|[l, t, r, b]| (l..r).contains(&x) && (t..b).contains(&y))
}

/// Nothing of it stays down.
fn end(n: Id, press: Option<Press>, out: &mut Vec<Do>) {
    match press {
        Some(Press::Finger | Press::Tap { .. }) => out.push(Do::Finger(n, None)),
        Some(Press::Ok) => out.push(Do::Ok(n, false)),
        Some(Press::List | Press::Takes { .. }) => out.push(Do::Say(format!("drop {n}"))),
        Some(Press::Open { .. } | Press::Aims { .. } | Press::Rests { .. } | Press::Clicks)
        | None => {}
    }
}

fn spot(words: &[&str]) -> Option<Spot> {
    let sides: Vec<f64> = words.iter().filter_map(|w| w.parse().ok()).collect();
    let s: Spot = sides.try_into().ok()?;
    let inside = s.iter().all(|v| (0.0..=1.0).contains(v));
    (inside && s[0] < s[2] && s[1] < s[3]).then_some(s)
}

/// The line to the helper. Connecting starts it, and it ends with the line.
#[derive(Debug)]
pub struct Helper {
    stream: UnixStream,
    /// The beginning of a line whose end has not come yet.
    rest: Vec<u8>,
}

impl Helper {
    pub fn connect(path: &Path) -> io::Result<Self> {
        Self::on(UnixStream::connect(path)?)
    }

    fn on(stream: UnixStream) -> io::Result<Self> {
        // The hand never waits for an app.
        stream.set_nonblocking(true)?;
        Ok(Self {
            stream,
            rest: Vec::new(),
        })
    }

    pub fn fd(&self) -> RawFd {
        self.stream.as_raw_fd()
    }

    /// Somebody who doesn't listen for so long that this can't be said any
    /// more is as good as gone.
    pub fn say(&mut self, line: &str) -> io::Result<()> {
        self.stream.write_all(format!("{line}\n").as_bytes())
    }

    /// What it said since the last time; an error when it is gone.
    pub fn lines(&mut self) -> io::Result<Vec<String>> {
        let mut buf = [0; 4096];
        let mut lines = Vec::new();
        loop {
            match self.stream.read(&mut buf) {
                Ok(0) if lines.is_empty() => return Err(ErrorKind::UnexpectedEof.into()),
                Ok(0) => break,
                Ok(n) => self.rest.extend(&buf[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
            while let Some(end) = self.rest.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.rest.drain(..=end).collect();
                lines.push(String::from_utf8_lossy(&line[..end]).into_owned());
            }
            if self.rest.len() > 4096 {
                return Err(ErrorKind::InvalidData.into());
            }
        }
        Ok(lines)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    const CARD: Spot = [0.28, 0.22, 0.41, 0.51];
    const AT: (f64, f64) = (0.345, 0.33);

    fn say(line: &str) -> Do {
        Do::Say(line.into())
    }

    /// Hand 1 on a card of a TV app.
    fn on_a_card() -> Reach {
        let mut r = Reach::default();
        assert_eq!(r.heard("ready", 0.0), []);
        assert_eq!(r.hand(1, Some(AT), 0.0), [say("at 1 0.3450 0.3300")]);
        assert_eq!(
            r.heard("spot 1 0.28 0.22 0.41 0.51", 0.1),
            [Do::Frame(1, Some(CARD))]
        );
        r
    }

    #[test]
    fn without_the_helper_a_finger_is_a_finger() {
        let mut r = Reach::default();
        assert_eq!(r.hand(1, Some(AT), 0.0), []);
        for at in [Some(AT), Some((0.5, 0.5)), None] {
            assert_eq!(r.finger(1, at, 0.1), [Do::Finger(1, at)]);
        }
        assert_eq!(r.next(), None);
        assert_eq!(r.hand(1, None, 0.2), []);
        // Nobody has seen that hand.
        assert_eq!(r.finger(2, Some(AT), 0.3), [Do::Finger(2, Some(AT))]);
    }

    #[test]
    fn a_short_press_on_a_card_is_ok() {
        let mut r = on_a_card();
        assert_eq!(r.finger(1, Some(AT), 1.0), []);
        assert_eq!(r.finger(1, None, 1.1), [say("aim 1 0.3450 0.3300")]);
        assert_eq!(
            r.heard("aimed 1 ok", 1.15),
            [Do::Ok(1, true), Do::Ok(1, false)]
        );
        // Once.
        assert_eq!(r.heard("aimed 1 ok", 1.2), []);
        assert_eq!(r.next(), None);
    }

    #[test]
    fn what_takes_no_focus_is_pressed_by_the_helper() {
        let mut r = on_a_card();
        r.finger(1, Some(AT), 1.0);
        r.finger(1, None, 1.1);
        assert_eq!(r.heard("aimed 1 click", 1.15), [say("click 1")]);
        // Held longer: when it is let go of.
        r.finger(1, Some(AT), 2.0);
        assert_eq!(r.tick(2.5), [say("aim 1 0.3450 0.3300")]);
        assert_eq!(r.heard("aimed 1 click", 2.55), []);
        assert_eq!(r.finger(1, None, 3.0), [say("click 1")]);
    }

    #[test]
    fn where_nothing_can_be_done_a_finger_taps() {
        let mut r = on_a_card();
        r.finger(1, Some(AT), 1.0);
        r.finger(1, None, 1.1);
        assert_eq!(r.heard("aimed 1 touch", 1.2), [Do::Finger(1, Some(AT))]);
        assert_eq!(r.tick(1.2), []);
        let t = r.next().unwrap();
        assert!(t > 1.2 && t < 1.3, "{t}");
        assert_eq!(r.tick(t), [Do::Finger(1, None)]);
        assert_eq!(r.next(), None);
    }

    #[test]
    fn a_page_and_an_app_for_a_phone_get_the_finger_at_once() {
        let mut r = on_a_card();
        assert_eq!(r.heard("spot 1 finger", 0.5), [Do::Frame(1, None)]);
        // The helper only hears of it: a finger can lead to a text box too.
        assert_eq!(
            r.finger(1, Some(AT), 1.0),
            [say("touch 1 0.3450 0.3300"), Do::Finger(1, Some(AT))]
        );
        for at in [Some((0.5, 0.5)), None] {
            assert_eq!(r.finger(1, at, 1.0), [Do::Finger(1, at)]);
        }
    }

    #[test]
    fn a_remotes_ok_may_lead_to_a_text_box_too() {
        let mut r = Reach::default();
        assert_eq!(r.ok(), []);
        r.heard("ready", 0.0);
        assert_eq!(r.ok(), [say("ok")]);
        // The keyboard's own keys are no business of the app's.
        r.keyboard(Some([0.12, 0.58, 0.88, 0.97]), 0.1);
        assert_eq!(r.ok(), []);
        r.keyboard(None, 0.2);
        assert_eq!(r.ok(), [say("ok")]);
    }

    #[test]
    fn a_text_box_is_told_until_nobody_writes_there() {
        const BOX: Spot = [0.05, 0.28, 0.45, 0.36];
        let written = |lines| [Do::Box(Some((BOX, lines)))];
        let mut r = on_a_card();
        assert_eq!(r.heard("box 0.05 0.28 0.45 0.36", 1.0), written(false));
        assert_eq!(r.heard("box 0.05 0.28 0.45 0.36 lines", 1.1), written(true));
        assert_eq!(r.heard("nobox", 1.2), [Do::Box(None)]);
        for nonsense in ["box", "box 0.05 0.28 0.45", "box 0.5 0.28 0.45 0.36"] {
            assert_eq!(r.heard(nonsense, 1.3), [], "{nonsense}");
        }
        // Without the helper, or without Android, there is nobody who could
        // tell when that is over.
        assert!(!r.gone(1.4).contains(&Do::Box(None)));
        r.heard("ready", 2.0);
        r.heard("box 0.05 0.28 0.45 0.36", 2.1);
        assert!(r.gone(2.2).contains(&Do::Box(None)));
        r.heard("ready", 3.0);
        r.heard("box 0.05 0.28 0.45 0.36", 3.1);
        assert!(r.leave(3.2).contains(&Do::Box(None)));
        assert!(!r.leave(3.3).contains(&Do::Box(None)));
    }

    #[test]
    fn a_press_that_lasts_holds_ok_down() {
        let mut r = on_a_card();
        r.finger(1, Some(AT), 1.0);
        assert_eq!(r.next(), Some(1.0 + LONG));
        assert_eq!(r.tick(1.0 + LONG), [say("aim 1 0.3450 0.3300")]);
        assert_eq!(r.heard("aimed 1 ok", 1.5), [Do::Ok(1, true)]);
        // It trembles.
        assert_eq!(r.finger(1, Some((0.4, 0.33)), 1.7), []);
        assert_eq!(r.finger(1, None, 2.5), [Do::Ok(1, false)]);
        // Let go of before the answer: a short one after all.
        r.finger(1, Some(AT), 3.0);
        r.tick(3.4);
        assert_eq!(r.finger(1, None, 3.41), []);
        assert_eq!(
            r.heard("aimed 1 ok", 3.45),
            [Do::Ok(1, true), Do::Ok(1, false)]
        );
    }

    #[test]
    fn what_knows_no_long_press_waits_for_the_hand() {
        let mut r = on_a_card();
        r.finger(1, Some(AT), 1.0);
        assert_eq!(r.tick(1.4), [say("aim 1 0.3450 0.3300")]);
        assert_eq!(r.heard("aimed 1 short", 1.45), []);
        assert_eq!(r.next(), None);
        assert_eq!(r.finger(1, None, 3.0), [Do::Ok(1, true), Do::Ok(1, false)]);
        // The hand moves on after all: that is no press any more.
        let hold = [say("hold 1 0.3450 0.3300 0.3200 0.3300")];
        r.finger(1, Some(AT), 4.0);
        r.tick(4.4);
        r.heard("aimed 1 short", 4.45);
        assert_eq!(r.finger(1, Some((0.32, 0.33)), 5.0), hold);
        r.heard("held 1 list", 5.1);
        assert_eq!(r.finger(1, None, 5.5), [say("drop 1")]);
        // Before there is an answer.
        r.finger(1, Some(AT), 6.0);
        r.tick(6.4);
        assert_eq!(r.finger(1, Some((0.32, 0.33)), 6.5), hold);
        assert_eq!(r.heard("aimed 1 ok", 6.6), []);
        r.heard("held 1 list", 6.7);
        assert_eq!(r.finger(1, None, 7.0), [say("drop 1")]);
        // A short press is a short press.
        r.finger(1, Some(AT), 8.0);
        r.finger(1, None, 8.1);
        let outs = r.heard("aimed 1 short", 8.2);
        assert_eq!(outs[..2], [Do::Ok(1, true), Do::Ok(1, false)]);
    }

    /// Android leaves the front while A is down, somebody takes the D-pad, or
    /// the remote is silent.
    #[test]
    fn a_press_that_is_cut_short_is_none() {
        let mut r = on_a_card();
        let stages: [(&str, f64, Vec<Do>); 6] = [
            ("", 0.1, vec![]),
            ("aimed 1 ok", 0.5, vec![Do::Ok(1, false)]),
            ("aimed 1 short", 0.5, vec![]),
            ("aimed 1 click", 0.5, vec![]),
            ("aimed 1 touch", 0.5, vec![Do::Finger(1, None)]),
            ("held 1 list", 0.5, vec![say("drop 1")]),
        ];
        for (i, (line, held, want)) in stages.into_iter().enumerate() {
            let t = 10.0 * i as f64;
            r.finger(1, Some(AT), t);
            r.tick(t + held);
            if line.starts_with("held") {
                r.finger(1, Some((0.32, 0.33)), t + held);
            }
            r.heard(line, t + held);
            assert_eq!(r.lost(1), want, "{line:?}");
            // The answer comes too late, or never; and A goes up at last.
            assert_eq!(r.heard("aimed 1 ok", t + 1.0), [], "{line:?}");
            assert_eq!(r.tick(t + 5.0), [], "{line:?}");
            r.hand(1, Some(AT), t + 5.5);
        }
    }

    /// The app took so long that a finger does it. Then the answer comes.
    #[test]
    fn a_list_that_answers_too_late_is_let_go_of() {
        let mut r = on_a_card();
        r.finger(1, Some(AT), 1.0);
        r.finger(1, Some((0.32, 0.33)), 1.1);
        let outs = r.tick(1.1 + PATIENCE);
        assert_eq!(outs[0], say("drop 1"));
        assert_eq!(
            outs[1..3],
            [Do::Finger(1, Some(AT)), Do::Finger(1, Some((0.32, 0.33)))]
        );
        assert_eq!(r.heard("held 1 list", 3.0), []);
        assert_eq!(r.finger(1, None, 3.1), [Do::Finger(1, None)]);
    }

    #[test]
    fn a_hand_that_holds_ok_down_still_points() {
        let mut r = on_a_card();
        r.finger(1, Some(AT), 1.0);
        r.tick(1.4);
        r.heard("aimed 1 ok", 1.5);
        let to = (0.5, 0.5);
        assert_eq!(r.hand(1, Some(to), 1.6), [say("at 1 0.5000 0.5000")]);
        assert_eq!(r.heard("spot 1", 1.7), [Do::Frame(1, None)]);
        assert_eq!(r.finger(1, None, 2.0), [Do::Ok(1, false)]);
    }

    #[test]
    fn a_list_moves_with_the_hand_that_holds_it() {
        let mut r = on_a_card();
        r.finger(1, Some(AT), 1.0);
        assert_eq!(
            r.finger(1, Some((0.32, 0.33)), 1.1),
            [say("hold 1 0.3450 0.3300 0.3200 0.3300")]
        );
        assert_eq!(r.finger(1, Some((0.30, 0.33)), 1.12), []);
        assert_eq!(r.heard("held 1 list", 1.15), [say("drag 1 0.3000 0.3300")]);
        // Not more often than it can be followed, and the last place counts.
        assert_eq!(r.finger(1, Some((0.25, 0.33)), 1.16), []);
        assert_eq!(r.finger(1, Some((0.20, 0.33)), 1.17), []);
        let t = r.next().unwrap();
        assert_eq!(r.tick(t), [say("drag 1 0.2000 0.3300")]);
        assert_eq!(r.next(), None);
        assert_eq!(r.finger(1, None, 1.5), [say("drop 1")]);
        // From then on it only points.
        assert_eq!(
            r.hand(1, Some((0.21, 0.33)), 1.6),
            [say("at 1 0.2100 0.3300")]
        );
    }

    #[test]
    fn on_the_keyboard_a_hand_is_a_finger() {
        let mut r = on_a_card();
        let keys = Some([0.2, 0.2, 0.8, 0.6]);
        // It opens under the hand.
        assert_eq!(r.keyboard(keys, 1.0), [say("off 1"), Do::Frame(1, None)]);
        assert_eq!(r.keyboard(keys, 1.1), []);
        assert_eq!(r.heard("spot 1 0.28 0.22 0.41 0.51", 1.1), [], "too late");
        let q = Some((0.4, 0.4));
        assert_eq!(r.hand(1, q, 1.2), []);
        assert_eq!(r.next(), None);
        for at in [q, None] {
            assert_eq!(r.finger(1, at, 1.3), [Do::Finger(1, at)]);
        }
        // Next to it, and under it once it is gone, is the app.
        let beside = Some((0.1, 0.1));
        assert_eq!(r.hand(1, beside, 2.0), [say("at 1 0.1000 0.1000")]);
        assert_eq!(
            r.heard("spot 1 0.0 0.0 0.15 0.15", 2.1),
            [Do::Frame(1, Some([0.0, 0.0, 0.15, 0.15]))]
        );
        assert_eq!(r.finger(1, beside, 2.2), []);
        assert_eq!(r.finger(1, None, 2.3), [say("aim 1 0.1000 0.1000")]);
        r.heard("aimed 1 ok", 2.4);
        assert_eq!(r.hand(1, Some(AT), 3.0), [say("off 1"), Do::Frame(1, None)]);
        assert_eq!(r.keyboard(None, 3.1), [say("at 1 0.3450 0.3300")]);
    }

    #[test]
    fn what_began_in_the_app_goes_on_over_the_keyboard() {
        let mut r = on_a_card();
        r.finger(1, Some(AT), 1.0);
        r.finger(1, Some((0.345, 0.4)), 1.1);
        r.heard("held 1 list", 1.15);
        assert_eq!(r.keyboard(Some([0.1, 0.5, 0.9, 1.0]), 1.2), []);
        assert_eq!(
            r.finger(1, Some((0.345, 0.7)), 1.3),
            [say("drag 1 0.3450 0.7000")]
        );
        assert_eq!(r.finger(1, None, 1.4), [say("drop 1")]);
        assert_eq!(
            r.hand(1, Some((0.345, 0.7)), 1.5),
            [say("off 1"), Do::Frame(1, None)]
        );
        // And the other way round: no list is taken along from there.
        let (q, up) = (Some((0.3, 0.6)), Some((0.3, 0.3)));
        r.finger(1, q, 2.0);
        r.heard("spot 1 0.28 0.22 0.41 0.51", 2.1);
        assert_eq!(r.finger(1, up, 2.2), [Do::Finger(1, up)]);
        assert_eq!(r.finger(1, None, 2.3), [Do::Finger(1, None)]);
    }

    #[test]
    fn what_is_no_list_is_dragged_by_the_finger() {
        let mut r = on_a_card();
        r.finger(1, Some(AT), 1.0);
        r.finger(1, Some((0.32, 0.33)), 1.1);
        let at = (0.30, 0.33);
        r.finger(1, Some(at), 1.12);
        // From where it was taken hold of.
        assert_eq!(
            r.heard("held 1 finger", 1.15),
            [Do::Finger(1, Some(AT)), Do::Finger(1, Some(at))]
        );
        assert_eq!(
            r.finger(1, Some((0.2, 0.3)), 1.2),
            [Do::Finger(1, Some((0.2, 0.3)))]
        );
        // What it is on meanwhile.
        assert_eq!(r.tick(1.25), [say("at 1 0.2000 0.3000")]);
        assert_eq!(r.heard("spot 1", 1.27), [Do::Frame(1, None)]);
        assert_eq!(r.finger(1, None, 1.3), [Do::Finger(1, None)]);
    }

    #[test]
    fn an_app_that_hangs_gets_the_finger() {
        let mut r = on_a_card();
        r.finger(1, Some(AT), 1.0);
        r.finger(1, None, 1.1);
        let t = r.next().unwrap();
        assert!((t - 1.1 - PATIENCE).abs() < 1e-9);
        assert_eq!(r.tick(t), [Do::Finger(1, Some(AT))]);
        let t = r.next().unwrap();
        assert_eq!(r.tick(t), [Do::Finger(1, None)]);
        // The answer after all: too late.
        assert_eq!(r.heard("aimed 1 ok", 3.0), []);
    }

    #[test]
    fn when_the_helper_goes_the_finger_goes_on() {
        let mut r = on_a_card();
        r.finger(1, Some(AT), 1.0);
        assert_eq!(r.gone(1.1), [Do::Frame(1, None), Do::Finger(1, Some(AT))]);
        assert_eq!(r.finger(1, None, 1.2), [Do::Finger(1, None)]);
        assert_eq!(r.hand(1, Some((0.5, 0.5)), 1.3), []);
        // It is back.
        assert_eq!(r.heard("ready", 2.0), [say("at 1 0.5000 0.5000")]);
    }

    #[test]
    fn a_hand_that_moves_is_told_of_now_and_then_and_where_it_stops() {
        let mut r = on_a_card();
        let mut said = 0;
        for i in 0..100 {
            let t = 1.0 + f64::from(i) * 0.01;
            said += r.tick(t).len();
            said += r.hand(1, Some((0.3 + f64::from(i) * 0.001, 0.5)), t).len();
        }
        assert!((25..=40).contains(&said), "{said}");
        while let Some(t) = r.next() {
            for d in r.tick(t) {
                assert_eq!(d, say("at 1 0.3990 0.5000"));
            }
        }
        assert_eq!(r.hand(1, None, 3.0), [say("off 1"), Do::Frame(1, None)]);
        assert_eq!(r.hand(1, None, 3.1), []);
    }

    #[test]
    fn two_hands_do_two_things() {
        let mut r = on_a_card();
        let other = (0.8, 0.8);
        assert_eq!(r.hand(2, Some(other), 0.2), [say("at 2 0.8000 0.8000")]);
        r.heard("spot 2 finger", 0.3);
        r.finger(1, Some(AT), 1.0);
        assert_eq!(
            r.finger(2, Some(other), 1.0),
            [say("touch 2 0.8000 0.8000"), Do::Finger(2, Some(other))]
        );
        r.finger(1, None, 1.1);
        assert_eq!(
            r.heard("aimed 1 ok", 1.2),
            [Do::Ok(1, true), Do::Ok(1, false)]
        );
        assert_eq!(r.finger(2, None, 1.3), [Do::Finger(2, None)]);
    }

    #[test]
    fn what_makes_no_sense_changes_nothing() {
        let mut r = on_a_card();
        for line in [
            "",
            "spot",
            "spot 1 0.1 0.2",
            "spot 1 0.1 0.2 0.05 0.3",
            "spot 1 0.1 0.2 1.5 0.3",
            "spot 1 a b c d",
            "spot 7 0.1 0.2 0.3 0.4",
            "aimed 1",
            "aimed 1 ok",
            "held 1 list",
            "held x list",
            "what 1",
        ] {
            assert_eq!(r.heard(line, 1.0), [], "{line}");
        }
        assert_eq!(r.hands[&1].under, Under::Spot(CARD));
    }

    /// Whatever happens in whatever order, nothing stays pressed.
    #[test]
    fn nothing_is_left_behind() {
        let mut seed = 7u64;
        let mut dice = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let lines = [
            "ready",
            "spot 1 0.28 0.22 0.41 0.51",
            "spot 1",
            "spot 1 finger",
            "aimed 1 ok",
            "aimed 1 click",
            "aimed 1 short",
            "aimed 1 touch",
            "held 1 list",
            "held 1 finger",
        ];
        let mut r = Reach::default();
        let (mut finger, mut ok, mut frame, mut t) = (false, false, false, 0.0);
        let mut follow = |outs: Vec<Do>| {
            for d in outs {
                match d {
                    Do::Finger(1, at) => {
                        assert!(at.is_some() || finger, "lifted twice");
                        finger = at.is_some();
                    }
                    Do::Ok(1, down) => {
                        assert_ne!(down, ok);
                        ok = down;
                    }
                    Do::Frame(1, s) => frame = s.is_some(),
                    Do::Say(_) => {}
                    other => panic!("{other:?}"),
                }
            }
            (finger, ok, frame)
        };
        for _ in 0..3000 {
            r.hand(1, Some(AT), t);
            let mut down = false;
            for _ in 0..dice(12) {
                t += dice(300) as f64 / 1000.0;
                let at = (0.3 + dice(100) as f64 / 1000.0, 0.33);
                let outs = match dice(5) {
                    0 => {
                        down = !down;
                        r.finger(1, down.then_some(AT), t)
                    }
                    1 if down => r.finger(1, Some(at), t),
                    1 => r.hand(1, Some(at), t),
                    2 => r.tick(t),
                    3 if dice(20) == 0 => r.gone(t),
                    3 if down => {
                        down = false;
                        r.lost(1)
                    }
                    _ => r.heard(lines[dice(lines.len() as u64) as usize], t),
                };
                follow(outs);
            }
            if down {
                follow(r.finger(1, None, t));
            }
            follow(r.leave(t));
            assert_eq!(follow(Vec::new()), (false, false, false));
            assert_eq!(r.next(), None);
        }
    }

    #[test]
    fn lines_come_whole() {
        let (here, mut there) = UnixStream::pair().unwrap();
        let mut h = Helper::on(here).unwrap();
        assert_eq!(h.lines().unwrap(), [""; 0]);
        there.write_all(b"ready\nspot 1 0.2").unwrap();
        assert_eq!(h.lines().unwrap(), ["ready"]);
        there.write_all(b"8 0.22 0.41 0.51\naimed 1 ok\n").unwrap();
        assert_eq!(
            h.lines().unwrap(),
            ["spot 1 0.28 0.22 0.41 0.51", "aimed 1 ok"]
        );
        h.say("at 1 0.5 0.5").unwrap();
        let mut buf = [0; 64];
        let n = there.read(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"at 1 0.5 0.5\n");
        there.write_all(b"ready\n").unwrap();
        drop(there);
        // What it said last still counts.
        assert_eq!(h.lines().unwrap(), ["ready"]);
        // A program that another test starts at this moment holds the other
        // end, too, until it runs.
        let end = Instant::now() + Duration::from_secs(5);
        while h.lines().is_ok_and(|l| l.is_empty()) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(h.lines().is_err());
        assert!(h.say("at 1 0.5 0.5").is_err());
    }
}
