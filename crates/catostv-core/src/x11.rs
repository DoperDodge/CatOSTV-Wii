//! What only the X server knows about X11 programs (Steam, many games).
//!
//! * Their arrow: they draw the pointer themselves and know nothing of the
//!   compositor's cursor theme, so that there would be an arrow under the Wii
//!   hand. The X server has a request to hide it, for everybody and for as
//!   long as the program that asked stays connected ([`Hidden`]): it cannot be
//!   left behind.
//! * Their windows ([`windows`]): which process one belongs to, whether its
//!   size may be changed, and what it says it is. The compositor passes none
//!   of that on, and not that a game has asked for another resolution. Only an
//!   X11 program can say where one of them should be ([`put`]).
//!
//! Just enough of the X11 protocol for that, without a library.

use crate::error::{Error, Result};
use crate::programs;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_millis(500);

const CONFIGURE_WINDOW: u8 = 12;
const GET_GEOMETRY: u8 = 14;
const INTERN_ATOM: u8 = 16;
const GET_ATOM_NAME: u8 = 17;
const GET_PROPERTY: u8 = 20;
const GET_INPUT_FOCUS: u8 = 43;
const QUERY_EXTENSION: u8 = 98;
/// Requests of the XFIXES extension (version 4 and later).
const FIXES_VERSION: u8 = 0;
const FIXES_HIDE_CURSOR: u8 = 29;
/// Of X-Resource: which client a window belongs to; its process.
const RES_CLIENT_IDS: u8 = 4;
const RES_PID: u32 = 2;
/// Of RANDR (version 1.5 and later): where the screens are.
const RANDR_VERSION: u8 = 0;
const RANDR_MONITORS: u8 = 42;

/// Names every X server knows by number.
const WM_NAME: u32 = 39;
const WM_NORMAL_HINTS: u32 = 40;
const WM_CLASS: u32 = 67;
const WM_TRANSIENT_FOR: u32 = 68;
/// In `WM_NORMAL_HINTS`: a smallest and a largest size are given.
const SIZES: u32 = 0x10 | 0x20;
/// Properties longer than this (in units of four bytes) are cut off.
const LONGEST: u32 = 1024;

/// No X11 program shows a pointer while this exists.
pub struct Hidden {
    _conn: UnixStream,
}

/// The X server's process runs. (The compositor starts it with the first
/// program that connects, and ends it after the last one: asking it for
/// something would do that, too.)
pub fn is_running(proc: &Path) -> bool {
    let Ok(all) = std::fs::read_dir(proc) else {
        return false;
    };
    all.flatten().any(|e| {
        let name = e.file_name();
        name.as_encoded_bytes().iter().all(u8::is_ascii_digit)
            && std::fs::read_to_string(e.path().join("comm")).is_ok_and(|c| c.trim() == "Xwayland")
    })
}

/// The socket of a local display: `:0`, `:1.0`.
fn socket(display: &str) -> Option<PathBuf> {
    let n = display.strip_prefix(':')?.split('.').next()?;
    let digits = !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| PathBuf::from(format!("/tmp/.X11-unix/X{n}")))
}

/// Hide the pointer of this session's X server.
pub fn hide_pointer() -> Result<Hidden> {
    hide_on(connect()?)
}

fn hide_on(s: UnixStream) -> Result<Hidden> {
    let mut x = Server::on(s)?;
    let fixes = x.extension("XFIXES")?;
    let version = x.ask(&[fixes, FIXES_VERSION, 3, 0, 4, 0, 0, 0, 0, 0, 0, 0])?;
    if number(&version, 8) < Some(4) {
        return Err(Error::msg("an X server that cannot hide its pointer"));
    }
    let mut hide = vec![fixes, FIXES_HIDE_CURSOR, 2, 0];
    hide.extend(x.root.to_le_bytes());
    // It only answers if that went wrong; this one it always does.
    hide.extend([GET_INPUT_FOCUS, 0, 1, 0]);
    x.ask(&hide)?;
    Ok(Hidden { _conn: x.s })
}

/// What a window says it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The window of a program.
    Normal,
    /// It asks something.
    Dialog,
    /// A picture while a program starts. It has no title.
    Splash,
    /// A box with tools, a message in the corner: it has a place of its own.
    Aside,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// An X11 program's window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Window {
    /// Its number on the X server.
    pub id: u32,
    /// What the compositor calls its app.
    pub class: String,
    pub title: String,
    pub pid: Option<u32>,
    /// The app that has started it ([`programs::mark`]).
    pub app: Option<String>,
    /// The one size it is made for.
    pub fixed: Option<(i32, i32)>,
    /// The resolution it has asked for. The TV keeps its own: Xwayland lets
    /// only this program believe it.
    pub switched: Option<(i32, i32)>,
    /// A game, going by its name or its process.
    pub game: bool,
    /// Older programs don't say.
    pub kind: Option<Kind>,
    /// It belongs to another window.
    pub belongs: bool,
    /// The compositor is to draw a title for it. (Steam does that itself.)
    pub titled: bool,
    pub at: Area,
    /// The screen it is on.
    pub screen: Area,
}

/// The windows there are now, the oldest first. Only while the server runs
/// ([`is_running`]).
pub fn windows() -> Result<Vec<Window>> {
    look(None)
}

/// One of them, as it is now. `None`: it is gone.
pub fn window(id: u32) -> Result<Option<Window>> {
    Ok(look(Some(id))?.pop())
}

fn look(only: Option<u32>) -> Result<Vec<Window>> {
    let mut all = windows_on(connect()?, only)?;
    for w in &mut all {
        w.app = w.pid.and_then(programs::mark);
        let of_steam = || w.pid.is_some_and(programs::is_of_steam);
        let program = w.pid.and_then(programs::name).unwrap_or_default();
        let before = comes_before(&w.title) || comes_before(&program);
        w.game = !before && (is_wines(&w.class) || of_steam());
    }
    Ok(all)
}

/// Wine calls a window what its program is called. Steam's Proton, which is
/// Wine, calls it after the game's number.
pub fn is_wines(class: &str) -> bool {
    let class = class.to_ascii_lowercase();
    class.starts_with("steam_app_") || class.ends_with(".exe")
}

/// Many games have a small program that comes before them. If the TV seems
/// smaller while that one is there, the game believes it, too.
fn comes_before(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["launch", "setup", "install", "config", "crash"]
        .iter()
        .any(|word| name.contains(word))
}

/// Give a window its place, and its size (`sized`), as the program it belongs
/// to would. The compositor has the last word.
pub fn put(window: u32, at: Area, sized: bool) -> Result<()> {
    put_on(connect()?, window, at, sized)
}

fn put_on(s: UnixStream, window: u32, at: Area, sized: bool) -> Result<()> {
    let mut server = Server::on(s)?;
    // Which values follow: x and y, and then width and height.
    let (which, values) = match sized {
        true => (0b1111, vec![at.x, at.y, at.w, at.h]),
        false => (0b11, vec![at.x, at.y]),
    };
    let mut ask = vec![CONFIGURE_WINDOW, 0, 3 + values.len() as u8, 0];
    for n in [window, which] {
        ask.extend(n.to_le_bytes());
    }
    for n in values {
        ask.extend(n.to_le_bytes());
    }
    // It only answers if that went wrong; this one it always does.
    ask.extend([GET_INPUT_FOCUS, 0, 1, 0]);
    server.ask(&ask).map(drop)
}

fn windows_on(s: UnixStream, only: Option<u32>) -> Result<Vec<Window>> {
    let mut x = Server::on(s)?;
    let list = x.atom("_NET_CLIENT_LIST")?;
    let name = x.atom("_NET_WM_NAME")?;
    let kind = x.atom("_NET_WM_WINDOW_TYPE")?;
    let frame = x.atom("_MOTIF_WM_HINTS")?;
    let switched = x.atom("_XWAYLAND_RANDR_EMU_MONITOR_RECTS")?;
    // (Without it nothing is said about processes.)
    let resources = x.extension("X-Resource").ok();
    let screens = x.screens()?;
    let all = match only {
        Some(id) => vec![id],
        None => numbers(&x.property(x.root, list)?),
    };
    let mut found = Vec::new();
    for id in all {
        // One that is gone by now is an error, and no window any more.
        let mut look = || -> Result<Window> {
            let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
            let class = x.property(id, WM_CLASS)?;
            let mut title = x.property(id, name)?;
            if title.is_empty() {
                title = x.property(id, WM_NAME)?;
            }
            let kinds = numbers(&x.property(id, kind)?);
            let hints = numbers(&x.property(id, WM_NORMAL_HINTS)?);
            let at = x.area(id)?;
            Ok(Window {
                id,
                // "instance\0class\0"
                class: text(class.split(|b| *b == 0).nth(1).unwrap_or_default()),
                title: text(title.split(|b| *b == 0).next().unwrap_or_default()),
                pid: resources.and_then(|r| x.process(r, id).ok().flatten()),
                app: None,
                fixed: fixed(&hints),
                // Where it is, and how large, for each display.
                switched: match numbers(&x.property(id, switched)?)[..] {
                    [_, _, w, h, ..] if w > 0 && h > 0 => Some((w as i32, h as i32)),
                    _ => None,
                },
                game: false,
                // The one it would like best comes first.
                kind: kinds.iter().find_map(|k| called(&x.name(*k).ok()?)),
                belongs: numbers(&x.property(id, WM_TRANSIENT_FOR)?)
                    .first()
                    .is_some_and(|w| ![0, id, x.root].contains(w)),
                titled: titled(&numbers(&x.property(id, frame)?)),
                at,
                screen: screen_of(at, &screens),
            })
        };
        found.extend(look());
    }
    if x.late {
        return Err(Error::msg("the X server takes too long"));
    }
    // (The compositor lists them the other way round.)
    found.reverse();
    Ok(found)
}

/// A type of window by its name. (KDE has some of its own.)
fn called(name: &str) -> Option<Kind> {
    Some(match name.strip_prefix("_NET_WM_WINDOW_TYPE_")? {
        "NORMAL" => Kind::Normal,
        "DIALOG" => Kind::Dialog,
        "SPLASH" => Kind::Splash,
        _ => Kind::Aside,
    })
}

/// `_MOTIF_WM_HINTS`: what is given, what it can do, what it wants around it
/// (everything; or an edge, …, a title).
fn titled(hints: &[u32]) -> bool {
    match hints {
        [given, _, wants, ..] => given & 2 == 0 || wants & 1 != 0 || wants & 0b1010 == 0b1010,
        _ => true,
    }
}

/// `WM_NORMAL_HINTS`: flags, place, size, the smallest size, the largest.
fn fixed(hints: &[u32]) -> Option<(i32, i32)> {
    match *hints {
        [flags, _, _, _, _, min_w, min_h, max_w, max_h, ..]
            if flags & SIZES == SIZES && max_w > 0 && (min_w, min_h) == (max_w, max_h) =>
        {
            Some((max_w as i32, max_h as i32))
        }
        _ => None,
    }
}

/// The one its middle is on. The first one, if it is on none.
fn screen_of(at: Area, screens: &[Area]) -> Area {
    let (x, y) = (at.x + at.w / 2, at.y + at.h / 2);
    let on = |s: &&Area| (s.x..s.x + s.w).contains(&x) && (s.y..s.y + s.h).contains(&y);
    let screen = screens.iter().find(on).or(screens.first());
    screen.copied().unwrap_or_default()
}

/// This session's.
fn connect() -> Result<UnixStream> {
    let display = std::env::var("DISPLAY").unwrap_or_default();
    let path = socket(&display).ok_or_else(|| Error::msg("no X11 display"))?;
    Ok(UnixStream::connect(path)?)
}

/// A connection to an X server.
struct Server {
    s: UnixStream,
    root: u32,
    /// An answer has not come in time. It would be taken for the next one.
    late: bool,
}

impl Server {
    fn on(mut s: UnixStream) -> Result<Self> {
        s.set_read_timeout(Some(TIMEOUT))?;
        s.set_write_timeout(Some(TIMEOUT))?;
        // Little endian, protocol 11.0, no authorisation.
        s.write_all(&[b'l', 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0])?;
        let mut head = [0u8; 8];
        s.read_exact(&mut head)?;
        let mut about = vec![0u8; 4 * usize::from(u16::from_le_bytes([head[6], head[7]]))];
        s.read_exact(&mut about)?;
        if head[0] != 1 {
            return Err(Error::msg("the X server lets nobody in"));
        }
        let root = root_window(&about).ok_or_else(|| Error::msg("an X server without a screen"))?;
        let late = false;
        Ok(Self { s, root, late })
    }

    /// Ask for something that is answered.
    fn ask(&mut self, bytes: &[u8]) -> Result<Vec<u8>> {
        if std::mem::replace(&mut self.late, true) {
            return Err(Error::msg("the X server takes too long"));
        }
        self.s.write_all(bytes)?;
        loop {
            let mut answer = vec![0u8; 32];
            self.s.read_exact(&mut answer)?;
            match answer[0] {
                1 => {
                    let more = 4 * u64::from(number(&answer, 4).unwrap_or_default());
                    let got = (&self.s).take(more).read_to_end(&mut answer)?;
                    self.late = got as u64 != more;
                    return match self.late {
                        false => Ok(answer),
                        true => Err(Error::msg("the X server is gone")),
                    };
                }
                0 => {
                    self.late = false;
                    let code = answer[1];
                    return Err(Error::msg(format!("the X server says error {code}")));
                }
                // An event nobody asked for.
                _ => {}
            }
        }
    }

    /// The number its requests begin with.
    fn extension(&mut self, name: &str) -> Result<u8> {
        let answer = self.ask(&named(QUERY_EXTENSION, name))?;
        (answer[8] != 0)
            .then_some(answer[9])
            .ok_or_else(|| Error::msg(format!("an X server without {name}")))
    }

    fn atom(&mut self, name: &str) -> Result<u32> {
        let answer = self.ask(&named(INTERN_ATOM, name))?;
        number(&answer, 8).ok_or_else(|| Error::msg("an X server without names"))
    }

    fn name(&mut self, atom: u32) -> Result<String> {
        let mut ask = vec![GET_ATOM_NAME, 0, 2, 0];
        ask.extend(atom.to_le_bytes());
        let answer = self.ask(&ask)?;
        let len = usize::from(u16::from_le_bytes([answer[8], answer[9]]));
        Ok(answer[32..]
            .iter()
            .take(len)
            .map(|b| char::from(*b))
            .collect())
    }

    /// Empty if the window doesn't have it.
    fn property(&mut self, window: u32, name: u32) -> Result<Vec<u8>> {
        let mut ask = vec![GET_PROPERTY, 0, 6, 0];
        for n in [window, name, 0, 0, LONGEST] {
            ask.extend(n.to_le_bytes());
        }
        let answer = self.ask(&ask)?;
        // So many units of 8, 16 or 32 bits.
        let len = number(&answer, 16).unwrap_or_default() as usize * usize::from(answer[1]) / 8;
        Ok(answer[32..].iter().take(len).copied().collect())
    }

    /// Where a window is. None of them is in a frame here, so that says it.
    fn area(&mut self, window: u32) -> Result<Area> {
        let mut ask = vec![GET_GEOMETRY, 0, 2, 0];
        ask.extend(window.to_le_bytes());
        area(&self.ask(&ask)?, 12).ok_or_else(|| Error::msg("a window that is nowhere"))
    }

    /// Where the screens are.
    fn screens(&mut self) -> Result<Vec<Area>> {
        let randr = self.extension("RANDR")?;
        self.ask(&[randr, RANDR_VERSION, 3, 0, 1, 0, 0, 0, 5, 0, 0, 0])?;
        let mut ask = vec![randr, RANDR_MONITORS, 3, 0];
        ask.extend(self.root.to_le_bytes());
        // Only those that are lit.
        ask.extend([1, 0, 0, 0]);
        let answer = self.ask(&ask)?;
        let (mut found, mut at) = (Vec::new(), 32);
        // Name, two switches, how many outputs; the area; its size in
        // millimetres; the outputs.
        while let (Some(screen), Some(more)) = (area(&answer, at + 8), number(&answer, at + 4)) {
            found.push(screen);
            at += 24 + 4 * (more >> 16) as usize;
        }
        Ok(found)
    }

    /// The process of a window.
    fn process(&mut self, resources: u8, window: u32) -> Result<Option<u32>> {
        let mut ask = vec![resources, RES_CLIENT_IDS, 4, 0];
        for n in [1, window, RES_PID] {
            ask.extend(n.to_le_bytes());
        }
        // One answer: whose (two numbers), its length, and the number itself.
        let answer = numbers(&self.ask(&ask)?[32..]);
        Ok(match answer[..] {
            [_, mask, 4, pid, ..] if mask & RES_PID != 0 && pid != 0 => Some(pid),
            _ => None,
        })
    }
}

/// A request with a name in it.
fn named(request: u8, name: &str) -> Vec<u8> {
    let len = name.len().next_multiple_of(4);
    let mut ask = vec![
        request,
        0,
        2 + (len / 4) as u8,
        0,
        name.len() as u8,
        0,
        0,
        0,
    ];
    ask.extend(name.as_bytes());
    ask.resize(8 + len, 0);
    ask
}

fn number(bytes: &[u8], at: usize) -> Option<u32> {
    let four = bytes.get(at..at + 4)?;
    Some(u32::from_le_bytes([four[0], four[1], four[2], four[3]]))
}

/// Four numbers of 16 bits.
fn area(bytes: &[u8], at: usize) -> Option<Area> {
    let (place, size) = (number(bytes, at)?, number(bytes, at + 4)?);
    let signed = |n: u32| i32::from(n as u16 as i16);
    Some(Area {
        x: signed(place),
        y: signed(place >> 16),
        w: (size & 0xffff) as i32,
        h: (size >> 16) as i32,
    })
}

fn numbers(bytes: &[u8]) -> Vec<u32> {
    (0..bytes.len() / 4)
        .filter_map(|i| number(bytes, 4 * i))
        .collect()
}

/// The first screen's root window, in what the server says about itself.
fn root_window(about: &[u8]) -> Option<u32> {
    let vendor = usize::from(u16::from_le_bytes([*about.get(16)?, *about.get(17)?]));
    let (screens, formats) = (*about.get(20)?, usize::from(*about.get(21)?));
    let root = number(about, 32 + vendor.next_multiple_of(4) + 8 * formats);
    root.filter(|_| screens > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;
    use std::thread;

    /// An X server that answers like this, and what it was asked.
    fn serve(
        mut answer: impl FnMut(&[u8]) -> Vec<u8> + Send + 'static,
    ) -> (UnixStream, thread::JoinHandle<Vec<Vec<u8>>>) {
        let (ours, mut s) = UnixStream::pair().unwrap();
        let run = thread::spawn(move || {
            let mut asked = Vec::new();
            let mut hello = [0u8; 12];
            s.read_exact(&mut hello).unwrap();
            asked.push(hello.to_vec());
            // Vendor "CatosTV" (padded), two formats, one screen.
            let mut about = vec![0u8; 32 + 8 + 16 + 40];
            (about[16], about[20], about[21]) = (7, 1, 2);
            about[56..60].copy_from_slice(&0x4a5u32.to_le_bytes());
            let mut head = vec![1, 0, 11, 0, 0, 0];
            head.extend((about.len() as u16 / 4).to_le_bytes());
            s.write_all(&head).unwrap();
            s.write_all(&about).unwrap();
            let mut head = [0u8; 4];
            while s.read_exact(&mut head).is_ok() {
                let len = 4 * usize::from(u16::from_le_bytes([head[2], head[3]]));
                let mut rest = vec![0u8; len - 4];
                s.read_exact(&mut rest).unwrap();
                let asks = [&head[..], &rest].concat();
                // Whoever was told of an error may have hung up already.
                if s.write_all(&answer(&asks)).is_err() {
                    break;
                }
                asked.push(asks);
            }
            asked
        });
        (ours, run)
    }

    /// An answer: these numbers from byte 8 on, and what follows.
    fn says(numbers: &[u32], more: &[u8]) -> Vec<u8> {
        let mut a = vec![1, 0, 0, 0];
        a.extend((more.len().div_ceil(4) as u32).to_le_bytes());
        a.extend(numbers.iter().flat_map(|n| n.to_le_bytes()));
        a.resize(32, 0);
        a.extend(more);
        a.resize(a.len().next_multiple_of(4), 0);
        a
    }

    /// One that knows how to hide the pointer, or not.
    fn server(fixes: u8, version: u8, error: u8) -> (UnixStream, thread::JoinHandle<Vec<Vec<u8>>>) {
        serve(move |asks| match (asks[0], asks[1]) {
            (QUERY_EXTENSION, _) => says(
                &[u32::from_le_bytes([(fixes > 0).into(), fixes, 0, 0])],
                &[],
            ),
            (f, FIXES_VERSION) if f == fixes => says(&[version.into()], &[]),
            (f, _) if f == fixes && error == 0 => vec![],
            (f, _) if f == fixes => {
                let mut a = says(&[], &[]);
                (a[0], a[1]) = (0, error);
                a
            }
            // An event comes first.
            _ => [vec![34; 32], says(&[], &[])].concat(),
        })
    }

    /// Windows, as Steam, an old game and an installer have them.
    #[test]
    fn windows_say_what_they_are() {
        const NAMES: [&str; 9] = [
            "_XWAYLAND_RANDR_EMU_MONITOR_RECTS",
            "_MOTIF_WM_HINTS",
            "_NET_CLIENT_LIST",
            "_NET_WM_NAME",
            "_NET_WM_WINDOW_TYPE",
            "_NET_WM_WINDOW_TYPE_NORMAL",
            "_NET_WM_WINDOW_TYPE_DIALOG",
            "_NET_WM_WINDOW_TYPE_NOTIFICATION",
            "_KDE_NET_WM_WINDOW_TYPE_OVERRIDE",
        ];
        let atom = |name: &str| 500 + NAMES.iter().position(|n| *n == name).unwrap() as u32;
        let words = |w: &[u32]| {
            (
                32,
                w.iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<u8>>(),
            )
        };
        let text = |t: &str| (8, t.as_bytes().to_vec());
        let hints = move |flags, min: [u32; 2], max: [u32; 2]| {
            let mut h = [0; 18];
            h[0] = flags;
            (h[5], h[6], h[7], h[8]) = (min[0], min[1], max[0], max[1]);
            words(&h)
        };
        // (Without a frame, KDE's own word says first.)
        let normal = words(&[
            atom("_KDE_NET_WM_WINDOW_TYPE_OVERRIDE"),
            atom("_NET_WM_WINDOW_TYPE_NORMAL"),
        ]);
        let of = move |window: u32, name: u32| match (window, name) {
            // (As the compositor lists them: the newest first.)
            (0x4a5, n) if n == atom("_NET_CLIENT_LIST") => words(&[11, 10, 9, 8, 7]),
            (7, WM_CLASS) => text("steamwebhelper\0steam\0"),
            (7, n) if n == atom("_NET_WM_NAME") => text("Steam – Anmelden"),
            (7, WM_NAME) => text("?"),
            (7, n) if n == atom("_NET_WM_WINDOW_TYPE") => normal.clone(),
            (7, WM_NORMAL_HINTS) => hints(0x30, [700, 440], [700, 440]),
            (7, n) if n == atom("_MOTIF_WM_HINTS") => words(&[2, 0, 0, 0, 0]),
            (8, n) if n == atom("_MOTIF_WM_HINTS") => words(&[3, 1, 1, 0, 0]),
            (8, WM_CLASS) => text("game.exe\0game.exe\0"),
            (8, WM_NAME) => text("Red Alert\0"),
            (8, WM_NORMAL_HINTS) => hints(0x30, [640, 480], [0, 0]),
            (8, n) if n == atom("_XWAYLAND_RANDR_EMU_MONITOR_RECTS") => {
                words(&[0, 0, 640, 480, 1920, 0, 640, 480])
            }
            (10, n) if n == atom("_NET_WM_WINDOW_TYPE") => words(&[
                atom("_NET_WM_WINDOW_TYPE_DIALOG"),
                atom("_NET_WM_WINDOW_TYPE_NORMAL"),
            ]),
            (10, WM_TRANSIENT_FOR) => words(&[8]),
            (10, WM_NORMAL_HINTS) => hints(0x10, [300, 200], [300, 200]),
            (11, n) if n == atom("_NET_WM_WINDOW_TYPE") => {
                words(&[atom("_NET_WM_WINDOW_TYPE_NOTIFICATION")])
            }
            // For the root window: for the whole program, that is.
            (11, WM_TRANSIENT_FOR) => words(&[0x4a5]),
            _ => (0, vec![]),
        };
        let short = |n: [i16; 4]| n.iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<u8>>();
        let (ours, run) = serve(move |asks| {
            let n = |i: usize| number(asks, 4 * i).unwrap();
            let name = || {
                let len = usize::from(asks[4]);
                std::str::from_utf8(&asks[8..8 + len]).unwrap()
            };
            match (asks[0], asks[1]) {
                (QUERY_EXTENSION, _) => {
                    let major = match name() {
                        "X-Resource" => 150,
                        "RANDR" => 139,
                        other => panic!("{other}"),
                    };
                    says(&[u32::from_le_bytes([1, major, 0, 0])], &[])
                }
                (139, RANDR_VERSION) => says(&[1, 6], &[]),
                // The laptop's own screen, with two outputs, and the TV.
                (139, RANDR_MONITORS) => {
                    assert_eq!((n(1), n(2)), (0x4a5, 1));
                    let all = [
                        words(&[70, 0x2_0001]).1,
                        short([-1366, 0, 1366, 768]),
                        words(&[310, 170, 61, 62]).1,
                        words(&[71, 0x1_0000]).1,
                        short([0, 0, 1920, 1080]),
                        words(&[1200, 680, 63]).1,
                    ];
                    says(&[0, 2, 3], &all.concat())
                }
                (GET_GEOMETRY, _) => {
                    let at = match n(1) {
                        7 => [0, 0, 1920, 1080],
                        8 => [-1366, 0, 640, 480],
                        _ => [5000, 30, 300, 200],
                    };
                    let at = words(&numbers(&short(at))).1;
                    says(
                        &[0x4a5, number(&at, 0).unwrap(), number(&at, 4).unwrap()],
                        &[],
                    )
                }
                (INTERN_ATOM, _) => says(&[atom(name())], &[]),
                (GET_ATOM_NAME, _) => {
                    let name = NAMES[n(1) as usize - 500];
                    says(&[name.len() as u32], name.as_bytes())
                }
                // Window 9 closes in this moment.
                (GET_PROPERTY, _) if n(1) == 9 => {
                    let mut a = says(&[], &[]);
                    (a[0], a[1]) = (0, 3);
                    a
                }
                (GET_PROPERTY, _) => {
                    let (format, value) = of(n(1), n(2));
                    let units = value.len() as u32 * 8 / u32::from(format).max(1);
                    let mut a = says(&[1, 0, units], &value);
                    a[1] = format;
                    a
                }
                (150, RES_CLIENT_IDS) => {
                    let pid = if n(2) == 7 { 4711 } else { 0 };
                    says(&[1], &words(&[n(2), RES_PID, 4, pid]).1)
                }
                other => panic!("{other:?}"),
            }
        });
        let found = windows_on(ours, None).unwrap();
        let area = |x, y, w, h| Area { x, y, w, h };
        let (tv, laptop) = (area(0, 0, 1920, 1080), area(-1366, 0, 1366, 768));
        let steam = Window {
            id: 7,
            class: "steam".into(),
            title: "Steam – Anmelden".into(),
            pid: Some(4711),
            app: None,
            fixed: Some((700, 440)),
            kind: Some(Kind::Normal),
            at: tv,
            screen: tv,
            ..Window::default()
        };
        let game = Window {
            id: 8,
            class: "game.exe".into(),
            title: "Red Alert".into(),
            switched: Some((640, 480)),
            titled: true,
            at: area(-1366, 0, 640, 480),
            screen: laptop,
            ..Window::default()
        };
        let asks = Window {
            id: 10,
            kind: Some(Kind::Dialog),
            belongs: true,
            titled: true,
            at: area(5000, 30, 300, 200),
            // (It is on none of them.)
            screen: laptop,
            ..Window::default()
        };
        let message = Window {
            id: 11,
            kind: Some(Kind::Aside),
            belongs: false,
            ..asks.clone()
        };
        assert_eq!(found, [steam, game, asks, message]);
        run.join().unwrap();
    }

    /// Only the one that was asked for is looked at.
    #[test]
    fn one_window_says_what_it_is_now() {
        let (ours, run) = serve(move |asks| match (asks[0], asks[1]) {
            (QUERY_EXTENSION, _) => says(&[u32::from_le_bytes([1, 139, 0, 0])], &[]),
            (139, RANDR_MONITORS) => says(&[0, 0, 0], &[]),
            (GET_PROPERTY, _) => {
                let window = number(asks, 4).unwrap();
                assert_eq!(window, 8, "nothing else");
                let mut a = says(&[1, 0, 4], b"game");
                a[1] = 8;
                a
            }
            _ => says(&[0], &[]),
        });
        let found = windows_on(ours, Some(8)).unwrap();
        assert_eq!(found.iter().map(|w| w.id).collect::<Vec<_>>(), [8]);
        run.join().unwrap();
    }

    #[test]
    fn games_are_known_by_what_their_windows_are_called() {
        for game in [
            "steam_app_2229830",
            "RA3.exe",
            "game.EXE",
            "steam_app_default",
        ] {
            assert!(is_wines(game), "{game}");
        }
        for other in ["steam", "steamwebhelper", "", "exe", "Minecraft* 1.21.4"] {
            assert!(!is_wines(other), "{other}");
        }
    }

    #[test]
    fn what_comes_before_a_game_is_none() {
        for name in [
            "REDlauncher.exe",
            "Paradox Launcher",
            "SETUP.EXE",
            "RA2 Config",
        ] {
            assert!(comes_before(name), "{name}");
        }
        for name in ["", "RA3.exe", "Command & Conquer™ Generals", "cncs105.dll"] {
            assert!(!comes_before(name), "{name}");
        }
    }

    #[test]
    fn an_answer_that_comes_too_late_is_no_answer_to_the_next_question() {
        for late in [true, false] {
            let (ours, run) = serve(move |asks| match asks[0] {
                QUERY_EXTENSION => {
                    let screens = asks[8..].starts_with(b"RANDR");
                    let major = if screens { 139 } else { 150 };
                    says(&[u32::from_le_bytes([1, major, 0, 0])], &[])
                }
                150 => {
                    if late {
                        thread::sleep(TIMEOUT + Duration::from_millis(100));
                    }
                    says(&[], &[])
                }
                GET_PROPERTY => {
                    let mut a = says(&[1, 0, 1], &7u32.to_le_bytes());
                    a[1] = 32;
                    a
                }
                _ => says(&[1], &[]),
            });
            // One window, and nobody knows in time what its process is.
            assert_eq!(windows_on(ours, None).is_err(), late);
            run.join().unwrap();
        }
    }

    #[test]
    fn a_window_is_put_where_it_should_be() {
        let answers = |error: u8| {
            serve(move |asks| match asks[0] {
                CONFIGURE_WINDOW if error == 0 => vec![],
                CONFIGURE_WINDOW => {
                    let mut a = says(&[], &[]);
                    (a[0], a[1]) = (0, error);
                    a
                }
                _ => says(&[], &[]),
            })
        };
        let (ours, run) = answers(0);
        let at = Area {
            x: 290,
            y: -5,
            w: 1024,
            h: 768,
        };
        put_on(ours, 0x140_0036, at, true).unwrap();
        let asked = run.join().unwrap();
        let numbers = |i: usize| number(&asked[1], 4 * i).unwrap();
        assert_eq!(asked[1][..4], [12, 0, 7, 0]);
        assert_eq!(
            [1, 2, 3, 4, 5, 6].map(numbers),
            [0x140_0036, 15, 290, -5i32 as u32, 1024, 768]
        );
        // It keeps the size it has.
        let (ours, run) = answers(0);
        put_on(ours, 0x140_0036, at, false).unwrap();
        let asked = run.join().unwrap();
        assert_eq!(asked[1].len(), 20);
        let numbers = |i: usize| number(&asked[1], 4 * i).unwrap();
        assert_eq!(
            [0, 1, 2, 3, 4].map(numbers),
            [0x5_000c, 0x140_0036, 3, 290, -5i32 as u32]
        );
        // It has closed meanwhile.
        let (ours, run) = answers(3);
        assert!(put_on(ours, 7, Area::default(), true).is_err());
        run.join().unwrap();
    }

    #[test]
    fn the_pointer_is_hidden_as_long_as_somebody_is_there() {
        let (ours, run) = server(138, 5, 0);
        let hidden = hide_on(ours).unwrap();
        thread::sleep(Duration::from_millis(20));
        assert!(!run.is_finished(), "the connection stays");
        drop(hidden);
        let asked = run.join().unwrap();
        assert_eq!(asked[0][..4], [b'l', 0, 11, 0]);
        assert_eq!(asked[1][8..14], *b"XFIXES");
        // Hide it on the root window.
        assert_eq!(asked[3], [138, 29, 2, 0, 0xa5, 4, 0, 0]);
    }

    #[test]
    fn a_server_that_cannot_says_so() {
        for (fixes, version, error) in [(0, 0, 0), (138, 3, 0), (138, 5, 3)] {
            let (ours, run) = server(fixes, version, error);
            assert!(hide_on(ours).is_err(), "{fixes} {version} {error}");
            run.join().unwrap();
        }
        // One that closes the door at once.
        let (ours, theirs) = UnixStream::pair().unwrap();
        drop(theirs);
        assert!(hide_on(ours).is_err());
    }

    #[test]
    fn local_displays_have_a_socket() {
        let path = |d| socket(d).map(|p| p.display().to_string());
        assert_eq!(path(":0"), Some("/tmp/.X11-unix/X0".into()));
        assert_eq!(path(":12.0"), Some("/tmp/.X11-unix/X12".into()));
        for other in ["", ":", "tv:0", ":x", ":0/../../x"] {
            assert_eq!(path(other), None, "{other:?}");
        }
    }

    #[test]
    fn the_server_is_found_among_the_processes() {
        let dir = TempDir::new("x11-proc");
        let proc = |pid: &str, name: &str| {
            std::fs::create_dir_all(dir.path().join(pid)).unwrap();
            std::fs::write(dir.path().join(pid).join("comm"), format!("{name}\n")).unwrap();
        };
        proc("1", "systemd");
        proc("self", "Xwayland");
        assert!(!is_running(dir.path()));
        proc("77", "Xwayland");
        assert!(is_running(dir.path()));
        assert!(!is_running(&dir.path().join("nothing")));
    }
}
