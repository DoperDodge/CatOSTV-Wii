//! Typing for the on-screen keyboard that lies over the apps: what is pressed
//! on it reaches the program in front as the keys of a keyboard, and it hears
//! when a text box waits for them.
//!
//! * The keys come from a virtual keyboard (`zwp_virtual_keyboard_v1`) with the
//!   US key map and the numbers a real one has, Shift being a key like any
//!   other. So they mean the same everywhere: Wayland programs read the key
//!   map, X11 programs get it from Xwayland, and Android only ever looks at
//!   the numbers.
//! * Programs report their text boxes to the input method
//!   (`zwp_input_method_v2`), which is us. Nothing is written that way.
//! * While the keyboard is open the input method holds all others
//!   ([`Typing::hold`]): the arrows of every remote move on it then. What it
//!   has no use for goes on from a second virtual keyboard, with the key map it
//!   came with.
//!
//! What is typed is not kept and not logged.

use crate::error::{Error, Result};
use crate::fdpass::memory;
use crate::uinput::{Front, ascii_key};
use crate::wayland::{Arg, Conn, REGISTRY, connect, now, rd_u32};
use std::ffi::CStr;
use std::fs::File;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::time::Duration;

pub const KEY_ESC: u16 = 1;
pub const KEY_BACKSPACE: u16 = 14;
pub const KEY_TAB: u16 = 15;
pub const KEY_ENTER: u16 = 28;
const KEY_KPENTER: u16 = 96;
/// Shift and Ctrl: the keys, and what they are in `modifiers`: the first and
/// the third of the eight every key map has.
const SHIFT: (u16, u32) = (42, 1);
const CTRL: (u16, u32) = (29, 4);

/// A US keyboard, put together by the compositor from the parts every system
/// has.
const KEY_MAP: &CStr = c"xkb_keymap {\
    xkb_keycodes { include \"evdev+aliases(qwerty)\" };\
    xkb_types { include \"complete\" };\
    xkb_compat { include \"complete\" };\
    xkb_symbols { include \"pc+us+inet(evdev)\" };\
};";
/// `wl_keyboard.keymap_format`.
const XKB_V1: u32 = 1;

const SEAT: &str = "wl_seat";
const KEYBOARDS: &str = "zwp_virtual_keyboard_manager_v1";
const METHODS: &str = "zwp_input_method_manager_v2";
/// `zwp_text_input_v3.content_hint`: what is typed is hidden; Return begins a
/// new line.
const HIDDEN: u32 = 0x40;
const MULTILINE: u32 = 0x200;
/// `content_purpose`.
const TERMINAL: u32 = 13;

/// What happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// A text box waits for text. Said again when something in it changed or
    /// somebody clicked into it once more. `lines`: of several lines;
    /// `secret`: for a password; `terminal`: it is a command line, and waits
    /// as long as that is in front.
    Box {
        lines: bool,
        secret: bool,
        terminal: bool,
    },
    /// It does not any more.
    NoBox,
    /// A key of another keyboard, while they are held.
    Key { code: u16, down: bool },
    /// Somebody writes from somewhere else, like the phone (`wtype`): that
    /// comes from a keyboard, too, but one whose keys are only characters,
    /// with numbers that mean nothing.
    Written { code: u16, down: bool },
    /// Which of Shift, Ctrl and the like are down there
    /// ([`Typing::modifiers`]).
    Modifiers([u32; 4]),
}

pub struct Typing {
    conn: Conn,
    seat: u32,
    keyboards: u32,
    /// What we type on …
    ours: Option<u32>,
    /// … and what passes on the keys of others.
    others: Option<u32>,
    method: Option<u32>,
    /// What the input method heard, and what it said of it.
    waits: bool,
    hint: u32,
    purpose: u32,
    said: bool,
    grab: Option<u32>,
    /// What comes from there is writing ([`Event::Written`]).
    written: bool,
}

impl Typing {
    /// Into the programs of this session's compositor.
    pub fn connect() -> Result<Self> {
        Self::on(connect()?)
    }

    pub fn on(s: UnixStream) -> Result<Self> {
        let mut conn = Conn::new(s);
        let globals = conn.globals()?;
        let mut bind = |interface: &str| {
            let global = globals
                .iter()
                .find(|g| g.1 == interface)
                .ok_or_else(|| Error::msg(format!("the compositor has no {interface}")))?;
            conn.bind(global.0, interface, 1)
        };
        let seat = bind(SEAT)?;
        let keyboards = bind(KEYBOARDS)?;
        let method = match bind(METHODS) {
            Ok(methods) => {
                let method = conn.new_id();
                conn.send(methods, 0, &[Arg::U(seat), Arg::U(method)])?;
                Some(method)
            }
            Err(_) => None,
        };
        conn.set_timeout(Duration::from_secs(5));
        Ok(Self {
            conn,
            seat,
            keyboards,
            ours: None,
            others: None,
            method,
            waits: false,
            hint: 0,
            purpose: 0,
            said: false,
            grab: None,
            written: false,
        })
    }

    pub fn as_fd(&self) -> BorrowedFd<'_> {
        self.conn.as_fd()
    }

    /// Everything that happened since the last time. An error means that the
    /// connection is gone.
    pub fn events(&mut self) -> Result<Vec<Event>> {
        let mut events = Vec::new();
        for (obj, op, args) in self.conn.pending()? {
            let word = |i: usize| rd_u32(&args, 4 * i).unwrap_or(0);
            if Some(obj) == self.method {
                match op {
                    0 => (self.waits, self.hint, self.purpose) = (true, 0, 0),
                    1 => self.waits = false,
                    4 => (self.hint, self.purpose) = (word(0), word(1)),
                    5 => events.extend(self.say()),
                    // There is another input method already.
                    6 => {
                        self.conn.send(obj, 6, &[])?;
                        self.method = None;
                        self.waits = false;
                        events.extend(self.say());
                    }
                    _ => {}
                }
            } else if obj != self.seat && obj != REGISTRY {
                // The other keyboards; one that was let go of may still have
                // something to say.
                match op {
                    0 => {
                        if let Some(map) = self.conn.take_fd().map(File::from) {
                            self.written = !has_keys(&map);
                            self.pass_map(word(0), &map, word(1))?;
                        }
                    }
                    1 => {
                        let (code, down) = (word(2) as u16, word(3) != 0);
                        events.push(match self.written {
                            true => Event::Written { code, down },
                            false => Event::Key { code, down },
                        });
                    }
                    2 => events.push(Event::Modifiers([1, 2, 3, 4].map(word))),
                    _ => {}
                }
            }
        }
        Ok(events)
    }

    fn say(&mut self) -> Option<Event> {
        let before = std::mem::replace(&mut self.said, self.waits);
        if self.waits {
            Some(Event::Box {
                lines: self.hint & MULTILINE != 0,
                secret: self.hint & HIDDEN != 0,
                terminal: self.purpose == TERMINAL,
            })
        } else {
            before.then_some(Event::NoBox)
        }
    }

    fn keyboard(&mut self) -> Result<u32> {
        let id = self.conn.new_id();
        self.conn
            .send(self.keyboards, 0, &[Arg::U(self.seat), Arg::U(id)])?;
        Ok(id)
    }

    fn pass_map(&mut self, format: u32, map: &File, size: u32) -> Result<()> {
        let k = match self.others {
            Some(k) => k,
            None => {
                let k = self.keyboard()?;
                self.others = Some(k);
                k
            }
        };
        self.conn
            .send_fd(k, 0, &[Arg::U(format), Arg::U(size)], map.as_fd())
    }

    fn key(&mut self, keyboard: u32, code: u16, down: bool) -> Result<()> {
        let args = [Arg::U(now()), Arg::U(code.into()), Arg::U(u32::from(down))];
        self.conn.send(keyboard, 1, &args)
    }

    /// Press a key and let go of it.
    pub fn press(&mut self, code: u16) -> Result<()> {
        self.press_with(code, None)
    }

    fn press_with(&mut self, code: u16, with: Option<(u16, u32)>) -> Result<()> {
        let k = match self.ours {
            Some(k) => k,
            None => {
                let k = self.keyboard()?;
                self.ours = Some(k);
                let text = KEY_MAP.to_bytes_with_nul();
                let map = memory(text.len() as u64)
                    .and_then(|m| m.write_all_at(text, 0).map(|()| m))
                    .map_err(|e| Error::msg(format!("memory for the key map: {e}")))?;
                let args = [Arg::U(XKB_V1), Arg::U(text.len() as u32)];
                self.conn.send_fd(k, 0, &args, map.as_fd())?;
                k
            }
        };
        let hold = |held: u32| [held, 0, 0, 0].map(Arg::U);
        if let Some((key, held)) = with {
            self.key(k, key, true)?;
            self.conn.send(k, 2, &hold(held))?;
        }
        self.key(k, code, true)?;
        self.key(k, code, false)?;
        if let Some((key, _)) = with {
            self.key(k, key, false)?;
            self.conn.send(k, 2, &hold(0))?;
        }
        Ok(())
    }

    /// Type a character. One that a US keyboard does not have is left out.
    pub fn write(&mut self, c: char) -> Result<()> {
        match u8::try_from(c).ok().and_then(ascii_key) {
            Some((code, shift)) => self.press_with(code, shift.then_some(SHIFT)),
            None => Ok(()),
        }
    }

    /// The character's key together with Ctrl.
    pub fn with_ctrl(&mut self, c: char) -> Result<()> {
        match u8::try_from(c).ok().and_then(ascii_key) {
            Some((code, _)) => self.press_with(code, Some(CTRL)),
            None => Ok(()),
        }
    }

    /// The keys of all other keyboards come here from now on
    /// ([`Event::Key`]), as far as the compositor itself has no use for them.
    pub fn hold(&mut self) -> Result<()> {
        if let (Some(method), None) = (self.method, self.grab) {
            let id = self.conn.new_id();
            self.conn.send(method, 5, &[Arg::U(id)])?;
            self.grab = Some(id);
        }
        Ok(())
    }

    /// They go to the program in front again.
    pub fn let_go(&mut self) -> Result<()> {
        match self.grab.take() {
            Some(grab) => self.conn.send(grab, 0, &[]),
            None => Ok(()),
        }
    }

    /// Shift and the like, as a keyboard says it.
    pub fn modifiers(&mut self, state: [u32; 4]) -> Result<()> {
        match self.others {
            Some(k) => self.conn.send(k, 2, &state.map(Arg::U)),
            None => Ok(()),
        }
    }

    /// This key is for the program in front after all.
    pub fn pass(&mut self, code: u16, down: bool) -> Result<()> {
        match self.others {
            Some(k) => self.key(k, code, down),
            None => Ok(()),
        }
    }
}

/// Is this the key map of a keyboard? The names of its keys come first, and
/// Escape is the very first one.
fn has_keys(map: &File) -> bool {
    let mut names = [0; 4096];
    let n = map.read_at(&mut names, 0).unwrap_or(0);
    n == 0 || names[..n].windows(5).any(|w| w == b"<ESC>")
}

/// The number of this key for what is in front: to Android TV, Return is the
/// OK of a remote, which does nothing in a text box. The one on the number pad
/// is what it says.
pub fn number(code: u16, front: Front) -> u16 {
    match (code, front) {
        (KEY_ENTER, Front::Android) => KEY_KPENTER,
        _ => code,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wayland::fake::{Fake, pair};
    use std::io::Read;

    /// A compositor with (or without) room for an input method: what it knows
    /// us by is returned, too (the list of keyboards, the method).
    fn start(with_method: bool) -> (Typing, Fake, u32, u32) {
        let (client, mut fake) = pair();
        let t = std::thread::spawn(move || {
            fake.read(); // get_registry
            let (_, _, sync) = fake.read();
            for (n, name, version) in [(1, SEAT, 9), (2, KEYBOARDS, 1), (3, METHODS, 1)] {
                if n < 3 || with_method {
                    fake.send(REGISTRY, 0, &[Arg::U(n), Arg::S(name), Arg::U(version)]);
                }
            }
            fake.send(rd_u32(&sync, 0).unwrap(), 0, &[Arg::U(1)]);
            let seat = fake.bound(1, SEAT);
            let keyboards = fake.bound(2, KEYBOARDS);
            let mut method = 0;
            if with_method {
                let methods = fake.bound(3, METHODS);
                let (obj, op, args) = fake.read();
                assert_eq!((obj, op, rd_u32(&args, 0)), (methods, 0, Some(seat)));
                method = rd_u32(&args, 4).unwrap();
            }
            (fake, keyboards, method)
        });
        let typing = Typing::on(client).unwrap();
        let (fake, keyboards, method) = t.join().unwrap();
        (typing, fake, keyboards, method)
    }

    /// The keys that were pressed on it, and how Shift was.
    fn strokes(asked: &[(u32, u16, Vec<i32>)], keyboard: u32) -> Vec<(i32, i32)> {
        let of = asked.iter().filter(|a| a.0 == keyboard);
        of.filter_map(|(_, op, args)| match op {
            1 => Some((args[1], args[2])),
            2 => Some((-1, args[0])),
            _ => None,
        })
        .collect()
    }

    #[test]
    fn what_is_written_goes_out_as_the_keys_of_a_us_keyboard() {
        let (mut t, mut tv, keyboards, _) = start(true);
        assert!(tv.asked().is_empty(), "no keyboard before it is needed");
        t.write('a').unwrap();
        let asked = tv.asked();
        assert_eq!((asked[0].0, asked[0].1), (keyboards, 0));
        let ours = asked[0].2[1] as u32;
        let (_, _, map) = asked.iter().find(|a| (a.0, a.1) == (ours, 0)).unwrap();
        let mut text = String::new();
        let file = File::from(tv.fds.pop_front().expect("the key map"));
        let mut file = file.take(map[1] as u64);
        file.read_to_string(&mut text).unwrap();
        assert!(text.starts_with("xkb_keymap {") && text.ends_with("};\0"));
        assert!(text.contains("+us+"));
        assert_eq!(strokes(&asked, ours), [(30, 1), (30, 0)]);

        t.write('A').unwrap();
        t.write('@').unwrap();
        t.write('ü').unwrap();
        t.with_ctrl('c').unwrap();
        t.press(KEY_ENTER).unwrap();
        let (down, up) = ([(42, 1), (-1, 1)], [(42, 0), (-1, 0)]);
        let mut want = down.to_vec();
        want.extend([(30, 1), (30, 0)]);
        want.extend(up);
        want.extend(down);
        want.extend([(3, 1), (3, 0)]);
        want.extend(up);
        want.extend([(29, 1), (-1, 4), (46, 1), (46, 0), (29, 0), (-1, 0)]);
        want.extend([(28, 1), (28, 0)]);
        assert_eq!(strokes(&tv.asked(), ours), want);
        assert!(tv.fds.is_empty(), "the same keyboard");
    }

    #[test]
    fn a_text_box_is_told_when_all_of_it_is_known() {
        let (mut t, mut tv, _, method) = start(true);
        let plain = Event::Box {
            lines: false,
            secret: false,
            terminal: false,
        };
        // Nobody is anywhere yet.
        tv.send(method, 5, &[]);
        assert!(t.events().unwrap().is_empty());
        tv.send(method, 0, &[]);
        tv.send(method, 4, &[Arg::U(0x80 | 0x40), Arg::U(8)]);
        assert!(t.events().unwrap().is_empty());
        tv.send(method, 5, &[]);
        let secret = Event::Box {
            lines: false,
            secret: true,
            terminal: false,
        };
        assert_eq!(t.events().unwrap(), [secret]);
        // Clicked into once more.
        tv.send(method, 2, &[Arg::S("x"), Arg::U(1), Arg::U(1)]);
        tv.send(method, 5, &[]);
        assert_eq!(t.events().unwrap(), [secret]);
        // The next one has several lines. The one after that says nothing.
        tv.send(method, 0, &[]);
        tv.send(method, 4, &[Arg::U(MULTILINE), Arg::U(0)]);
        tv.send(method, 5, &[]);
        tv.send(method, 1, &[]);
        tv.send(method, 0, &[]);
        tv.send(method, 5, &[]);
        let lines = Event::Box {
            lines: true,
            secret: false,
            terminal: false,
        };
        assert_eq!(t.events().unwrap(), [lines, plain]);
        // A command line; a box right after it is none.
        tv.send(method, 0, &[]);
        tv.send(method, 4, &[Arg::U(0), Arg::U(13)]);
        tv.send(method, 5, &[]);
        tv.send(method, 0, &[]);
        tv.send(method, 5, &[]);
        let terminal = Event::Box {
            lines: false,
            secret: false,
            terminal: true,
        };
        assert_eq!(t.events().unwrap(), [terminal, plain]);
        tv.send(method, 1, &[]);
        tv.send(method, 5, &[]);
        tv.send(method, 5, &[]);
        assert_eq!(t.events().unwrap(), [Event::NoBox]);
    }

    #[test]
    fn other_keyboards_are_held_and_passed_on() {
        let (mut t, mut tv, keyboards, method) = start(true);
        t.pass(30, true).unwrap();
        assert!(tv.asked().is_empty(), "nothing is held");
        t.hold().unwrap();
        t.hold().unwrap();
        let asked = tv.asked();
        assert_eq!(asked.len(), 1, "{asked:?}");
        assert_eq!((asked[0].0, asked[0].1), (method, 5));
        let grab = asked[0].2[0] as u32;
        let german = b"xkb_keycodes \"german\" {\n\t<ESC> = 9;\n}\0";
        let size = german.len() as u32;
        let map = memory(size.into()).unwrap();
        map.write_all_at(german, 0).unwrap();
        tv.send_fd(grab, 0, &[Arg::U(1), Arg::U(size)], map.as_fd());
        tv.send(grab, 3, &[Arg::I(25), Arg::I(600)]);
        tv.send(grab, 1, &[9, 1000, 103, 1].map(Arg::U));
        tv.send(grab, 2, &[10, 4, 0, 2, 1].map(Arg::U));
        let up = Event::Key {
            code: 103,
            down: true,
        };
        let state = [4, 0, 2, 1];
        assert_eq!(t.events().unwrap(), [up, Event::Modifiers(state)]);
        t.pass(103, true).unwrap();
        t.modifiers(state).unwrap();
        let asked = tv.asked();
        assert_eq!((asked[0].0, asked[0].1), (keyboards, 0));
        let others = asked[0].2[1] as u32;
        assert_eq!(asked[1], (others, 0, vec![1, size as i32]));
        assert_eq!(strokes(&asked[2..3], others), [(103, 1)]);
        assert_eq!(asked[3], (others, 2, vec![4, 0, 2, 1]));
        let mut text = vec![0; german.len()];
        let map = File::from(tv.fds.pop_front().expect("its key map"));
        map.read_exact_at(&mut text, 0).unwrap();
        assert_eq!(text, german);

        t.let_go().unwrap();
        t.let_go().unwrap();
        assert_eq!(tv.asked(), [(grab, 0, vec![])]);
        // This was on its way already.
        tv.send(grab, 1, &[11, 1050, 103, 0].map(Arg::U));
        let up = Event::Key {
            code: 103,
            down: false,
        };
        assert_eq!(t.events().unwrap(), [up]);
        t.pass(103, false).unwrap();
        assert_eq!(strokes(&tv.asked(), others), [(103, 0)]);
    }

    /// Its first character is number 1, which is Escape on a keyboard.
    #[test]
    fn what_the_phone_writes_is_told_from_keys() {
        let (mut t, mut tv, _, _) = start(true);
        t.hold().unwrap();
        let grab = tv.asked()[0].2[0] as u32;
        let (esc, k1) = ("<ESC> = 9;", "<K1> = 9;\n\t<K2> = 10;");
        let (code, down) = (1, true);
        for (key, want) in [
            (k1, Event::Written { code, down }),
            (esc, Event::Key { code, down }),
        ] {
            let text = format!("xkb_keymap {{\nxkb_keycodes \"(unnamed)\" {{\n\t{key}\n}};\0");
            let map = memory(text.len() as u64).unwrap();
            map.write_all_at(text.as_bytes(), 0).unwrap();
            let args = [Arg::U(1), Arg::U(text.len() as u32)];
            tv.send_fd(grab, 0, &args, map.as_fd());
            tv.send(grab, 1, &[9, 1000, 1, 1].map(Arg::U));
            assert_eq!(t.events().unwrap(), [want]);
        }
        assert!(!tv.asked().is_empty(), "the key maps are passed on, too");
    }

    #[test]
    fn return_is_ok_in_android_unless_it_is_the_other_one() {
        for front in [Front::App, Front::Shell] {
            assert_eq!(number(KEY_ENTER, front), KEY_ENTER);
        }
        assert_ne!(number(KEY_ENTER, Front::Android), KEY_ENTER);
        assert_eq!(number(KEY_TAB, Front::Android), KEY_TAB);
    }

    #[test]
    fn without_an_input_method_it_types_all_the_same() {
        let (mut t, mut tv, _, _) = start(false);
        t.hold().unwrap();
        t.write('q').unwrap();
        assert_eq!(tv.asked().len(), 4, "a keyboard, its key map, two strokes");
        // Another program is the input method.
        let (mut t, mut tv, _, method) = start(true);
        tv.send(method, 0, &[]);
        tv.send(method, 5, &[]);
        tv.send(method, 6, &[]);
        assert_eq!(t.events().unwrap().last(), Some(&Event::NoBox));
        assert_eq!(tv.asked(), [(method, 6, vec![])]);
        t.hold().unwrap();
        assert!(tv.asked().is_empty());
    }
}
