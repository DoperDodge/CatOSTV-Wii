//! Every window there is, followed over one connection to the compositor
//! (the protocol of [`crate::toplevel`], which looks once and acts on the
//! newest window of an app).
//!
//! An app can have several windows, and can start programs that have their
//! own: Minecraft out of a launcher, a game out of Steam. Going back to "the
//! app" then shows the launcher, and the game behind it cannot be reached
//! any more. So each window has a number here, for as long as it exists, by
//! which it is brought back, put away and closed.

use crate::backdrop::{self, Backdrop};
use crate::error::{Error, Result};
use crate::toplevel::MANAGER_INTERFACE;
use crate::wayland::{Arg, Conn, connect, rd_str, rd_u32, rd_u32_array};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::time::Duration;

// zwlr_foreign_toplevel_handle_v1, its `state` values.
const MAXIMIZED: u32 = 0;
const MINIMIZED: u32 = 1;
const ACTIVATED: u32 = 2;
const FULLSCREEN: u32 = 3;

/// A window, as the compositor describes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Window {
    /// No other window ever gets this number.
    pub id: u64,
    pub app_id: String,
    pub title: String,
    pub activated: bool,
    pub minimized: bool,
    pub maximized: bool,
    pub fullscreen: bool,
    /// It is a dialog of this window.
    pub parent: Option<u64>,
}

/// What can be done to a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// In front of the others, with the keys (and the desktop it is on).
    Show,
    /// Ask it to close, as its own X does.
    Close,
    Minimize,
    Maximize(bool),
    Fullscreen(bool),
}

struct Entry {
    handle: u32,
    now: Window,
    /// What has been said about it since the last `done`.
    told: Window,
    /// The compositor has described it once.
    ready: bool,
}

/// The windows, the one used last first.
#[derive(Default)]
struct List {
    manager: u32,
    all: Vec<Entry>,
    last_id: u64,
    changed: bool,
    /// Handles of closed windows, to be given back.
    closed: Vec<u32>,
}

impl List {
    /// A message from the compositor.
    fn take(&mut self, obj: u32, op: u16, args: &[u8]) {
        if obj == self.manager {
            if op == 0
                && let Some(handle) = rd_u32(args, 0)
            {
                self.last_id += 1;
                let new = Window {
                    id: self.last_id,
                    ..Window::default()
                };
                self.all.push(Entry {
                    handle,
                    now: new.clone(),
                    told: new,
                    ready: false,
                });
            }
            return;
        }
        let Some(at) = self.all.iter().position(|e| e.handle == obj) else {
            return;
        };
        let told = &mut self.all[at].told;
        match op {
            0 => told.title = rd_str(args, &mut 0).unwrap_or_default(),
            1 => told.app_id = rd_str(args, &mut 0).unwrap_or_default(),
            4 => {
                let states = rd_u32_array(args, &mut 0).unwrap_or_default();
                told.maximized = states.contains(&MAXIMIZED);
                told.minimized = states.contains(&MINIMIZED);
                told.activated = states.contains(&ACTIVATED);
                told.fullscreen = states.contains(&FULLSCREEN);
            }
            5 => self.done(at),
            6 => {
                self.all.remove(at);
                self.closed.push(obj);
                self.changed = true;
            }
            7 => {
                let parent = rd_u32(args, 0).filter(|&h| h != 0);
                self.all[at].told.parent = parent
                    .and_then(|h| self.all.iter().find(|e| e.handle == h))
                    .map(|e| e.now.id);
            }
            _ => {}
        }
    }

    /// Everything said about it so far holds from now on. One that comes to
    /// the front was used last, and so was a new one.
    fn done(&mut self, at: usize) {
        let e = &mut self.all[at];
        let first = !e.ready || (e.told.activated && !e.now.activated);
        self.changed |= !e.ready || e.now != e.told;
        e.now = e.told.clone();
        e.ready = true;
        if first {
            let e = self.all.remove(at);
            self.all.insert(0, e);
        }
    }
}

/// The connection, and what is known through it.
pub struct Windows {
    conn: Conn,
    seat: u32,
    list: List,
    /// What the compositor can do (its number, its name, its version).
    globals: Vec<(u32, String, u32)>,
    backdrop: Option<Backdrop>,
}

impl Windows {
    /// `after`: the last number that an earlier connection has given out.
    pub fn open(after: u64) -> Result<Self> {
        Self::on(connect()?, after)
    }

    pub fn on(s: UnixStream, after: u64) -> Result<Self> {
        let mut conn = Conn::new(s);
        let globals = conn.globals()?;
        let find = |interface: &str| globals.iter().find(|(_, i, _)| i == interface);
        let (Some((seat, ..)), Some((manager, _, version))) =
            (find("wl_seat"), find(MANAGER_INTERFACE))
        else {
            return Err(Error::msg(
                "the compositor does not say which windows there are",
            ));
        };
        let (seat, manager, version) = (*seat, *manager, (*version).min(3));
        let seat = conn.bind(seat, "wl_seat", 1)?;
        let manager = conn.bind(manager, MANAGER_INTERFACE, version)?;
        let mut all = Self {
            conn,
            seat,
            list: List {
                manager,
                last_id: after,
                ..List::default()
            },
            globals,
            backdrop: None,
        };
        all.sync()?;
        // Whoever opens this looks at the list first.
        all.list.changed = false;
        Ok(all)
    }

    /// The last number given out.
    pub fn last_id(&self) -> u64 {
        self.list.last_id
    }

    /// Every window, the one used last first.
    pub fn all(&self) -> Vec<Window> {
        let ready = self.list.all.iter().filter(|e| e.ready);
        let ready = ready.filter(|e| e.now.app_id != backdrop::APP_ID);
        ready.map(|e| e.now.clone()).collect()
    }

    /// Cover everything with a plain window ([`crate::backdrop`]), for a
    /// small one that comes next.
    pub fn cover(&mut self) -> Result<()> {
        if self.backdrop.is_none() {
            self.backdrop = Backdrop::open(&mut self.conn, &self.globals)?;
            // Its first size, and when that is drawn the one it is to have.
            self.sync()?;
            self.sync()?;
        }
        let all = &self.list.all;
        let Some(e) = all.iter().find(|e| e.told.app_id == backdrop::APP_ID) else {
            return Ok(());
        };
        self.conn.send(e.handle, 4, &[Arg::U(self.seat)])?;
        self.sync()
    }

    /// Take in what has happened, without waiting. Has anything changed?
    /// After an error the connection is of no use any more.
    pub fn update(&mut self) -> Result<bool> {
        for (obj, op, args) in self.conn.pending()? {
            self.list.take(obj, op, &args);
            if let Some(backdrop) = &mut self.backdrop {
                backdrop.take(obj, op, &args);
            }
        }
        self.give_back()?;
        Ok(std::mem::take(&mut self.list.changed))
    }

    /// … or wait for it, at most this long.
    pub fn wait(&mut self, most: Duration) -> Result<bool> {
        if !self.list.changed {
            crate::wait::readable(&[self.conn.as_fd().as_raw_fd()], Some(most))?;
        }
        self.update()
    }

    /// Do that to window `id`. `Ok(false)`: it is gone.
    pub fn act(&mut self, id: u64, act: Act) -> Result<bool> {
        let Some(e) = self.list.all.iter().find(|e| e.now.id == id) else {
            return Ok(false);
        };
        let (handle, minimized) = (e.handle, e.now.minimized);
        match act {
            Act::Show => {
                if minimized {
                    self.conn.send(handle, 3, &[])?;
                }
                self.conn.send(handle, 4, &[Arg::U(self.seat)])?;
            }
            Act::Close => self.conn.send(handle, 5, &[])?,
            Act::Minimize => self.conn.send(handle, 2, &[])?,
            Act::Maximize(on) => self.conn.send(handle, u16::from(!on), &[])?,
            // No output named: the compositor picks.
            Act::Fullscreen(true) => self.conn.send(handle, 8, &[Arg::U(0)])?,
            Act::Fullscreen(false) => self.conn.send(handle, 9, &[])?,
        }
        self.sync()?;
        Ok(true)
    }

    /// Everything asked for has been done, and what came of it is known.
    fn sync(&mut self) -> Result<()> {
        let (list, backdrop) = (&mut self.list, &mut self.backdrop);
        self.conn.roundtrip(|obj, op, args| {
            list.take(obj, op, args);
            if let Some(backdrop) = backdrop {
                backdrop.take(obj, op, args);
            }
        })?;
        self.give_back()
    }

    fn give_back(&mut self) -> Result<()> {
        for handle in std::mem::take(&mut self.list.closed) {
            self.conn.send(handle, 7, &[])?;
        }
        if let Some(backdrop) = &mut self.backdrop {
            backdrop.answer(&mut self.conn)?;
        }
        Ok(())
    }
}

impl AsFd for Windows {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.conn.as_fd()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wayland::fake::{Fake, pair};
    use crate::wayland::{DISPLAY, REGISTRY};
    use std::thread;

    const SEAT: u32 = 4;
    const MANAGER: u32 = 5;
    const A: u32 = 0xff00_0000;
    const B: u32 = 0xff00_0001;
    const C: u32 = 0xff00_0002;

    impl Fake {
        fn window(&mut self, handle: u32, app: &str, title: &str, states: &[u32]) {
            self.send(MANAGER, 0, &[Arg::U(handle)]);
            self.send(handle, 0, &[Arg::S(title)]);
            self.send(handle, 1, &[Arg::S(app)]);
            self.state(handle, states);
        }

        fn state(&mut self, handle: u32, states: &[u32]) {
            self.send_array(handle, 4, states);
            self.send(handle, 5, &[]);
        }
    }

    /// Two windows: the launcher, and the game that came after it.
    fn two() -> (Windows, Fake) {
        two_after(0)
    }

    fn two_after(last: u64) -> (Windows, Fake) {
        let (ours, mut fake) = pair();
        let run = thread::spawn(move || {
            assert_eq!(fake.read().0, DISPLAY); // get_registry
            let about = [("wl_seat", 7), (MANAGER_INTERFACE, 9)];
            for (interface, global) in about {
                fake.send(REGISTRY, 0, &[Arg::U(global), Arg::S(interface), Arg::U(3)]);
            }
            fake.sync();
            assert_eq!(fake.bound(7, "wl_seat"), SEAT);
            assert_eq!(fake.bound(9, MANAGER_INTERFACE), MANAGER);
            fake.window(A, "ModrinthApp", "Modrinth App", &[MAXIMIZED]);
            fake.window(
                B,
                "Minecraft* 1.21.4",
                "Minecraft",
                &[FULLSCREEN, ACTIVATED],
            );
            fake.sync();
            fake
        });
        (Windows::on(ours, last).unwrap(), run.join().unwrap())
    }

    fn ids(w: &Windows) -> Vec<u64> {
        w.all().iter().map(|w| w.id).collect()
    }

    #[test]
    fn the_windows_are_known_the_one_used_last_first() {
        let (mut w, mut fake) = two();
        let all = w.all();
        assert_eq!(ids(&w), [2, 1]);
        assert_eq!(all[0].title, "Minecraft");
        assert!(all[0].activated && all[0].fullscreen && !all[0].maximized);
        assert_eq!(all[1].app_id, "ModrinthApp");
        assert!(all[1].maximized && !all[1].activated);
        // The launcher is clicked on, then a third one opens behind it all.
        fake.state(B, &[FULLSCREEN]);
        fake.state(A, &[MAXIMIZED, ACTIVATED]);
        assert!(w.update().unwrap());
        assert_eq!(ids(&w), [1, 2]);
        fake.window(C, "org.videolan.VLC", "VLC", &[]);
        assert!(w.update().unwrap());
        assert_eq!(ids(&w), [3, 1, 2], "a new one counts as used");
        assert!(!w.update().unwrap(), "nothing new");
    }

    #[test]
    fn nothing_half_said_is_believed() {
        let (mut w, mut fake) = two();
        fake.send(MANAGER, 0, &[Arg::U(C)]);
        fake.send(C, 1, &[Arg::S("org.videolan.VLC")]);
        fake.send(A, 0, &[Arg::S("Modrinth App - Library")]);
        assert!(!w.update().unwrap());
        assert_eq!(ids(&w), [2, 1]);
        assert_eq!(w.all()[1].title, "Modrinth App");
        fake.send(A, 5, &[]);
        fake.send(C, 5, &[]);
        assert!(w.update().unwrap());
        assert_eq!(ids(&w), [3, 2, 1], "a new title is no use of a window");
        assert_eq!(w.all()[2].title, "Modrinth App - Library");
    }

    #[test]
    fn a_closed_window_is_gone_for_good() {
        let (mut w, mut fake) = two();
        fake.send(B, 6, &[]);
        assert!(w.update().unwrap());
        assert_eq!(ids(&w), [1]);
        assert_eq!(fake.asked(), [(B, 7, vec![])], "its handle is given back");
        assert!(!w.act(2, Act::Show).unwrap());
        assert!(fake.asked().is_empty());
        // The next one with the same handle is another window.
        fake.window(B, "Minecraft* 1.21.4", "Minecraft", &[]);
        assert!(w.update().unwrap());
        assert_eq!(ids(&w), [3, 1]);
        // Nor does a new connection give one a number that was another's.
        let (w, _fake) = two_after(w.last_id());
        assert_eq!(ids(&w), [5, 4]);
    }

    #[test]
    fn a_dialog_knows_whose_it_is() {
        let (mut w, mut fake) = two();
        fake.send(MANAGER, 0, &[Arg::U(C)]);
        fake.send(C, 7, &[Arg::U(A)]);
        fake.state(C, &[ACTIVATED]);
        w.update().unwrap();
        assert_eq!(w.all()[0].parent, Some(1));
        fake.send(C, 7, &[Arg::U(0)]);
        fake.send(C, 5, &[]);
        w.update().unwrap();
        assert_eq!(w.all()[0].parent, None);
    }

    #[test]
    fn a_window_is_acted_on_by_its_number() {
        let asked = |act: Act, minimized: bool| {
            let (mut w, mut fake) = two();
            if minimized {
                fake.state(B, &[MINIMIZED]);
                w.update().unwrap();
            }
            let run = thread::spawn(move || {
                let mut all = Vec::new();
                loop {
                    let (obj, op, args) = fake.read();
                    if obj == DISPLAY {
                        fake.send(rd_u32(&args, 0).unwrap(), 0, &[Arg::U(1)]);
                        return all;
                    }
                    all.push((obj, op, rd_u32(&args, 0)));
                }
            });
            assert!(w.act(2, act).unwrap());
            run.join().unwrap()
        };
        assert_eq!(asked(Act::Show, false), [(B, 4, Some(SEAT))]);
        assert_eq!(asked(Act::Show, true), [(B, 3, None), (B, 4, Some(SEAT))]);
        assert_eq!(asked(Act::Close, false), [(B, 5, None)]);
        assert_eq!(asked(Act::Minimize, false), [(B, 2, None)]);
        assert_eq!(asked(Act::Maximize(true), false), [(B, 0, None)]);
        assert_eq!(asked(Act::Maximize(false), false), [(B, 1, None)]);
        assert_eq!(asked(Act::Fullscreen(true), false), [(B, 8, Some(0))]);
        assert_eq!(asked(Act::Fullscreen(false), false), [(B, 9, None)]);
    }

    #[test]
    fn a_plain_window_covers_the_others() {
        const HANDLE: u32 = C;
        let (ours, mut fake) = pair();
        // Answer requests until so many questions for an echo have come:
        // before the echo of question n, `tell` says what has happened.
        fn serve(
            fake: &mut Fake,
            echoes: usize,
            mut tell: impl FnMut(&mut Fake, usize, &[(u32, u16, Vec<u8>)]),
        ) -> Vec<(u32, u16, Vec<u8>)> {
            let mut all = Vec::new();
            for n in 0..echoes {
                loop {
                    let m = fake.read();
                    if (m.0, m.1) == (DISPLAY, 0) {
                        tell(fake, n, &all);
                        fake.send(rd_u32(&m.2, 0).unwrap(), 0, &[Arg::U(1)]);
                        break;
                    }
                    all.push(m);
                }
            }
            all
        }
        let run = thread::spawn(move || {
            let hello = |fake: &mut Fake, n: usize, _: &[_]| {
                let about = [
                    ("wl_seat", 7),
                    (MANAGER_INTERFACE, 9),
                    ("wl_compositor", 11),
                    ("xdg_wm_base", 12),
                    ("wp_viewporter", 13),
                    ("wp_single_pixel_buffer_manager_v1", 14),
                ];
                for (interface, global) in about.into_iter().filter(|_| n == 0) {
                    fake.send(REGISTRY, 0, &[Arg::U(global), Arg::S(interface), Arg::U(6)]);
                }
            };
            serve(&mut fake, 2, hello);
            fake
        });
        let mut w = Windows::on(ours, 0).unwrap();
        let mut fake = run.join().unwrap();
        fake.window(A, "org.mozilla.firefox", "Firefox", &[MAXIMIZED, ACTIVATED]);
        w.update().unwrap();

        let run = thread::spawn(move || {
            let (mut xdg, mut toplevel, mut surface) = (0, 0, 0);
            let asked = serve(&mut fake, 3, |fake, n, asked| {
                let new = |op: u16, len: usize| {
                    let is = |m: &&(u32, u16, Vec<u8>)| m.1 == op && m.2.len() == len;
                    rd_u32(&asked.iter().rfind(is).unwrap().2, 0).unwrap()
                };
                match n {
                    0 => {
                        surface = rd_u32(&asked[4].2, 0).unwrap();
                        (xdg, toplevel) = (new(2, 8), new(1, 4));
                        // As large as it likes, at first.
                        fake.send(toplevel, 0, &[Arg::I(0), Arg::I(0), Arg::U(0)]);
                        fake.send(xdg, 0, &[Arg::U(71)]);
                    }
                    1 => {
                        fake.window(HANDLE, "catostv-backdrop", "CatosTV", &[MAXIMIZED]);
                        fake.send(toplevel, 0, &[Arg::I(1920), Arg::I(1080), Arg::U(0)]);
                        fake.send(xdg, 0, &[Arg::U(72)]);
                    }
                    _ => {}
                }
            });
            (fake, asked, xdg, toplevel, surface)
        });
        w.cover().unwrap();
        let (mut fake, asked, xdg, toplevel, surface) = run.join().unwrap();
        // (What it takes of the compositor comes first.)
        let taken: Vec<u32> = asked[..4]
            .iter()
            .map(|m| rd_u32(&m.2, m.2.len() - 4).unwrap())
            .collect();
        // libwayland ends the connection over a number that is not the next.
        let made = asked[4..9].iter().filter_map(|m| rd_u32(&m.2, 0));
        let next = taken[3] + 1;
        assert_eq!(made.collect::<Vec<_>>(), Vec::from_iter(next..next + 5));
        let of = |obj: u32| {
            let its = asked.iter().filter(|m| m.0 == obj);
            its.map(|m| (m.1, rd_u32(&m.2, 0).unwrap_or_default()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            rd_str(
                &asked
                    .iter()
                    .find(|m| m.0 == toplevel && m.1 == 3)
                    .unwrap()
                    .2,
                &mut 0
            )
            .unwrap(),
            "catostv-backdrop"
        );
        // Nothing is drawn before the compositor has said how large.
        assert_eq!(of(xdg)[1..], [(4, 71), (4, 72)]);
        let drawn: Vec<u16> = of(surface).iter().map(|m| m.0).collect();
        assert_eq!(drawn, [6, 1, 2, 6, 1, 2, 6]);
        let last = asked.iter().rfind(|m| m.0 == surface && m.1 == 2).unwrap();
        assert_eq!(
            (rd_u32(&last.2, 8), rd_u32(&last.2, 12)),
            (Some(1920), Some(1080))
        );
        // It comes to the front, and is nobody's window.
        assert_eq!(of(HANDLE), [(4, SEAT)]);
        assert_eq!(ids(&w), [1]);
        // From then on it is only brought back.
        let run = thread::spawn(move || {
            let asked = serve(&mut fake, 1, |_, _, _| {});
            (fake, asked)
        });
        w.cover().unwrap();
        let (mut fake, asked) = run.join().unwrap();
        assert_eq!(
            asked.iter().map(|m| (m.0, m.1)).collect::<Vec<_>>(),
            [(HANDLE, 4)]
        );
        // The compositor asks whether anybody is there.
        let shell = taken[1];
        fake.send(shell, 0, &[Arg::U(99)]);
        w.update().unwrap();
        assert_eq!(fake.asked(), [(shell, 3, vec![99])]);
    }

    #[test]
    fn a_compositor_without_plain_windows_does_without() {
        let (mut w, mut fake) = two();
        let run = thread::spawn(move || {
            fake.sync();
            fake.sync();
            fake
        });
        w.cover().unwrap();
        assert!(run.join().unwrap().asked().is_empty());
        assert_eq!(ids(&w), [2, 1]);
    }

    #[test]
    fn waiting_ends_as_soon_as_something_happens() {
        let (mut w, mut fake) = two();
        assert!(!w.wait(Duration::from_millis(10)).unwrap());
        let run = thread::spawn(move || {
            thread::sleep(Duration::from_millis(30));
            fake.state(A, &[ACTIVATED]);
            fake
        });
        assert!(w.wait(Duration::from_secs(5)).unwrap());
        drop(run.join().unwrap());
        assert!(w.wait(Duration::from_secs(5)).is_err(), "it has hung up");
    }
}
