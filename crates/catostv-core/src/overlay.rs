//! Pictures over everything else, full-screen apps included: the Wii
//! Remotes' hands and the on-screen keyboard (program `catostv-overlay`).
//!
//! A [`Board`] is a surface of the compositor's topmost layer
//! (`zwlr_layer_shell_v1`, "overlay") on one display. It shows a picture of
//! its own and carries [`Sprite`]s, pictures that can be moved about without
//! being drawn again: that is how a hand follows the remote. Fingers and the
//! pointer go through them to the app, except for those that are solid: the
//! keyboard. Pressing on that takes nothing away from the app, which keeps the
//! keys. Pictures are drawn in ordinary memory, so this needs no graphics card
//! of its own, and while nothing is shown there is no surface at all and a
//! film keeps the display to itself.

use crate::error::{Error, Result};
use crate::fdpass::memory;
use crate::outputs::{Layout, Outputs};
use crate::wayland::{Arg, Conn, Message, REGISTRY, connect, rd_global, rd_u32};
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::time::Duration;

/// A surface of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Board(u32);

/// A picture on a [`Board`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Sprite(u32);

/// Something a picture can be put on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    Board(Board),
    Sprite(Sprite),
}

impl From<Board> for Place {
    fn from(b: Board) -> Self {
        Self::Board(b)
    }
}

impl From<Sprite> for Place {
    fn from(s: Sprite) -> Self {
        Self::Sprite(s)
    }
}

impl Place {
    fn surface(self) -> u32 {
        match self {
            Self::Board(Board(s)) | Self::Sprite(Sprite(s)) => s,
        }
    }
}

/// Edges of the display, added up.
pub const TOP: u32 = 1;
pub const BOTTOM: u32 = 2;
pub const LEFT: u32 = 4;
pub const RIGHT: u32 = 8;

/// What a board is to be.
#[derive(Debug, Clone, Copy)]
pub struct Spec<'a> {
    /// The display's name; one that is not there: the first.
    pub display: &'a str,
    /// What the compositor calls it ("namespace").
    pub name: &'a str,
    /// Logical pixels.
    pub size: (u32, u32),
    /// The edges it sits at.
    pub at: u32,
    /// Fingers and pointers land on it; otherwise they go through.
    pub solid: bool,
    /// How much of the display, from its edge, windows are to leave free
    /// (logical pixels); none: it lies over them.
    pub room: i32,
}

/// A picture: pixels as blue, green, red, alpha, each colour already
/// multiplied with the alpha.
pub struct Picture<'a> {
    pub w: u32,
    pub h: u32,
    pub pixels: &'a [[u8; 4]],
    /// How large it is shown (logical pixels).
    pub size: (i32, i32),
    /// What changed since the last picture of this size in the same place:
    /// x, y, width, height in its pixels.
    pub changed: (u32, u32, u32, u32),
}

/// What presses on a solid sprite. A hand is a finger on its touch screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Who {
    Pointer,
    Finger(i32),
}

/// What happened.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// The board can be drawn on now.
    Ready(Board),
    /// The compositor took it away (its display is gone).
    Closed(Board),
    /// The time for the next picture, as asked for with [`Overlay::beat`].
    Beat(Board),
    /// A finger or the pointer is on a solid sprite (logical pixels from its
    /// left top corner), presses there, lets go, and is there no more.
    At(Who, Sprite, f64, f64),
    Down(Who),
    Up(Who),
    Away(Who),
}

const COMPOSITOR: &str = "wl_compositor";
const SUBCOMPOSITOR: &str = "wl_subcompositor";
const SHM: &str = "wl_shm";
const SHELL: &str = "zwlr_layer_shell_v1";
const VIEWPORTER: &str = "wp_viewporter";
const SEAT: &str = "wl_seat";
const SHAPES: &str = "wp_cursor_shape_manager_v1";
const SOURCES: &str = "ext_output_image_capture_source_manager_v1";
const CAPTURE: &str = "ext_image_copy_capture_manager_v1";

/// What a seat has (`wl_seat.capabilities`).
const POINTER: u32 = 1;
const TOUCH: u32 = 4;
const BTN_LEFT: u32 = 0x110;
/// The usual arrow (`wp_cursor_shape_device_v1.shape`).
const ARROW: u32 = 1;

/// The layer above full-screen windows.
const OVERLAY: u32 = 3;
/// Blue, green, red, alpha in memory.
const ARGB8888: u32 = 0;
/// The compositor copies a picture right when it gets it; one more for the
/// time in between, and one in case it does not.
const BUFFERS: usize = 3;

struct Buffer {
    id: u32,
    at: u64,
    busy: bool,
    /// The rows that were drawn since it was used last: the first, and the one
    /// after the last.
    lacks: (u32, u32),
}

/// Memory shared with the compositor for the pictures of one place.
struct Memory {
    file: File,
    size: (u32, u32),
    buffers: Vec<Buffer>,
    next: usize,
}

struct Surface {
    memory: Option<Memory>,
    viewport: Option<u32>,
    /// `zwlr_layer_surface_v1` or `wl_subsurface`.
    role: u32,
    /// The board a sprite belongs to.
    parent: Option<u32>,
    ready: bool,
}

/// What a seat has to press with.
#[derive(Default)]
struct Seat {
    id: u32,
    shapes: Option<u32>,
    pointer: Option<u32>,
    /// What gives the pointer its picture.
    shape: Option<u32>,
    touch: Option<u32>,
    /// What they are on.
    on: BTreeMap<Who, u32>,
}

/// Tells where the pointer is, as long as it is on this display.
struct Seeker {
    display: String,
    source: u32,
    session: u32,
}

pub struct Overlay {
    conn: Conn,
    compositor: u32,
    subcompositor: u32,
    shm: u32,
    shell: u32,
    viewporter: u32,
    outputs: Outputs,
    surfaces: HashMap<u32, Surface>,
    /// `wl_callback` → board.
    beats: HashMap<u32, u32>,
    seat: Seat,
    /// The managers of picture sources and of pictures, and who looks for the
    /// pointer.
    capture: Option<(u32, u32)>,
    seekers: Vec<Seeker>,
    /// Where it was found (the display, and how many of its pixels down).
    found: Option<(String, i32)>,
}

impl Overlay {
    /// Over the apps of this session's compositor.
    pub fn connect() -> Result<Self> {
        Self::on(connect()?)
    }

    pub fn on(s: UnixStream) -> Result<Self> {
        let mut conn = Conn::new(s);
        let globals = conn.globals()?;
        let mut bind = |interface: &str, most: u32| {
            let (global, _, version) = globals
                .iter()
                .find(|g| g.1 == interface)
                .ok_or_else(|| Error::msg(format!("the compositor has no {interface}")))?;
            conn.bind(*global, interface, (*version).min(most))
        };
        let compositor = bind(COMPOSITOR, 4)?;
        let subcompositor = bind(SUBCOMPOSITOR, 1)?;
        let shm = bind(SHM, 1)?;
        let shell = bind(SHELL, 3)?;
        let viewporter = bind(VIEWPORTER, 1)?;
        // (Without these it is for the eyes only.)
        let seat = Seat {
            id: bind(SEAT, 4).unwrap_or(0),
            shapes: bind(SHAPES, 1).ok(),
            ..Seat::default()
        };
        let capture = match (bind(SOURCES, 1), bind(CAPTURE, 1)) {
            (Ok(sources), Ok(pictures)) => Some((sources, pictures)),
            _ => None,
        };
        let mut outputs = Outputs::default();
        for (global, interface, version) in &globals {
            outputs.global(&mut conn, (*global, interface, *version))?;
        }
        outputs.settle(&mut conn)?;
        let mut events = Vec::new();
        conn.roundtrip(|obj, op, args| events.push((obj, op, args.to_vec())))?;
        let mut o = Self {
            conn,
            compositor,
            subcompositor,
            shm,
            shell,
            viewporter,
            outputs,
            surfaces: HashMap::new(),
            beats: HashMap::new(),
            seat,
            capture,
            seekers: Vec::new(),
            found: None,
        };
        o.take_note(events)?;
        o.conn.set_timeout(Duration::from_secs(5));
        Ok(o)
    }

    pub fn as_fd(&self) -> BorrowedFd<'_> {
        self.conn.as_fd()
    }

    pub fn layout(&self) -> &Layout {
        self.outputs.layout()
    }

    /// Everything that happened since the last time. An error means that the
    /// connection is gone.
    pub fn events(&mut self) -> Result<Vec<Event>> {
        let news = self.conn.pending()?;
        self.take_note(news)
    }

    fn take_note(&mut self, news: Vec<Message>) -> Result<Vec<Event>> {
        let mut events = Vec::new();
        let mut displays = false;
        for (obj, op, args) in news {
            if obj == REGISTRY {
                displays = true;
                if op == 0 {
                    let (global, interface, version) = rd_global(&args);
                    self.outputs
                        .global(&mut self.conn, (global, &interface, version))?;
                } else {
                    self.outputs.gone(rd_u32(&args, 0).unwrap_or(0));
                }
            } else if obj == self.seat.id && obj != 0 {
                if op == 0 {
                    self.seat_has(rd_u32(&args, 0).unwrap_or(0), &mut events)?;
                }
            } else if Some(obj) == self.seat.pointer {
                self.pointer(op, &args, &mut events)?;
            } else if Some(obj) == self.seat.touch {
                self.touch(op, &args, &mut events);
            } else if let Some(s) = self.seekers.iter().find(|s| s.session == obj) {
                // position(x, y)
                if op == 2 {
                    let y = rd_u32(&args, 4).unwrap_or(0) as i32;
                    self.found = Some((s.display.clone(), y));
                }
            } else if let Some(board) = self.beats.remove(&obj) {
                if self.surfaces.contains_key(&board) {
                    events.push(Event::Beat(Board(board)));
                }
            } else if let Some((&id, s)) = self
                .surfaces
                .iter_mut()
                .find(|(_, s)| s.role == obj && s.parent.is_none())
            {
                if op == 0 {
                    // ack_configure(serial)
                    let serial = rd_u32(&args, 0).unwrap_or(0);
                    self.conn.send(obj, 6, &[Arg::U(serial)])?;
                    if !s.ready {
                        s.ready = true;
                        events.push(Event::Ready(Board(id)));
                    }
                } else if op == 1 {
                    events.push(Event::Closed(Board(id)));
                }
            } else if let Some(b) = self
                .surfaces
                .values_mut()
                .filter_map(|s| s.memory.as_mut())
                .flat_map(|m| &mut m.buffers)
                .find(|b| b.id == obj)
            {
                b.busy = false;
            } else {
                displays = true;
                self.outputs.event(obj, op, &args);
            }
        }
        if displays {
            self.outputs.settle(&mut self.conn)?;
        }
        Ok(events)
    }

    fn seat_has(&mut self, what: u32, events: &mut Vec<Event>) -> Result<()> {
        let seat = self.seat.id;
        match (what & POINTER != 0, self.seat.pointer) {
            (true, None) => {
                let id = self.conn.new_id();
                self.conn.send(seat, 0, &[Arg::U(id)])?;
                self.seat.pointer = Some(id);
                if let Some(shapes) = self.seat.shapes {
                    let shape = self.conn.new_id();
                    self.conn.send(shapes, 1, &[Arg::U(shape), Arg::U(id)])?;
                    self.seat.shape = Some(shape);
                }
            }
            (false, Some(id)) => {
                self.stop_seeking()?;
                if let Some(shape) = self.seat.shape.take() {
                    self.conn.send(shape, 0, &[])?;
                }
                self.conn.send(id, 1, &[])?;
                self.seat.pointer = None;
                self.leaves(|who| who == Who::Pointer, events);
            }
            _ => {}
        }
        match (what & TOUCH != 0, self.seat.touch) {
            (true, None) => {
                let id = self.conn.new_id();
                self.conn.send(seat, 2, &[Arg::U(id)])?;
                self.seat.touch = Some(id);
            }
            (false, Some(id)) => {
                self.conn.send(id, 0, &[])?;
                self.seat.touch = None;
                self.leaves(|who| who != Who::Pointer, events);
            }
            _ => {}
        }
        Ok(())
    }

    /// These are on nothing any more.
    fn leaves(&mut self, which: impl Fn(Who) -> bool, events: &mut Vec<Event>) {
        self.seat.on.retain(|&who, _| {
            let go = which(who);
            if go {
                events.extend([Event::Up(who), Event::Away(who)]);
            }
            !go
        });
    }

    fn comes(&mut self, who: Who, surface: u32, at: [f64; 2], events: &mut Vec<Event>) {
        self.seat.on.insert(who, surface);
        self.moves(who, at, events);
    }

    fn moves(&self, who: Who, [x, y]: [f64; 2], events: &mut Vec<Event>) {
        if let Some(&surface) = self.seat.on.get(&who) {
            events.push(Event::At(who, Sprite(surface), x, y));
        }
    }

    fn pointer(&mut self, op: u16, args: &[u8], events: &mut Vec<Event>) -> Result<()> {
        let word = |i: usize| rd_u32(args, 4 * i).unwrap_or(0);
        let who = Who::Pointer;
        match op {
            0 => {
                if let Some(shape) = self.seat.shape {
                    self.conn
                        .send(shape, 1, &[Arg::U(word(0)), Arg::U(ARROW)])?;
                }
                self.comes(who, word(1), [fixed(word(2)), fixed(word(3))], events);
            }
            1 => self.leaves(|w| w == who, events),
            2 => self.moves(who, [fixed(word(1)), fixed(word(2))], events),
            3 if word(2) == BTN_LEFT && self.seat.on.contains_key(&who) => {
                events.push(if word(3) == 1 {
                    Event::Down(who)
                } else {
                    Event::Up(who)
                });
            }
            _ => {}
        }
        Ok(())
    }

    fn touch(&mut self, op: u16, args: &[u8], events: &mut Vec<Event>) {
        let word = |i: usize| rd_u32(args, 4 * i).unwrap_or(0);
        let finger = |i: usize| Who::Finger(word(i) as i32);
        match op {
            0 => {
                let who = finger(3);
                self.comes(who, word(2), [fixed(word(4)), fixed(word(5))], events);
                events.push(Event::Down(who));
            }
            1 => self.leaves(|who| who == finger(2), events),
            2 => self.moves(finger(1), [fixed(word(2)), fixed(word(3))], events),
            4 => self.leaves(|who| who != Who::Pointer, events),
            _ => {}
        }
    }

    /// Find out where the pointer is, until [`Self::stop_seeking`]. What the
    /// compositor says first may be one picture old.
    pub fn seek_pointer(&mut self) -> Result<()> {
        self.stop_seeking()?;
        let (Some(pointer), Some((sources, pictures))) = (self.seat.pointer, self.capture) else {
            return Ok(());
        };
        let all = self.layout().outputs.clone();
        for o in all {
            let Some(output) = self.outputs.object(&o.name) else {
                continue;
            };
            let [source, session] = std::array::from_fn(|_| self.conn.new_id());
            self.conn
                .send(sources, 0, &[Arg::U(source), Arg::U(output)])?;
            let args = [Arg::U(session), Arg::U(source), Arg::U(pointer)];
            self.conn.send(pictures, 1, &args)?;
            self.seekers.push(Seeker {
                display: o.name,
                source,
                session,
            });
        }
        Ok(())
    }

    /// What was found out since the last time: the display, and how far down on
    /// it (a share).
    pub fn pointer_at(&mut self) -> Option<(String, f64)> {
        let (display, y) = self.found.take()?;
        let o = self.layout().choose(&display)?;
        let h = (f64::from(o.h) * o.scale()).max(1.0);
        Some((display, (f64::from(y) / h).clamp(0.0, 1.0)))
    }

    pub fn stop_seeking(&mut self) -> Result<()> {
        for s in std::mem::take(&mut self.seekers) {
            self.conn.send(s.session, 0, &[])?;
            self.conn.send(s.source, 0, &[])?;
        }
        self.found = None;
        Ok(())
    }

    fn surface(&mut self) -> Result<u32> {
        let id = self.conn.new_id();
        self.conn.send(self.compositor, 0, &[Arg::U(id)])?;
        Ok(id)
    }

    /// Nothing lands on this surface.
    fn let_through(&mut self, surface: u32) -> Result<()> {
        let region = self.conn.new_id();
        self.conn.send(self.compositor, 1, &[Arg::U(region)])?;
        self.conn.send(surface, 5, &[Arg::U(region)])?;
        self.conn.send(region, 0, &[])
    }

    /// A new board, above those that are there. It can be drawn on once
    /// [`Event::Ready`] has come.
    pub fn board(&mut self, spec: &Spec) -> Result<Board> {
        let name = self
            .layout()
            .choose(spec.display)
            .map_or_else(String::new, |o| o.name.clone());
        let output = self.outputs.object(&name).unwrap_or(0);
        let surface = self.surface()?;
        let role = self.conn.new_id();
        self.conn.send(
            self.shell,
            0,
            &[
                Arg::U(role),
                Arg::U(surface),
                Arg::U(output),
                Arg::U(OVERLAY),
                Arg::S(spec.name),
            ],
        )?;
        self.conn
            .send(role, 0, &[Arg::U(spec.size.0), Arg::U(spec.size.1)])?;
        self.conn.send(role, 1, &[Arg::U(spec.at)])?;
        // (-1: also over what others keep free.)
        let room = if spec.room > 0 { spec.room } else { -1 };
        self.conn.send(role, 2, &[Arg::I(room)])?;
        if !spec.solid {
            self.let_through(surface)?;
        }
        self.conn.send(surface, 6, &[])?;
        self.surfaces.insert(
            surface,
            Surface {
                memory: None,
                viewport: None,
                role,
                parent: None,
                ready: false,
            },
        );
        Ok(Board(surface))
    }

    /// A new picture on a board, above those that are there. `solid`: fingers
    /// and the pointer land on it.
    pub fn sprite(&mut self, on: Board, solid: bool) -> Result<Sprite> {
        let surface = self.surface()?;
        let role = self.conn.new_id();
        self.conn.send(
            self.subcompositor,
            1,
            &[Arg::U(role), Arg::U(surface), Arg::U(on.0)],
        )?;
        if !solid {
            self.let_through(surface)?;
        }
        self.surfaces.insert(
            surface,
            Surface {
                memory: None,
                viewport: None,
                role,
                parent: Some(on.0),
                ready: true,
            },
        );
        Ok(Sprite(surface))
    }

    /// Where a sprite's left top corner is on its board, which is where its
    /// board begins (logical pixels). Seen with the next [`Self::show`].
    pub fn place(&mut self, sprite: Sprite, x: i32, y: i32) -> Result<()> {
        let Some(s) = self.surfaces.get(&sprite.0) else {
            return Ok(());
        };
        self.conn.send(s.role, 1, &[Arg::I(x), Arg::I(y)])
    }

    fn allot(&mut self, size: (u32, u32)) -> Result<Memory> {
        let one = u64::from(size.0) * u64::from(size.1) * 4;
        let len = one * BUFFERS as u64;
        let file = memory(len).map_err(|e| Error::msg(format!("memory for a picture: {e}")))?;
        let len = i32::try_from(len).map_err(|_| Error::msg("a picture that is too large"))?;
        let pool = self.conn.new_id();
        self.conn
            .send_fd(self.shm, 0, &[Arg::U(pool), Arg::I(len)], file.as_fd())?;
        let mut buffers = Vec::with_capacity(BUFFERS);
        for i in 0..BUFFERS as u64 {
            let id = self.conn.new_id();
            self.conn.send(
                pool,
                0,
                &[
                    Arg::U(id),
                    Arg::I((i * one) as i32),
                    Arg::I(size.0 as i32),
                    Arg::I(size.1 as i32),
                    Arg::I(size.0 as i32 * 4),
                    Arg::U(ARGB8888),
                ],
            )?;
            buffers.push(Buffer {
                id,
                at: i * one,
                busy: false,
                lacks: (0, size.1),
            });
        }
        // The buffers keep what they need.
        self.conn.send(pool, 1, &[])?;
        Ok(Memory {
            file,
            size,
            buffers,
            next: 0,
        })
    }

    fn give_back(&mut self, memory: Memory) -> Result<()> {
        for b in memory.buffers {
            self.conn.send(b.id, 0, &[])?;
        }
        Ok(())
    }

    /// Put a picture there. Seen with the next [`Self::show`].
    pub fn draw(&mut self, on: impl Into<Place>, picture: &Picture) -> Result<()> {
        let surface = on.into().surface();
        let size = (picture.w, picture.h);
        debug_assert_eq!(picture.pixels.len(), (size.0 * size.1) as usize);
        let Some(s) = self.surfaces.get_mut(&surface) else {
            return Ok(());
        };
        let parent = s.parent;
        let mut changed = picture.changed;
        let old = s.memory.take();
        let (mut memory, left) = match old {
            Some(m) if m.size == size => (m, None),
            old => {
                changed = (0, 0, size.0, size.1);
                (self.allot(size)?, old)
            }
        };
        // The one that was used longest ago, unless it is still being read.
        let n = memory.buffers.len();
        let i = (0..n)
            .map(|i| (memory.next + i) % n)
            .find(|&i| !memory.buffers[i].busy)
            .unwrap_or(memory.next);
        memory.next = (i + 1) % n;
        let (top, bottom) = (changed.1, (changed.1 + changed.3).min(size.1));
        for b in &mut memory.buffers {
            b.lacks = match b.lacks {
                (from, to) if from < to => (from.min(top), to.max(bottom)),
                _ => (top, bottom),
            };
        }
        let b = &mut memory.buffers[i];
        b.busy = true;
        let row = size.0 as usize * 4;
        let (from, to) = std::mem::take(&mut b.lacks);
        let (from, to) = (from as usize * row, to as usize * row);
        memory
            .file
            .write_all_at(&picture.pixels.as_flattened()[from..to], b.at + from as u64)
            .map_err(|e| Error::msg(format!("memory for a picture: {e}")))?;
        let id = b.id;
        let viewport = match self.surfaces.get(&surface).and_then(|s| s.viewport) {
            Some(v) => v,
            None => {
                let v = self.conn.new_id();
                self.conn
                    .send(self.viewporter, 1, &[Arg::U(v), Arg::U(surface)])?;
                v
            }
        };
        self.conn.send(
            viewport,
            2,
            &[Arg::I(picture.size.0), Arg::I(picture.size.1)],
        )?;
        self.conn
            .send(surface, 1, &[Arg::U(id), Arg::I(0), Arg::I(0)])?;
        // damage_buffer
        self.conn.send(
            surface,
            9,
            &[
                Arg::I(changed.0 as i32),
                Arg::I(changed.1 as i32),
                Arg::I(changed.2 as i32),
                Arg::I(changed.3 as i32),
            ],
        )?;
        if parent.is_some() {
            self.conn.send(surface, 6, &[])?;
        }
        if let Some(s) = self.surfaces.get_mut(&surface) {
            s.viewport = Some(viewport);
            s.memory = Some(memory);
        }
        if let Some(left) = left {
            self.give_back(left)?;
        }
        Ok(())
    }

    /// Nothing there any more; the next picture brings it back.
    pub fn clear(&mut self, sprite: Sprite) -> Result<()> {
        if self.surfaces.contains_key(&sprite.0) {
            self.conn
                .send(sprite.0, 1, &[Arg::U(0), Arg::I(0), Arg::I(0)])?;
            self.conn.send(sprite.0, 6, &[])?;
        }
        Ok(())
    }

    /// Show what was drawn and moved since the last time, all at once.
    pub fn show(&mut self, board: Board) -> Result<()> {
        if self.surfaces.contains_key(&board.0) {
            self.conn.send(board.0, 6, &[])?;
        }
        Ok(())
    }

    /// Say when the next picture is due ([`Event::Beat`], after the next
    /// [`Self::show`]).
    pub fn beat(&mut self, board: Board) -> Result<()> {
        if self.surfaces.contains_key(&board.0) {
            let cb = self.conn.new_id();
            self.conn.send(board.0, 3, &[Arg::U(cb)])?;
            self.beats.insert(cb, board.0);
        }
        Ok(())
    }

    /// It lies under another sprite of its board. Seen with the next
    /// [`Self::show`].
    pub fn below(&mut self, sprite: Sprite, other: Sprite) -> Result<()> {
        match self.surfaces.get(&sprite.0) {
            Some(s) if self.surfaces.contains_key(&other.0) => {
                self.conn.send(s.role, 3, &[Arg::U(other.0)])
            }
            _ => Ok(()),
        }
    }

    /// It lies under all other sprites of its board. Seen like that, too.
    pub fn lowest(&mut self, sprite: Sprite) -> Result<()> {
        match self.surfaces.get(&sprite.0) {
            Some(Surface {
                role,
                parent: Some(board),
                ..
            }) => self.conn.send(*role, 2, &[Arg::U(*board)]),
            _ => Ok(()),
        }
    }

    pub fn remove_sprite(&mut self, sprite: Sprite) -> Result<()> {
        self.remove(sprite.0)
    }

    /// Take a board away with all that is on it.
    pub fn remove_board(&mut self, board: Board) -> Result<()> {
        let on_it: Vec<u32> = self
            .surfaces
            .iter()
            .filter(|(_, s)| s.parent == Some(board.0))
            .map(|(&id, _)| id)
            .collect();
        for id in on_it {
            self.remove(id)?;
        }
        self.remove(board.0)
    }

    fn remove(&mut self, surface: u32) -> Result<()> {
        let Some(s) = self.surfaces.remove(&surface) else {
            return Ok(());
        };
        self.seat.on.retain(|_, on| *on != surface);
        if let Some(v) = s.viewport {
            self.conn.send(v, 0, &[])?;
        }
        let destroy = if s.parent.is_some() { 0 } else { 7 };
        self.conn.send(s.role, destroy, &[])?;
        self.conn.send(surface, 0, &[])?;
        match s.memory {
            Some(m) => self.give_back(m),
            None => Ok(()),
        }
    }
}

/// A number with 8 bits behind the point.
fn fixed(v: u32) -> f64 {
    f64::from(v as i32) / 256.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wayland::DISPLAY;
    use crate::wayland::fake::{Fake, pair};

    /// A compositor with one 4K display.
    struct Tv {
        fake: Fake,
        output: u32,
        ids: HashMap<&'static str, u32>,
    }

    fn start() -> (Overlay, Tv) {
        let (client, mut fake) = pair();
        let t = std::thread::spawn(move || {
            assert_eq!(fake.read().0, DISPLAY); // get_registry
            let (_, _, sync) = fake.read();
            let all = [
                (1, COMPOSITOR, 6),
                (2, SUBCOMPOSITOR, 1),
                (3, SHM, 2),
                (4, SHELL, 5),
                (5, VIEWPORTER, 1),
                (8, SEAT, 9),
                (9, SHAPES, 2),
                (10, SOURCES, 1),
                (11, CAPTURE, 1),
                (6, "zxdg_output_manager_v1", 3),
                (7, "wl_output", 4),
            ];
            for (n, name, version) in all {
                fake.send(REGISTRY, 0, &[Arg::U(n), Arg::S(name), Arg::U(version)]);
            }
            fake.send(rd_u32(&sync, 0).unwrap(), 0, &[Arg::U(1)]);
            let mut ids = HashMap::new();
            for (n, name, _) in &all[..10] {
                ids.insert(*name, fake.bound(*n, name));
            }
            let output = fake.bound(7, "wl_output");
            let (_, op, args) = fake.read();
            assert_eq!(op, 1, "get_xdg_output");
            let xdg = rd_u32(&args, 0).unwrap();
            fake.send(xdg, 1, &[Arg::I(1920), Arg::I(1080)]);
            fake.send(xdg, 3, &[Arg::S("HDMI-A-1")]);
            let mode = [Arg::U(1), Arg::I(3840), Arg::I(2160), Arg::I(60000)];
            fake.send(output, 1, &mode);
            fake.sync();
            Tv { fake, output, ids }
        });
        let o = Overlay::on(client).unwrap();
        (o, t.join().unwrap())
    }

    impl Tv {
        fn asked(&mut self) -> Vec<(u32, u16, Vec<i32>)> {
            self.fake.asked()
        }

        fn id(&self, name: &str) -> u32 {
            self.ids[name]
        }
    }

    const SPEC: Spec = Spec {
        display: "",
        name: "hands",
        size: (1, 1),
        at: TOP | LEFT,
        solid: false,
        room: 0,
    };

    fn dot(pixels: &[[u8; 4]]) -> Picture<'_> {
        Picture {
            w: 2,
            h: 1,
            pixels,
            size: (1, 1),
            changed: (0, 0, 2, 1),
        }
    }

    #[test]
    fn a_board_is_asked_for_and_waits_for_the_compositor() {
        let (mut o, mut tv) = start();
        assert_eq!(o.layout().choose("").unwrap().scale(), 2.0);
        let b = o.board(&SPEC).unwrap();
        let asked = tv.asked();
        let (_, _, layer) = asked
            .iter()
            .find(|a| (a.0, a.1) == (tv.id(SHELL), 0))
            .expect("a layer surface");
        let role = layer[0] as u32;
        assert_eq!(layer[1], b.0 as i32);
        assert_eq!(layer[2], tv.output as i32, "on the display it is for");
        assert_eq!(layer[3], 3, "above full-screen windows");
        assert!(asked.contains(&(role, 0, vec![1, 1])));
        assert!(asked.contains(&(role, 1, vec![5])), "left top corner");
        assert!(asked.contains(&(role, 2, vec![-1])), "takes no room");
        assert!(asked.iter().any(|a| (a.0, a.1) == (b.0, 5)), "no clicks");
        assert_eq!(asked.last().unwrap(), &(b.0, 6, vec![]));
        assert!(o.events().unwrap().is_empty());

        tv.fake.send(role, 0, &[Arg::U(77), Arg::U(1), Arg::U(1)]);
        assert_eq!(o.events().unwrap(), [Event::Ready(b)]);
        assert_eq!(tv.asked(), [(role, 6, vec![77])], "acknowledged");
        // It may be told again; that is no news.
        tv.fake.send(role, 0, &[Arg::U(78), Arg::U(1), Arg::U(1)]);
        assert!(o.events().unwrap().is_empty());
        assert_eq!(tv.asked(), [(role, 6, vec![78])]);
        tv.fake.send(role, 1, &[]);
        assert_eq!(o.events().unwrap(), [Event::Closed(b)]);

        let solid = o
            .board(&Spec {
                solid: true,
                ..SPEC
            })
            .unwrap();
        assert!(!tv.asked().iter().any(|a| (a.0, a.1) == (solid.0, 5)));
        let (at, room) = (BOTTOM, 300);
        o.board(&Spec { at, room, ..SPEC }).unwrap();
        assert!(tv.asked().iter().any(|a| (a.1, &a.2[..]) == (2, &[300])));
    }

    #[test]
    fn pictures_are_drawn_moved_and_taken_away() {
        let (mut o, mut tv) = start();
        let b = o.board(&SPEC).unwrap();
        let s = o.sprite(b, false).unwrap();
        tv.asked();
        o.draw(s, &dot(&[[1, 2, 3, 4], [5, 6, 7, 8]])).unwrap();
        o.place(s, -40, 1000).unwrap();
        o.beat(b).unwrap();
        o.show(b).unwrap();
        let asked = tv.asked();
        let file = File::from(tv.fake.fds.pop_front().expect("the memory"));
        let first = asked
            .iter()
            .filter(|a| a.1 == 0 && a.2.len() == 6)
            .map(|a| a.2.clone())
            .collect::<Vec<_>>();
        assert_eq!(first.len(), BUFFERS);
        assert_eq!(first[0][1..], [0, 2, 1, 8, 0]);
        let mut there = [0u8; 8];
        file.read_exact_at(&mut there, 0).unwrap();
        assert_eq!(there, [1, 2, 3, 4, 5, 6, 7, 8]);
        assert!(asked.contains(&(s.0, 1, vec![first[0][0], 0, 0])));
        assert!(asked.contains(&(s.0, 9, vec![0, 0, 2, 1])));
        assert!(asked.iter().any(|a| a.1 == 1 && a.2 == [-40, 1000]));
        assert!(
            asked.iter().any(|a| a.1 == 2 && a.2 == [1, 1]),
            "two pixels of a 4K TV are one"
        );
        let (_, _, beat) = asked.iter().find(|a| (a.0, a.1) == (b.0, 3)).unwrap();
        // All of it is seen with the board's commit, which is the last.
        assert_eq!(asked.last().unwrap(), &(b.0, 6, vec![]));
        assert!(asked.contains(&(s.0, 6, vec![])));

        tv.fake.send(beat[0] as u32, 0, &[Arg::U(5)]);
        tv.fake.send(DISPLAY, 1, &[Arg::U(beat[0] as u32)]);
        assert_eq!(o.events().unwrap(), [Event::Beat(b)]);
        // The next picture goes elsewhere while this one may still be read,
        // and then the numbers and the memory are used again.
        for (i, want) in [(1, 1), (2, 2), (0, 0)] {
            o.draw(s, &dot(&[[9; 4]; 2])).unwrap();
            let asked = tv.asked();
            assert!(tv.fake.fds.is_empty(), "no new memory");
            assert!(
                asked.contains(&(s.0, 1, vec![first[want][0], 0, 0])),
                "{i}: {asked:?}"
            );
            if i == 1 {
                tv.fake.send(first[0][0] as u32, 0, &[]);
                o.events().unwrap();
            }
        }
        o.beat(b).unwrap();
        assert_eq!(tv.asked()[0].2, *beat, "the same number");

        o.clear(s).unwrap();
        assert_eq!(tv.asked()[0], (s.0, 1, vec![0, 0, 0]));
        // A larger picture needs new memory and gives the old back.
        let big = Picture {
            w: 2,
            h: 2,
            pixels: &[[0; 4]; 4],
            size: (1, 1),
            changed: (0, 0, 1, 1),
        };
        o.draw(s, &big).unwrap();
        let asked = tv.asked();
        assert_eq!(tv.fake.fds.len(), 1);
        assert!(asked.contains(&(s.0, 9, vec![0, 0, 2, 2])), "all is new");
        for f in &first {
            assert!(asked.contains(&(f[0] as u32, 0, vec![])));
        }
        o.remove_board(b).unwrap();
        let asked = tv.asked();
        let gone = |id: u32| asked.iter().position(|a| (a.0, a.1) == (id, 0));
        assert!(gone(s.0).unwrap() < gone(b.0).unwrap());
        // Things that are gone are no error.
        o.place(s, 1, 1).unwrap();
        o.draw(s, &dot(&[[0; 4]; 2])).unwrap();
        o.show(b).unwrap();
        o.clear(s).unwrap();
        o.beat(b).unwrap();
        assert!(tv.asked().is_empty());
    }

    #[test]
    fn the_compositor_gets_all_that_changed() {
        let (mut o, mut tv) = start();
        let b = o.board(&SPEC).unwrap();
        let s = o.sprite(b, false).unwrap();
        tv.asked();
        let (w, h) = (3, 8);
        let mut pixels = vec![[9; 4]; (w * h) as usize];
        // The rows that change: the first, and how many.
        let steps = [
            (0, 8),
            (2, 1),
            (5, 2),
            (1, 1),
            (7, 1),
            (3, 0),
            (0, 2),
            (4, 3),
        ];
        let mut used: Vec<u32> = Vec::new();
        for (n, (from, rows)) in steps.into_iter().enumerate() {
            let changed = (from * w) as usize..((from + rows) * w) as usize;
            pixels[changed].fill([n as u8; 4]);
            let picture = Picture {
                w,
                h,
                pixels: &pixels,
                size: (3, 8),
                changed: (0, from, w, rows),
            };
            o.draw(s, &picture).unwrap();
            let asked = tv.asked();
            let attach = asked.iter().find(|a| (a.0, a.1) == (s.0, 1)).unwrap();
            let id = attach.2[0] as u32;
            let memory = o.surfaces[&s.0].memory.as_ref().unwrap();
            let at = memory.buffers.iter().find(|b| b.id == id).unwrap().at;
            let mut there = vec![0; (w * h * 4) as usize];
            memory.file.read_exact_at(&mut there, at).unwrap();
            assert_eq!(there, pixels.as_flattened(), "picture {n}");
            used.push(id);
            // Sometimes it takes longer to let go of one.
            if n % 3 != 1 {
                for id in used.drain(..used.len() - 1) {
                    tv.fake.send(id, 0, &[]);
                }
                o.events().unwrap();
            }
        }
    }

    #[test]
    fn what_is_solid_can_be_pressed() {
        let (mut o, mut tv) = start();
        let b = o.board(&SPEC).unwrap();
        let clear = o.sprite(b, false).unwrap();
        let keys = o.sprite(b, true).unwrap();
        o.lowest(keys).unwrap();
        let asked = tv.asked();
        assert!(asked.iter().any(|a| (a.0, a.1) == (clear.0, 5)));
        assert!(!asked.iter().any(|a| (a.0, a.1) == (keys.0, 5)));
        let (_, _, lowest) = asked.last().unwrap();
        assert_eq!(*lowest, [b.0 as i32], "right above its board");

        // The first remote brings the touch screen.
        let seat = tv.id(SEAT);
        tv.fake.send(seat, 0, &[Arg::U(POINTER | 2)]);
        o.events().unwrap();
        let asked = tv.asked();
        let pointer = asked[0].2[0] as u32;
        assert_eq!((asked[0].0, asked[0].1), (seat, 0));
        assert_eq!((asked[1].0, asked[1].1), (tv.id(SHAPES), 1));
        let shape = asked[1].2[0] as u32;
        tv.fake.send(seat, 0, &[Arg::U(POINTER | TOUCH)]);
        o.events().unwrap();
        let asked = tv.asked();
        assert_eq!(asked.len(), 1, "the pointer is there already");
        assert_eq!((asked[0].0, asked[0].1), (seat, 2));
        let touch = asked[0].2[0] as u32;

        let f = |v: f64| Arg::U((v * 256.0) as i32 as u32);
        let (w, l) = (Who::Pointer, Who::Finger(3));
        tv.fake
            .send(pointer, 0, &[Arg::U(7), Arg::U(keys.0), f(10.5), f(2.0)]);
        tv.fake.send(pointer, 2, &[Arg::U(1), f(11.0), f(-1.0)]);
        let button = |code, down| [8, 1, code, down].map(Arg::U);
        for (code, down) in [(BTN_LEFT, 1), (BTN_LEFT + 1, 1), (BTN_LEFT, 0)] {
            tv.fake.send(pointer, 3, &button(code, down));
        }
        let there = [
            Event::At(w, keys, 10.5, 2.0),
            Event::At(w, keys, 11.0, -1.0),
        ];
        let all = [&there[..], &[Event::Down(w), Event::Up(w)]].concat();
        assert_eq!(o.events().unwrap(), all);
        assert_eq!(tv.asked(), [(shape, 1, vec![7, ARROW as i32])]);
        tv.fake.send(pointer, 1, &[Arg::U(9), Arg::U(keys.0)]);
        tv.fake.send(pointer, 3, &button(BTN_LEFT, 1));
        assert_eq!(o.events().unwrap(), [Event::Up(w), Event::Away(w)]);

        let down = |id| {
            [
                Arg::U(1),
                Arg::U(1),
                Arg::U(keys.0),
                Arg::U(id),
                f(4.0),
                f(5.0),
            ]
        };
        tv.fake.send(touch, 0, &down(3));
        tv.fake.send(touch, 0, &down(0));
        tv.fake
            .send(touch, 2, &[Arg::U(2), Arg::U(3), f(6.0), f(5.0)]);
        tv.fake.send(touch, 1, &[Arg::U(3), Arg::U(3), Arg::U(3)]);
        let first = Who::Finger(0);
        let all = [
            Event::At(l, keys, 4.0, 5.0),
            Event::Down(l),
            Event::At(first, keys, 4.0, 5.0),
            Event::Down(first),
            Event::At(l, keys, 6.0, 5.0),
            Event::Up(l),
            Event::Away(l),
        ];
        assert_eq!(o.events().unwrap(), all);
        // The compositor takes the other one back; then the screen goes.
        tv.fake.send(touch, 4, &[]);
        assert_eq!(o.events().unwrap(), [Event::Up(first), Event::Away(first)]);
        tv.fake.send(touch, 0, &down(1));
        o.events().unwrap();
        tv.fake.send(seat, 0, &[Arg::U(0)]);
        let second = Who::Finger(1);
        assert_eq!(
            o.events().unwrap(),
            [Event::Up(second), Event::Away(second)]
        );
        let asked = tv.asked();
        for gone in [(shape, 0, vec![]), (pointer, 1, vec![]), (touch, 0, vec![])] {
            assert!(asked.contains(&gone));
        }
    }

    #[test]
    fn the_pointer_can_be_found() {
        let (mut o, mut tv) = start();
        o.seek_pointer().unwrap();
        assert!(tv.asked().is_empty(), "there is none");
        tv.fake.send(tv.id(SEAT), 0, &[Arg::U(POINTER)]);
        o.events().unwrap();
        tv.asked();
        for _ in 0..2 {
            o.seek_pointer().unwrap();
            assert_eq!(o.pointer_at(), None);
            let asked = tv.asked();
            assert_eq!(asked[0].0, tv.id(SOURCES));
            assert_eq!(asked[0].2[1], tv.output as i32);
            assert_eq!((asked[1].0, asked[1].1), (tv.id(CAPTURE), 1));
            let session = asked[1].2[0] as u32;
            tv.fake.send(session, 0, &[]);
            for (y, share) in [(540, 0.25), (1080, 0.5)] {
                tv.fake.send(session, 2, &[Arg::I(5), Arg::I(y)]);
                o.events().unwrap();
                assert_eq!(o.pointer_at(), Some(("HDMI-A-1".to_string(), share)));
                assert_eq!(o.pointer_at(), None, "nothing new");
            }
            o.stop_seeking().unwrap();
            assert!(tv.asked().contains(&(session, 0, vec![])));
        }
    }

    #[test]
    fn a_compositor_without_layers_is_reported() {
        let (client, mut fake) = pair();
        let t = std::thread::spawn(move || {
            fake.read();
            let (_, _, sync) = fake.read();
            fake.send(REGISTRY, 0, &[Arg::U(1), Arg::S(COMPOSITOR), Arg::U(6)]);
            fake.send(rd_u32(&sync, 0).unwrap(), 0, &[Arg::U(1)]);
            fake
        });
        let e = Overlay::on(client).err().expect("no overlay");
        assert!(e.to_string().contains(SUBCOMPOSITOR), "{e}");
        t.join().unwrap();
    }
}
