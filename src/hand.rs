//! The hand the Wii Remote points with (pictures and where they come from:
//! assets/wii-hand), as CatosTV's pages show it: the picture of the remote in
//! Settings, and the hand that waves.
//!
//! The hands that point are drawn by catostv-overlay, over Home as over every
//! app. Home only hears from catostv-inputd that there is one (`Hand`), and
//! tells the overlay whether there is something to press under it.

use crate::canvas::Canvas;
use crate::theme;
use catostv_core::wiimote::seat::Id;
use eframe::egui::{self, Color32, Mesh, Pos2, TextureHandle, TextureId, Vec2, pos2, vec2};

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

/// The compositor may still report the hand's last way this long after it
/// went.
const LEAVES: f64 = 0.25;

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

/// Whether a remote's hand moves the pointer, as catostv-inputd says.
#[derive(Debug, Default)]
pub struct Hand {
    here: bool,
    went: Option<f64>,
    /// What the overlay was told last ([`Self::comes_onto`]).
    on: Option<bool>,
}

impl Hand {
    pub fn is_here(&self) -> bool {
        self.here
    }

    /// The pointer is moved by the remote, not by a mouse.
    pub fn moves_pointer(&self, now: f64) -> bool {
        self.here || self.went.is_some_and(|t| now - t < LEAVES)
    }

    /// There is something to press under it, or nothing. Returns whether that
    /// is news.
    pub fn comes_onto(&mut self, something: bool) -> bool {
        self.on.replace(something) != Some(something)
    }

    /// It came or went. `now` here and above: seconds on one clock that also
    /// runs while nothing is drawn (egui's stands still then).
    pub fn tell(&mut self, here: bool, now: f64) {
        if self.here && !here {
            self.went = Some(now);
        }
        self.here = here;
        self.on = None;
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

    /// The end of its way can come in later than the news that it went.
    #[test]
    fn the_pointer_is_the_hands_until_it_has_arrived() {
        let mut h = Hand::default();
        assert!(!h.is_here() && !h.moves_pointer(0.0));
        h.tell(true, 1.0);
        assert!(h.is_here() && h.moves_pointer(9.0));
        h.tell(false, 9.0);
        assert!(!h.is_here());
        assert!(h.moves_pointer(9.2) && !h.moves_pointer(9.3));
        // Nobody there, said once more.
        h.tell(false, 12.0);
        assert!(!h.moves_pointer(12.1));
    }

    #[test]
    fn the_overlay_is_told_what_it_is_on_once() {
        let mut h = Hand::default();
        h.tell(true, 1.0);
        let news: Vec<bool> = [false, false, true, true, false]
            .map(|on| h.comes_onto(on))
            .into();
        assert_eq!(news, [true, false, true, false, true]);
        // It was away: who draws it may be a new one.
        h.tell(true, 9.0);
        assert!(h.comes_onto(false));
    }

    #[test]
    fn a_hand_has_a_shadow() {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 720.0))),
            ..Default::default()
        };
        let out = ctx.run_ui(input, |ui| {
            let c: Canvas<()> = Canvas::new(ui, 0);
            draw(&c, pos2(100.0, 100.0), Look::new(Pose::Point, 1, 74.0));
        });
        let meshes = out
            .shapes
            .iter()
            .filter(|s| matches!(s.shape, egui::Shape::Mesh(_)))
            .count();
        out.drop_without_applying_deltas();
        assert_eq!(meshes, 2);
    }
}
