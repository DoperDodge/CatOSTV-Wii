//! The on-screen keyboard over the apps, as `catostv-overlay` shows it: one
//! picture, under the hands. When it opens and what its keys do is decided in
//! [`catostv_core::app_keyboard`]; here it is drawn like the one on CatosTV's
//! own pages ([`crate::widgets::key`]), and its wishes are passed on to the
//! programs.

use super::{Painter, Shown};
use crate::canvas::{Canvas, ease_out};
use crate::raster::{Area, Painting};
use crate::{i18n, theme, widgets};
use catostv_core::app_keyboard::{self, Do, HEIGHT, Keyboard, On, PADDING, Place, Spot, WIDTH};
use catostv_core::hands::{self, News};
use catostv_core::osk::{At, KeyCap};
use catostv_core::outputs::{Layout, Output};
use catostv_core::overlay::{Board, Overlay, Picture, Sprite, Who};
use catostv_core::typing::{Typing, number};
use catostv_core::uinput::{self, Front};
use catostv_core::wiimote::seat::Id;
use catostv_core::wiimote::status::Control;
use catostv_core::{Result, display, prefs};
use std::collections::BTreeMap;
use std::os::fd::BorrowedFd;

/// Seconds it takes to come, to go and to change ends, and a key to light up
/// and to go dark.
const COMES: f64 = 0.20;
const GOES: f64 = 0.14;
const TURNS: f64 = 0.24;
const LIGHTS: f64 = 0.05;
const DIMS: f64 = 0.16;
/// Steps of a key's light that can be told apart.
const SHADES: f32 = 24.0;
const ROUND: f32 = 30.0;
/// What a key may paint around itself: less than half of what is between two.
const ROOM: f32 = 3.0;
/// The picture of the keys, in design units.
const W: f32 = WIDTH as f32;
const H: f32 = HEIGHT as f32;
const PAD: f32 = PADDING as f32;

/// How a key looks.
#[derive(Debug, Clone, PartialEq)]
struct Look {
    key: KeyCap,
    light: u8,
    pressed: bool,
}

/// A key, where it is among them, and where in the picture.
type Key = (At, KeyCap, [f32; 4]);

/// The picture of it.
struct Face {
    painting: Painting,
    /// Pixels for each design unit.
    unit: f32,
    looks: Vec<Look>,
}

impl Face {
    fn new(w: u32, h: u32) -> Self {
        Self {
            painting: Painting::new(w, h),
            unit: w as f32 / W,
            looks: Vec::new(),
        }
    }

    /// Draw the keys that look different. Where that was.
    fn paint(&mut self, painter: &mut Painter, keys: &[Key], looks: &[Look], now: f64) -> Area {
        let all = looks.len() != self.looks.len();
        let new: Vec<usize> = (0..looks.len())
            .filter(|&i| all || looks[i] != self.looks[i])
            .collect();
        if new.is_empty() {
            return Area::NOTHING;
        }
        let rect = |i: usize| keys[i].2.map(|v| v * self.unit);
        let areas: Vec<Area> = if all {
            vec![self.painting.all()]
        } else {
            let around = |i| {
                let ([x, y, w, h], pad) = (rect(i), PAD * self.unit);
                let out = ROOM * self.unit;
                let px = |v: f32| (v + pad).round() as i32;
                Area {
                    x0: px(x - out),
                    y0: px(y - out),
                    x1: px(x + w + out),
                    y1: px(y + h + out),
                }
                .within(self.painting.all())
            };
            new.iter().copied().map(around).collect()
        };
        painter.repaint(&mut self.painting, &areas, self.unit, now, |c| {
            background(c);
            for &i in &new {
                let (look, [x, y, w, h]) = (&looks[i], keys[i].2);
                let mut rect = c.r(x + PAD, y + PAD, w, h);
                if look.pressed {
                    rect = rect.shrink(c.len(1.5));
                }
                widgets::key(c, rect, &look.key, f32::from(look.light) / SHADES);
            }
        });
        self.looks = looks.to_vec();
        areas.into_iter().fold(Area::NOTHING, Area::with)
    }
}

/// It on the screen.
struct Drawn {
    board: Board,
    sprite: Sprite,
    /// In logical pixels.
    size: (i32, i32),
    face: Face,
    at: Option<(i32, i32)>,
}

pub(super) struct Panel {
    rules: Keyboard,
    /// Without it nothing can be typed, and it never opens.
    typing: Option<Typing>,
    painter: Option<Painter>,
    /// With the fonts for Chinese.
    cjk: bool,
    /// Where it is, or was last; the share of the display the TV may cut off.
    place: Place,
    inset: f64,
    /// 0..=1: how far it has come, and how far it is at the top.
    here: f32,
    end: f32,
    lights: BTreeMap<At, f32>,
    last: f64,
    drawn: Option<Drawn>,
    /// What is where on it.
    on: BTreeMap<Who, On>,
    /// What the service was told.
    said: Option<Spot>,
}

fn towards(v: &mut f32, to: f32, step: f64) -> bool {
    *v += (to - *v).clamp(-step as f32, step as f32);
    *v != to
}

impl Panel {
    pub fn new(typing: Option<Typing>) -> Self {
        // Left behind by one that did not end in order.
        app_keyboard::say(None);
        Self {
            rules: Keyboard::new(),
            typing,
            painter: None,
            cjk: false,
            place: Place::default(),
            inset: 0.0,
            here: 0.0,
            end: 0.0,
            lights: BTreeMap::new(),
            last: 0.0,
            drawn: None,
            on: BTreeMap::new(),
            said: None,
        }
    }

    pub fn as_fd(&self) -> Option<BorrowedFd<'_>> {
        self.typing.as_ref().map(Typing::as_fd)
    }

    /// The display it is on, as long as something of it is seen.
    pub fn display(&self) -> Option<&str> {
        (self.here > 0.0).then_some(&self.place.display)
    }

    pub fn next(&self) -> Option<f64> {
        self.rules.next()
    }

    // ----------------------------------------------------------- news

    /// A hand; `before`: it pressed already.
    pub fn hand(&mut self, hand: &hands::Hand, before: bool, layout: &Layout, now: f64) {
        let app = hand.pressed && !before && uinput::front() != Front::Shell;
        let on = self.under(hand, layout);
        self.rules.hand(hand, on, app, now);
    }

    pub fn hand_gone(&mut self, id: Id, now: f64) {
        self.rules.hand_gone(id, now);
    }

    /// Returns whether it matters where the pointer is.
    pub fn told(&mut self, news: &News, now: f64) -> bool {
        match *news {
            News::Click if uinput::front() == Front::Shell => return false,
            News::Click => self.rules.click(now),
            News::Text(text) => self.rules.in_android(text, now),
            News::Keyboard(open) => self.rules.ask(open, now),
            News::Hand(_) | News::Gone(_) | News::On(_) | News::Sheet(_) => {}
        }
        *news == News::Click
    }

    pub fn clicked_at(&mut self, display: &str, y: f64) {
        self.rules.clicked_at(display, y);
    }

    /// The programs, and other keyboards.
    pub fn hear(&mut self, now: f64) -> Result<()> {
        if let Some(t) = &mut self.typing {
            for event in t.events()? {
                self.rules.hear(event, now);
            }
        }
        Ok(())
    }

    /// Something is on it (logical pixels from its corner).
    pub fn at(&mut self, who: Who, x: f64, y: f64) {
        let Some(d) = &self.drawn else { return };
        let unit = f64::from(d.size.0) / WIDTH;
        let on = self.key_at(x / unit, y / unit);
        self.on.insert(who, on);
        if who == Who::Pointer {
            self.rules.pointer(on);
        }
    }

    pub fn down(&mut self, who: Who, now: f64) {
        if let Some(On::Key(key)) = self.on.get(&who) {
            self.rules.down(who, *key, now);
        }
    }

    pub fn up(&mut self, who: Who) {
        self.rules.up(who);
    }

    pub fn away(&mut self, who: Who) {
        self.on.remove(&who);
        if who == Who::Pointer {
            self.rules.pointer(On::Elsewhere);
        }
    }

    fn key_at(&self, x: f64, y: f64) -> On {
        let (x, y) = (x as f32 - PAD, y as f32 - PAD);
        match self.rules.keys().at(W - 2.0 * PAD, x, y) {
            Some(key) => On::Key(key),
            None => On::Panel,
        }
    }

    fn under(&self, hand: &hands::Hand, layout: &Layout) -> On {
        let Some((place, o)) = self.rules.place().zip(layout.choose(&hand.display)) else {
            return On::Elsewhere;
        };
        if layout.choose(&place.display) != Some(o) {
            return On::Elsewhere;
        }
        let [x, y, w, h] = place.on(o.w.into(), o.h.into(), self.inset);
        let (hx, hy) = (hand.x * f64::from(o.w) - x, hand.y * f64::from(o.h) - y);
        if (0.0..w).contains(&hx) && (0.0..h).contains(&hy) {
            self.key_at(hx * WIDTH / w, hy * HEIGHT / h)
        } else {
            On::Elsewhere
        }
    }

    /// The room the program in front is to leave: at which end of which
    /// display, and how much (logical pixels).
    pub fn room(&self, layout: &Layout) -> Option<(Output, bool, i32)> {
        let place = self.rules.place().filter(|_| self.rules.needs_room())?;
        let o = layout.choose(&place.display)?;
        let h = f64::from(o.h);
        let [_, y, _, kh] = place.on(o.w.into(), h, self.inset);
        let high = if place.top { y + kh } else { h - y };
        Some((o.clone(), place.top, high.ceil() as i32))
    }

    // ----------------------------------------------------------- work

    /// What is due, and everything that has to be done because of the news.
    pub fn work(&mut self, layout: &Layout, now: f64) -> Result<()> {
        self.rules.tick(now);
        if self.typing.is_none() {
            self.rules.ask(Some(false), now);
        }
        for d in self.rules.take() {
            if let Do::Feel(id) = d {
                // (Nobody there to let it be felt: nothing is lost.)
                let _ = Control::Hover(Some(id)).send();
                continue;
            }
            let Some(t) = &mut self.typing else { continue };
            match d {
                Do::Write(c) => t.write(c)?,
                Do::WithCtrl(c) => t.with_ctrl(c)?,
                Do::Press(code) => t.press(number(code, uinput::front()))?,
                Do::Pass(code, down) => t.pass(code, down)?,
                Do::Modifiers(state) => t.modifiers(state)?,
                Do::Hold => t.hold()?,
                Do::LetGo => t.let_go()?,
                Do::Feel(_) => {}
            }
        }
        if let Some(place) = self.rules.place() {
            if self.here == 0.0 {
                let place = place.clone();
                self.begin(&place);
            } else {
                self.place.clone_from(place);
            }
        }
        self.say(layout);
        Ok(())
    }

    /// It comes: in the colours and the language CatosTV has now.
    fn begin(&mut self, place: &Place) {
        self.place.clone_from(place);
        self.end = f32::from(u8::from(place.top));
        self.lights.clear();
        let prefs = prefs::load();
        theme::set_accent(&prefs.accent);
        theme::set_theme(prefs.theme);
        i18n::apply(&prefs.lang);
        self.inset = f64::from(display::load_prefs().safe_area_pct) / 100.0;
        let cjk = i18n::needs_cjk();
        if self.painter.is_none() || cjk && !self.cjk {
            let painter = Painter::default();
            theme::set_fonts(&painter.ctx, cjk);
            (self.painter, self.cjk) = (Some(painter), cjk);
        }
    }

    /// Tell the service where it is.
    fn say(&mut self, layout: &Layout) {
        let at = self.rules.place().and_then(|p| {
            let o = layout.choose(&p.display)?;
            let (w, h) = (f64::from(o.w), f64::from(o.h));
            let [x, y, kw, kh] = p.on(w, h, self.inset);
            Some((o.name.clone(), [x / w, y / h, (x + kw) / w, (y + kh) / h]))
        });
        if at != self.said {
            app_keyboard::say(at.as_ref());
            self.said = at;
        }
    }

    /// One step in time; whether it still changes.
    pub fn step(&mut self, now: f64) -> bool {
        let dt = (now - self.last).clamp(0.0, 0.05);
        self.last = now;
        let open = self.rules.place().is_some();
        let (to, secs) = if open { (1.0, COMES) } else { (0.0, GOES) };
        let mut moving = towards(&mut self.here, to, dt / secs);
        let end = f32::from(u8::from(self.place.top));
        moving |= towards(&mut self.end, end, dt / TURNS);
        if open {
            for (key, ..) in self.rules.keys().places(W - 2.0 * PAD) {
                let to = if self.rules.lit(key) { 1.0 } else { 0.0 };
                let secs = if to > 0.0 { LIGHTS } else { DIMS };
                moving |= towards(self.lights.entry(key).or_default(), to, dt / secs);
            }
        }
        moving
    }

    /// Show it on this board. Whether something changed.
    pub fn show(
        &mut self,
        overlay: &mut Overlay,
        board: Board,
        o: &Output,
        now: f64,
    ) -> Result<bool> {
        let (w, h) = (f64::from(o.w), f64::from(o.h));
        let at = |top| {
            Place {
                top,
                ..self.place.clone()
            }
            .on(w, h, self.inset)
        };
        let ([x, bottom, kw, kh], [_, top, ..]) = (at(false), at(true));
        let size = (Shown::whole(kw as f32), Shown::whole(kh as f32));
        let scale = o.scale();
        let px = |side: i32| (f64::from(side) * scale).round() as u32;
        let fits = |d: &Drawn| {
            let painted = (d.face.painting.w, d.face.painting.h);
            (d.board, d.size, painted) == (board, size, (px(size.0), px(size.1)))
        };
        if !self.drawn.as_ref().is_some_and(fits) {
            self.hide(overlay)?;
            let sprite = overlay.sprite(board, true)?;
            overlay.lowest(sprite)?;
            self.drawn = Some(Drawn {
                board,
                sprite,
                size,
                face: Face::new(px(size.0), px(size.1)),
                at: None,
            });
        }
        let mut changed = self.draw(overlay, now)?;
        let Some(d) = &mut self.drawn else {
            return Ok(changed);
        };
        // It slides in from the edge it is at.
        let turn = f64::from(ease_out(self.end));
        let there = bottom + (top - bottom) * turn;
        let from = if self.place.top { -kh } else { h };
        let y = from + (there - from) * f64::from(ease_out(self.here));
        let at = (x.round() as i32, y.round() as i32);
        if d.at != Some(at) {
            d.at = Some(at);
            overlay.place(d.sprite, at.0, at.1)?;
            changed = true;
        }
        Ok(changed)
    }

    fn draw(&mut self, overlay: &mut Overlay, now: f64) -> Result<bool> {
        let (Some(d), Some(painter)) = (&mut self.drawn, &mut self.painter) else {
            return Ok(false);
        };
        let keys = self.rules.keys().places(W - 2.0 * PAD);
        let look = |(at, key, _): &Key| Look {
            key: key.clone(),
            light: (self.lights.get(at).copied().unwrap_or(0.0) * SHADES).round() as u8,
            pressed: self.rules.pressed(*at),
        };
        let looks: Vec<Look> = keys.iter().map(look).collect();
        let changed = d.face.paint(painter, &keys, &looks, now);
        if changed.is_empty() {
            return Ok(false);
        }
        let painting = &d.face.painting;
        overlay.draw(
            d.sprite,
            &Picture {
                w: painting.w,
                h: painting.h,
                pixels: &painting.pixels,
                size: d.size,
                changed: changed.corner_and_size(),
            },
        )?;
        Ok(true)
    }

    /// Take it away, if it is there. Whether it was.
    pub fn hide(&mut self, overlay: &mut Overlay) -> Result<bool> {
        let Some(d) = self.drawn.take() else {
            return Ok(false);
        };
        self.left();
        overlay.remove_sprite(d.sprite).map(|()| true)
    }

    /// Its board is gone.
    pub fn lost(&mut self, board: Board) {
        if self.drawn.take_if(|d| d.board == board).is_some() {
            self.left();
        }
    }

    /// Nothing is on it any more (and nobody says so when it is gone).
    fn left(&mut self) {
        for who in std::mem::take(&mut self.on).into_keys() {
            self.up(who);
            self.away(who);
        }
    }

    pub fn is_on(&self, board: Board) -> bool {
        self.drawn.as_ref().is_some_and(|d| d.board == board)
    }
}

fn background(c: &Canvas<()>) {
    let all = c.r(0.0, 0.0, W, H);
    if theme::flat() {
        c.fill(all, ROUND.min(28.0), theme::surface(1));
        return;
    }
    // (Nothing of the page between the letters.)
    c.fill(all, ROUND, theme::rgb(theme::PANEL));
    c.outline(all, ROUND, 1.0, theme::border_hi());
}

#[cfg(test)]
mod tests {
    use super::*;
    use catostv_core::osk::Keys;

    #[test]
    fn what_changes_is_drawn_as_if_all_were_drawn_anew() {
        let mut painter = Painter::default();
        theme::set_fonts(&painter.ctx, false);
        let mut keys = Keys::for_apps();
        let mut face = Face::new(735, 210);
        let mut n: u32 = 7;
        for round in 0..12 {
            if round % 4 == 3 {
                keys.shift();
            }
            let places = keys.places(W - 2.0 * PAD);
            let looks: Vec<Look> = places
                .iter()
                .map(|(_, key, _)| {
                    n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                    let light = if n >> 16 & 7 == 0 { n >> 20 } else { 0 };
                    Look {
                        key: key.clone(),
                        light: (light % 25) as u8,
                        pressed: n >> 16 & 15 == 0,
                    }
                })
                .collect();
            let changed = face.paint(&mut painter, &places, &looks, 0.0);
            assert!(!changed.is_empty());
            let mut anew = Face::new(735, 210);
            anew.paint(&mut painter, &places, &looks, 0.0);
            assert!(
                face.painting.pixels == anew.painting.pixels,
                "round {round}"
            );
            let again = face.paint(&mut painter, &places, &looks, 0.0);
            assert!(again.is_empty(), "nothing changed");
        }
    }
}
