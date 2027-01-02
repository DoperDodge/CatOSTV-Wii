//! What lies over every app and over Home (`catostv-overlay`): the Wii
//! Remotes' hands, and under them the keyboard of the apps ([`keyboard`]) and
//! the performance display ([`sheet`]).
//!
//! `catostv-inputd` tells where each hand is ([`catostv_core::hands`]). How
//! it moves, turns, presses and fades is decided here, and it is drawn with
//! the same pictures everywhere ([`crate::hand`]), in the same size. Each
//! hand is a small picture the compositor moves about; it is drawn again
//! only when it looks different.

mod keyboard;
mod sheet;

use crate::canvas::{Canvas, DESIGN_H, ease_out};
use crate::hand::{self, Look, Pose, SIZE};
use crate::raster::{Area, Painting, Raster};
use catostv_core::Result;
use catostv_core::hands::{self, FORGOTTEN, News};
use catostv_core::outputs::Output;
use catostv_core::overlay::{BOTTOM, Board, Event, LEFT, Overlay, Picture, Spec, Sprite, TOP};
use catostv_core::typing::Typing;
use catostv_core::wiimote::seat::Id;
use eframe::egui::epaint::ClippedPrimitive;
use eframe::egui::{self, Pos2, Rect, pos2, vec2};
use keyboard::Panel;
use sheet::Corner;
use std::collections::BTreeMap;
use std::f32::consts::{PI, TAU};
use std::os::fd::BorrowedFd;

/// Seconds the hand takes to come, to go, to press and to turn after the
/// remote.
const COMES: f64 = 0.10;
const GOES: f64 = 0.20;
const PRESSES: f64 = 0.07;
const TURNS: f64 = 0.045;
/// Nothing to press for this long opens the hand.
const OPENS: f64 = 0.35;
/// The ring that runs from where it pressed: how long, and how large in the
/// end (radius, design units).
const RIPPLE: f64 = 0.32;
const RING: f32 = 30.0;
const RING_WIDTH: f32 = 3.0;
/// What the hand is on, where the app doesn't show it: a frame this far
/// outside of it, this wide, with corners this round (design units). None
/// around what is nearly a page (shares of the screen).
const FRAME_GAP: f32 = 4.0;
const FRAME_WIDTH: f32 = 3.0;
const FRAME_ROUND: f32 = 12.0;
const FRAME_MOST: f64 = 0.4;
/// The hand can be turned any way: its picture reaches this far from the
/// fingertip (shares of its height), with its shadow.
const REACH: f32 = 1.12;
/// A compositor that owes a frame for this long shows nothing (the TV is
/// off): go on without.
const OVERDUE: f64 = 0.25;
/// Seconds to look for the pointer after a click: what is said of it lags
/// behind by a picture.
const SEEKS: f64 = 0.05;

/// A hand, from when it comes until it has faded.
struct Hand {
    told: hands::Hand,
    /// Not told to go yet.
    here: bool,
    heard: f64,
    last: f64,
    turn: f32,
    /// 0..=1.
    shown: f32,
    press: f32,
    /// Since when, and where.
    ripple: Option<(f64, String, f64, f64)>,
    /// Over nothing to press since.
    nothing_since: Option<f64>,
}

impl Hand {
    fn new(told: hands::Hand, now: f64) -> Self {
        Self {
            turn: f32::from(told.roll).to_radians(),
            told,
            here: true,
            heard: now,
            last: now,
            shown: 0.0,
            press: 0.0,
            ripple: None,
            nothing_since: None,
        }
    }

    fn tell(&mut self, told: hands::Hand, now: f64) {
        if told.pressed && !self.told.pressed {
            self.ripple = Some((now, told.display.clone(), told.x, told.y));
        }
        if !self.here && self.shown == 0.0 {
            self.turn = f32::from(told.roll).to_radians();
        }
        self.told = told;
        self.here = true;
        self.heard = now;
    }

    /// One step in time. `target`: there is something to press under it.
    /// Returns whether it still changes.
    fn step(&mut self, target: bool, now: f64) -> bool {
        // The first step after a while is not a long one.
        let dt = (now - self.last).clamp(0.0, 0.05);
        self.last = now;
        if now - self.heard > FORGOTTEN.as_secs_f64() {
            self.here = false;
        }
        let towards = |v: &mut f32, to: bool, secs: f64| {
            let to = f32::from(u8::from(to));
            let most = (dt / secs) as f32;
            *v += (to - *v).clamp(-most, most);
            *v != to
        };
        let mut moving = towards(
            &mut self.shown,
            self.here,
            if self.here { COMES } else { GOES },
        );
        moving |= towards(&mut self.press, self.here && self.told.pressed, PRESSES);
        // The short way round.
        let to = f32::from(self.told.roll).to_radians();
        let left = (to - self.turn + PI).rem_euclid(TAU) - PI;
        if left.abs() > 0.004 {
            let k = 1.0 - (-dt / TURNS).exp() as f32;
            self.turn = (self.turn + left * k + PI).rem_euclid(TAU) - PI;
            moving = true;
        }
        if target || !self.here {
            self.nothing_since = None;
        } else {
            self.nothing_since.get_or_insert(now);
        }
        self.ripple.take_if(|r| now - r.0 > RIPPLE);
        moving || self.ripple.is_some()
    }

    fn gone(&self) -> bool {
        !self.here && self.shown == 0.0 && self.ripple.is_none()
    }

    /// When it changes next by itself.
    fn next(&self, now: f64) -> Option<f64> {
        let opens = self.nothing_since.map(|t| t + OPENS).filter(|t| *t > now);
        let goes = self.here.then_some(self.heard + FORGOTTEN.as_secs_f64());
        [opens, goes].into_iter().flatten().reduce(f64::min)
    }

    fn pose(&self, now: f64) -> Pose {
        if self.told.holds {
            Pose::Closed
        } else if self.press == 0.0 && self.nothing_since.is_some_and(|t| now - t >= OPENS) {
            Pose::Open
        } else {
            Pose::Point
        }
    }

    fn look(&self, now: f64) -> Look {
        Look {
            pose: self.pose(now),
            player: self.told.id,
            turn: self.turn,
            size: SIZE * (1.0 - 0.09 * self.press) * (0.9 + 0.1 * self.shown),
            lift: 1.0 - self.press,
        }
    }
}

/// Draws with the shell's own means into a picture.
#[derive(Default)]
pub struct Painter {
    ctx: egui::Context,
    raster: Raster,
}

impl Painter {
    /// `unit`: pixels for each design unit. Returns where something was
    /// painted.
    pub fn paint(
        &mut self,
        on: &mut Painting,
        area: Area,
        unit: f32,
        now: f64,
        draw: impl FnMut(&Canvas<()>),
    ) -> Area {
        let shapes = self.shapes(on, unit, now, draw);
        self.raster.paint(on, area, &shapes, 1.0)
    }

    /// Paint these areas anew; the rest stays as it is.
    fn repaint(
        &mut self,
        on: &mut Painting,
        areas: &[Area],
        unit: f32,
        now: f64,
        draw: impl FnMut(&Canvas<()>),
    ) {
        let shapes = self.shapes(on, unit, now, draw);
        for area in areas {
            on.clear(*area);
            self.raster.paint(on, *area, &shapes, 1.0);
        }
    }

    fn shapes(
        &mut self,
        on: &Painting,
        unit: f32,
        now: f64,
        mut draw: impl FnMut(&Canvas<()>),
    ) -> Vec<ClippedPrimitive> {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                vec2(on.w as f32, on.h as f32),
            )),
            time: Some(now),
            ..Default::default()
        };
        let mut out = self.ctx.run_ui(input, |ui| {
            let mut c: Canvas<()> = Canvas::new(ui, 0);
            (c.s, c.origin) = (unit, Pos2::ZERO);
            draw(&c);
        });
        self.raster.take(std::mem::take(&mut out.textures_delta));
        self.ctx.tessellate(out.shapes, 1.0)
    }
}

/// A picture on the screen and what is in it.
struct Shown {
    sprite: Sprite,
    painting: Painting,
    used: Area,
    /// What was drawn, as far as it can be told apart.
    looks: Option<[i32; 6]>,
    at: Option<(i32, i32)>,
    /// In logical pixels.
    size: (i32, i32),
}

impl Shown {
    fn new(overlay: &mut Overlay, board: Board, size: (f32, f32), scale: f64) -> Result<Self> {
        let size = (Self::whole(size.0), Self::whole(size.1));
        let px = |side: i32| (f64::from(side) * scale).round() as u32;
        Ok(Self {
            sprite: overlay.sprite(board, false)?,
            painting: Painting::new(px(size.0), px(size.1)),
            used: Area::NOTHING,
            looks: None,
            at: None,
            size,
        })
    }

    /// A whole number of pixels for every usual scale.
    fn whole(side: f32) -> i32 {
        (side / 4.0).ceil() as i32 * 4
    }

    /// Draw it if it looks different. `draw` gets the middle of the picture.
    fn draw(
        &mut self,
        overlay: &mut Overlay,
        painter: &mut Painter,
        looks: [i32; 6],
        unit: f32,
        now: f64,
        mut draw: impl FnMut(&Canvas<()>, Pos2),
    ) -> Result<bool> {
        if self.looks == Some(looks) {
            return Ok(false);
        }
        self.looks = Some(looks);
        let before = std::mem::replace(&mut self.used, Area::NOTHING);
        self.painting.clear(before);
        let middle = pos2(self.painting.w as f32, self.painting.h as f32) * 0.5;
        let all = self.painting.all();
        self.used = painter.paint(&mut self.painting, all, unit, now, |c| draw(c, middle));
        let changed = match before.with(self.used) {
            a if a.is_empty() => all,
            a => a,
        };
        overlay.draw(
            self.sprite,
            &Picture {
                w: self.painting.w,
                h: self.painting.h,
                pixels: &self.painting.pixels,
                size: self.size,
                changed: changed.corner_and_size(),
            },
        )?;
        Ok(true)
    }

    /// Its middle goes there (logical pixels).
    fn place(&mut self, overlay: &mut Overlay, x: f64, y: f64) -> Result<bool> {
        let corner = |middle: f64, side: i32| (middle - f64::from(side) / 2.0).round() as i32;
        let at = (corner(x, self.size.0), corner(y, self.size.1));
        if self.at == Some(at) {
            return Ok(false);
        }
        self.at = Some(at);
        overlay.place(self.sprite, at.0, at.1)?;
        Ok(true)
    }
}

/// The surface the hands of one display are on.
struct Table {
    board: Board,
    output: Output,
    ready: bool,
    /// A frame was asked for then.
    beat: Option<f64>,
    hands: BTreeMap<Id, Shown>,
    rings: BTreeMap<Id, Shown>,
    frames: BTreeMap<Id, Shown>,
}

/// All of it, on the compositor.
pub struct Stage {
    overlay: Overlay,
    painter: Painter,
    hands: BTreeMap<Id, Hand>,
    panel: Panel,
    corner: Corner,
    tables: Vec<Table>,
    /// There is something to press under the hand that opens.
    on: bool,
    /// Something is to be shown that is not on the screen yet.
    due: bool,
    /// What keeps a terminal from under the keyboard, and where.
    room: Option<(Board, (Output, bool, i32))>,
    /// When something about the hands changes by itself.
    next: Option<f64>,
    /// It looks for the pointer until then.
    seeks: Option<f64>,
}

impl Stage {
    /// Without `typing` there is no keyboard.
    pub fn new(overlay: Overlay, typing: Option<Typing>) -> Self {
        Self {
            overlay,
            painter: Painter::default(),
            hands: BTreeMap::new(),
            panel: Panel::new(typing),
            corner: Corner::default(),
            tables: Vec::new(),
            on: true,
            due: false,
            room: None,
            next: None,
            seeks: None,
        }
    }

    /// What to wait for: the compositor says something about our pictures
    /// ([`Self::follow`]), or about text boxes and keys ([`Self::hear`]).
    pub fn fds(&self) -> [Option<BorrowedFd<'_>>; 2] {
        [Some(self.overlay.as_fd()), self.panel.as_fd()]
    }

    /// News from `catostv-inputd` and from the shell.
    pub fn tell(&mut self, news: News, now: f64) -> Result<()> {
        if self.panel.told(&news, now) {
            self.overlay.seek_pointer()?;
            self.seeks = Some(now + SEEKS);
        }
        match news {
            News::Hand(told) => {
                let before = self.hands.get(&told.id).is_some_and(|h| h.told.pressed);
                self.panel.hand(&told, before, self.overlay.layout(), now);
                match self.hands.get_mut(&told.id) {
                    Some(hand) => hand.tell(told, now),
                    None => _ = self.hands.insert(told.id, Hand::new(told, now)),
                }
            }
            News::Gone(id) => {
                self.panel.hand_gone(id, now);
                if let Some(hand) = self.hands.get_mut(&id) {
                    hand.here = false;
                }
            }
            News::On(something) => self.on = something,
            News::Sheet(sheet) => self.corner.tell(sheet, now),
            News::Click | News::Text(_) | News::Keyboard(_) => {}
        }
        self.due = true;
        Ok(())
    }

    /// News of the programs' text boxes and of other keyboards.
    pub fn hear(&mut self, now: f64) -> Result<()> {
        self.due = true;
        self.panel.hear(now)
    }

    /// News from the compositor.
    pub fn follow(&mut self, now: f64) -> Result<()> {
        for event in self.overlay.events()? {
            match event {
                Event::Ready(board) => {
                    // The surface itself is one pixel nobody sees.
                    let nothing = Picture {
                        w: 1,
                        h: 1,
                        pixels: &[[0; 4]],
                        size: (1, 1),
                        changed: (0, 0, 1, 1),
                    };
                    if let Some(t) = self.tables.iter_mut().find(|t| t.board == board) {
                        t.ready = true;
                        self.overlay.draw(board, &nothing)?;
                        self.due = true;
                    } else if self.room.as_ref().is_some_and(|r| r.0 == board) {
                        self.overlay.draw(board, &nothing)?;
                        self.overlay.show(board)?;
                    }
                }
                Event::Beat(board) => {
                    if let Some(t) = self.tables.iter_mut().find(|t| t.board == board) {
                        t.beat = None;
                    }
                }
                Event::Closed(board) => {
                    self.overlay.remove_board(board)?;
                    self.tables.retain(|t| t.board != board);
                    self.room.take_if(|r| r.0 == board);
                    self.panel.lost(board);
                    self.corner.lost(board);
                    self.due = true;
                }
                // (Only the keyboard takes them.)
                Event::At(who, _, x, y) => self.panel.at(who, x, y),
                Event::Down(who) => self.panel.down(who, now),
                Event::Up(who) => self.panel.up(who),
                Event::Away(who) => self.panel.away(who),
            }
            if let Event::At(..) | Event::Down(_) | Event::Up(_) | Event::Away(_) = event {
                self.due = true;
            }
        }
        if let Some((display, y)) = self.overlay.pointer_at() {
            self.panel.clicked_at(&display, y);
        }
        Ok(())
    }

    /// How long nothing has to be done without news (seconds).
    pub fn rest(&self, now: f64) -> Option<f64> {
        let hands = if self.due {
            // Waiting for a frame, or for the compositor to be ready.
            let asked = self.tables.iter().filter_map(|t| t.beat);
            asked.map(|t| t + OVERDUE).reduce(f64::min)
        } else {
            self.next
        };
        let next = [hands, self.panel.next(), self.corner.next(), self.seeks];
        let next = next.into_iter().flatten().reduce(f64::min);
        next.map(|t| (t - now).max(0.0))
    }

    /// Show what there is to show, unless the last picture is still on its
    /// way.
    pub fn update(&mut self, now: f64) -> Result<()> {
        if self.panel.next().is_some_and(|t| now >= t) || self.next.is_some_and(|t| now >= t) {
            self.due = true;
        }
        self.due |= self.corner.forget(now);
        if self.seeks.take_if(|t| now >= *t).is_some() {
            self.overlay.stop_seeking()?;
        }
        self.panel.work(self.overlay.layout(), now)?;
        self.make_room()?;
        let waits = |t: &Table| t.beat.is_some_and(|b| now - b < OVERDUE);
        if !self.due || self.tables.iter().any(waits) {
            return Ok(());
        }
        self.due = false;
        let mut moving = false;
        for (id, hand) in &mut self.hands {
            let target = !hand.told.opens || self.on;
            let here = hand.here;
            moving |= hand.step(target, now);
            if here && !hand.here {
                self.panel.hand_gone(*id, now);
            }
        }
        moving |= self.panel.step(now);
        let went: Vec<Id> = self
            .hands
            .iter()
            .filter(|(_, h)| h.gone())
            .map(|(&id, _)| id)
            .collect();
        for id in went {
            self.hands.remove(&id);
        }
        self.set_tables()?;
        for i in 0..self.tables.len() {
            if self.tables[i].ready {
                self.show(i, moving, now)?;
            }
        }
        self.next = self
            .hands
            .values()
            .filter_map(|h| h.next(now))
            .reduce(f64::min);
        self.due |= moving;
        Ok(())
    }

    /// A terminal ends where its keyboard begins.
    fn make_room(&mut self) -> Result<()> {
        let wanted = self.panel.room(self.overlay.layout());
        if self.room.as_ref().map(|r| &r.1) == wanted.as_ref() {
            return Ok(());
        }
        let before = self.room.take();
        if let Some((o, top, room)) = wanted {
            let board = self.overlay.board(&Spec {
                display: &o.name,
                name: "catostv-room",
                size: (1, 1),
                at: if top { TOP } else { BOTTOM },
                solid: false,
                room,
            })?;
            self.room = Some((board, (o, top, room)));
        }
        // (After the new one, so that the window doesn't grow in between.)
        before.map_or(Ok(()), |r| self.overlay.remove_board(r.0))
    }

    /// The display a hand is on.
    fn output(&self, display: &str) -> Option<Output> {
        self.overlay.layout().choose(display).cloned()
    }

    /// A surface on every display that something is on, and on no other.
    fn set_tables(&mut self) -> Result<()> {
        let mut wanted: Vec<Output> = Vec::new();
        let hands = self.hands.values().map(|h| h.told.display.as_str());
        for display in hands
            .chain(self.panel.display())
            .chain(self.corner.display())
        {
            if let Some(o) = self.output(display)
                && !wanted.contains(&o)
            {
                wanted.push(o);
            }
        }
        let (stay, go) = std::mem::take(&mut self.tables)
            .into_iter()
            .partition(|t| wanted.contains(&t.output));
        self.tables = stay;
        for t in go {
            self.overlay.remove_board(t.board)?;
            self.panel.lost(t.board);
            self.corner.lost(t.board);
        }
        for output in wanted {
            if self.tables.iter().any(|t| t.output == output) {
                continue;
            }
            let board = self.overlay.board(&Spec {
                display: &output.name,
                name: "catostv-hands",
                size: (1, 1),
                at: TOP | LEFT,
                solid: false,
                room: 0,
            })?;
            self.tables.push(Table {
                board,
                output,
                ready: false,
                beat: None,
                hands: BTreeMap::new(),
                rings: BTreeMap::new(),
                frames: BTreeMap::new(),
            });
        }
        Ok(())
    }

    /// Everything on one display.
    fn show(&mut self, table: usize, moving: bool, now: f64) -> Result<()> {
        let (overlay, painter) = (&mut self.overlay, &mut self.painter);
        let t = &mut self.tables[table];
        let o = &t.output;
        let scale = o.scale();
        // Logical pixels for each design unit, and the display's own.
        let unit = o.h as f32 / DESIGN_H;
        let px = (f64::from(unit) * scale) as f32;
        let layout = overlay.layout().clone();
        let here = |display: &str| layout.choose(display) == Some(o);
        let at = |x: f64, y: f64| {
            (
                x * f64::from((o.w - 1).max(0)),
                y * f64::from((o.h - 1).max(0)),
            )
        };
        let mut changed = match self.panel.display() {
            Some(display) if here(display) => self.panel.show(overlay, t.board, o, now)?,
            _ if self.panel.is_on(t.board) => self.panel.hide(overlay)?,
            _ => false,
        };
        changed |= match self.corner.display() {
            Some(display) if here(display) => self.corner.show(overlay, t.board, o, now)?,
            _ if self.corner.is_on(t.board) => self.corner.hide(overlay)?,
            _ => false,
        };
        for (&id, h) in &self.hands {
            let ring = h.ripple.as_ref().filter(|r| here(&r.1));
            if let Some((since, _, x, y)) = ring {
                let shown = match t.rings.remove(&id) {
                    Some(s) => t.rings.entry(id).or_insert(s),
                    None => {
                        let side = 2.0 * (RING + RING_WIDTH) * unit;
                        let s = Shown::new(overlay, t.board, (side, side), scale)?;
                        t.rings.entry(id).or_insert(s)
                    }
                };
                let k = ease_out(((now - since) / RIPPLE) as f32);
                let seen = h.shown * (1.0 - k) * 0.7;
                let looks = [
                    (k * 200.0) as i32,
                    (seen * 255.0) as i32,
                    id.into(),
                    0,
                    0,
                    0,
                ];
                changed |= shown.draw(overlay, painter, looks, px, now, |c, middle| {
                    let c = c.opacity(seen);
                    let (x, y) = c.to_design(middle);
                    c.ring(x, y, 6.0 + (RING - 6.0) * k, RING_WIDTH, hand::colour(id));
                })?;
                let (x, y) = at(*x, *y);
                changed |= shown.place(overlay, x, y)?;
            } else if let Some(s) = t.rings.remove(&id) {
                overlay.remove_sprite(s.sprite)?;
                changed = true;
            }
            if h.shown > 0.0 && here(&h.told.display) {
                let shown = match t.hands.remove(&id) {
                    Some(s) => t.hands.entry(id).or_insert(s),
                    None => {
                        let side = 2.0 * REACH * SIZE * unit;
                        let s = Shown::new(overlay, t.board, (side, side), scale)?;
                        t.hands.entry(id).or_insert(s)
                    }
                };
                let look = h.look(now);
                let looks = [
                    look.pose as i32,
                    look.player.into(),
                    (look.turn.to_degrees() * 2.0).round() as i32,
                    (look.size * px * 2.0).round() as i32,
                    (look.lift * 20.0).round() as i32,
                    (h.shown * 255.0).round() as i32,
                ];
                changed |= shown.draw(overlay, painter, looks, px, now, |c, middle| {
                    hand::draw(&c.opacity(h.shown), middle, look);
                })?;
                let (x, y) = at(h.told.x, h.told.y);
                changed |= shown.place(overlay, x, y)?;
            } else if let Some(s) = t.hands.remove(&id) {
                overlay.remove_sprite(s.sprite)?;
                changed = true;
            }
            let framed = h.told.frame.filter(|_| h.here && here(&h.told.display));
            let framed = framed.filter(|[l, t, r, b]| (r - l) * (b - t) <= FRAME_MOST);
            // (Without its hand there is nothing it could be under.)
            if let (Some([left, top, right, bottom]), Some(hand)) = (framed, t.hands.get(&id)) {
                let (x0, y0) = at(left, top);
                let (x1, y1) = at(right, bottom);
                let (w, h) = ((x1 - x0) as f32, (y1 - y0) as f32);
                let edge = 2.0 * (FRAME_GAP + FRAME_WIDTH) * unit;
                let size = (w + edge, h + edge);
                let fits = (Shown::whole(size.0), Shown::whole(size.1));
                let shown = match t.frames.remove(&id) {
                    Some(s) if s.size == fits => t.frames.entry(id).or_insert(s),
                    other => {
                        if let Some(s) = other {
                            overlay.remove_sprite(s.sprite)?;
                        }
                        let s = Shown::new(overlay, t.board, size, scale)?;
                        overlay.below(s.sprite, hand.sprite)?;
                        t.frames.entry(id).or_insert(s)
                    }
                };
                let looks = [w as i32, h as i32, id.into(), 0, 0, 0];
                changed |= shown.draw(overlay, painter, looks, px, now, |c, middle| {
                    let gap = vec2(FRAME_GAP, FRAME_GAP) * c.s;
                    let inner = vec2(w, h) * scale as f32;
                    let rect = Rect::from_center_size(middle, inner + gap * 2.0);
                    c.outline(rect, FRAME_ROUND, FRAME_WIDTH, hand::colour(id));
                })?;
                changed |= shown.place(overlay, (x0 + x1) / 2.0, (y0 + y1) / 2.0)?;
            } else if let Some(s) = t.frames.remove(&id) {
                overlay.remove_sprite(s.sprite)?;
                changed = true;
            }
        }
        // Whoever has gone completely.
        for list in [&mut t.hands, &mut t.rings, &mut t.frames] {
            let gone: Vec<Id> = list
                .keys()
                .filter(|id| !self.hands.contains_key(id))
                .copied()
                .collect();
            for id in gone {
                if let Some(s) = list.remove(&id) {
                    overlay.remove_sprite(s.sprite)?;
                    changed = true;
                }
            }
        }
        if changed || moving {
            if t.beat.is_none() {
                overlay.beat(t.board)?;
                t.beat = Some(now);
            }
            overlay.show(t.board)?;
        }
        Ok(())
    }
}

/// Over the apps of this session.
pub fn connect() -> Result<Stage> {
    let overlay = Overlay::connect()?;
    let typing = Typing::connect().inspect_err(|e| eprintln!("catostv-overlay: no keyboard: {e}"));
    Ok(Stage::new(overlay, typing.ok()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pose after `secs` of a hand that is told all the time.
    fn after(told: &hands::Hand, something: bool, secs: f64) -> Pose {
        let mut h = Hand::new(told.clone(), 0.0);
        let mut now = 0.0;
        while now < secs {
            now += 0.016;
            h.tell(told.clone(), now);
            h.step(!told.opens || something, now);
        }
        h.pose(now)
    }

    #[test]
    fn a_hand_opens_over_nothing_on_our_own_pages_only() {
        let home = hands::Hand {
            id: 1,
            opens: true,
            ..Default::default()
        };
        assert_eq!(after(&home, true, 2.0), Pose::Point);
        assert_eq!(after(&home, false, 0.2), Pose::Point, "on its way");
        assert_eq!(after(&home, false, 0.6), Pose::Open);
        let app = hands::Hand {
            opens: false,
            ..home.clone()
        };
        assert_eq!(after(&app, false, 2.0), Pose::Point);
        for hand in [home, app] {
            let holds = hands::Hand {
                pressed: true,
                holds: true,
                ..hand
            };
            assert_eq!(after(&holds, false, 2.0), Pose::Closed);
        }
    }

    #[test]
    fn a_hand_nobody_speaks_of_goes_by_itself() {
        let mut h = Hand::new(hands::Hand::default(), 0.0);
        let mut now = 0.0;
        while now < 1.5 {
            now += 0.016;
            h.step(true, now);
        }
        assert!(h.shown == 1.0 && !h.gone());
        while now < 2.0 {
            now += 0.016;
            h.step(true, now);
        }
        assert!(h.gone());
    }
}
