//! The hand the Wii Remote points with (pictures and where they come from:
//! assets/wii-hand).
//!
//! In apps the compositor draws the pointer: the same hand, as the cursor
//! theme "CatosTV-Wii". On CatosTV's own screens the shell draws it, so that
//! it turns with the remote, presses, shows whose it is, opens when there is
//! nothing to press, and fades when it goes. There is never a second cursor:
//! while the hand is here the compositor's is off.

use crate::canvas::{Canvas, ease_out};
use crate::theme;
use catostv_core::wiimote::{engine::HandState, seat::Id};
use eframe::egui::{self, Color32, Mesh, Pos2, TextureHandle, TextureId, Vec2, pos2, vec2};
use std::f32::consts::{PI, TAU};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Pose {
    Point,
    Open,
    Closed,
}

/// The picture's size and the tip of the finger in it, in shares of its
/// height (VIEW and HOT in assets/wii-hand/draw.py).
const PICTURE: Vec2 = vec2(220.0 / 256.0, 1.0);
const TIP: Vec2 = vec2(90.5 / 256.0, 18.0 / 256.0);
const WRIST: Vec2 = vec2(129.5 / 256.0, 240.0 / 256.0);
/// How high the bundled pictures are (pixels).
const PIXELS: u32 = 320;

/// Height on CatosTV's screens (design units): the hand is about a tenth of
/// the screen, as on the Wii.
pub const SIZE: f32 = 74.0;

/// Seconds the hand takes to come, to go, to press and to turn after the
/// remote.
const COMES: f64 = 0.10;
const GOES: f64 = 0.20;
const PRESSES: f64 = 0.07;
const TURNS: f32 = 0.045;
/// It comes when the pointer has been moved there, and at the latest now.
const WAITS: f64 = 0.06;
/// Nothing to press for this long opens the hand.
const OPENS: f64 = 0.35;
/// The compositor may still report the hand's last way this long after it
/// went.
const LEAVES: f64 = 0.25;
const RIPPLE: f64 = 0.32;

fn picture(pose: Pose, player: Id) -> &'static [u8] {
    macro_rules! of {
        ($name:literal) => {
            match player {
                2 => include_bytes!(concat!("../assets/wii-hand/", $name, "-2.png")),
                3 => include_bytes!(concat!("../assets/wii-hand/", $name, "-3.png")),
                4 => include_bytes!(concat!("../assets/wii-hand/", $name, "-4.png")),
                _ => include_bytes!(concat!("../assets/wii-hand/", $name, "-1.png")),
            }
        };
    }
    match pose {
        Pose::Point => of!("point"),
        Pose::Open => of!("open"),
        Pose::Closed => of!("closed"),
    }
}

/// How high a picture may be drawn (pixels) without getting blurred.
pub const SHARPEST: u32 = PIXELS;

/// The colour of a player's number.
pub fn colour(player: Id) -> Color32 {
    match player {
        2 => theme::rgb((0xF2, 0x35, 0x3A)),
        3 => theme::rgb((0x1F, 0xAE, 0x3C)),
        4 => theme::rgb((0xF0, 0xA1, 0x00)),
        _ => theme::rgb((0x02, 0x8C, 0xFF)),
    }
}

/// The hand and its shadow as textures, `height` pixels high: scaled once,
/// to the size they are drawn in, so that they are sharp on every TV.
fn textures(
    ctx: &egui::Context,
    pose: Pose,
    player: Id,
    height: u32,
) -> Option<(TextureId, TextureId)> {
    let key = egui::Id::new(("wii-hand", pose, player, height));
    if let Some((hand, shadow)) =
        ctx.data_mut(|d| d.get_temp::<(TextureHandle, TextureHandle)>(key))
    {
        return Some((hand.id(), shadow.id()));
    }
    let mut hand = image::load_from_memory(picture(pose, player))
        .ok()?
        .to_rgba8();
    if hand.height() != height {
        let width = (height as f32 * PICTURE.x).round() as u32;
        hand = image::imageops::resize(
            &hand,
            width.max(1),
            height.max(1),
            image::imageops::FilterType::CatmullRom,
        );
    }
    let size = [hand.width() as usize, hand.height() as usize];
    let alpha = image::GrayImage::from_fn(hand.width(), hand.height(), |x, y| {
        image::Luma([hand.get_pixel(x, y).0[3]])
    });
    let soft = image::imageops::blur(&alpha, height as f32 * 0.014);
    let shadow: Vec<u8> = soft.pixels().flat_map(|p| [0, 0, 0, p.0[0]]).collect();
    let load = |name: &str, rgba: &[u8]| {
        ctx.load_texture(
            format!("wii-hand-{name}-{pose:?}-{player}-{height}"),
            egui::ColorImage::from_rgba_unmultiplied(size, rgba),
            egui::TextureOptions::LINEAR,
        )
    };
    let both = (load("hand", hand.as_raw()), load("shadow", &shadow));
    let ids = (both.0.id(), both.1.id());
    ctx.data_mut(|d| d.insert_temp(key, both));
    Some(ids)
}

/// How a hand looks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub pose: Pose,
    pub player: Id,
    /// Clockwise, in radians, around the tip of the finger.
    pub turn: f32,
    /// Height of the picture (design units).
    pub size: f32,
    /// 1 = floats over the screen, 0 = touches it (its shadow).
    pub lift: f32,
}

impl Look {
    pub fn new(pose: Pose, player: Id, size: f32) -> Self {
        Self {
            pose,
            player,
            turn: 0.0,
            size,
            lift: 1.0,
        }
    }

    pub fn turned(self, turn: f32) -> Self {
        Self { turn, ..self }
    }
}

/// Draw a hand with the tip of its finger at `tip` (on the screen).
pub fn draw<H: Copy>(c: &Canvas<H>, tip: Pos2, look: Look) {
    let height = c.len(look.size);
    // One picture for every state of a hand: it shrinks a little when it
    // presses.
    let pixels = (height * c.ctx.pixels_per_point() / 8.0).round() * 8.0;
    let pixels = (pixels as u32).clamp(16, PIXELS);
    let Some((hand, shadow)) = textures(&c.ctx, look.pose, look.player, pixels) else {
        return;
    };
    if !theme::flat() {
        let away = height * (0.012 + 0.032 * look.lift);
        let dark = Color32::from_white_alpha((90.0 - 20.0 * look.lift) as u8);
        turned(
            c,
            shadow,
            tip + vec2(away * 0.35, away),
            height,
            look.turn,
            dark,
        );
    }
    turned(c, hand, tip, height, look.turn, Color32::WHITE);
}

/// The same with the middle of its wrist at `wrist`, and turned around it:
/// to wave.
pub fn draw_at_wrist<H: Copy>(c: &Canvas<H>, wrist: Pos2, look: Look) {
    let (sin, cos) = look.turn.sin_cos();
    let d = (TIP - WRIST) * c.len(look.size);
    draw(
        c,
        wrist + vec2(d.x * cos - d.y * sin, d.x * sin + d.y * cos),
        look,
    );
}

/// A picture of the hand, turned around the tip of the finger.
fn turned<H: Copy>(
    c: &Canvas<H>,
    texture: TextureId,
    tip: Pos2,
    height: f32,
    turn: f32,
    tint: Color32,
) {
    let (sin, cos) = turn.sin_cos();
    let mut mesh = Mesh::with_texture(texture);
    for (x, y) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
        let d = (vec2(x, y) * PICTURE - TIP) * height;
        mesh.vertices.push(egui::epaint::Vertex {
            pos: tip + vec2(d.x * cos - d.y * sin, d.x * sin + d.y * cos),
            uv: pos2(x, y),
            color: tint,
        });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    c.painter.add(mesh);
}

/// The hand on CatosTV's screens. How it looks comes from catostv-inputd,
/// where it is from the compositor like every pointer.
#[derive(Debug, Default)]
pub struct Hand {
    /// As it was told last; `None` = gone.
    told: Option<(Id, HandState)>,
    /// When it came, until it is known where.
    came: Option<f64>,
    went: Option<f64>,
    tip: Option<Pos2>,
    player: Id,
    turn: f32,
    /// 0..=1.
    shown: f32,
    press: f32,
    pressed_at: Option<(f64, Pos2)>,
    /// Over nothing to press since.
    nothing_since: Option<f64>,
    last: f64,
}

impl Hand {
    /// The remote's pointer is on the screen: it is this hand.
    pub fn is_here(&self) -> bool {
        self.told.is_some()
    }

    /// The pointer is moved by the remote, not by a mouse.
    pub fn moves_pointer(&self, now: f64) -> bool {
        self.is_here() || self.went.is_some_and(|t| now - t < LEAVES)
    }

    /// News of the hand. `now` here and below: seconds on one clock that
    /// also runs while nothing is drawn (egui's stands still then).
    pub fn tell(&mut self, look: Option<(Id, HandState)>, now: f64) {
        if look.is_none() && self.is_here() {
            self.went = Some(now);
        }
        if let Some((id, state)) = look {
            if self.told.is_none() {
                self.came = Some(now);
                self.nothing_since = None;
                if self.shown == 0.0 {
                    self.turn = f32::from(state.roll).to_radians();
                }
            }
            self.player = id;
            let was = self.told.is_some_and(|(_, s)| s.pressed);
            if state.pressed
                && !was
                && let Some(tip) = self.tip
            {
                self.pressed_at = Some((now, tip));
            }
        }
        self.told = look;
    }

    /// The compositor moved the pointer.
    pub fn moved(&mut self, to: Pos2) {
        if self.is_here() {
            self.tip = Some(to);
            self.came = None;
        }
    }

    /// One step in time. `pointer`: where the pointer is as far as known;
    /// `target`: there is something to press under it. Returns whether
    /// something still moves.
    fn step(&mut self, pointer: Option<Pos2>, target: bool, now: f64) -> bool {
        // The first frame after a while is not a long one.
        let dt = (now - self.last).clamp(0.0, 0.05);
        self.last = now;
        if let Some(came) = self.came
            && now - came >= WAITS
        {
            self.came = None;
            self.tip = pointer.or(self.tip);
        }
        let here = self.told.is_some() && self.came.is_none() && self.tip.is_some();
        let towards = |v: &mut f32, to: f32, secs: f64| {
            let most = (dt / secs) as f32;
            *v += (to - *v).clamp(-most, most);
            (*v - to).abs() > 1e-3
        };
        let mut moving = towards(
            &mut self.shown,
            f32::from(u8::from(here)),
            if here { COMES } else { GOES },
        );
        let state = self.told.map(|(_, s)| s);
        let pressed = state.is_some_and(|s| s.pressed);
        moving |= towards(&mut self.press, f32::from(u8::from(pressed)), PRESSES);
        if let Some(s) = state {
            let to = f32::from(s.roll).to_radians();
            // The short way round.
            let left = (to - self.turn + PI).rem_euclid(TAU) - PI;
            let k = 1.0 - (-(dt as f32) / TURNS).exp();
            self.turn = (self.turn + left * k + PI).rem_euclid(TAU) - PI;
            moving |= left.abs() > 0.004;
        }
        if target || !here {
            self.nothing_since = None;
        } else {
            self.nothing_since.get_or_insert(now);
        }
        if self.pressed_at.is_some_and(|(t, _)| now - t > RIPPLE) {
            self.pressed_at = None;
        }
        moving || self.came.is_some() || self.pressed_at.is_some()
    }

    fn pose(&self, holds: bool, now: f64) -> Pose {
        if holds {
            Pose::Closed
        } else if self.press == 0.0 && self.nothing_since.is_some_and(|t| now - t >= OPENS) {
            Pose::Open
        } else {
            Pose::Point
        }
    }

    /// Draw it over everything else. `target`: the pointer is over something
    /// to press; `holds`: the remote holds on to something (the test page).
    pub fn show<H: Copy>(
        &mut self,
        c: &Canvas<H>,
        now: f64,
        pointer: Option<Pos2>,
        target: bool,
        holds: bool,
    ) {
        if self.told.is_none() && self.shown == 0.0 {
            return;
        }
        if self.step(pointer, target, now) {
            c.ctx.request_repaint();
        } else if let Some(t) = self.nothing_since
            && now - t < OPENS
        {
            let left = std::time::Duration::from_secs_f64(OPENS - (now - t) + 0.005);
            c.ctx.request_repaint_after(left);
        }
        if let Some((t, at)) = self.pressed_at {
            let k = ease_out(((now - t) / RIPPLE) as f32);
            let c = c.opacity(self.shown * (1.0 - k) * 0.7);
            let (x, y) = c.to_design(at);
            c.ring(x, y, 6.0 + 24.0 * k, 3.0, colour(self.player));
        }
        let Some(tip) = self.tip.filter(|_| self.shown > 0.0) else {
            return;
        };
        let look = Look {
            pose: self.pose(holds, now),
            player: self.player,
            turn: self.turn,
            size: SIZE * (1.0 - 0.09 * self.press) * (0.9 + 0.1 * self.shown),
            lift: 1.0 - self.press,
        };
        draw(&c.opacity(self.shown), tip, look);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const POSES: [Pose; 3] = [Pose::Point, Pose::Open, Pose::Closed];

    #[test]
    fn every_hand_is_bundled_and_its_own() {
        let mut seen = std::collections::HashSet::new();
        for pose in POSES {
            for player in 1..=4 {
                let img = image::load_from_memory(picture(pose, player))
                    .unwrap()
                    .to_rgba8();
                assert_eq!(img.dimensions(), (275, PIXELS), "{pose:?} {player}");
                assert_eq!(img.get_pixel(0, 0).0[3], 0, "nothing around it");
                assert!(seen.insert(img.into_raw()), "{pose:?} {player} is a copy");
            }
        }
        // A fifth remote cannot connect; it would still have a hand.
        assert_eq!(picture(Pose::Point, 9), picture(Pose::Point, 1));
    }

    #[test]
    fn the_finger_points_at_the_pointer() {
        let img = image::load_from_memory(picture(Pose::Point, 1))
            .unwrap()
            .to_rgba8();
        let at = |d: Vec2| {
            let p = (TIP + d) * PIXELS as f32;
            img.get_pixel(p.x as u32, p.y as u32).0
        };
        assert_eq!(at(Vec2::ZERO), [0, 0, 0, 255], "on the outline of the tip");
        assert_eq!(at(vec2(0.0, -0.035))[3], 0, "nothing above it");
        assert_eq!(at(vec2(0.0, 0.1)), [255, 255, 255, 255], "the finger below");
        for side in [-0.12, 0.12] {
            assert_eq!(at(vec2(side, 0.05))[3], 0, "the middle of the finger");
        }
    }

    /// The hand at the end of a second of frames.
    fn run(h: &mut Hand, from: f64, pointer: Option<Pos2>, target: bool) -> f64 {
        for i in 1..=60 {
            h.step(pointer, target, from + f64::from(i) / 60.0);
        }
        from + 1.0
    }

    fn look(roll: i16, pressed: bool) -> Option<(Id, HandState)> {
        Some((1, HandState { roll, pressed }))
    }

    #[test]
    fn it_comes_where_the_pointer_is_moved_to_and_fades_where_it_was() {
        let old = pos2(10.0, 10.0);
        let new = pos2(500.0, 300.0);
        let mut h = Hand::default();
        assert!(!h.is_here());
        h.tell(look(0, false), 1.0);
        assert!(h.is_here());
        // The pointer is still where it was used last: nothing to see there.
        h.step(Some(old), true, 1.02);
        assert_eq!((h.tip, h.shown), (None, 0.0));
        h.moved(new);
        h.step(Some(new), true, 1.04);
        assert_eq!(h.tip, Some(new));
        assert!(h.shown > 0.0);
        let t = run(&mut h, 1.04, Some(new), true);
        assert_eq!(h.shown, 1.0);

        assert!(h.moves_pointer(t + 5.0));
        h.tell(None, t);
        assert!(!h.is_here());
        // The end of its way can come in later than the news that it went.
        assert!(h.moves_pointer(t + 0.2) && !h.moves_pointer(t + 0.3));
        // A mouse is moved while the hand fades.
        h.moved(old);
        assert!(h.step(Some(old), true, t + 0.02));
        assert!(h.shown > 0.0 && h.shown < 1.0);
        assert_eq!(h.tip, Some(new));
        run(&mut h, t, Some(old), true);
        assert_eq!(h.shown, 0.0);
    }

    #[test]
    fn a_hand_that_does_not_move_comes_as_well() {
        let at = pos2(40.0, 50.0);
        let mut h = Hand::default();
        h.tell(look(0, false), 1.0);
        assert!(h.step(Some(at), true, 1.03), "it still waits");
        assert_eq!(h.shown, 0.0);
        h.step(Some(at), true, 1.07);
        h.step(Some(at), true, 1.09);
        assert_eq!(h.tip, Some(at));
        assert!(h.shown > 0.0);
    }

    #[test]
    fn it_turns_the_short_way_and_presses() {
        let at = pos2(40.0, 50.0);
        let mut h = Hand::default();
        h.tell(look(170, false), 1.0);
        assert!((h.turn - 170f32.to_radians()).abs() < 1e-5, "right away");
        h.moved(at);
        let t = run(&mut h, 1.0, Some(at), true);
        h.tell(look(-170, false), t);
        for i in 1..=60 {
            h.step(Some(at), true, t + f64::from(i) / 60.0);
            assert!(h.turn.abs() > 169f32.to_radians(), "{}", h.turn);
        }
        assert!((h.turn + 170f32.to_radians()).abs() < 0.01);

        assert_eq!(h.press, 0.0);
        h.tell(look(-170, true), t + 1.0);
        assert!(h.pressed_at.is_some());
        let t = run(&mut h, t + 1.0, Some(at), true);
        assert_eq!(h.press, 1.0);
        assert!(h.pressed_at.is_none(), "the ripple is over");
        h.tell(look(-170, false), t);
        run(&mut h, t, Some(at), true);
        assert_eq!(h.press, 0.0);
    }

    #[test]
    fn it_opens_where_there_is_nothing_to_press() {
        let at = pos2(40.0, 50.0);
        let mut h = Hand::default();
        h.tell(look(0, false), 1.0);
        h.moved(at);
        let mut t = run(&mut h, 1.0, Some(at), true);
        assert_eq!(h.pose(false, t), Pose::Point);
        // Between two tiles is not nothing.
        h.step(Some(at), false, t + 0.1);
        h.step(Some(at), true, t + 0.2);
        h.step(Some(at), false, t + 0.4);
        assert_eq!(h.pose(false, t + 0.4), Pose::Point);
        t = run(&mut h, t + 0.4, Some(at), false);
        assert_eq!(h.pose(false, t), Pose::Open);
        assert_eq!(h.pose(true, t), Pose::Closed);
        h.step(Some(at), true, t + 0.02);
        assert_eq!(h.pose(false, t + 0.02), Pose::Point, "right away");
    }

    #[test]
    fn it_draws_itself_and_rests() {
        let ctx = egui::Context::default();
        let mut h = Hand::default();
        h.tell(look(20, false), 0.0);
        h.moved(pos2(100.0, 100.0));
        let mut meshes = 0;
        for i in 0..40 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 720.0))),
                ..Default::default()
            };
            let out = ctx.run_ui(input, |ui| {
                let c: Canvas<()> = Canvas::new(ui, 0);
                h.show(&c, f64::from(i) / 60.0, None, true, false);
            });
            meshes = out
                .shapes
                .iter()
                .filter(|s| matches!(s.shape, egui::Shape::Mesh(_)))
                .count();
            out.drop_without_applying_deltas();
        }
        assert_eq!(meshes, 2, "the hand and its shadow");
        assert!(!h.step(None, true, 0.7), "nothing moves any more");
    }
}
